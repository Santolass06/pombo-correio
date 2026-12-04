//! Convites para a família e troca de listas entre membros.
//!
//! O desenho está no PLANO («Inscrição, troca de listas e renovação»). A lista
//! vale por si (cada ato é assinado); a assinatura da entrega diz **quem** a
//! entrega, e só se responde ou junta o que vem de um membro não revogado —
//! senão um revogado pedia listas frescas, tirava-lhes a revogação e
//! renovava quem ainda não a conhece.

use std::{net::SocketAddr, path::Path, sync::Arc, time::Duration};

use anyhow::{Context, Result, bail};
use pombo_correio_core::{
    family::{List, Transport, Membership, Rigor},
    identity::{Identity, PublicIdentity},
};

use crate::{
    family::Family,
    protocol::{EncryptedList, DeliveredList, Purpose, Rejection, RejectionBody},
};

/// Maior corpo aceite num convite ou numa troca: a lista (até 16 MiB), selada
/// e em hexadecimal, e um pouco mais.
pub(crate) const DELIVERY_LIMIT: usize = 34 << 20;

fn read_list(delivered: &DeliveredList) -> Option<List> {
    let t: Transport = serde_json::from_str(&delivered.list).ok()?;
    // Dos atos, os que valerem: um estragado não estraga a troca toda.
    List::import(t, Rigor::WhatCounts).ok()
}

fn export(list: &List) -> Result<String> {
    Ok(serde_json::to_string(&list.export())?)
}

/// Um convite que chegou e se conferiu: falta a pessoa aceitar.
#[derive(Debug, Clone)]
pub struct Invitation {
    /// Quem convida (o aparelho; o número dele é o que se compara).
    pub from: PublicIdentity,
    /// O nome, na lista, da chave de administração que assinou o convite.
    pub admin: String,
    pub list: List,
}

impl Invitation {
    /// O início da raiz, como o painel o mostra.
    pub fn family(&self) -> String {
        hex::encode(&self.list.root()[..8])
    }

    /// O `quando` do ato mais recente: uma data velha pode ser uma cópia de
    /// antes (de um administrador já retirado, que não se apanha offline).
    /// Limitado como as datas do painel: vem assinado por outros.
    pub fn updated(&self) -> u64 {
        self.list.latest().min(crate::panel::MAX_WHEN)
    }
}

/// Confere um convite que chegou a `eu`. Não muda nada: aceitar é da pessoa.
///
/// O convite tem de vir assinado pela identidade de quem o entrega **e** por
/// uma chave de administração em funções na lista que traz; quem entrega tem
/// de ser membro nessa lista e, se a nomeação diz o aparelho da chave, esse
/// aparelho. Uma cópia de antes de uma retirada não se apanha aqui (ver
/// «Revisão de `arrumacoes`» no PLANO).
pub(crate) fn verify_invitation(
    me: &PublicIdentity,
    family: &Family,
    delivered: &DeliveredList,
) -> Result<Invitation, Rejection> {
    let key = delivered
        .inviter_key(me)
        .ok_or(Rejection::InvalidSignature)?;
    if family.list().is_some() || family.problem().is_some() {
        return Err(Rejection::AlreadyInFamily);
    }
    let list = read_list(delivered).ok_or(Rejection::InvalidSignature)?;
    let none = Default::default();
    let Some(admin) = list.admins(&none).remove(&key) else {
        return Err(Rejection::InvalidSignature);
    };
    let member = |who: &PublicIdentity| matches!(list.membership(&who.fingerprint(), &none), Membership::Member { .. });
    if !member(me) || !member(&delivered.from) {
        return Err(Rejection::InvalidSignature);
    }
    // Uma chave guardada num aparelho, usada por outro, não convida.
    if list.device_of(&key).is_some_and(|device| device != delivered.from.fingerprint()) {
        return Err(Rejection::InvalidSignature);
    }
    Ok(Invitation {
        from: delivered.from.clone(),
        admin: crate::displayable(&admin),
        list,
    })
}

