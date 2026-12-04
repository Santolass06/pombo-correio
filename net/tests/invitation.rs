//! Convite e troca de listas entre dois servidores a sério, em loopback.

use std::{
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};

use pombo_correio_core::{
    family::{Acao, ChaveDeFamilia, Pertenca},
    identity::Identity,
};
use pombo_correio_net::{
    Evento, Metricas,
    family::{Familia, Fundacao},
    protocol::ListaEntregue,
    receive,
    exchange::{self, Convidado, Convite},
};

struct Aparelho {
    pasta: PathBuf,
    eu: Identity,
    familia: Arc<Familia>,
    endereco: SocketAddr,
    convites: Arc<Mutex<Vec<Convite>>>,
}

impl Drop for Aparelho {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.pasta);
    }
}

impl Aparelho {
    async fn novo(nome: &str) -> Self {
        let pasta = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("convite-{nome}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&pasta);
        std::fs::create_dir_all(&pasta).unwrap();
        let eu = Identity::generate(nome);
        let familia = Arc::new(Familia::carregar(pasta.join("familia.json")));
        let convites: Arc<Mutex<Vec<Convite>>> = Default::default();
        let porta = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap().local_addr().unwrap().port();
        let guarda = convites.clone();
        tokio::spawn(receive::servir_em_familia(
            eu.clone(),
            pasta.join("recebidos"),
            Arc::new(|_| Ok(pombo_correio_net::trusted::Entrada::Aceite { nome_anterior: None })),
            porta,
            Arc::new(move |e| {
                if let Evento::Convite(c) = e {
                    guarda.lock().unwrap().push(c);
                }
            }),
            Default::default(),
            Metricas::no_diretorio(&pasta),
            familia.clone(),
        ));
        let endereco: SocketAddr = ([127, 0, 0, 1], porta).into();
        for _ in 0..100 {
            if tokio::net::TcpStream::connect(endereco).await.is_ok() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        Self { pasta, eu, familia, endereco, convites }
    }

    fn admin(&self) -> PathBuf {
        self.pasta.join("administracao")
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn convidar_aceitar_e_trocar_listas() {
    let a = Aparelho::novo("a").await;
    let n = Aparelho::novo("n").await;
    a.familia.criar(Fundacao::nova(&a.eu.public()).unwrap(), &a.admin()).unwrap();

    // O número compara-se pela identidade que o destino apresenta.
    let quem = exchange::identidade_em(n.endereco).await.unwrap();
    assert_eq!(quem, n.eu.public());

    // A convida; N vê o convite, mas não entra sozinho.
    assert_eq!(exchange::convidar(&a.eu, &a.familia, &a.admin(), n.endereco, &quem).await.unwrap(), Convidado::Entregue);
    let convite = n.convites.lock().unwrap().pop().expect("o convite não chegou");
    assert_eq!(convite.de, a.eu.public());
    assert!(n.familia.lista().is_none());
    exchange::aceitar(&n.familia, convite).unwrap();
    assert!(n.pasta.join("familia-raiz").exists(), "a raiz não ficou fixada");

    // Já dentro, outro convite diz que já está numa família (e não assina
    // outra inscrição).
    let atos = a.familia.lista().unwrap().ids().len();
    assert_eq!(exchange::convidar(&a.eu, &a.familia, &a.admin(), n.endereco, &quem).await.unwrap(), Convidado::JaEmFamilia);
    assert_eq!(a.familia.lista().unwrap().ids().len(), atos);

    // A muda a validade; N sabe-o na troca seguinte, nos dois sentidos.
    let chave = a.familia.minha_chave(&a.admin()).unwrap();
    a.familia.assinar(&chave, Acao::Validade { dias: Some(30) }).unwrap();
    assert_eq!(exchange::trocar(&n.eu, &n.familia, &n.admin(), a.endereco, &a.eu.public()).await.unwrap(), 1);
    assert_eq!(n.familia.lista(), a.familia.lista());
    a.familia.assinar(&chave, Acao::Validade { dias: Some(90) }).unwrap();
    // De A para N: A não aprende nada, N junta o que A lhe mandou.
    assert_eq!(exchange::trocar(&a.eu, &a.familia, &a.admin(), n.endereco, &n.eu.public()).await.unwrap(), 0);
    assert_eq!(n.familia.lista(), a.familia.lista());

    // Revogado, N já não troca com A: nem recebe a lista, nem lhe entrega nada.
    a.familia.assinar(&chave, Acao::Revogar { impressao: n.eu.public().fingerprint(), nome: "n".into() }).unwrap();
    let antes = a.familia.lista();
    let erro = exchange::trocar(&n.eu, &n.familia, &n.admin(), a.endereco, &a.eu.public())
        .await
        .unwrap_err();
    assert!(
        erro.to_string().contains("revogado"),
        "o 403 diz-se: {erro:#}"
    );
    assert_eq!(a.familia.lista(), antes);
}

#[tokio::test(flavor = "multi_thread")]
async fn um_convite_de_outra_identidade_que_nao_a_do_destino_nao_entra() {
    let a = Aparelho::novo("a2").await;
    let n = Aparelho::novo("n2").await;
    a.familia.criar(Fundacao::nova(&a.eu.public()).unwrap(), &a.admin()).unwrap();
    // A inscreve e convida outro aparelho, mas manda para o endereço de N.
    let outro = Identity::generate("outro").public();
    let antes = a.familia.lista();
    assert!(
        exchange::convidar(&a.eu, &a.familia, &a.admin(), n.endereco, &outro)
            .await
            .is_err()
    );
    assert!(n.convites.lock().unwrap().is_empty());
    assert_eq!(
        a.familia.lista(),
        antes,
        "a inscrição só se grava com o «sim»"
    );
}

/// Convidar um aparelho que já está noutra família não o deixa inscrito na
/// lista de quem convidou (membro fantasma, que só uma revogação tirava).
#[tokio::test(flavor = "multi_thread")]
async fn um_convite_para_quem_ja_tem_familia_nao_deixa_rasto() {
    let a = Aparelho::novo("a3").await;
    let n = Aparelho::novo("n3").await;
    a.familia
        .criar(Fundacao::nova(&a.eu.public()).unwrap(), &a.admin())
        .unwrap();
    n.familia
        .criar(Fundacao::nova(&n.eu.public()).unwrap(), &n.admin())
        .unwrap();
    let antes = a.familia.lista();
    let quem = exchange::identidade_em(n.endereco).await.unwrap();
    assert_eq!(
        exchange::convidar(&a.eu, &a.familia, &a.admin(), n.endereco, &quem)
            .await
            .unwrap(),
        Convidado::JaEmFamilia
    );
    assert_eq!(a.familia.lista(), antes);
    assert_eq!(
        a.familia.pertenca(&quem),
        pombo_correio_core::family::Pertenca::Fora
    );
    // Sem ninguém a responder, também nada muda.
    let fechado: SocketAddr = ([127, 0, 0, 1], 1).into();
    assert!(
        exchange::convidar(&a.eu, &a.familia, &a.admin(), fechado, &quem)
            .await
            .is_err()
    );
    assert_eq!(a.familia.lista(), antes);
}

/// Entrega um convite feito à mão (cifrado para `para`) e devolve o estado.
async fn entregar(
    de: &Identity,
    chave: &ChaveDeFamilia,
    familia: &Familia,
    para: &Aparelho,
) -> reqwest::StatusCode {
    let lista = serde_json::to_string(&familia.lista().unwrap().exportar()).unwrap();
    let corpo = ListaEntregue::convite(de, chave, lista, &para.eu.public()).cifrar(&para.eu.public()).unwrap();
    reqwest::Client::new()
        .post(format!("http://{}/familia/convite", para.endereco))
        .json(&corpo)
        .send()
        .await
        .unwrap()
        .status()
}

/// Só convida uma chave em funções, entregue por um membro e, se a nomeação
/// diz o aparelho, por esse aparelho. Cada caso isola a sua condição: N é
/// sempre membro na lista que chega.
#[tokio::test(flavor = "multi_thread")]
async fn so_convida_uma_chave_em_funcoes_pelo_seu_aparelho() {
    let a = Aparelho::novo("a4").await;
    let n = Aparelho::novo("n4").await;
    let fundacao = Fundacao::nova(&a.eu.public()).unwrap();
    let raiz = ChaveDeFamilia::de_bytes(fundacao.raiz().bytes());
    a.familia.criar(fundacao, &a.admin()).unwrap();
    let minha = a.familia.minha_chave(&a.admin()).unwrap();
    let inscrever = |quem: &Identity| Acao::Inscrever { impressao: quem.public().fingerprint(), nome: quem.label.clone() };
    a.familia.assinar(&minha, inscrever(&n.eu)).unwrap();
    // Uma chave retirada (N inscrito por outra, em funções).
    let antiga = ChaveDeFamilia::gerar();
    a.familia.assinar(&raiz, Acao::Nomear { admin: antiga.publica(), nome: "Antigo".into(), aparelho: None }).unwrap();
    a.familia.assinar(&raiz, Acao::Retirar { admin: antiga.publica(), nome: "Antigo".into(), mantem: vec![] }).unwrap();
    assert_eq!(entregar(&a.eu, &antiga, &a.familia, &n).await, 403, "chave retirada");
    // A chave deste aparelho, entregue por outro membro.
    let outro = Identity::generate("Outro");
    a.familia.assinar(&minha, inscrever(&outro)).unwrap();
    assert_eq!(entregar(&outro, &minha, &a.familia, &n).await, 403, "chave de outro aparelho");
    // Uma chave em funções sem aparelho dito, entregue por quem não é membro.
    let solta = ChaveDeFamilia::gerar();
    a.familia.assinar(&raiz, Acao::Nomear { admin: solta.publica(), nome: "Solta".into(), aparelho: None }).unwrap();
    assert_eq!(entregar(&Identity::generate("Estranho"), &solta, &a.familia, &n).await, 403, "quem entrega não é membro");
    // O aparelho de administração revogado, com a chave ainda em funções.
    a.familia.assinar(&minha, Acao::Revogar { impressao: outro.public().fingerprint(), nome: "Outro".into() }).unwrap();
    assert_eq!(entregar(&outro, &solta, &a.familia, &n).await, 403, "quem entrega foi revogado");
    assert!(n.convites.lock().unwrap().is_empty());
    // E o caso certo passa.
    assert_eq!(entregar(&a.eu, &minha, &a.familia, &n).await, 202);
    assert_eq!(n.convites.lock().unwrap().len(), 1);
}

/// O 202 perdido: N entra, A não gravou. A troca de N com A fecha-o (P1 da
/// revisão de `arrumacoes`).
#[tokio::test(flavor = "multi_thread")]
async fn o_202_perdido_fecha_na_troca_seguinte() {
    let a = Aparelho::novo("a6").await;
    let n = Aparelho::novo("n6").await;
    a.familia.criar(Fundacao::nova(&a.eu.public()).unwrap(), &a.admin()).unwrap();
    let chave = a.familia.minha_chave(&a.admin()).unwrap();
    // A cópia que `convidar` manda, sem o `juntar` do 202.
    let mut copia = a.familia.lista().unwrap();
    copia
        .assinar(&chave, Acao::Inscrever { impressao: n.eu.public().fingerprint(), nome: "n".into() }, 1)
        .unwrap();
    exchange::aceitar(&n.familia, Convite { de: a.eu.public(), administrador: "a".into(), lista: copia }).unwrap();
    assert_eq!(a.familia.pertenca(&n.eu.public()), Pertenca::Fora);
    exchange::trocar(&n.eu, &n.familia, &n.admin(), a.endereco, &a.eu.public()).await.unwrap();
    assert!(matches!(a.familia.pertenca(&n.eu.public()), Pertenca::Membro { .. }), "a troca não fechou o 202 perdido");
    assert!(!n.familia.desconhecida(&n.eu.public()));
}

/// A cópia velha de um administrador retirado ainda convida (não se apanha
/// offline), mas N vê que nenhum membro o reconhece e pode sair.
#[tokio::test(flavor = "multi_thread")]
async fn a_copia_velha_de_um_retirado_avisa_e_deixa_sair() {
    let a = Aparelho::novo("a7").await;
    let b = Aparelho::novo("b7").await;
    let n = Aparelho::novo("n7").await;
    let fundacao = Fundacao::nova(&a.eu.public()).unwrap();
    let raiz = ChaveDeFamilia::de_bytes(fundacao.raiz().bytes());
    a.familia.criar(fundacao, &a.admin()).unwrap();
    let minha = a.familia.minha_chave(&a.admin()).unwrap();
    let kb = ChaveDeFamilia::gerar();
    a.familia.assinar(&minha, Acao::Inscrever { impressao: b.eu.public().fingerprint(), nome: "b".into() }).unwrap();
    a.familia
        .assinar(&raiz, Acao::Nomear { admin: kb.publica(), nome: "B".into(), aparelho: Some(b.eu.public().fingerprint()) })
        .unwrap();
    // B guarda a cópia; depois a raiz retira-o. B segue a lista atual.
    let velha = Familia::nenhuma();
    velha.seguir(a.familia.lista().unwrap()).unwrap();
    a.familia.assinar(&raiz, Acao::Retirar { admin: kb.publica(), nome: "B".into(), mantem: vec![] }).unwrap();
    b.familia.seguir(a.familia.lista().unwrap()).unwrap();
    // Na cópia, B inscreve N e convida: o cartão aparece.
    velha.assinar(&kb, Acao::Inscrever { impressao: n.eu.public().fingerprint(), nome: "n".into() }).unwrap();
    assert_eq!(entregar(&b.eu, &kb, &velha, &n).await, 202);
    let convite = n.convites.lock().unwrap().pop().unwrap();
    assert!(convite.atualizada() > 0);
    exchange::aceitar(&n.familia, convite).unwrap();
    // Nenhum membro o reconhece: a família fica marcada, e pode sair-se.
    for (quem, onde) in [(&a, a.endereco), (&b, b.endereco)] {
        exchange::trocar(&n.eu, &n.familia, &n.admin(), onde, &quem.eu.public()).await.unwrap();
    }
    assert!(n.familia.desconhecida(&n.eu.public()));
    assert!(n.familia.painel(&n.admin(), &n.eu.public()).unwrap().desconhecida);
    assert_eq!(a.familia.pertenca(&n.eu.public()), Pertenca::Fora, "A não aceitou N");
    n.familia.sair(&n.admin()).unwrap();
    assert!(n.familia.lista().is_none());
    assert!(!n.pasta.join("familia.json").exists());
    let postos: Vec<_> = std::fs::read_dir(&n.pasta).unwrap().flatten().map(|e| e.file_name().into_string().unwrap()).collect();
    assert!(postos.iter().any(|f| f.starts_with("familia.json.saida-")), "não ficou guardado: {postos:?}");
    // Um administrador não sai.
    assert!(a.familia.sair(&a.admin()).is_err());
}

/// A troca periódica só troca com quem apresenta a identidade que o anúncio
/// diz: um anúncio com a impressão de um membro, à frente de outro aparelho,
/// não recebe a lista.
#[tokio::test(flavor = "multi_thread")]
async fn a_troca_periodica_confere_a_impressao_do_anuncio() {
    use pombo_correio_net::discovery::{Descoberto, impressao_curta};
    let a = Aparelho::novo("a5").await;
    let n = Aparelho::novo("n5").await;
    let intruso = Aparelho::novo("i5").await;
    a.familia
        .criar(Fundacao::nova(&a.eu.public()).unwrap(), &a.admin())
        .unwrap();
    let quem = exchange::identidade_em(n.endereco).await.unwrap();
    exchange::convidar(&a.eu, &a.familia, &a.admin(), n.endereco, &quem)
        .await
        .unwrap();
    exchange::aceitar(&n.familia, n.convites.lock().unwrap().pop().unwrap()).unwrap();
    let chave = a.familia.minha_chave(&a.admin()).unwrap();
    a.familia
        .assinar(&chave, Acao::Validade { dias: Some(30) })
        .unwrap();
    let visto = |endereco, impressao: &Identity| Descoberto {
        nome: "x".into(),
        endereco,
        impressao: Some(impressao_curta(&impressao.public())),
    };
    // A impressão de N (membro) à frente de outro aparelho: A não troca,
    // porque quem responde não é quem se anunciou. (Um anúncio com a
    // impressão de quem não é membro nem chega a ser contactado.)
    let vistos = vec![visto(intruso.endereco, &n.eu), visto(n.endereco, &intruso.eu)];
    assert_eq!(exchange::trocar_com_os_vistos(&a.eu, &a.familia, &a.admin(), vistos).await, 0);
    assert_ne!(n.familia.lista(), a.familia.lista(), "N não devia ter recebido a lista");
    // Com o anúncio certo de A, N aprende a validade nova.
    let vistos = vec![visto(a.endereco, &a.eu)];
    assert_eq!(exchange::trocar_com_os_vistos(&n.eu, &n.familia, &n.admin(), vistos).await, 1);
    assert_eq!(n.familia.lista(), a.familia.lista());
}

/// O limite por endereço admite à entrada: esgotadas as fichas com pedidos
/// recusados, o seguinte leva 503 `cheio` com `Retry-After`, mesmo com um
/// corpo que nem se chega a ler.
#[tokio::test(flavor = "multi_thread")]
async fn o_limite_recusa_antes_de_ler_o_corpo() {
    let n = Aparelho::novo("n8").await;
    let cliente = reqwest::Client::new();
    let url = format!("http://{}/familia/convite", n.endereco);
    for _ in 0..10 {
        let r = cliente.post(&url).header("content-type", "application/json").body("{}").send().await.unwrap();
        assert_eq!(r.status(), 422);
    }
    let r = cliente.post(&url).header("content-type", "application/json").body("lixo").send().await.unwrap();
    assert_eq!(r.status(), 503);
    assert_eq!(r.headers().get("retry-after").unwrap(), "6");
}

/// Anúncios mudos não prendem a volta: os que não são de membros nem se
/// contactam, e um membro mudo desiste ao fim do prazo da identidade.
#[tokio::test(flavor = "multi_thread")]
async fn uma_volta_com_anuncios_mudos_acaba_depressa() {
    use pombo_correio_net::discovery::{Descoberto, impressao_curta};
    let a = Aparelho::novo("a9").await;
    let n = Identity::generate("Mudo");
    a.familia.criar(Fundacao::nova(&a.eu.public()).unwrap(), &a.admin()).unwrap();
    let chave = a.familia.minha_chave(&a.admin()).unwrap();
    a.familia.assinar(&chave, Acao::Inscrever { impressao: n.public().fingerprint(), nome: "n".into() }).unwrap();
    // Aceita ligações e nunca responde; conta quantas chegam.
    let mudo = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endereco = mudo.local_addr().unwrap();
    let ligacoes = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let conta = ligacoes.clone();
    tokio::spawn(async move {
        let mut presas = Vec::new();
        while let Ok((s, _)) = mudo.accept().await {
            conta.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            presas.push(s);
        }
    });
    let mut vistos: Vec<Descoberto> = (0..50)
        .map(|i| Descoberto { nome: format!("x{i}"), endereco, impressao: Some(format!("{i:016x}")) })
        .collect();
    vistos.push(Descoberto { nome: "n".into(), endereco, impressao: Some(impressao_curta(&n.public())) });
    let inicio = std::time::Instant::now();
    assert_eq!(exchange::trocar_com_os_vistos(&a.eu, &a.familia, &a.admin(), vistos).await, 0);
    assert!(inicio.elapsed() < Duration::from_secs(6), "a volta levou {:?}", inicio.elapsed());
    assert_eq!(ligacoes.load(std::sync::atomic::Ordering::SeqCst), 1, "só o anúncio do membro se contacta");
}

/// A troca entre membros devolve a ficha do limite: muitas trocas seguidas
/// do mesmo endereço continuam a passar.
#[tokio::test(flavor = "multi_thread")]
async fn as_trocas_entre_membros_nao_esgotam_o_limite() {
    let a = Aparelho::novo("a10").await;
    let n = Aparelho::novo("n10").await;
    a.familia.criar(Fundacao::nova(&a.eu.public()).unwrap(), &a.admin()).unwrap();
    let quem = exchange::identidade_em(n.endereco).await.unwrap();
    exchange::convidar(&a.eu, &a.familia, &a.admin(), n.endereco, &quem).await.unwrap();
    exchange::aceitar(&n.familia, n.convites.lock().unwrap().pop().unwrap()).unwrap();
    for _ in 0..15 {
        exchange::trocar(&n.eu, &n.familia, &n.admin(), a.endereco, &a.eu.public()).await.unwrap();
    }
    let chave = a.familia.minha_chave(&a.admin()).unwrap();
    a.familia.assinar(&chave, Acao::Validade { dias: Some(30) }).unwrap();
    assert_eq!(exchange::trocar(&n.eu, &n.familia, &n.admin(), a.endereco, &a.eu.public()).await.unwrap(), 1);
}
