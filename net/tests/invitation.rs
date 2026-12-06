//! Invitation and list exchange between two real servers, on loopback.
#![allow(clippy::disallowed_methods)]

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
        let family = Arc::new(Family::load(dir.join("family.json")));
        let invitations: Arc<Mutex<Vec<Invitation>>> = Default::default();
        let port = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap().local_addr().unwrap().port();
        let guard = invitations.clone();
        tokio::spawn(receive::serve_in_family(
            me.clone(),
            dir.join("received"),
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
        self.dir.join("admin-key")
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn invite_accept_and_exchange_lists() {
    let a = Device::new("a").await;
    let n = Device::new("n").await;
    a.family.create(Founding::new(&a.me.public()).unwrap(), &a.admin()).unwrap();

    // The number is compared through the identity the destination presents.
    let who = exchange::identity_at(n.address).await.unwrap();
    assert_eq!(who, n.me.public());

    // A invites; N sees the invitation, but does not join on its own.
    assert_eq!(exchange::invite(&a.me, &a.family, &a.admin(), n.address, &who).await.unwrap(), InviteOutcome::Delivered);
    let invitation = n.invitations.lock().unwrap().pop().expect("the invitation did not arrive");
    assert_eq!(invitation.from, a.me.public());
    assert!(n.family.list().is_none());
    exchange::accept(&n.family, invitation).unwrap();
    assert!(n.dir.join("family-root").exists(), "the root was not pinned");

    // Already inside, another invitation says it is already in a family (and
    // does not sign another enrollment).
    let entries = a.family.list().unwrap().ids().len();
    assert_eq!(exchange::invite(&a.me, &a.family, &a.admin(), n.address, &who).await.unwrap(), InviteOutcome::AlreadyInFamily);
    assert_eq!(a.family.list().unwrap().ids().len(), entries);

    // A changes the validity; N learns it in the next exchange, in both
    // directions.
    let key = a.family.my_key(&a.admin()).unwrap();
    a.family.sign(&key, Action::Validity { days: Some(30) }).unwrap();
    assert_eq!(exchange::exchange(&n.me, &n.family, &n.admin(), a.address, &a.me.public()).await.unwrap(), 1);
    assert_eq!(n.family.list(), a.family.list());
    a.family.sign(&key, Action::Validity { days: Some(90) }).unwrap();
    // From A to N: A learns nothing, N merges what A sent it.
    assert_eq!(exchange::exchange(&a.me, &a.family, &a.admin(), n.address, &n.me.public()).await.unwrap(), 0);
    assert_eq!(n.family.list(), a.family.list());

    // Revoked, N no longer exchanges with A: it neither receives the list nor
    // delivers anything to it.
    a.family.sign(&key, Action::Revoke { fingerprint: n.me.public().fingerprint(), name: "n".into() }).unwrap();
    let before = a.family.list();
    let error = exchange::exchange(&n.me, &n.family, &n.admin(), a.address, &a.me.public())
        .await
        .unwrap_err();
    assert!(
        error.to_string().contains("revogado"),
        "the 403 is reported: {error:#}"
    );
    assert_eq!(a.family.list(), before);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_invitation_from_another_identity_than_the_destinations_does_not_join() {
    let a = Device::new("a2").await;
    let n = Device::new("n2").await;
    a.family.create(Founding::new(&a.me.public()).unwrap(), &a.admin()).unwrap();
    // A enrolls and invites another device, but sends to N's address.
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
        "the enrollment is only saved on the \"yes\""
    );
}

/// Inviting a device that is already in another family does not leave it
/// enrolled in the inviter's list (a ghost member, which only a revocation
/// would remove).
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
    // With nobody answering, nothing changes either.
    let closed: SocketAddr = ([127, 0, 0, 1], 1).into();
    assert!(
        exchange::invite(&a.me, &a.family, &a.admin(), closed, &who)
            .await
            .is_err()
    );
    assert_eq!(a.family.list(), before);
}

/// Delivers a hand-made invitation (encrypted for `to`) and returns the
/// status.
async fn deliver(
    from: &Identity,
    key: &FamilyKey,
    family: &Family,
    to: &Device,
) -> reqwest::StatusCode {
    let list = serde_json::to_string(&family.list().unwrap().export()).unwrap();
    let body = DeliveredList::invitation(from, key, list, &to.me.public()).encrypt(&to.me.public()).unwrap();
    reqwest::Client::new()
        .post(format!("http://{}/family/invitation", to.address))
        .json(&body)
        .send()
        .await
        .unwrap()
        .status()
}

/// Only a key in office invites, delivered by a member and, if the
/// appointment names the device, by that device. Each case isolates its
/// condition: N is always a member in the incoming list.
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
    // A removed key (N enrolled by another, in office).
    let old = FamilyKey::generate();
    a.family.sign(&root, Action::Appoint { admin: old.public(), name: "Antigo".into(), device: None }).unwrap();
    a.family.sign(&root, Action::Remove { admin: old.public(), name: "Antigo".into(), keep: vec![] }).unwrap();
    assert_eq!(deliver(&a.me, &old, &a.family, &n).await, 403, "chave retirada");
    // This device's key, delivered by another member.
    let other = Identity::generate("Outro");
    a.family.sign(&mine, enroll(&other)).unwrap();
    assert_eq!(deliver(&other, &mine, &a.family, &n).await, 403, "another device's key");
    // A key in office with no device named, delivered by a non-member.
    let loose = FamilyKey::generate();
    a.family.sign(&root, Action::Appoint { admin: loose.public(), name: "Solta".into(), device: None }).unwrap();
    assert_eq!(deliver(&Identity::generate("Estranho"), &loose, &a.family, &n).await, 403, "the deliverer is not a member");
    // The admin device revoked, with the key still in office.
    a.family.sign(&mine, Action::Revoke { fingerprint: other.public().fingerprint(), name: "Outro".into() }).unwrap();
    assert_eq!(deliver(&other, &loose, &a.family, &n).await, 403, "the deliverer was revoked");
    assert!(n.invitations.lock().unwrap().is_empty());
    // And the right case passes.
    assert_eq!(deliver(&a.me, &mine, &a.family, &n).await, 202);
    assert_eq!(n.invitations.lock().unwrap().len(), 1);
}