/// Atende uma troca: junta a lista que chegou e devolve a deste aparelho. `None`
/// quando não há nada a trocar (sem família, de outra, ou de quem não é
/// membro): responde-se sem lista, e não se junta nada.
///
/// Quem não é membro aqui passa a sê-lo se a lista dele, junta à deste
/// aparelho, o fizer membro: é o convite cujo «sim» (o 202) se perdeu. A
/// vista é a deste aparelho depois da união, por isso uma cópia velha não
/// desfaz uma revogação nem dá poder a uma chave retirada.
pub(crate) fn serve_exchange(me: &Identity, family: &Family, delivered: &DeliveredList) -> Result<Option<DeliveredList>, Rejection> {
    if !delivered.verify(Purpose::Exchange, &me.public()) {
        return Err(Rejection::InvalidSignature);
    }
    let Some(mine) = family.list() else { return Ok(None) };
    let Some(theirs) = read_list(delivered) else { return Ok(None) };
    if theirs.root() != mine.root() {
        return Ok(None);
    }
    let matured = family.matured();
    match mine.membership(&delivered.from.fingerprint(), &matured) {
        Membership::Member { .. } => {}
        Membership::Revoked => return Err(Rejection::Revoked),
        Membership::Outsider => {
            let mut merged = mine.clone();
            if merged.merge(&theirs).is_err()
                || !matches!(merged.membership(&delivered.from.fingerprint(), &matured), Membership::Member { .. })
            {
                return Ok(None);
            }
        }
    }
    // Gravar pode falhar (um `familia.json` com problema): a resposta segue
    // na mesma, que é o que o outro lado precisa.
    let _ = family.merge(&theirs);
    let mine = family.list().unwrap_or(mine);
    let list = export(&mine).map_err(|_| Rejection::Internal)?;
    Ok(Some(DeliveredList::sign(me, Purpose::Exchange, list, &delivered.from)))
}

fn client_with(deadline: Duration) -> Result<reqwest::Client> {
    Ok(reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(5))
        .timeout(deadline)
        .build()?)
}

fn client() -> Result<reqwest::Client> {
    client_with(Duration::from_secs(30))
}

/// A troca vem depois de uma transferência que já acabou, e não pode prender
/// quem a fez (o terminal só sai depois dela): 5 s sem receber nada desiste.
/// Uma lista grande (até 16 MiB) a correr pode levar mais, até 60 s.
fn exchange_client() -> Result<reqwest::Client> {
    Ok(reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(5))
        .read_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(60))
        .build()?)
}

async fn rejection_of(reply: reqwest::Response) -> Option<Rejection> {
    reply.json::<RejectionBody>().await.ok().map(|r| r.code)
}

/// A identidade de quem está em `endereco`, para comparar o número antes de
/// o convidar.
pub async fn identity_at(address: SocketAddr) -> Result<PublicIdentity> {
    client_with(Duration::from_secs(10))?
        .get(format!("http://{address}/identidade"))
        .send()
        .await
        .context("não consegui falar com esse aparelho")?
        .json()
        .await
        .context("esse aparelho não respondeu como um Pombo-Correio")
}

/// Como acabou um convite.
#[derive(Debug, PartialEq, Eq)]
pub enum InviteOutcome {
    /// Entregue: falta aceitar no outro aparelho.
    Delivered,
    /// O outro aparelho já está numa família.
    AlreadyInFamily,
}

/// Inscreve `destino` (se ainda não estiver) com a chave de administração
/// deste aparelho e manda-lhe o convite, em `endereco`. Quem chama já
/// comparou o número de segurança de `destino` com o que ele mostra.
pub async fn invite(
    me: &Identity,
    family: &Arc<Family>,
    admin_path: &Path,
    address: SocketAddr,
    destination: &PublicIdentity,
) -> Result<InviteOutcome> {
    // Assinar, exportar e cifrar uma lista grande é trabalho: fora do
    // executor, que também serve as receções.
    let (f, admin, who, me_) = (family.clone(), admin_path.to_path_buf(), destination.clone(), me.clone());
    let (list, enrolled, body) = tokio::task::spawn_blocking(move || -> Result<_> {
        let mut list = f.list().context("este aparelho não está em nenhuma família")?;
        let key = f.my_key(&admin).context("este aparelho não tem chave de administração desta família")?;
        // A inscrição assina-se numa cópia, e só se grava com o «sim» do outro
        // lado: um aparelho que já tem família, ou que não responde, não fica
        // na lista como membro que nunca entrou.
        let mut enrolled = false;
        match list.membership(&who.fingerprint(), &f.matured()) {
            Membership::Revoked => {
                bail!("esse aparelho foi revogado; para voltar precisa de outra identidade (reinstalar a app)")
            }
            // Reenviar um convite a quem já está inscrito não assina outra vez.
            Membership::Member { .. } => {}
            Membership::Outsider => {
                let action = pombo_correio_core::family::Action::Enroll {
                    fingerprint: who.fingerprint(),
                    name: crate::displayable(&who.label),
                };
                if let Some(why) = list.why_not(&key.public(), &action, &f.matured()) {
                    bail!("{why}");
                }
                list.sign(&key, action, crate::family::clock())?;
                enrolled = true;
            }
        }
        let body = DeliveredList::invitation(&me_, &key, export(&list)?, &who).encrypt(&who)?;
        Ok((list, enrolled, body))
    })
    .await??;
    let reply = client()?
        .post(format!("http://{address}/familia/convite"))
        .json(&body)
        .send()
        .await
        .context("o convite não chegou; nada mudou, e pode repetir-se")?;
    match reply.status().as_u16() {
        200..=299 => {
            if enrolled {
                // Se não gravar, N entra na mesma, e a troca seguinte de N
                // traz a inscrição (ver `atender_troca`).
                let f = family.clone();
                tokio::task::spawn_blocking(move || f.merge(&list))
                    .await?
                    .context("o convite foi entregue, mas a inscrição não se gravou aqui")?;
            }
            Ok(InviteOutcome::Delivered)
        }
        _ => match rejection_of(reply).await {
            Some(Rejection::AlreadyInFamily) => Ok(InviteOutcome::AlreadyInFamily),
            Some(r) => bail!("{}", crate::texts::for_sender(r)),
            None => bail!("o outro aparelho não aceitou o convite (versão diferente?)"),
        },
    }
}

