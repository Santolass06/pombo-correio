//! Family invitations and list exchanges between members.
//!
//! The design is in plan/sprints/s07/enrollment-and-exchange.md. The
//! list stands on its own (each entry is signed); the delivery's signature
//! says **who** delivers it, and only what comes from a non-revoked member is
//! answered or merged; otherwise a revoked device would ask for fresh lists,
//! strip the revocation from them and renew whoever does not know it yet.

use std::{net::SocketAddr, path::Path, sync::Arc, time::Duration};

use anyhow::{Context, Result, bail};
use pombo_correio_core::{
    family::{List, Matured, Transport, Membership, Rigor},
    identity::{Identity, PublicIdentity},
};

use crate::{
    family::Family,
    protocol::{EncryptedList, DeliveredList, Purpose, ROUTE_EXCHANGE, ROUTE_IDENTITY, ROUTE_INVITATION, Rejection, RejectionBody},
};

/// Largest body accepted in an invitation or an exchange: the list (up to
/// 16 MiB), sealed and in hexadecimal, and a little more.
pub(crate) const DELIVERY_LIMIT: usize = 34 << 20;

fn read_list(delivered: &DeliveredList) -> Option<List> {
    let t: Transport = serde_json::from_str(&delivered.list).ok()?;
    // Of the entries, the valid ones: a broken one does not spoil the whole
    // exchange.
    List::import(t, Rigor::WhatCounts).ok()
}

fn export(list: &List) -> Result<String> {
    Ok(serde_json::to_string(&list.export())?)
}

/// An invitation that arrived and checked out: the person still has to
/// accept it.
#[derive(Debug, Clone)]
pub struct Invitation {
    /// Who invites (the device; its number is what gets compared).
    pub from: PublicIdentity,
    /// The name, in the list, of the admin key that signed the invitation.
    pub admin: String,
    pub list: List,
}

impl Invitation {
    /// The start of the root, as the panel shows it.
    pub fn family(&self) -> String {
        hex::encode(&self.list.root()[..8])
    }

    /// The `when` of the most recent entry: an old date may be an earlier copy
    /// (from an admin already removed, which cannot be caught offline). Capped
    /// like the panel's dates: it comes signed by others.
    pub fn updated(&self) -> u64 {
        self.list.latest(&Default::default()).min(crate::panel::MAX_WHEN)
    }
}

/// Verifies an invitation that reached `me`. Changes nothing: accepting is up
/// to the person.
///
/// The invitation must come signed by the deliverer's identity **and** by an
/// admin key in office in the list it carries; the deliverer must be a member
/// of that list and, if the appointment names the key's device, that device.
/// A copy from before a removal is not caught here (see
/// plan/sprints/s07/tidying-review.md).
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
    // A key stored on one device, used by another, does not invite.
    if list.device_of(&key).is_some_and(|device| device != delivered.from.fingerprint()) {
        return Err(Rejection::InvalidSignature);
    }
    Ok(Invitation {
        from: delivered.from.clone(),
        admin: crate::displayable(&admin),
        list,
    })
}

