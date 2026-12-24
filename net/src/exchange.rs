use std::{net::SocketAddr, path::Path, sync::Arc, time::Duration};

use anyhow::{Context, Result, bail};
use pombo_correio_core::{
    family::{Key, List, Transport, Membership, Rigor},
    identity::{Identity, PublicIdentity},
};

use crate::{
    family::Family,
    protocol::{EncryptedList, DeliveredList, Purpose, ROUTE_EXCHANGE, ROUTE_IDENTITY, ROUTE_INVITATION, Rejection, RejectionBody},
};

pub(crate) const DELIVERY_LIMIT: usize = 24 << 20;

fn read_list(delivered: &DeliveredList, expected_root: Option<Key>) -> Option<List> {
    if delivered.list.len() as u64 > crate::family::LIST_LIMIT {
        return None;
    }
    let t: Transport = serde_json::from_str(&delivered.list).ok()?;
    if t.entries.len() > pombo_correio_core::family::MAX_ENTRIES || expected_root.is_some_and(|root| root != *t.root.hash()) {
        return None;
    }
    List::import(t, Rigor::WhatCounts).ok()
}

fn from_the_destination(theirs: &DeliveredList, destination: &PublicIdentity, me: &PublicIdentity) -> bool {
    theirs.from == *destination && theirs.verify(Purpose::Exchange, me)
}

fn export(list: &List) -> Result<String> {
    Ok(serde_json::to_string(&list.export())?)
}

#[derive(Debug, Clone)]
pub struct Invitation {
    pub from: PublicIdentity,
    pub admin: Option<String>,
    pub list: List,
}

impl Invitation {
    pub fn family(&self) -> String {
        hex::encode(&self.list.root()[..8])
    }

    pub fn updated(&self) -> u64 {
        self.list.latest(&Default::default()).min(crate::panel::MAX_WHEN)
    }
}

pub(crate) fn verify_invitation(
    me: &PublicIdentity,
    family: &Family,
    delivered: &DeliveredList,
) -> Result<Invitation, Rejection> {
    if !delivered.verify(Purpose::Invitation, me) || (delivered.admin.is_some() && delivered.inviter_key(me).is_none()) {
        return Err(Rejection::InvalidSignature);
    }
    if family.list().is_some() || family.problem().is_some() {
        return Err(Rejection::AlreadyInFamily);
    }
    let list = read_list(delivered, None).ok_or(Rejection::InvalidSignature)?;
    let now = crate::family::clock();
    let by_its_dates = list.waits().into_iter().filter(|w| now >= w.when.saturating_add(w.seconds)).map(|w| w.id).collect();
    let member = |who: &PublicIdentity| matches!(list.membership(&who.fingerprint(), &by_its_dates), Membership::Member { .. });
    if !member(me) || !member(&delivered.from) {
        return Err(Rejection::InvalidSignature);
    }
    let admin = match delivered.inviter_key(me) {
        None if !list.roll(&by_its_dates).full(&delivered.from.fingerprint()) => return Err(Rejection::InvalidSignature),
        None => None,
        Some(key) => {
            if list.device_of(&key).is_some_and(|device| device != delivered.from.fingerprint()) {
                return Err(Rejection::InvalidSignature);
            }
            Some(list.admins(&by_its_dates).remove(&key).ok_or(Rejection::InvalidSignature)?)
        }
    };
    Ok(Invitation {
        from: delivered.from.clone(),
        admin: admin.as_deref().map(crate::displayable),
        list,
    })
}

