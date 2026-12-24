#![allow(clippy::disallowed_methods, reason = "tests read back the files they wrote themselves")]

mod common;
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
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("invitation-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let me = Identity::generate(name);
        let family = Arc::new(Family::load(dir.join("family.json")));
        let invitations: Arc<Mutex<Vec<Invitation>>> = Default::default();
        let guard = invitations.clone();
        let events = common::Events::new();
        let record = events.listener();
        tokio::spawn(receive::serve_in_family(
            me.clone(),
            dir.join("received"),
            Arc::new(|_| Ok(pombo_correio_net::trusted::Admission::Acceptance { previous_name: None })),
            0,
            Arc::new(move |e| {
                if let Event::Invitation(c) = &e {
                    guard.lock().unwrap().push(c.clone());
                }
                record(e);
            }),
            Default::default(),
            Metrics::in_dir(&dir),
            family.clone(),
        ));
        let address: SocketAddr = ([127, 0, 0, 1], events.port().await).into();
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

    let who = exchange::identity_at(n.address).await.unwrap();
    assert_eq!(who, n.me.public());

    assert_eq!(exchange::invite(&a.me, &a.family, &a.admin(), n.address, &who).await.unwrap(), InviteOutcome::Delivered);
    let invitation = n.invitations.lock().unwrap().pop().expect("the invitation did not arrive");
    assert_eq!(invitation.from, a.me.public());
    assert!(n.family.list().is_none());
    exchange::accept(&n.family, invitation).unwrap();
    assert!(n.dir.join("family-root").exists(), "the root was not pinned");

    let entries = a.family.list().unwrap().ids().len();
    assert_eq!(exchange::invite(&a.me, &a.family, &a.admin(), n.address, &who).await.unwrap(), InviteOutcome::AlreadyInFamily);
    assert_eq!(a.family.list().unwrap().ids().len(), entries);

    let key = a.family.my_key(&a.admin()).unwrap();
    a.family.sign(&key, Action::Validity { days: Some(30) }).unwrap();
    assert_eq!(exchange::exchange(&n.me, &n.family, &n.admin(), a.address, &a.me.public()).await.unwrap(), 1);
    assert_eq!(n.family.list(), a.family.list());
    a.family.sign(&key, Action::Validity { days: Some(90) }).unwrap();
    assert_eq!(exchange::exchange(&a.me, &a.family, &a.admin(), n.address, &n.me.public()).await.unwrap(), 0);
    assert_eq!(n.family.list(), a.family.list());

    a.family.sign(&key, Action::Revoke { fingerprint: n.me.public().fingerprint(), name: "n".into() }).unwrap();
    let before = a.family.list();
    let error = exchange::exchange(&n.me, &n.family, &n.admin(), a.address, &a.me.public())
        .await
        .unwrap_err();
    assert!(
        error.to_string().contains("revoked"),
        "the 403 is reported: {error:#}"
    );
    assert_eq!(a.family.list(), before);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_invitation_from_another_identity_than_the_destinations_does_not_join() {
    let a = Device::new("a2").await;
    let n = Device::new("n2").await;
    a.family.create(Founding::new(&a.me.public()).unwrap(), &a.admin()).unwrap();
    let other = Identity::generate("other").public();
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
        a.family.membership(&who).unwrap(),
        pombo_correio_core::family::Membership::Outsider
    );
    let closed: SocketAddr = ([127, 0, 0, 1], 1).into();
    assert!(
        exchange::invite(&a.me, &a.family, &a.admin(), closed, &who)
            .await
            .is_err()
    );
    assert_eq!(a.family.list(), before);
}

async fn deliver(
    from: &Identity,
    key: &FamilyKey,
    family: &Family,
    to: &Device,
) -> reqwest::StatusCode {
    let list = serde_json::to_string(&family.list().unwrap().export()).unwrap();
    let body = DeliveredList::invitation(from, key, list, &to.me.public()).encrypt(from, &to.me.public());
    reqwest::Client::new()
        .post(format!("http://{}/family/invitation", to.address))
        .json(&body)
        .send()
        .await
        .unwrap()
        .status()
}