/// The lost 202: N joins, A did not save. N's exchange with A closes it (P1
/// of the `arrumacoes` review).
#[tokio::test(flavor = "multi_thread")]
async fn a_lost_202_closes_on_the_next_exchange() {
    let a = Device::new("a6").await;
    let n = Device::new("n6").await;
    a.family.create(Founding::new(&a.me.public()).unwrap(), &a.admin()).unwrap();
    let key = a.family.my_key(&a.admin()).unwrap();
    // The copy `invite` sends, without the 202's `merge`.
    let mut copy = a.family.list().unwrap();
    copy
        .sign(&key, Action::Enroll { fingerprint: n.me.public().fingerprint(), name: "n".into() }, 1)
        .unwrap();
    exchange::accept(&n.family, Invitation { from: a.me.public(), admin: "a".into(), list: copy }).unwrap();
    assert_eq!(a.family.membership(&n.me.public()), Membership::Outsider);
    exchange::exchange(&n.me, &n.family, &n.admin(), a.address, &a.me.public()).await.unwrap();
    assert!(matches!(a.family.membership(&n.me.public()), Membership::Member { .. }), "the exchange did not close the lost 202");
    assert!(!n.family.unknown(&n.me.public()));
}

/// A removed admin's stale copy still invites (it cannot be caught offline),
/// but N sees that no member recognizes it and can leave.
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
    // B keeps the copy; then the root removes it. B follows the current list.
    let old = Family::none();
    old.follow(a.family.list().unwrap()).unwrap();
    a.family.sign(&root, Action::Remove { admin: kb.public(), name: "B".into(), keep: vec![] }).unwrap();
    b.family.follow(a.family.list().unwrap()).unwrap();
    // On the copy, B enrolls N and invites: the card appears.
    old.sign(&kb, Action::Enroll { fingerprint: n.me.public().fingerprint(), name: "n".into() }).unwrap();
    assert_eq!(deliver(&b.me, &kb, &old, &n).await, 202);
    let invitation = n.invitations.lock().unwrap().pop().unwrap();
    assert!(invitation.updated() > 0);
    exchange::accept(&n.family, invitation).unwrap();
    // No member recognizes it: the family is flagged, and it can leave.
    for (who, spot) in [(&a, a.address), (&b, b.address)] {
        exchange::exchange(&n.me, &n.family, &n.admin(), spot, &who.me.public()).await.unwrap();
    }
    assert!(n.family.unknown(&n.me.public()));
    assert!(n.family.panel(&n.admin(), &n.me.public()).unwrap().unknown);
    assert_eq!(a.family.membership(&n.me.public()), Membership::Outsider, "A did not accept N");
    n.family.leave(&n.admin()).unwrap();
    assert!(n.family.list().is_none());
    assert!(!n.dir.join("family.json").exists());
    let listed: Vec<_> = std::fs::read_dir(&n.dir).unwrap().flatten().map(|e| e.file_name().into_string().unwrap()).collect();
    assert!(listed.iter().any(|f| f.starts_with("family.json.left-")), "was not stored: {listed:?}");
    // An admin does not leave.
    assert!(a.family.leave(&a.admin()).is_err());
}