pub(crate) fn serve_exchange(me: &Identity, family: &Family, delivered: &DeliveredList) -> Result<Option<DeliveredList>, Rejection> {
    if !delivered.verify(Purpose::Exchange, &me.public()) {
        return Err(Rejection::InvalidSignature);
    }
    let Some(mine) = family.list() else { return Ok(None) };
    let matured = family.matured();
    let membership = mine.membership(&delivered.from.fingerprint(), &matured);
    if membership == Membership::Revoked {
        return Err(Rejection::Revoked);
    }
    if membership == Membership::Suspended {
        return Err(Rejection::Suspended);
    }
    let Some(theirs) = read_list(delivered, Some(mine.root())) else { return Ok(None) };
    if membership == Membership::Outsider {
        let mut merged = mine.clone();
        if merged.merge(&theirs).is_err() || !merged.vouches_for(&delivered.from.fingerprint(), &matured) {
            return Ok(None);
        }
        family.merge(&theirs).map_err(|_| Rejection::Internal)?;
    } else {
        let _ = family.merge(&theirs);
    }
    let mine = family.list().unwrap_or(mine);
    let list = export(&mine).map_err(|_| Rejection::Internal)?;
    Ok(Some(DeliveredList::sign(me, Purpose::Exchange, list, &delivered.from)))
}

fn client_with(deadline: Duration, silence: Duration) -> Result<reqwest::Client> {
    Ok(reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(5))
        .read_timeout(silence)
        .timeout(deadline)
        .build()?)
}

async fn rejection_of(reply: reqwest::Response) -> Option<Rejection> {
    crate::json_within::<RejectionBody>(reply, crate::ANSWER_LIMIT).await.ok().map(|r| r.code)
}

pub async fn identity_at(address: SocketAddr) -> Result<PublicIdentity> {
    crate::read_identity(
        client_with(Duration::from_secs(10), Duration::from_secs(10))?.get(format!("http://{address}{ROUTE_IDENTITY}")),
        "could not reach that device",
    )
    .await
}

#[derive(Debug, PartialEq, Eq)]
pub enum InviteOutcome {
    Delivered,
    AlreadyInFamily,
}

pub async fn invite(
    me: &Identity,
    family: &Arc<Family>,
    admin_path: &Path,
    address: SocketAddr,
    destination: &PublicIdentity,
) -> Result<InviteOutcome> {
    let (f, admin, who, me_) = (family.clone(), admin_path.to_path_buf(), destination.clone(), me.clone());
    let (list, enrolled, body) = tokio::task::spawn_blocking(move || -> Result<_> {
        let mut list = f.list().context("this device is not in any family")?;
        let matured = f.matured();
        let key = f.my_key(&admin).filter(|k| list.admins(&matured).contains_key(&k.public()));
        if key.is_none() && !list.roll(&matured).full(&me_.public().fingerprint()) {
            bail!("{}", crate::texts::NEWCOMERS_LET_NOBODY_IN);
        }
        let mut enrolled = false;
        match list.membership(&who.fingerprint(), &matured) {
            Membership::Revoked => {
                bail!("that device was revoked; to come back it needs another identity (reinstall the app)")
            }
            Membership::Suspended => bail!("that device is suspended: lift that before inviting it again"),
            Membership::Member { .. } => {}
            Membership::Outsider => {
                let (name, now) = (crate::displayable(&who.label), crate::family::clock());
                if let Some(key) = &key {
                    let action = pombo_correio_core::family::Action::Enroll { fingerprint: who.fingerprint(), name };
                    if let Some(why) = list.why_not(&key.public(), &action, &matured) {
                        bail!("{why}");
                    }
                    list.sign(key, action, now)?;
                } else {
                    let act = list.bringing(&me_.public(), who.fingerprint(), &name, now, &matured).map_err(anyhow::Error::msg)?;
                    list.sign(&pombo_correio_core::family::FamilyKey::of_device(&me_), act, now)?;
                }
                enrolled = true;
            }
        }
        let list_ = export(&list)?;
        let body = match &key {
            Some(key) => DeliveredList::invitation(&me_, key, list_, &who),
            None => DeliveredList::sign(&me_, Purpose::Invitation, list_, &who),
        }
        .encrypt(&me_, &who);
        Ok((list, enrolled, body))
    })
    .await??;
    let reply = client_with(Duration::from_secs(30), Duration::from_secs(30))?
        .post(format!("http://{address}{ROUTE_INVITATION}"))
        .json(&body)
        .send()
        .await
        .context("the invitation did not arrive; nothing changed, and it can be repeated")?;
    match reply.status().as_u16() {
        200..=299 => {
            if enrolled {
                let f = family.clone();
                tokio::task::spawn_blocking(move || f.merge(&list))
                    .await?
                    .context("the invitation was delivered, but the enrollment was not saved here")?;
            }
            Ok(InviteOutcome::Delivered)
        }
        _ => match rejection_of(reply).await {
            Some(Rejection::AlreadyInFamily) => Ok(InviteOutcome::AlreadyInFamily),
            Some(r) => bail!("{}", crate::texts::for_sender(r)),
            None => bail!("{}", crate::texts::for_sender(Rejection::DifferentVersion)),
        },
    }
}