/// Serves an exchange: merges the incoming list and returns this device's.
/// `None` when there is nothing to exchange (no family, another one, or from
/// a non-member): the reply carries no list, and nothing is merged.
///
/// A non-member here becomes one if their list, merged with this device's,
/// makes them a member: that is the invitation whose "yes" (the 202) was
/// lost. The view is this device's after the union, so a stale copy does not
/// undo a revocation nor give power to a removed key.
pub(crate) fn serve_exchange(me: &Identity, family: &Family, delivered: &DeliveredList) -> Result<Option<DeliveredList>, Rejection> {
    if !delivered.verify(Purpose::Exchange, &me.public()) {
        return Err(Rejection::InvalidSignature);
    }
    let Some(mine) = family.list() else { return Ok(None) };
    let matured = family.matured();
    // Who it is comes from the signature, not the list: a revoked device is
    // refused before its list is even read.
    let membership = mine.membership(&delivered.from.fingerprint(), &matured);
    if membership == Membership::Revoked {
        return Err(Rejection::Revoked);
    }
    // Read (and verified) once; merging does not verify again.
    let Some(theirs) = read_list(delivered) else { return Ok(None) };
    if theirs.root() != mine.root() {
        return Ok(None);
    }
    if membership == Membership::Outsider {
        let mut merged = mine.clone();
        if merged.merge(&theirs).is_err() || !vouched_for(&merged, &delivered.from, &matured) {
            return Ok(None);
        }
        // Entering is what this reply says: only once it is saved. If saving
        // fails, the other side counts nothing and tries again.
        family.merge(&theirs).map_err(|_| Rejection::Internal)?;
    } else {
        // Between members, saving may fail (a `family.json` with a problem):
        // the reply goes out anyway; the other side is a member here either way.
        let _ = family.merge(&theirs);
    }
    let mine = family.list().unwrap_or(mine);
    let list = export(&mine).map_err(|_| Rejection::Internal)?;
    Ok(Some(DeliveredList::sign(me, Purpose::Exchange, list, &delivered.from)))
}