/// Troca listas com `destino`, em `endereco` (depois de uma transferência, ou
/// na troca periódica). Devolve quantos atos novos chegaram. Antes, assina a
/// presença se for a altura. Sem família, ou se o destino não for membro,
/// não faz nada. Se o destino responder que **este** aparelho foi revogado,
/// é erro (diz-se).
pub async fn exchange(
    me: &Identity,
    family: &Arc<Family>,
    admin_path: &Path,
    address: SocketAddr,
    destination: &PublicIdentity,
) -> Result<usize> {
    // A presença, a lista e a cifra: fora do executor.
    let (f, admin, who, me_) = (family.clone(), admin_path.to_path_buf(), destination.clone(), me.clone());
    let prepared = tokio::task::spawn_blocking(move || -> Result<Option<(List, EncryptedList)>> {
        let _ = f.presence(&admin);
        let Some(mine) = f.list() else { return Ok(None) };
        if !matches!(mine.membership(&who.fingerprint(), &f.matured()), Membership::Member { .. }) {
            return Ok(None);
        }
        let body = DeliveredList::sign(&me_, Purpose::Exchange, export(&mine)?, &who).encrypt(&who)?;
        Ok(Some((mine, body)))
    })
    .await??;
    let Some((mine, body)) = prepared else { return Ok(0) };
    let reply = exchange_client()?
        .post(format!("http://{address}/familia/troca"))
        .json(&body)
        .send()
        .await?;
    match reply.status().as_u16() {
        200 => {}
        // Um membro que não reconhece este aparelho: pode ser a cópia velha
        // de um administrador retirado (o painel avisa).
        204 => {
            family.does_not_recognize_me(destination);
            return Ok(0);
        }
        403 if rejection_of(reply).await == Some(Rejection::Revoked) => {
            bail!("{}", crate::texts::for_sender(Rejection::Revoked))
        }
        _ => return Ok(0),
    }
    let theirs: EncryptedList = reply.json().await?;
    // Decifrar, conferir, ler (cada ato) e juntar: fora do executor.
    let (f, me_, who) = (family.clone(), me.clone(), destination.clone());
    tokio::task::spawn_blocking(move || -> Result<usize> {
        let theirs = theirs.open(&me_).context("a resposta da troca não era para este aparelho")?;
        // A resposta tem de vir do destino a quem se enviou, e para este aparelho.
        if theirs.from != who || !theirs.verify(Purpose::Exchange, &me_.public()) {
            bail!("a resposta da troca não veio do destino");
        }
        f.recognized();
        let Some(list) = read_list(&theirs) else { return Ok(0) };
        if list.root() != mine.root() {
            return Ok(0);
        }
        f.merge(&list)
    })
    .await?
}

/// Quando é a primeira volta da troca periódica, depois de arrancar.
pub const FIRST_EXCHANGE: Duration = Duration::from_secs(30);
/// De quanto em quanto tempo se troca com os membros à vista.
pub const EXCHANGE_INTERVAL: Duration = Duration::from_secs(10 * 60);