pub async fn exchange(
    me: &Identity,
    family: &Arc<Family>,
    admin_path: &Path,
    address: SocketAddr,
    destination: &PublicIdentity,
) -> Result<usize> {
    let (f, admin, who, me_) = (family.clone(), admin_path.to_path_buf(), destination.clone(), me.clone());
    let prepared = tokio::task::spawn_blocking(move || -> Result<Option<(List, EncryptedList)>> {
        let _ = f.presence(&admin);
        let Some(mine) = f.list() else { return Ok(None) };
        if !matches!(mine.membership(&who.fingerprint(), &f.matured()), Membership::Member { .. }) {
            return Ok(None);
        }
        let body = DeliveredList::sign(&me_, Purpose::Exchange, export(&mine)?, &who).encrypt(&me_, &who);
        Ok(Some((mine, body)))
    })
    .await??;
    let Some((mine, body)) = prepared else { return Ok(0) };
    let reply = client_with(Duration::from_secs(60), ROUND_DEADLINE)?
        .post(format!("http://{address}{ROUTE_EXCHANGE}"))
        .json(&body)
        .send()
        .await?;
    match reply.status().as_u16() {
        200 => {}
        403 => {
            let answer = crate::body_within(reply, crate::ANSWER_LIMIT).await.unwrap_or_default();
            if let Ok(refusal) = serde_json::from_slice::<crate::protocol::ExchangeRefusal>(&answer)
                && refusal.verify(destination, &me.public(), &body.sealed)
            {
                family.does_not_recognize_me(destination);
                return Ok(0);
            }
            if let Ok(RejectionBody { code: code @ (Rejection::Revoked | Rejection::Suspended) }) = serde_json::from_slice(&answer) {
                bail!("{}", crate::texts::for_sender(code));
            }
            return Ok(0);
        }
        404 | 400 | 415 | 422 | 426 => bail!("{}", crate::which_is_older(reply.url()).await),
        _ => return Ok(0),
    }
    let theirs: EncryptedList = crate::json_within(reply, DELIVERY_LIMIT).await?;
    let (f, me_, who) = (family.clone(), me.clone(), destination.clone());
    tokio::task::spawn_blocking(move || -> Result<usize> {
        let theirs = theirs.open(&me_).context("the exchange reply was not for this device")?;
        if !from_the_destination(&theirs, &who, &me_.public()) {
            bail!("the exchange reply did not come from the destination");
        }
        f.recognized();
        let Some(list) = read_list(&theirs, Some(mine.root())) else { return Ok(0) };
        f.merge(&list)
    })
    .await?
}

pub const FIRST_EXCHANGE: Duration = Duration::from_secs(30);
pub const EXCHANGE_INTERVAL: Duration = Duration::from_secs(10 * 60);

const MAX_ANNOUNCEMENTS: usize = 16;
const AT_ONCE: usize = 4;
const IDENTITY_DEADLINE: Duration = Duration::from_secs(3);
const ROUND_DEADLINE: Duration = Duration::from_secs(30);

pub async fn exchange_on_network(me: &Identity, family: &Arc<Family>, admin_path: &Path) -> usize {
    if family.list().is_none() {
        return 0;
    }
    let mine = crate::discovery::short_fingerprint(&me.public());
    let searching = family.clone();
    let lookup = tokio::task::spawn_blocking(move || {
        crate::discovery::search_with(Duration::from_secs(3), Some(&mine), &searching)
    });
    let Ok(Ok(seen_devices)) = lookup.await else {
        return 0;
    };
    exchange_with_seen(me, family, admin_path, seen_devices).await
}