/// Whether `who` is a member of `list` by an enrollment that may admit through
/// the exchange: signed by the root, or by an admin key whose device (if the
/// appointment names it) was not revoked. A revoked admin device whose key the
/// root has not removed yet still holds a key in office; through the
/// invitation it is stopped (the deliverer must be the key's device), and here
/// it is stopped too. The same rule as `List::renews`.
fn vouched_for(list: &List, who: &PublicIdentity, matured: &Matured) -> bool {
    if !matches!(list.membership(&who.fingerprint(), matured), Membership::Member { .. }) {
        return false;
    }
    let revoked = list.revoked(matured);
    list.enrolled_by(&who.fingerprint(), matured)
        .iter()
        .any(|k| *k == list.root() || list.device_of(k).is_none_or(|d| !revoked.contains(&d)))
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

/// The exchange comes after a transfer that already ended, and must not hold
/// up whoever made it (the terminal only exits after it): 5 s without
/// receiving anything gives up. A large list (up to 16 MiB) in flight may
/// take longer, up to 60 s.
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

/// The identity of whoever is at `address`, to compare the number before
/// inviting it.
pub async fn identity_at(address: SocketAddr) -> Result<PublicIdentity> {
    crate::read_identity(
        client_with(Duration::from_secs(10))?.get(format!("http://{address}{ROUTE_IDENTITY}")),
        "não consegui falar com esse aparelho",
    )
    .await
}

/// How an invitation ended.
#[derive(Debug, PartialEq, Eq)]
pub enum InviteOutcome {
    /// Delivered: still to be accepted on the other device.
    Delivered,
    /// The other device is already in a family.
    AlreadyInFamily,
}

/// Enrolls `destination` (if not yet enrolled) with this device's admin key
/// and sends it the invitation, at `address`. The caller already compared
/// `destination`'s safety number with the one it shows.
pub async fn invite(
    me: &Identity,
    family: &Arc<Family>,
    admin_path: &Path,
    address: SocketAddr,
    destination: &PublicIdentity,
) -> Result<InviteOutcome> {
    // Signing, exporting and encrypting a large list is work: off the executor,
    // which also serves receptions.
    let (f, admin, who, me_) = (family.clone(), admin_path.to_path_buf(), destination.clone(), me.clone());
    let (list, enrolled, body) = tokio::task::spawn_blocking(move || -> Result<_> {
        let mut list = f.list().context("este aparelho não está em nenhuma família")?;
        let key = f.my_key(&admin).context("este aparelho não tem chave de administração desta família")?;
        // The enrollment is signed on a copy, and only saved on the other side's
        // "yes": a device that already has a family, or does not answer, does not
        // stay in the list as a member that never joined.
        let mut enrolled = false;
        match list.membership(&who.fingerprint(), &f.matured()) {
            Membership::Revoked => {
                bail!("esse aparelho foi revogado; para voltar precisa de outra identidade (reinstalar a app)")
            }
            // Resending an invitation to someone already enrolled does not sign again.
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
        .post(format!("http://{address}{ROUTE_INVITATION}"))
        .json(&body)
        .send()
        .await
        .context("o convite não chegou; nada mudou, e pode repetir-se")?;
    match reply.status().as_u16() {
        200..=299 => {
            if enrolled {
                // If it does not save, N joins anyway, and N's next exchange brings the
                // enrollment (see `serve_exchange`).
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

/// Exchanges lists with `destination`, at `address` (after a transfer, or in
/// the periodic exchange). Returns how many new entries arrived. First, signs
/// the presence if it is time. Without a family, or if the destination is not
/// a member, does nothing. If the destination replies that **this** device
/// was revoked, it is an error (and says so).
pub async fn exchange(
    me: &Identity,
    family: &Arc<Family>,
    admin_path: &Path,
    address: SocketAddr,
    destination: &PublicIdentity,
) -> Result<usize> {
    // The presence, the list and the encryption: off the executor.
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
        .post(format!("http://{address}{ROUTE_EXCHANGE}"))
        .json(&body)
        .send()
        .await?;
    match reply.status().as_u16() {
        200 => {}
        403 => {
            let answer = reply.bytes().await.unwrap_or_default();
            // A member that does not recognize this device (it may be a removed
            // admin's stale copy; the panel warns). Only if the refusal is
            // signed by that destination, over what was just sent.
            if let Ok(refusal) = serde_json::from_slice::<crate::protocol::ExchangeRefusal>(&answer)
                && refusal.verify(destination, &me.public(), &body.sealed)
            {
                family.does_not_recognize_me(destination);
                return Ok(0);
            }
            if serde_json::from_slice::<RejectionBody>(&answer).is_ok_and(|r| r.code == Rejection::Revoked) {
                bail!("{}", crate::texts::for_sender(Rejection::Revoked));
            }
            return Ok(0);
        }
        // Another version: the routes changed in S7b.
        404 => bail!("{}", crate::texts::for_sender(Rejection::DifferentVersion)),
        _ => return Ok(0),
    }
    let theirs: EncryptedList = reply.json().await?;
    // Decrypting, verifying, reading (each entry) and merging: off the executor.
    let (f, me_, who) = (family.clone(), me.clone(), destination.clone());
    tokio::task::spawn_blocking(move || -> Result<usize> {
        let theirs = theirs.open(&me_).context("a resposta da troca não era para este aparelho")?;
        // The reply must come from the destination it was sent to, and for this
        // device.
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

/// When the first round of the periodic exchange happens, after starting.
pub const FIRST_EXCHANGE: Duration = Duration::from_secs(30);
/// How often to exchange with the members in sight.
pub const EXCHANGE_INTERVAL: Duration = Duration::from_secs(10 * 60);

/// How many announcements are considered per round, how many at once, how
/// long to wait for each identity, and for the whole round (see
/// plan/sprints/s07/tidying-review.md): one silent announcement, or many, do not delay
/// the round.
const MAX_ANNOUNCEMENTS: usize = 16;
const AT_ONCE: usize = 4;
const IDENTITY_DEADLINE: Duration = Duration::from_secs(3);
const ROUND_DEADLINE: Duration = Duration::from_secs(30);

/// One round of the periodic exchange: searches the local network, checks
/// each announced device's identity against the announcement's fingerprint
/// and exchanges with those that are members (see
/// plan/sprints/s07/enrollment-review.md). Returns how many new entries arrived. No failure stops the round:
/// that device is skipped.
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

/// The rest of the round, without mDNS. Before any request, only the
/// announcements with a member's short fingerprint stay (up to
/// [`MAX_ANNOUNCEMENTS`]); then it only exchanges with those presenting the
/// identity the announcement claims.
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
    // Whatever does not finish within the round's deadline is dropped (the
    // `JoinSet` aborts it). The deadline is the network's: an aborted exchange
    // starts no further step, but a step already off the executor
    // (`spawn_blocking`: decrypting and verifying the list once, merging,
    // saving) runs to its end. At most `AT_ONCE` of them, each bounded by the
    // 16 MiB list, and the next round is ten minutes away (review P7).
    let _ = tokio::time::timeout(ROUND_DEADLINE, async {
        while let Some(done) = tasks.join_next().await {
            new_ones += done.ok().flatten().unwrap_or(0);
        }
    })
    .await;
    new_ones
}

/// The periodic exchange, forever: the first round [`FIRST_EXCHANGE`] after
/// starting, then every [`EXCHANGE_INTERVAL`], counted from the start of each
/// round (a late round does not push the next). Without a family in a round
/// it does nothing (a family may be joined midway).
pub async fn exchange_periodically(me: Identity, family: Arc<Family>, admin_path: std::path::PathBuf) {
    let mut clock = tokio::time::interval_at(tokio::time::Instant::now() + FIRST_EXCHANGE, EXCHANGE_INTERVAL);
    clock.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        clock.tick().await;
        exchange_on_network(&me, &family, &admin_path).await;
    }
}

/// Accepts an invitation: joins the family and pins the root.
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

    /// An admin with a family, in `d`.
    fn admin(d: &Path) -> (Identity, Family) {
        let me = Identity::generate("Portátil");
        let f = Family::load(d.join("family.json"));
        f.create(Founding::new(&me.public()).unwrap(), &d.join("admin-key")).unwrap();
        (me, f)
    }

    fn enroll(f: &Family, d: &Path, who: &PublicIdentity) {
        let key = f.my_key(&d.join("admin-key")).unwrap();
        f.sign(&key, Action::Enroll { fingerprint: who.fingerprint(), name: who.label.clone() }).unwrap();
    }

    #[test]
    fn an_invitation_only_counts_signed_for_its_recipient_with_their_enrollment() {
        let d = dir("convite");
        let (a, fa) = admin(&d);
        let n = Identity::generate("Tablet");
        let list = || export(&fa.list().unwrap()).unwrap();
        let key = fa.my_key(&d.join("admin-key")).unwrap();
        // Without N's enrollment in the list, it is not an invitation.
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
        // Only with the identity (a former member with a copy), or with a key that
        // does not administer this family, it is not an invitation.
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
        // For another device, or as an exchange, it does not work.
        let other = Identity::generate("Outro");
        assert!(verify_invitation(&other.public(), &Family::none(), &good).is_err());
        let exchange = DeliveredList::sign(&a, Purpose::Exchange, list(), &n.public());
        assert!(verify_invitation(&n.public(), &Family::none(), &exchange).is_err());
        // A device already in a family says so.
        let (_, already) = admin(&dir("convite-ja"));
        assert_eq!(verify_invitation(&n.public(), &already, &good).unwrap_err(), Rejection::AlreadyInFamily);
        // Accepting joins the family.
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
        // N is not a member yet: A does not exchange with it.
        let from_n = |l: String| DeliveredList::sign(&n, Purpose::Exchange, l, &a.public());
        assert!(serve_exchange(&a, &fa, &from_n(list())).unwrap().is_none());
        // Enrolled, it exchanges, and the reply comes signed by A for N.
        enroll(&fa, &d, &n.public());
        let reply = serve_exchange(&a, &fa, &from_n(list())).unwrap().unwrap();
        assert!(reply.verify(Purpose::Exchange, &n.public()));
        // Revoked, it is rejected and nothing is merged.
        let key = fa.my_key(&d.join("admin-key")).unwrap();
        fa.sign(&key, Action::Revoke { fingerprint: n.public().fingerprint(), name: "Tablet".into() }).unwrap();
        assert_eq!(serve_exchange(&a, &fa, &from_n(list())).unwrap_err(), Rejection::Revoked);
        // Signed by another, or for another, it does not check out.
        let intruder = Identity::generate("Intruso");
        let fake = DeliveredList::sign(&intruder, Purpose::Exchange, list(), &n.public());
        assert_eq!(serve_exchange(&a, &fa, &fake).unwrap_err(), Rejection::InvalidSignature);
    }
}