#[tokio::test(flavor = "multi_thread")]
async fn only_a_key_in_office_invites_through_its_device() {
    let a = Device::new("a4").await;
    let n = Device::new("n4").await;
    let founding = Founding::new(&a.me.public()).unwrap();
    let root = FamilyKey::from_bytes(founding.root().bytes());
    a.family.create(founding, &a.admin()).unwrap();
    let mine = a.family.my_key(&a.admin()).unwrap();
    let enroll = |who: &Identity| Action::Enroll { fingerprint: who.public().fingerprint(), name: who.label() };
    a.family.sign(&mine, enroll(&n.me)).unwrap();
    let old = FamilyKey::generate();
    a.family.sign(&root, Action::Appoint { admin: old.public(), name: "Antigo".into(), device: None }).unwrap();
    a.family.sign(&root, Action::Remove { admin: old.public(), name: "Antigo".into(), keep: vec![] }).unwrap();
    assert_eq!(deliver(&a.me, &old, &a.family, &n).await, 403, "removed key");
    let other = Identity::generate("Other");
    a.family.sign(&mine, enroll(&other)).unwrap();
    assert_eq!(deliver(&other, &mine, &a.family, &n).await, 403, "another device's key");
    let loose = FamilyKey::generate();
    a.family.sign(&root, Action::Appoint { admin: loose.public(), name: "Solta".into(), device: None }).unwrap();
    assert_eq!(deliver(&Identity::generate("Estranho"), &loose, &a.family, &n).await, 403, "the deliverer is not a member");
    a.family.sign(&mine, Action::Revoke { fingerprint: other.public().fingerprint(), name: "Other".into() }).unwrap();
    assert_eq!(deliver(&other, &loose, &a.family, &n).await, 403, "the deliverer was revoked");
    assert!(n.invitations.lock().unwrap().is_empty());
    assert_eq!(deliver(&a.me, &mine, &a.family, &n).await, 202);
    assert_eq!(n.invitations.lock().unwrap().len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn with_no_admin_near_a_member_lets_a_device_in_and_the_admin_learns_it_later() {
    let a = Device::new("a-away").await;
    let relative = Device::new("relative").await;
    let new = Device::new("new").await;
    a.family.create(Founding::new(&a.me.public()).unwrap(), &a.admin()).unwrap();
    exchange::invite(&a.me, &a.family, &a.admin(), relative.address, &relative.me.public()).await.unwrap();
    exchange::accept(&relative.family, relative.invitations.lock().unwrap().pop().unwrap()).unwrap();

    let who = new.me.public();
    assert_eq!(exchange::invite(&relative.me, &relative.family, &relative.admin(), new.address, &who).await.unwrap(), InviteOutcome::Delivered);
    let invitation = new.invitations.lock().unwrap().pop().expect("the invitation did not arrive");
    assert_eq!(invitation.admin, None);
    exchange::accept(&new.family, invitation).unwrap();
    assert!(matches!(relative.family.membership(&who).unwrap(), Membership::Member { .. }));

    let third = Device::new("third").await;
    let error = exchange::invite(&new.me, &new.family, &new.admin(), third.address, &third.me.public()).await.unwrap_err();
    assert!(error.to_string().contains("48 hours"), "{error:#}");
    assert!(third.invitations.lock().unwrap().is_empty());

    assert_eq!(a.family.membership(&who).unwrap(), Membership::Outsider);
    exchange::exchange(&new.me, &new.family, &new.admin(), a.address, &a.me.public()).await.unwrap();
    assert!(matches!(a.family.membership(&who).unwrap(), Membership::Member { .. }), "the admin's device did not learn of the newcomer from itself");
    a.family.approve(who.fingerprint(), &a.admin()).unwrap();
    exchange::exchange(&new.me, &new.family, &new.admin(), a.address, &a.me.public()).await.unwrap();
    assert_eq!(exchange::invite(&new.me, &new.family, &new.admin(), third.address, &third.me.public()).await.unwrap(), InviteOutcome::Delivered);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_lost_202_closes_on_the_next_exchange() {
    let a = Device::new("a6").await;
    let n = Device::new("n6").await;
    a.family.create(Founding::new(&a.me.public()).unwrap(), &a.admin()).unwrap();
    let key = a.family.my_key(&a.admin()).unwrap();
    let mut copy = a.family.list().unwrap();
    copy
        .sign(&key, Action::Enroll { fingerprint: n.me.public().fingerprint(), name: "n".into() }, 1)
        .unwrap();
    exchange::accept(&n.family, Invitation { from: a.me.public(), admin: Some("a".into()), list: copy }).unwrap();
    assert_eq!(a.family.membership(&n.me.public()).unwrap(), Membership::Outsider);
    exchange::exchange(&n.me, &n.family, &n.admin(), a.address, &a.me.public()).await.unwrap();
    assert!(matches!(a.family.membership(&n.me.public()).unwrap(), Membership::Member { .. }), "the exchange did not close the lost 202");
    assert!(!n.family.unknown(&n.me.public()));
}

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
    let old = Family::none();
    old.follow(a.family.list().unwrap()).unwrap();
    a.family.sign(&root, Action::Remove { admin: kb.public(), name: "B".into(), keep: vec![] }).unwrap();
    b.family.follow(a.family.list().unwrap()).unwrap();
    old.sign(&kb, Action::Enroll { fingerprint: n.me.public().fingerprint(), name: "n".into() }).unwrap();
    assert_eq!(deliver(&b.me, &kb, &old, &n).await, 202);
    let invitation = n.invitations.lock().unwrap().pop().unwrap();
    assert!(invitation.updated() > 0);
    exchange::accept(&n.family, invitation).unwrap();
    for (who, spot) in [(&a, a.address), (&b, b.address)] {
        exchange::exchange(&n.me, &n.family, &n.admin(), spot, &who.me.public()).await.unwrap();
    }
    assert!(n.family.unknown(&n.me.public()));
    assert!(n.family.panel(&n.admin(), &n.me.public()).unwrap().unknown);
    assert_eq!(a.family.membership(&n.me.public()).unwrap(), Membership::Outsider, "A did not accept N");
    n.family.leave(&n.admin()).unwrap();
    assert!(n.family.list().is_none());
    assert!(!n.dir.join("family.json").exists());
    let listed: Vec<_> = std::fs::read_dir(&n.dir).unwrap().flatten().map(|e| e.file_name().into_string().unwrap()).collect();
    assert!(listed.iter().any(|f| f.starts_with("family.json.left-")), "was not stored: {listed:?}");
    assert!(a.family.leave(&a.admin()).is_err());
}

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
    let seen_devices = vec![seen(intruder.address, &n.me), seen(n.address, &intruder.me)];
    assert_eq!(exchange::exchange_with_seen(&a.me, &a.family, &a.admin(), seen_devices).await, 0);
    assert_ne!(n.family.list(), a.family.list(), "N should not have received the list");
    let seen_devices = vec![seen(a.address, &a.me)];
    assert_eq!(exchange::exchange_with_seen(&n.me, &n.family, &n.admin(), seen_devices).await, 1);
    assert_eq!(n.family.list(), a.family.list());
}

#[tokio::test(flavor = "multi_thread")]
async fn the_limit_rejects_before_reading_the_body() {
    let n = Device::new("n8").await;
    let client = reqwest::Client::new();
    let url = format!("http://{}/family/invitation", n.address);
    for _ in 0..10 {
        let r = client.post(&url).header("content-type", "application/json").body("{}").send().await.unwrap();
        assert_eq!(r.status(), 422);
    }
    let r = client.post(&url).header("content-type", "application/json").body("junk").send().await.unwrap();
    assert_eq!(r.status(), 503);
    assert_eq!(r.headers().get("retry-after").unwrap(), "6");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_round_with_silent_announcements_ends_quickly() {
    use pombo_correio_net::discovery::{Discovered, short_fingerprint};
    let a = Device::new("a9").await;
    let n = Identity::generate("Silent");
    a.family.create(Founding::new(&a.me.public()).unwrap(), &a.admin()).unwrap();
    let key = a.family.my_key(&a.admin()).unwrap();
    a.family.sign(&key, Action::Enroll { fingerprint: n.public().fingerprint(), name: "n".into() }).unwrap();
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

#[tokio::test(flavor = "multi_thread")]
async fn an_exchange_with_another_version_says_so_instead_of_staying_silent() {
    let a = Device::new("version-a").await;
    let n = Identity::generate("n");
    a.family.create(Founding::new(&a.me.public()).unwrap(), &a.admin()).unwrap();
    let key = a.family.my_key(&a.admin()).unwrap();
    a.family.sign(&key, Action::Enroll { fingerprint: n.public().fingerprint(), name: "n".into() }).unwrap();

    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let older = listener.local_addr().unwrap();
    let cannot_parse = axum::Router::new().fallback(|| async { axum::http::StatusCode::UNPROCESSABLE_ENTITY });
    tokio::spawn(async move { axum::serve(listener, cannot_parse).await });

    let error = exchange::exchange(&a.me, &a.family, &a.admin(), older, &n.public()).await.unwrap_err();
    let expected = pombo_correio_net::texts::for_sender(pombo_correio_net::protocol::Rejection::DifferentVersion);
    assert_eq!(format!("{error:#}"), expected);
}