/// Quantos anúncios se consideram por volta, quantos ao mesmo tempo, quanto
/// se espera por cada identidade, e pela volta inteira (ver «Revisão de
/// `arrumacoes`» no PLANO): um anúncio mudo, ou muitos, não adiam a volta.
const MAX_ANNOUNCEMENTS: usize = 16;
const AT_ONCE: usize = 4;
const IDENTITY_DEADLINE: Duration = Duration::from_secs(3);
const ROUND_DEADLINE: Duration = Duration::from_secs(30);

/// Uma volta da troca periódica: procura na rede local, confere a identidade
/// de cada aparelho anunciado com a impressão do anúncio e troca com os que
/// são membros (ver «Revisão da inscrição» no PLANO). Devolve quantos atos
/// novos chegaram. Nenhuma falha pára a volta: salta-se esse aparelho.
pub async fn exchange_on_network(me: &Identity, family: &Arc<Family>, admin_path: &Path) -> usize {
    if family.list().is_none() {
        return 0;
    }
    let mine = crate::discovery::short_fingerprint(&me.public());
    let lookup = tokio::task::spawn_blocking(move || {
        crate::discovery::search(Duration::from_secs(3), Some(&mine))
    });
    let Ok(Ok(seen_devices)) = lookup.await else {
        return 0;
    };
    exchange_with_seen(me, family, admin_path, seen_devices).await
}

/// O resto da volta, sem o mDNS. Antes de qualquer pedido, só ficam os
/// anúncios com a impressão curta de um membro (até [`MAX_ANNOUNCEMENTS`]); depois
/// só se troca com quem apresenta a identidade que o anúncio diz.
pub async fn exchange_with_seen(
    me: &Identity,
    family: &Arc<Family>,
    admin_path: &Path,
    seen_devices: Vec<crate::discovery::Discovered>,
) -> usize {
    let Some(list) = family.list() else {
        return 0;
    };
    let short = |i: &[u8; 32]| hex::encode(i)[..16].to_string();
    let members: std::collections::BTreeSet<String> =
        list.members(&family.matured()).keys().filter(|i| **i != me.public().fingerprint()).map(short).collect();
    let mut chosen = std::collections::BTreeMap::new();
    for d in seen_devices {
        if let Some(announced) = d.fingerprint.clone()
            && members.contains(&announced)
            && chosen.len() < MAX_ANNOUNCEMENTS
        {
            chosen.entry(announced).or_insert(d.address);
        }
    }
    let turn = Arc::new(tokio::sync::Semaphore::new(AT_ONCE));
    let mut tasks = tokio::task::JoinSet::new();
    for (announced, address) in chosen {
        let (turn, me, family, admin) = (turn.clone(), me.clone(), family.clone(), admin_path.to_path_buf());
        tasks.spawn(async move {
            let _turn = turn.acquire_owned().await.ok()?;
            let who = tokio::time::timeout(IDENTITY_DEADLINE, identity_at(address)).await.ok()?.ok()?;
            if crate::discovery::short_fingerprint(&who) != announced {
                return None;
            }
            exchange(&me, &family, &admin, address, &who).await.ok()
        });
    }
    let mut new_ones = 0;
    // O que não acabar no prazo da volta larga-se (o `JoinSet` aborta-o).
    let _ = tokio::time::timeout(ROUND_DEADLINE, async {
        while let Some(done) = tasks.join_next().await {
            new_ones += done.ok().flatten().unwrap_or(0);
        }
    })
    .await;
    new_ones
}

/// A troca periódica, para sempre: a primeira volta [`FIRST_EXCHANGE`] depois
/// de arrancar, e depois a cada [`EXCHANGE_INTERVAL`], contado do início de
/// cada volta (uma volta atrasada não empurra a seguinte). Sem família numa
/// volta não faz nada (pode entrar-se numa a meio).
pub async fn exchange_periodically(me: Identity, family: Arc<Family>, admin_path: std::path::PathBuf) {
    let mut clock = tokio::time::interval_at(tokio::time::Instant::now() + FIRST_EXCHANGE, EXCHANGE_INTERVAL);
    clock.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        clock.tick().await;
        exchange_on_network(&me, &family, &admin_path).await;
    }
}