fn members_seen(
    seen_devices: Vec<crate::discovery::Discovered>,
    members: &std::collections::BTreeSet<String>,
) -> std::collections::BTreeMap<String, std::net::SocketAddr> {
    let mut chosen = std::collections::BTreeMap::new();
    for d in seen_devices {
        if let Some(announced) = d.fingerprint
            && members.contains(&announced)
            && chosen.len() < MAX_ANNOUNCEMENTS
        {
            chosen.entry(announced).or_insert(d.address);
        }
    }
    chosen
}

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
    let chosen = members_seen(seen_devices, &members);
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
    let _ = tokio::time::timeout(ROUND_DEADLINE, async {
        while let Some(done) = tasks.join_next().await {
            new_ones += done.ok().flatten().unwrap_or(0);
        }
    })
    .await;
    new_ones
}

pub async fn exchange_periodically(me: Identity, family: Arc<Family>, admin_path: std::path::PathBuf) {
    let mut clock = tokio::time::interval_at(tokio::time::Instant::now() + FIRST_EXCHANGE, EXCHANGE_INTERVAL);
    clock.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut changes = family.changes();
    loop {
        next_round(&mut clock, &mut changes).await;
        exchange_on_network(&me, &family, &admin_path).await;
    }
}

async fn next_round(clock: &mut tokio::time::Interval, changes: &mut tokio::sync::watch::Receiver<()>) {
    tokio::select! {
        _ = clock.tick() => {}
        Ok(()) = changes.changed() => {}
    }
}

