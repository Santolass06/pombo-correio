//! Convite e troca de listas entre dois servidores a sério, em loopback.

use std::{
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};

use pombo_correio_core::{
    family::{Action, FamilyKey, Membership},
    identity::Identity,
};
use pombo_correio_net::{
    Event, Metrics,
    family::{Family, Founding},
    protocol::DeliveredList,
    receive,
    exchange::{self, InviteOutcome, Invitation},
};

struct Device {
    dir: PathBuf,
    me: Identity,
    family: Arc<Family>,
    address: SocketAddr,
    invitations: Arc<Mutex<Vec<Invitation>>>,
}

impl Drop for Device {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl Device {
    async fn new(name: &str) -> Self {
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("convite-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let me = Identity::generate(name);
        let family = Arc::new(Family::load(dir.join("familia.json")));
        let invitations: Arc<Mutex<Vec<Invitation>>> = Default::default();
        let port = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap().local_addr().unwrap().port();
        let guard = invitations.clone();
        tokio::spawn(receive::serve_in_family(
            me.clone(),
            dir.join("recebidos"),
            Arc::new(|_| Ok(pombo_correio_net::trusted::Admission::Acceptance { previous_name: None })),
            port,
            Arc::new(move |e| {
                if let Event::Invitation(c) = e {
                    guard.lock().unwrap().push(c);
                }
            }),
            Default::default(),
            Metrics::in_dir(&dir),
            family.clone(),
        ));
        let address: SocketAddr = ([127, 0, 0, 1], port).into();
        for _ in 0..100 {
            if tokio::net::TcpStream::connect(address).await.is_ok() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        Self { dir, me, family, address, invitations }
    }

    fn admin(&self) -> PathBuf {
        self.dir.join("administracao")
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn invite_accept_and_exchange_lists() {
    let a = Device::new("a").await;
    let n = Device::new("n").await;
    a.family.create(Founding::new(&a.me.public()).unwrap(), &a.admin()).unwrap();

    // O número compara-se pela identidade que o destino apresenta.
    let who = exchange::identity_at(n.address).await.unwrap();
    assert_eq!(who, n.me.public());

    // A convida; N vê o convite, mas não entra sozinho.
    assert_eq!(exchange::invite(&a.me, &a.family, &a.admin(), n.address, &who).await.unwrap(), InviteOutcome::Delivered);
    let invitation = n.invitations.lock().unwrap().pop().expect("o convite não chegou");
    assert_eq!(invitation.from, a.me.public());
    assert!(n.family.list().is_none());
    exchange::accept(&n.family, invitation).unwrap();
    assert!(n.dir.join("familia-raiz").exists(), "a raiz não ficou fixada");

    // Já dentro, outro convite diz que já está numa família (e não assina
    // outra inscrição).
    let entries = a.family.list().unwrap().ids().len();
    assert_eq!(exchange::invite(&a.me, &a.family, &a.admin(), n.address, &who).await.unwrap(), InviteOutcome::AlreadyInFamily);
    assert_eq!(a.family.list().unwrap().ids().len(), entries);

    // A muda a validade; N sabe-o na troca seguinte, nos dois sentidos.
    let key = a.family.my_key(&a.admin()).unwrap();
    a.family.sign(&key, Action::Validity { days: Some(30) }).unwrap();
    assert_eq!(exchange::exchange(&n.me, &n.family, &n.admin(), a.address, &a.me.public()).await.unwrap(), 1);
    assert_eq!(n.family.list(), a.family.list());
    a.family.sign(&key, Action::Validity { days: Some(90) }).unwrap();
    // De A para N: A não aprende nada, N junta o que A lhe mandou.
    assert_eq!(exchange::exchange(&a.me, &a.family, &a.admin(), n.address, &n.me.public()).await.unwrap(), 0);
    assert_eq!(n.family.list(), a.family.list());

    // Revogado, N já não troca com A: nem recebe a lista, nem lhe entrega nada.
    a.family.sign(&key, Action::Revoke { fingerprint: n.me.public().fingerprint(), name: "n".into() }).unwrap();
    let before = a.family.list();
    let error = exchange::exchange(&n.me, &n.family, &n.admin(), a.address, &a.me.public())
        .await
        .unwrap_err();
    assert!(
        error.to_string().contains("revogado"),
        "o 403 diz-se: {error:#}"
    );
    assert_eq!(a.family.list(), before);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_invitation_from_another_identity_than_the_destinations_does_not_join() {
    let a = Device::new("a2").await;
    let n = Device::new("n2").await;
    a.family.create(Founding::new(&a.me.public()).unwrap(), &a.admin()).unwrap();
    // A inscreve e convida outro aparelho, mas manda para o endereço de N.
    let other = Identity::generate("outro").public();
    let before = a.family.list();
    assert!(
        exchange::invite(&a.me, &a.family, &a.admin(), n.address, &other)
            .await
            .is_err()
    );
    assert!(n.invitations.lock().unwrap().is_empty());
    assert_eq!(
        a.family.list(),
        before,
        "a inscrição só se grava com o «sim»"
    );
}

/// Convidar um aparelho que já está noutra família não o deixa inscrito na
/// lista de quem convidou (membro fantasma, que só uma revogação tirava).
#[tokio::test(flavor = "multi_thread")]
async fn an_invitation_to_someone_already_in_a_family_leaves_no_trace() {
    let a = Device::new("a3").await;
    let n = Device::new("n3").await;
    a.family
        .create(Founding::new(&a.me.public()).unwrap(), &a.admin())
        .unwrap();
    n.family
        .create(Founding::new(&n.me.public()).unwrap(), &n.admin())
        .unwrap();
    let before = a.family.list();
    let who = exchange::identity_at(n.address).await.unwrap();
    assert_eq!(
        exchange::invite(&a.me, &a.family, &a.admin(), n.address, &who)
            .await
            .unwrap(),
        InviteOutcome::AlreadyInFamily
    );
    assert_eq!(a.family.list(), before);
    assert_eq!(
        a.family.membership(&who),
        pombo_correio_core::family::Membership::Outsider
    );
    // Sem ninguém a responder, também nada muda.
    let closed: SocketAddr = ([127, 0, 0, 1], 1).into();
    assert!(
        exchange::invite(&a.me, &a.family, &a.admin(), closed, &who)
            .await
            .is_err()
    );
    assert_eq!(a.family.list(), before);
}

/// Entrega um convite feito à mão (cifrado para `para`) e devolve o estado.
async fn deliver(
    from: &Identity,
    key: &FamilyKey,
    family: &Family,
    to: &Device,
) -> reqwest::StatusCode {
    let list = serde_json::to_string(&family.list().unwrap().export()).unwrap();
    let body = DeliveredList::invitation(from, key, list, &to.me.public()).encrypt(&to.me.public()).unwrap();
    reqwest::Client::new()
        .post(format!("http://{}/familia/convite", to.address))
        .json(&body)
        .send()
        .await
        .unwrap()
        .status()
}

/// Só convida uma chave em funções, entregue por um membro e, se a nomeação
/// diz o aparelho, por esse aparelho. Cada caso isola a sua condição: N é
/// sempre membro na lista que chega.
#[tokio::test(flavor = "multi_thread")]
async fn only_a_key_in_office_invites_through_its_device() {
    let a = Device::new("a4").await;
    let n = Device::new("n4").await;
    let founding = Founding::new(&a.me.public()).unwrap();
    let root = FamilyKey::from_bytes(founding.root().bytes());
    a.family.create(founding, &a.admin()).unwrap();
    let mine = a.family.my_key(&a.admin()).unwrap();
    let enroll = |who: &Identity| Action::Enroll { fingerprint: who.public().fingerprint(), name: who.label.clone() };
    a.family.sign(&mine, enroll(&n.me)).unwrap();
    // Uma chave retirada (N inscrito por outra, em funções).
    let old = FamilyKey::generate();
    a.family.sign(&root, Action::Appoint { admin: old.public(), name: "Antigo".into(), device: None }).unwrap();
    a.family.sign(&root, Action::Remove { admin: old.public(), name: "Antigo".into(), keep: vec![] }).unwrap();
    assert_eq!(deliver(&a.me, &old, &a.family, &n).await, 403, "chave retirada");
    // A chave deste aparelho, entregue por outro membro.
    let other = Identity::generate("Outro");
    a.family.sign(&mine, enroll(&other)).unwrap();
    assert_eq!(deliver(&other, &mine, &a.family, &n).await, 403, "chave de outro aparelho");
    // Uma chave em funções sem aparelho dito, entregue por quem não é membro.
    let loose = FamilyKey::generate();
    a.family.sign(&root, Action::Appoint { admin: loose.public(), name: "Solta".into(), device: None }).unwrap();
    assert_eq!(deliver(&Identity::generate("Estranho"), &loose, &a.family, &n).await, 403, "quem entrega não é membro");
    // O aparelho de administração revogado, com a chave ainda em funções.
    a.family.sign(&mine, Action::Revoke { fingerprint: other.public().fingerprint(), name: "Outro".into() }).unwrap();
    assert_eq!(deliver(&other, &loose, &a.family, &n).await, 403, "quem entrega foi revogado");
    assert!(n.invitations.lock().unwrap().is_empty());
    // E o caso certo passa.
    assert_eq!(deliver(&a.me, &mine, &a.family, &n).await, 202);
    assert_eq!(n.invitations.lock().unwrap().len(), 1);
}

/// O 202 perdido: N entra, A não gravou. A troca de N com A fecha-o (P1 da
/// revisão de `arrumacoes`).
#[tokio::test(flavor = "multi_thread")]
async fn a_lost_202_closes_on_the_next_exchange() {
    let a = Device::new("a6").await;
    let n = Device::new("n6").await;
    a.family.create(Founding::new(&a.me.public()).unwrap(), &a.admin()).unwrap();
    let key = a.family.my_key(&a.admin()).unwrap();
    // A cópia que `convidar` manda, sem o `juntar` do 202.
    let mut copy = a.family.list().unwrap();
    copy
        .sign(&key, Action::Enroll { fingerprint: n.me.public().fingerprint(), name: "n".into() }, 1)
        .unwrap();
    exchange::accept(&n.family, Invitation { from: a.me.public(), admin: "a".into(), list: copy }).unwrap();
    assert_eq!(a.family.membership(&n.me.public()), Membership::Outsider);
    exchange::exchange(&n.me, &n.family, &n.admin(), a.address, &a.me.public()).await.unwrap();
    assert!(matches!(a.family.membership(&n.me.public()), Membership::Member { .. }), "a troca não fechou o 202 perdido");
    assert!(!n.family.unknown(&n.me.public()));
}

/// A cópia velha de um administrador retirado ainda convida (não se apanha
/// offline), mas N vê que nenhum membro o reconhece e pode sair.
#[tokio::test(flavor = "multi_thread")]
async fn a_removed_admins_old_copy_warns_and_lets_leave() {
    let a = Device::new("a7").await;
    let b = Device::new("b7").await;
    let n = Device::new("n7").await;
    let founding = Founding::new(&a.me.public()).unwrap();
    let root = FamilyKey::from_bytes(founding.root().bytes());
    a.family.create(founding, &a.admin()).unwrap();
    let mine = a.family.my_key(&a.admin()).unwrap();
    let kb = FamilyKey::generate();
    a.family.sign(&mine, Action::Enroll { fingerprint: b.me.public().fingerprint(), name: "b".into() }).unwrap();
    a.family
        .sign(&root, Action::Appoint { admin: kb.public(), name: "B".into(), device: Some(b.me.public().fingerprint()) })
        .unwrap();
    // B guarda a cópia; depois a raiz retira-o. B segue a lista atual.
    let old = Family::none();
    old.follow(a.family.list().unwrap()).unwrap();
    a.family.sign(&root, Action::Remove { admin: kb.public(), name: "B".into(), keep: vec![] }).unwrap();
    b.family.follow(a.family.list().unwrap()).unwrap();
    // Na cópia, B inscreve N e convida: o cartão aparece.
    old.sign(&kb, Action::Enroll { fingerprint: n.me.public().fingerprint(), name: "n".into() }).unwrap();
    assert_eq!(deliver(&b.me, &kb, &old, &n).await, 202);
    let invitation = n.invitations.lock().unwrap().pop().unwrap();
    assert!(invitation.updated() > 0);
    exchange::accept(&n.family, invitation).unwrap();
    // Nenhum membro o reconhece: a família fica marcada, e pode sair-se.
    for (who, spot) in [(&a, a.address), (&b, b.address)] {
        exchange::exchange(&n.me, &n.family, &n.admin(), spot, &who.me.public()).await.unwrap();
    }
    assert!(n.family.unknown(&n.me.public()));
    assert!(n.family.panel(&n.admin(), &n.me.public()).unwrap().unknown);
    assert_eq!(a.family.membership(&n.me.public()), Membership::Outsider, "A não aceitou N");
    n.family.leave(&n.admin()).unwrap();
    assert!(n.family.list().is_none());
    assert!(!n.dir.join("familia.json").exists());
    let listed: Vec<_> = std::fs::read_dir(&n.dir).unwrap().flatten().map(|e| e.file_name().into_string().unwrap()).collect();
    assert!(listed.iter().any(|f| f.starts_with("familia.json.saida-")), "não ficou guardado: {listed:?}");
    // Um administrador não sai.
    assert!(a.family.leave(&a.admin()).is_err());
}

/// A troca periódica só troca com quem apresenta a identidade que o anúncio
/// diz: um anúncio com a impressão de um membro, à frente de outro aparelho,
/// não recebe a lista.
#[tokio::test(flavor = "multi_thread")]
async fn the_periodic_exchange_checks_the_announced_fingerprint() {
    use pombo_correio_net::discovery::{Discovered, short_fingerprint};
    let a = Device::new("a5").await;
    let n = Device::new("n5").await;
    let intruder = Device::new("i5").await;
    a.family
        .create(Founding::new(&a.me.public()).unwrap(), &a.admin())
        .unwrap();
    let who = exchange::identity_at(n.address).await.unwrap();
    exchange::invite(&a.me, &a.family, &a.admin(), n.address, &who)
        .await
        .unwrap();
    exchange::accept(&n.family, n.invitations.lock().unwrap().pop().unwrap()).unwrap();
    let key = a.family.my_key(&a.admin()).unwrap();
    a.family
        .sign(&key, Action::Validity { days: Some(30) })
        .unwrap();
    let seen = |address, fingerprint: &Identity| Discovered {
        name: "x".into(),
        address,
        fingerprint: Some(short_fingerprint(&fingerprint.public())),
    };
    // A impressão de N (membro) à frente de outro aparelho: A não troca,
    // porque quem responde não é quem se anunciou. (Um anúncio com a
    // impressão de quem não é membro nem chega a ser contactado.)
    let seen_devices = vec![seen(intruder.address, &n.me), seen(n.address, &intruder.me)];
    assert_eq!(exchange::exchange_with_seen(&a.me, &a.family, &a.admin(), seen_devices).await, 0);
    assert_ne!(n.family.list(), a.family.list(), "N não devia ter recebido a lista");
    // Com o anúncio certo de A, N aprende a validade nova.
    let seen_devices = vec![seen(a.address, &a.me)];
    assert_eq!(exchange::exchange_with_seen(&n.me, &n.family, &n.admin(), seen_devices).await, 1);
    assert_eq!(n.family.list(), a.family.list());
}

/// O limite por endereço admite à entrada: esgotadas as fichas com pedidos
/// recusados, o seguinte leva 503 `cheio` com `Retry-After`, mesmo com um
/// corpo que nem se chega a ler.
#[tokio::test(flavor = "multi_thread")]
async fn the_limit_rejects_before_reading_the_body() {
    let n = Device::new("n8").await;
    let client = reqwest::Client::new();
    let url = format!("http://{}/familia/convite", n.address);
    for _ in 0..10 {
        let r = client.post(&url).header("content-type", "application/json").body("{}").send().await.unwrap();
        assert_eq!(r.status(), 422);
    }
    let r = client.post(&url).header("content-type", "application/json").body("lixo").send().await.unwrap();
    assert_eq!(r.status(), 503);
    assert_eq!(r.headers().get("retry-after").unwrap(), "6");
}

/// Anúncios mudos não prendem a volta: os que não são de membros nem se
/// contactam, e um membro mudo desiste ao fim do prazo da identidade.
#[tokio::test(flavor = "multi_thread")]
async fn a_round_with_silent_announcements_ends_quickly() {
    use pombo_correio_net::discovery::{Discovered, short_fingerprint};
    let a = Device::new("a9").await;
    let n = Identity::generate("Mudo");
    a.family.create(Founding::new(&a.me.public()).unwrap(), &a.admin()).unwrap();
    let key = a.family.my_key(&a.admin()).unwrap();
    a.family.sign(&key, Action::Enroll { fingerprint: n.public().fingerprint(), name: "n".into() }).unwrap();
    // Aceita ligações e nunca responde; conta quantas chegam.
    let silent = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = silent.local_addr().unwrap();
    let connections = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counts = connections.clone();
    tokio::spawn(async move {
        let mut held = Vec::new();
        while let Ok((s, _)) = silent.accept().await {
            counts.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            held.push(s);
        }
    });
    let mut seen_devices: Vec<Discovered> = (0..50)
        .map(|i| Discovered { name: format!("x{i}"), address, fingerprint: Some(format!("{i:016x}")) })
        .collect();
    seen_devices.push(Discovered { name: "n".into(), address, fingerprint: Some(short_fingerprint(&n.public())) });
    let start = std::time::Instant::now();
    assert_eq!(exchange::exchange_with_seen(&a.me, &a.family, &a.admin(), seen_devices).await, 0);
    assert!(start.elapsed() < Duration::from_secs(6), "a volta levou {:?}", start.elapsed());
    assert_eq!(connections.load(std::sync::atomic::Ordering::SeqCst), 1, "só o anúncio do membro se contacta");
}

/// A troca entre membros devolve a ficha do limite: muitas trocas seguidas
/// do mesmo endereço continuam a passar.
#[tokio::test(flavor = "multi_thread")]
async fn exchanges_between_members_do_not_exhaust_the_limit() {
    let a = Device::new("a10").await;
    let n = Device::new("n10").await;
    a.family.create(Founding::new(&a.me.public()).unwrap(), &a.admin()).unwrap();
    let who = exchange::identity_at(n.address).await.unwrap();
    exchange::invite(&a.me, &a.family, &a.admin(), n.address, &who).await.unwrap();
    exchange::accept(&n.family, n.invitations.lock().unwrap().pop().unwrap()).unwrap();
    for _ in 0..15 {
        exchange::exchange(&n.me, &n.family, &n.admin(), a.address, &a.me.public()).await.unwrap();
    }
    let key = a.family.my_key(&a.admin()).unwrap();
    a.family.sign(&key, Action::Validity { days: Some(30) }).unwrap();
    assert_eq!(exchange::exchange(&n.me, &n.family, &n.admin(), a.address, &a.me.public()).await.unwrap(), 1);
}
