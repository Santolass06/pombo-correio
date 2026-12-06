//! Family rules the external review of the `nucleo` found broken
//! (plan/sprints/s07/core-review.md). Each test fails if its rule breaks
//! again.

use std::{path::PathBuf, sync::Arc, time::Duration};

use pombo_correio_core::{
    family::{Action, FamilyKey, List, Membership},
    identity::{Identity, PublicIdentity},
};
use pombo_correio_net::{
    Metrics,
    discovery::{Discovered, short_fingerprint},
    exchange,
    family::{Family, Founding},
    protocol::{DeliveredList, EncryptedList, Purpose},
    receive,
    trusted::Admission,
};

fn dir(name: &str) -> PathBuf {
    let d = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("rules-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs()
}

/// P4: a removed key can still sign a `Presence`; it must not freshen the
/// date the invitation card shows.
#[test]
fn a_removed_admin_does_not_freshen_the_date() {
    let d = dir("date");
    let me = Identity::generate("a");
    let family = Family::load(d.join("family.json"));
    let founding = Founding::new(&me.public()).unwrap();
    let root = FamilyKey::from_bytes(founding.root().bytes());
    family.create(founding, &d.join("admin-key")).unwrap();
    let k = FamilyKey::generate();
    family.sign(&root, Action::Appoint { admin: k.public(), name: "k".into(), device: None }).unwrap();
    family.sign(&root, Action::Remove { admin: k.public(), name: "k".into(), keep: vec![] }).unwrap();
    let before = family.list().unwrap().latest(&Default::default());
    let mut list = family.list().unwrap();
    list.sign(&k, Action::Presence, now() + 86_400).unwrap();
    assert_eq!(list.latest(&Default::default()), before, "a removed key's act freshened the date");
    let invitation = exchange::Invitation { from: me.public(), admin: "k".into(), list };
    assert_eq!(invitation.updated(), before);
    let _ = std::fs::remove_dir_all(&d);
}

/// P5: a device whose admin key was removed is no longer an admin, and
/// leaves like any member.
#[test]
fn a_removed_admin_key_can_leave() {
    let d = dir("leave");
    let a = Identity::generate("a");
    let b = Identity::generate("b");
    let family_a = Family::load(d.join("family.json"));
    let founding = Founding::new(&a.public()).unwrap();
    let root = FamilyKey::from_bytes(founding.root().bytes());
    family_a.create(founding, &d.join("admin-key")).unwrap();
    let admin = family_a.my_key(&d.join("admin-key")).unwrap();
    let k = FamilyKey::generate();
    family_a.sign(&admin, Action::Enroll { fingerprint: b.public().fingerprint(), name: "b".into() }).unwrap();
    family_a
        .sign(&root, Action::Appoint { admin: k.public(), name: "k".into(), device: Some(b.public().fingerprint()) })
        .unwrap();
    let bd = d.join("b");
    std::fs::create_dir(&bd).unwrap();
    pombo_correio_net::family::save_admin_key(&bd.join("admin-key"), &root.public(), &k).unwrap();
    let family_b = Family::load(bd.join("family.json"));
    family_b.follow(family_a.list().unwrap()).unwrap();
    // While the key is in office, the device does not leave.
    assert!(family_b.leave(&bd.join("admin-key")).is_err());
    family_a.sign(&root, Action::Remove { admin: k.public(), name: "k".into(), keep: vec![] }).unwrap();
    family_b.merge(&family_a.list().unwrap()).unwrap();
    assert!(!family_b.panel(&bd.join("admin-key"), &b.public()).unwrap().i_administer);
    family_b.leave(&bd.join("admin-key")).unwrap();
    assert!(family_b.list().is_none());
    let _ = std::fs::remove_dir_all(&d);
}


/// A device with its own folder, family and server, on loopback.
struct Device {
    dir: PathBuf,
    me: Identity,
    family: Arc<Family>,
    address: std::net::SocketAddr,
}

impl Device {
    async fn new(name: &str) -> Self {
        let dir = dir(name);
        let me = Identity::generate(name);
        let family = Arc::new(Family::load(dir.join("family.json")));
        let port = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap().local_addr().unwrap().port();
        tokio::spawn(receive::serve_in_family(
            me.clone(),
            dir.join("received"),
            Arc::new(|_| Ok(Admission::Acceptance { previous_name: None })),
            port,
            Arc::new(|_| {}),
            Default::default(),
            Metrics::in_dir(&dir),
            family.clone(),
        ));
        let address: std::net::SocketAddr = ([127, 0, 0, 1], port).into();
        for _ in 0..100 {
            if tokio::net::TcpStream::connect(address).await.is_ok() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        Self { dir, me, family, address }
    }

    fn admin(&self) -> PathBuf {
        self.dir.join("admin-key")
    }
}

fn export(list: &List) -> String {
    serde_json::to_string(&list.export()).unwrap()
}

async fn post_exchange(address: std::net::SocketAddr, from: &Identity, list: &List, to: &Identity) -> u16 {
    let body: EncryptedList =
        DeliveredList::sign(from, Purpose::Exchange, export(list), &to.public()).encrypt(&to.public()).unwrap();
    reqwest::Client::new()
        .post(format!("http://{address}/family/exchange"))
        .json(&body)
        .send()
        .await
        .unwrap()
        .status()
        .as_u16()
}

/// P1: a revoked admin device whose key the root has not removed yet does not
/// admit anyone through the exchange (through the invitation it never could).
#[tokio::test(flavor = "multi_thread")]
async fn a_revoked_admin_device_does_not_enroll_through_the_exchange() {
    let a = Device::new("p1-a").await;
    let founding = Founding::new(&a.me.public()).unwrap();
    let root = FamilyKey::from_bytes(founding.root().bytes());
    a.family.create(founding, &a.admin()).unwrap();
    let admin = a.family.my_key(&a.admin()).unwrap();
    let b = Identity::generate("b");
    let k = FamilyKey::generate();
    a.family.sign(&root, Action::Appoint { admin: k.public(), name: "k".into(), device: Some(b.public().fingerprint()) }).unwrap();
    a.family.sign(&admin, Action::Revoke { fingerprint: b.public().fingerprint(), name: "b".into() }).unwrap();

    let x = Identity::generate("x");
    let mut copy = a.family.list().unwrap();
    copy.sign(&k, Action::Enroll { fingerprint: x.public().fingerprint(), name: "x".into() }, 10).unwrap();
    assert_eq!(post_exchange(a.address, &x, &copy, &a.me).await, 403);
    assert_eq!(a.family.membership(&x.public()), Membership::Outsider, "the revoked device's key enrolled X");

    // A good key still admits through the exchange (the lost 202).
    let n = Identity::generate("n");
    let mut copy = a.family.list().unwrap();
    copy.sign(&admin, Action::Enroll { fingerprint: n.public().fingerprint(), name: "n".into() }, 11).unwrap();
    assert_eq!(post_exchange(a.address, &n, &copy, &a.me).await, 200);
    assert!(matches!(a.family.membership(&n.public()), Membership::Member { .. }));
}

/// P2: if A cannot save the enrollment, it does not answer as if it had.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn an_enrollment_not_saved_is_not_answered_with_the_list() {
    use std::os::unix::fs::PermissionsExt;
    let a = Device::new("p2-a").await;
    a.family.create(Founding::new(&a.me.public()).unwrap(), &a.admin()).unwrap();
    let key = a.family.my_key(&a.admin()).unwrap();
    let n = Identity::generate("n");
    let mut copy = a.family.list().unwrap();
    copy.sign(&key, Action::Enroll { fingerprint: n.public().fingerprint(), name: "n".into() }, 1).unwrap();
    std::fs::set_permissions(&a.dir, std::fs::Permissions::from_mode(0o555)).unwrap();
    let writable = std::fs::write(a.dir.join("probe"), b"").is_ok(); // root ignores permissions
    let status = post_exchange(a.address, &n, &copy, &a.me).await;
    std::fs::set_permissions(&a.dir, std::fs::Permissions::from_mode(0o755)).unwrap();
    if !writable {
        assert_eq!(status, 500, "answered with the list without saving");
        assert_eq!(a.family.membership(&n.public()), Membership::Outsider);
    }
}

/// A server that pretends to be `identity`: it serves its public identity and
/// answers the exchange with `status` and `body`.
async fn impostor(identity: PublicIdentity, status: u16, body: &'static str) -> std::net::SocketAddr {
    use axum::{Json, Router, body::Bytes, http::StatusCode, routing::{get, post}};
    let app = Router::new()
        .route("/identity", get(move || { let id = identity.clone(); async move { Json(id) } }))
        .route("/family/exchange", post(move |_: Bytes| async move { (StatusCode::from_u16(status).unwrap(), body) }));
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    address
}

/// P3: only a refusal signed by the member it claims to be counts towards
/// "no member recognizes this device". Impostors with the members' public
/// identities (mDNS and `/identity` are public) count nothing.
#[tokio::test(flavor = "multi_thread")]
async fn only_a_signed_refusal_marks_the_family_unknown() {
    let a = Device::new("p3-a").await;
    let n = Device::new("p3-n").await;
    let founding = Founding::new(&a.me.public()).unwrap();
    let root = FamilyKey::from_bytes(founding.root().bytes());
    a.family.create(founding, &a.admin()).unwrap();
    let key = a.family.my_key(&a.admin()).unwrap();
    let b = Identity::generate("b");
    a.family.sign(&key, Action::Enroll { fingerprint: b.public().fingerprint(), name: "b".into() }).unwrap();

    // N's copy enrolls N with a key the root then removes on A.
    let k = FamilyKey::generate();
    a.family.sign(&root, Action::Appoint { admin: k.public(), name: "k".into(), device: None }).unwrap();
    let mut copy = a.family.list().unwrap();
    copy.sign(&k, Action::Enroll { fingerprint: n.me.public().fingerprint(), name: "n".into() }, 5).unwrap();
    n.family.follow(copy).unwrap();
    a.family.sign(&root, Action::Remove { admin: k.public(), name: "k".into(), keep: vec![] }).unwrap();

    let forged = r#"{"code":"not_member","signature":"00000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000"}"#;
    let seen = |a_at, b_at| {
        vec![
            Discovered { name: "a".into(), address: a_at, fingerprint: Some(short_fingerprint(&a.me.public())) },
            Discovered { name: "b".into(), address: b_at, fingerprint: Some(short_fingerprint(&b.public())) },
        ]
    };
    let fake_a = impostor(a.me.public(), 403, forged).await;
    let fake_b = impostor(b.public(), 403, forged).await;
    exchange::exchange_with_seen(&n.me, &n.family, &n.admin(), seen(fake_a, fake_b)).await;
    assert!(!n.family.unknown(&n.me.public()), "unsigned or forged refusals marked the family unknown");

}

/// P3, the other side: a real member's signed refusal does count. A is N's
/// only other member, and N's enrollment no longer counts on A (its key was
/// removed): one verified refusal marks the family unknown.
#[tokio::test(flavor = "multi_thread")]
async fn a_real_members_signed_refusal_counts() {
    let a = Device::new("p3b-a").await;
    let n = Device::new("p3b-n").await;
    let founding = Founding::new(&a.me.public()).unwrap();
    let root = FamilyKey::from_bytes(founding.root().bytes());
    a.family.create(founding, &a.admin()).unwrap();
    let k = FamilyKey::generate();
    a.family.sign(&root, Action::Appoint { admin: k.public(), name: "k".into(), device: None }).unwrap();
    let mut copy = a.family.list().unwrap();
    copy.sign(&k, Action::Enroll { fingerprint: n.me.public().fingerprint(), name: "n".into() }, 5).unwrap();
    n.family.follow(copy).unwrap();
    a.family.sign(&root, Action::Remove { admin: k.public(), name: "k".into(), keep: vec![] }).unwrap();

    let seen = vec![Discovered { name: "a".into(), address: a.address, fingerprint: Some(short_fingerprint(&a.me.public())) }];
    exchange::exchange_with_seen(&n.me, &n.family, &n.admin(), seen).await;
    assert!(n.family.unknown(&n.me.public()), "a real member's signed refusal did not count");
}

/// P6: a revoked device is refused (403 `revoked`) before its list is read:
/// a list that does not even parse gets the same answer, without A spending
/// a verification on it.
#[tokio::test(flavor = "multi_thread")]
async fn a_revoked_device_is_refused_before_its_list_is_read() {
    let a = Device::new("p6-a").await;
    a.family.create(Founding::new(&a.me.public()).unwrap(), &a.admin()).unwrap();
    let key = a.family.my_key(&a.admin()).unwrap();
    let r = Identity::generate("r");
    a.family.sign(&key, Action::Enroll { fingerprint: r.public().fingerprint(), name: "r".into() }).unwrap();
    a.family.sign(&key, Action::Revoke { fingerprint: r.public().fingerprint(), name: "r".into() }).unwrap();
    let body: EncryptedList = DeliveredList::sign(&r, Purpose::Exchange, "not a list".into(), &a.me.public())
        .encrypt(&a.me.public())
        .unwrap();
    let reply = reqwest::Client::new()
        .post(format!("http://{}/family/exchange", a.address))
        .json(&body)
        .send()
        .await
        .unwrap();
    assert_eq!(reply.status(), 403);
    assert!(reply.text().await.unwrap().contains("revoked"), "a revoked device's unreadable list was not refused as revoked");
}