pub fn accept(family: &Family, invitation: Invitation) -> Result<()> {
    family.follow(invitation.list)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::family::Founding;
    use pombo_correio_core::family::Action;

    fn dir(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("pombo-exchange-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn admin(d: &Path) -> (Identity, Family) {
        let me = Identity::generate("Laptop");
        let f = Family::load(d.join("family.json"));
        f.create(Founding::new(&me.public()).unwrap(), &d.join("admin-key")).unwrap();
        (me, f)
    }

    fn enroll(f: &Family, d: &Path, who: &PublicIdentity) {
        let key = f.my_key(&d.join("admin-key")).unwrap();
        f.sign(&key, Action::Enroll { fingerprint: who.fingerprint(), name: who.label.clone() }).unwrap();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_change_in_the_list_goes_out_without_waiting_for_the_next_round() {
        let d = dir("rounds");
        let (a, fa) = admin(&d);
        let far = tokio::time::Instant::now() + EXCHANGE_INTERVAL;
        let mut clock = tokio::time::interval_at(far, EXCHANGE_INTERVAL);
        let mut changes = fa.changes();
        let phone = Identity::generate("Phone").public();
        enroll(&fa, &d, &phone);
        next_round(&mut clock, &mut changes).await;
        fa.suspend(&a, phone.fingerprint()).unwrap();
        next_round(&mut clock, &mut changes).await;
        assert!(tokio::time::Instant::now() < far, "a suspension waited for the next round");
        let nothing_new = tokio::time::timeout(Duration::from_millis(50), next_round(&mut clock, &mut changes)).await;
        assert!(nothing_new.is_err(), "a round with nothing new and before its time");
        clock.reset_immediately();
        next_round(&mut clock, &mut changes).await;
    }

    #[test]
    fn a_round_takes_at_most_sixteen_members_each_at_its_first_address() {
        let seen = |fingerprint: Option<String>, port: u16| crate::discovery::Discovered {
            name: "x".into(),
            address: ([127, 0, 0, 1], port).into(),
            fingerprint,
        };
        let members: std::collections::BTreeSet<String> = (0..20).map(|i| format!("member-{i:02}")).collect();
        let few = members_seen(
            vec![seen(None, 1), seen(Some("stranger".into()), 2), seen(Some("member-03".into()), 3), seen(Some("member-03".into()), 4)],
            &members,
        );
        assert_eq!(few.into_iter().collect::<Vec<_>>(), [("member-03".to_string(), ([127, 0, 0, 1], 3).into())]);
        let all = members.iter().map(|m| seen(Some(m.clone()), 5)).collect();
        assert_eq!(members_seen(all, &members).len(), 16);
    }

    #[test]
    fn an_incoming_list_is_bounded_and_checked_for_its_root_before_any_signature() {
        let d = dir("bounded");
        let (a, fa) = admin(&d);
        let mine = fa.list().unwrap();
        let carried = |list: String| DeliveredList::sign(&a, Purpose::Exchange, list, &a.public());
        let good = carried(export(&mine).unwrap());
        assert!(read_list(&good, Some(mine.root())).is_some());
        assert!(read_list(&good, Some([7; 32])).is_none(), "another family's root was imported");

        let mut t = mine.export();
        let one = t.entries[0].clone();
        t.entries = vec![one; pombo_correio_core::family::MAX_ENTRIES + 1];
        let crowded = carried(serde_json::to_string(&t).unwrap());
        assert!(read_list(&crowded, Some(mine.root())).is_none(), "more entries than the limit were verified");

        let huge = carried(export(&mine).unwrap() + &" ".repeat(usize::try_from(crate::family::LIST_LIMIT).unwrap()));
        assert!(read_list(&huge, Some(mine.root())).is_none(), "a list above the limit was parsed");

        let exported = export(&mine).unwrap();
        let limit = usize::try_from(crate::family::LIST_LIMIT).unwrap();
        let exact = carried(exported.clone() + &" ".repeat(limit - exported.len()));
        assert!(read_list(&exact, Some(mine.root())).is_some(), "a list of exactly the limit was refused");
        let mut t = mine.export();
        let one = t.entries.iter().find(|e| e.author == mine.root()).unwrap().clone();
        t.entries = vec![one; pombo_correio_core::family::MAX_ENTRIES];
        let full = carried(serde_json::to_string(&t).unwrap());
        assert!(read_list(&full, Some(mine.root())).is_some(), "exactly the limit of entries was refused");
    }

    #[test]
    fn a_reply_counts_only_from_the_destination_and_signed_by_it() {
        let (me, destination, other) = (Identity::generate("me"), Identity::generate("dest"), Identity::generate("other"));
        let from = |who: &Identity| DeliveredList::sign(who, Purpose::Exchange, "{}".into(), &me.public());
        assert!(from_the_destination(&from(&destination), &destination.public(), &me.public()));
        assert!(!from_the_destination(&from(&other), &destination.public(), &me.public()), "another device's reply counted");
        let mut posing = from(&other);
        posing.from = destination.public();
        assert!(!from_the_destination(&posing, &destination.public(), &me.public()), "a reply not signed by the destination counted");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_device_that_never_answers_is_given_up_at_the_deadline_or_by_its_silence() {
        let silent = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let at = silent.local_addr().unwrap();
        tokio::spawn(async move {
            let mut held = Vec::new();
            while let Ok((s, _)) = silent.accept().await {
                held.push(s);
            }
        });
        let (short, long) = (Duration::from_millis(300), Duration::from_secs(600));
        for (why, deadline, silence) in [("deadline", short, long), ("silence", long, short)] {
            let request = client_with(deadline, silence).unwrap().get(format!("http://{at}/")).send();
            let outcome = tokio::time::timeout(Duration::from_secs(120), request).await;
            let outcome = outcome.unwrap_or_else(|_| panic!("the {why} was not kept"));
            assert!(outcome.unwrap_err().is_timeout(), "{why}");
        }
    }

    #[test]
    fn an_invitation_only_counts_signed_for_its_recipient_with_their_enrollment() {
        let d = dir("invitation");
        let (a, fa) = admin(&d);
        let n = Identity::generate("Tablet");
        let list = || export(&fa.list().unwrap()).unwrap();
        let key = fa.my_key(&d.join("admin-key")).unwrap();
        let without = DeliveredList::invitation(&a, &key, list(), &n.public());
        assert_eq!(
            verify_invitation(&n.public(), &Family::none(), &without).unwrap_err(),
            Rejection::InvalidSignature
        );
        enroll(&fa, &d, &n.public());
        let good = DeliveredList::invitation(&a, &key, list(), &n.public());
        let invitation = verify_invitation(&n.public(), &Family::none(), &good).unwrap();
        assert_eq!(invitation.from, a.public());
        assert_eq!(invitation.admin.as_deref(), Some("Laptop"));
        assert_eq!(invitation.family().len(), 16);
        let by_a_member = DeliveredList::sign(&a, Purpose::Invitation, list(), &n.public());
        assert_eq!(verify_invitation(&n.public(), &Family::none(), &by_a_member).unwrap().admin, None);
        let by_a_stranger = DeliveredList::sign(&Identity::generate("Stranger"), Purpose::Invitation, list(), &n.public());
        assert_eq!(
            verify_invitation(&n.public(), &Family::none(), &by_a_stranger).unwrap_err(),
            Rejection::InvalidSignature
        );
        let newcomer = Identity::generate("Newcomer");
        let mut l = fa.list().unwrap();
        let now = crate::family::clock();
        let act = l.bringing(&a.public(), newcomer.public().fingerprint(), "Newcomer", now, &fa.matured()).unwrap();
        l.sign(&pombo_correio_core::family::FamilyKey::of_device(&a), act, now).unwrap();
        let by_a_newcomer = DeliveredList::sign(&newcomer, Purpose::Invitation, export(&l).unwrap(), &n.public());
        assert_eq!(
            verify_invitation(&n.public(), &Family::none(), &by_a_newcomer).unwrap_err(),
            Rejection::InvalidSignature,
            "a newcomer invited another"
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
        let other = Identity::generate("Other");
        assert!(verify_invitation(&other.public(), &Family::none(), &good).is_err());
        let exchange = DeliveredList::sign(&a, Purpose::Exchange, list(), &n.public());
        assert!(verify_invitation(&n.public(), &Family::none(), &exchange).is_err());
        let (_, already) = admin(&dir("invitation-again"));
        assert_eq!(verify_invitation(&n.public(), &already, &good).unwrap_err(), Rejection::AlreadyInFamily);
        let fn_ = Family::none();
        accept(&fn_, invitation).unwrap();
        assert!(fn_.list().is_some());
    }

    #[test]
    fn exchange_only_happens_between_members() {
        let d = dir("exchange");
        let (a, fa) = admin(&d);
        let n = Identity::generate("Tablet");
        let list = || export(&fa.list().unwrap()).unwrap();
        let from_n = |l: String| DeliveredList::sign(&n, Purpose::Exchange, l, &a.public());
        assert!(serve_exchange(&a, &fa, &from_n(list())).unwrap().is_none());
        enroll(&fa, &d, &n.public());
        let reply = serve_exchange(&a, &fa, &from_n(list())).unwrap().unwrap();
        assert!(reply.verify(Purpose::Exchange, &n.public()));
        let key = fa.my_key(&d.join("admin-key")).unwrap();
        fa.suspend(&a, n.public().fingerprint()).unwrap();
        assert_eq!(serve_exchange(&a, &fa, &from_n(list())).unwrap_err(), Rejection::Suspended);
        fa.lift(&a, n.public().fingerprint()).unwrap();
        assert!(serve_exchange(&a, &fa, &from_n(list())).unwrap().is_some());
        fa.sign(&key, Action::Revoke { fingerprint: n.public().fingerprint(), name: "Tablet".into() }).unwrap();
        assert_eq!(serve_exchange(&a, &fa, &from_n(list())).unwrap_err(), Rejection::Revoked);
        let intruder = Identity::generate("Intruder");
        let fake = DeliveredList::sign(&intruder, Purpose::Exchange, list(), &n.public());
        assert_eq!(serve_exchange(&a, &fa, &fake).unwrap_err(), Rejection::InvalidSignature);
    }
}