/// The periodic exchange only exchanges with whoever presents the identity
/// the announcement claims: an announcement with a member's fingerprint, in
/// front of another device, does not receive the list.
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
    // N's fingerprint (a member) in front of another device: A does not
    // exchange, because whoever answers is not who announced itself. (An
    // announcement with a non-member's fingerprint is not even contacted.)
    let seen_devices = vec![seen(intruder.address, &n.me), seen(n.address, &intruder.me)];
    assert_eq!(exchange::exchange_with_seen(&a.me, &a.family, &a.admin(), seen_devices).await, 0);
    assert_ne!(n.family.list(), a.family.list(), "N should not have received the list");
    // With A's correct announcement, N learns the new validity.
    let seen_devices = vec![seen(a.address, &a.me)];
    assert_eq!(exchange::exchange_with_seen(&n.me, &n.family, &n.admin(), seen_devices).await, 1);
    assert_eq!(n.family.list(), a.family.list());
}

/// The per-address limit admits on entry: once the tokens are used up by
/// rejected requests, the next one gets 503 `cheio` with `Retry-After`, even
/// with a body that is never read.
#[tokio::test(flavor = "multi_thread")]
async fn the_limit_rejects_before_reading_the_body() {
    let n = Device::new("n8").await;
    let client = reqwest::Client::new();
    let url = format!("http://{}/family/invitation", n.address);
    for _ in 0..10 {
        let r = client.post(&url).header("content-type", "application/json").body("{}").send().await.unwrap();
        assert_eq!(r.status(), 422);
    }
    let r = client.post(&url).header("content-type", "application/json").body("lixo").send().await.unwrap();
    assert_eq!(r.status(), 503);
    assert_eq!(r.headers().get("retry-after").unwrap(), "6");
}

/// Silent announcements do not hold up the round: non-members are not even
/// contacted, and a silent member gives up after the identity deadline.
#[tokio::test(flavor = "multi_thread")]
async fn a_round_with_silent_announcements_ends_quickly() {
    use pombo_correio_net::discovery::{Discovered, short_fingerprint};
    let a = Device::new("a9").await;
    let n = Identity::generate("Mudo");
    a.family.create(Founding::new(&a.me.public()).unwrap(), &a.admin()).unwrap();
    let key = a.family.my_key(&a.admin()).unwrap();
    a.family.sign(&key, Action::Enroll { fingerprint: n.public().fingerprint(), name: "n".into() }).unwrap();
    // Accepts connections and never answers; counts how many arrive.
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
    assert!(start.elapsed() < Duration::from_secs(6), "the round took {:?}", start.elapsed());
    assert_eq!(connections.load(std::sync::atomic::Ordering::SeqCst), 1, "only the member's announcement is contacted");
}

/// The exchange between members refunds the limit's token: many exchanges in
/// a row from the same address keep getting through.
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