/// Aceita um convite: entra na família e fixa a raiz.
pub fn accept(family: &Family, invitation: Invitation) -> Result<()> {
    family.follow(invitation.list)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::family::Founding;
    use pombo_correio_core::family::Action;

    fn dir(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("pombo-troca-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// Um administrador com família, em `d`.
    fn admin(d: &Path) -> (Identity, Family) {
        let me = Identity::generate("Portátil");
        let f = Family::load(d.join("familia.json"));
        f.create(Founding::new(&me.public()).unwrap(), &d.join("administracao")).unwrap();
        (me, f)
    }

    fn enroll(f: &Family, d: &Path, who: &PublicIdentity) {
        let key = f.my_key(&d.join("administracao")).unwrap();
        f.sign(&key, Action::Enroll { fingerprint: who.fingerprint(), name: who.label.clone() }).unwrap();
    }

    #[test]
    fn an_invitation_only_counts_signed_for_its_recipient_with_their_enrollment() {
        let d = dir("convite");
        let (a, fa) = admin(&d);
        let n = Identity::generate("Tablet");
        let list = || export(&fa.list().unwrap()).unwrap();
        let key = fa.my_key(&d.join("administracao")).unwrap();
        // Sem a inscrição de N na lista, não é convite.
        let without = DeliveredList::invitation(&a, &key, list(), &n.public());
        assert_eq!(
            verify_invitation(&n.public(), &Family::none(), &without).unwrap_err(),
            Rejection::InvalidSignature
        );
        enroll(&fa, &d, &n.public());
        let good = DeliveredList::invitation(&a, &key, list(), &n.public());
        let invitation = verify_invitation(&n.public(), &Family::none(), &good).unwrap();
        assert_eq!(invitation.from, a.public());
        assert_eq!(invitation.admin, "Portátil");
        assert_eq!(invitation.family().len(), 16);
        // Só com a identidade (um ex-membro com uma cópia), ou com uma chave
        // que não administra esta família, não é convite.
        let identity_only = DeliveredList::sign(&a, Purpose::Invitation, list(), &n.public());
        assert_eq!(
            verify_invitation(&n.public(), &Family::none(), &identity_only).unwrap_err(),
            Rejection::InvalidSignature
        );
        let stranger = DeliveredList::invitation(
            &a,
            &pombo_correio_core::family::FamilyKey::generate(),
            list(),
            &n.public(),
        );
        assert_eq!(
            verify_invitation(&n.public(), &Family::none(), &stranger).unwrap_err(),
            Rejection::InvalidSignature
        );
        // Para outro aparelho, ou como troca, não serve.
        let other = Identity::generate("Outro");
        assert!(verify_invitation(&other.public(), &Family::none(), &good).is_err());
        let exchange = DeliveredList::sign(&a, Purpose::Exchange, list(), &n.public());
        assert!(verify_invitation(&n.public(), &Family::none(), &exchange).is_err());
        // Quem já está numa família diz que já está.
        let (_, already) = admin(&dir("convite-ja"));
        assert_eq!(verify_invitation(&n.public(), &already, &good).unwrap_err(), Rejection::AlreadyInFamily);
        // Aceitar entra na família.
        let fn_ = Family::none();
        accept(&fn_, invitation).unwrap();
        assert!(fn_.list().is_some());
    }

    #[test]
    fn exchange_only_happens_between_members() {
        let d = dir("troca");
        let (a, fa) = admin(&d);
        let n = Identity::generate("Tablet");
        let list = || export(&fa.list().unwrap()).unwrap();
        // N ainda não é membro: A não troca com ele.
        let from_n = |l: String| DeliveredList::sign(&n, Purpose::Exchange, l, &a.public());
        assert!(serve_exchange(&a, &fa, &from_n(list())).unwrap().is_none());
        // Inscrito, troca, e a resposta vem assinada por A para N.
        enroll(&fa, &d, &n.public());
        let reply = serve_exchange(&a, &fa, &from_n(list())).unwrap().unwrap();
        assert!(reply.verify(Purpose::Exchange, &n.public()));
        // Revogado, recusa-se e não se junta nada.
        let key = fa.my_key(&d.join("administracao")).unwrap();
        fa.sign(&key, Action::Revoke { fingerprint: n.public().fingerprint(), name: "Tablet".into() }).unwrap();
        assert_eq!(serve_exchange(&a, &fa, &from_n(list())).unwrap_err(), Rejection::Revoked);
        // Assinada por outro, ou para outro, não confere.
        let intruder = Identity::generate("Intruso");
        let fake = DeliveredList::sign(&intruder, Purpose::Exchange, list(), &n.public());
        assert_eq!(serve_exchange(&a, &fa, &fake).unwrap_err(), Rejection::InvalidSignature);
    }
}
