#![allow(clippy::disallowed_methods, reason = "tests read back the files they wrote themselves")]

use std::{path::Path, sync::Arc};

use pombo_correio_core::{
    family::{Action, RelayPlace},
    identity::Identity,
};
use pombo_correio_net::{
    Event, Metrics, PathSource, beacon,
    family::Family,
    no_cancellation, receive,
    relayed::RelayAt,
    send::{self, Outcome},
};
use pombo_relay::announce::{self, Announcement};

mod common;

fn folder(name: &str) -> std::path::PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("finding-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("receiver/received")).unwrap();
    dir
}

async fn relay_at(dir: &Path) -> (RelayAt, tokio::task::JoinHandle<std::io::Result<()>>) {
    let limits = pombo_relay::Limits { keep_free: 0, ..pombo_relay::Limits::default() };
    let (address, serving) = pombo_relay::bind(dir.join("relay"), ([127, 0, 0, 1], 0).into(), limits).await.unwrap();
    let serving = tokio::spawn(serving);
    let me = send::relay_identity_at(address).await.unwrap();
    (RelayAt { address, fingerprint: me.fingerprint() }, serving)
}

fn announced_at(address: std::net::SocketAddr, list: &[String]) -> Announcement {
    Announcement { port: address.port(), public: Some(address), list: Some(list.to_vec()) }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_member_finds_the_relay_at_its_new_address_and_so_does_what_it_sends() {
    use pombo_correio_core::family::{FamilyKey, List};
    let dir = folder("moved");
    let public_list = tokio::task::spawn_blocking(|| mainline::Testnet::builder(10).build().unwrap()).await.unwrap();
    let at_the_relay = common::Family::admitted_at(&dir.join("relay"));
    let old_machine = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
    let there = dir.clone();
    let (old, _) = old_machine.spawn(async move { relay_at(&there).await }).await.unwrap();
    let (sender, receiver) = (Identity::generate("sender"), Identity::generate("receiver"));
    at_the_relay.admit_at(old.address, &[&sender, &receiver]).await;

    let (root, admin) = (FamilyKey::generate(), FamilyKey::generate());
    let mut list = List::new(root.public_key());
    list.sign(&root, Action::Appoint { admin: admin.public(), name: "admin".into(), device: None }, 1).unwrap();
    let family = Arc::new(Family::load(dir.join("receiver/family.json")));
    family.follow(list).unwrap();
    let place = RelayPlace { fingerprint: old.fingerprint, address: old.address.to_string(), domain: None };
    family.sign(&admin, Action::Relay { relay: Some(place) }).unwrap();
    let (heard, mut hears) = tokio::sync::mpsc::unbounded_channel();
    let _receiving = tokio::spawn(receive::serve_in_family(
        receiver.clone(),
        receive::Destination::from(dir.join("receiver/received")).looking_for_the_relay_from(public_list.bootstrap.clone()),
        Arc::new(|_| Ok(pombo_correio_net::trusted::Admission::Acceptance { previous_name: None })),
        0,
        Arc::new(move |e| drop(heard.send(e))),
        Default::default(),
        Metrics::off(),
        family.clone(),
    ));
    let beacons = dir.join("receiver/relay-beacons.json");
    common::until("the member to be given the beacon", || std::future::ready(beacons.exists().then_some(()))).await;

    let (new, _serving) = relay_at(&dir).await;
    let keeper = announce::load_or_create(&dir.join("relay")).unwrap();
    let said = announced_at(new.address, &public_list.bootstrap).publish_once(&keeper, pombo_correio_net::keys::now()).await.unwrap();
    assert!(said.contains(&new.address));
    old_machine.shutdown_background();

    let new_address = new.address.to_string();
    common::until("the member to find the relay", || {
        std::future::ready(std::fs::read_to_string(&beacons).ok().filter(|held| held.contains(&new_address)))
    })
    .await;
    std::fs::write(dir.join("away.txt"), "from far").unwrap();
    let to = receiver.public().fingerprint();
    let sent = send::deposit(&sender, &PathSource(dir.join("away.txt")), &old, &to, pombo_correio_net::silence(), no_cancellation(), &|_| Ok(())).await;
    assert_eq!(sent.unwrap(), Outcome::Kept, "a send that knows only the old address did not reach the relay");
    let arrived = async {
        while let Some(e) = hears.recv().await {
            if let Event::Received { path, .. } = e {
                return path;
            }
        }
        panic!("the receiver stopped");
    };
    let path = tokio::time::timeout(common::PATIENCE, arrived).await.unwrap();
    assert_eq!(std::fs::read(path).unwrap(), b"from far");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_record_that_leads_to_another_relay_is_not_followed() {
    let dir = folder("impostor");
    let public_list = tokio::task::spawn_blocking(|| mainline::Testnet::builder(10).build().unwrap()).await.unwrap();
    std::fs::create_dir_all(dir.join("mine/relay")).unwrap();
    let (mine, _a) = relay_at(&dir.join("mine")).await;
    let (other, _b) = relay_at(&dir.join("other")).await;
    let keeper = announce::load_or_create(&dir.join("mine/relay")).unwrap();
    let bootstrap = Some(public_list.bootstrap.clone());
    let dht = beacon::enter(&bootstrap).await.unwrap();
    let now = pombo_correio_net::keys::now();

    beacon::publish(&dht, &keeper, &[other.address], now).await.unwrap();
    assert_eq!(beacon::find(&dht, &keeper.beacon(), &mine).await, None, "another relay was taken for the family's");
    beacon::publish(&dht, &keeper, &[other.address, mine.address], now + 1).await.unwrap();
    assert_eq!(beacon::find(&dht, &keeper.beacon(), &mine).await, Some(mine.address));
}

#[tokio::test(flavor = "multi_thread")]
async fn where_the_relay_was_found_is_remembered_after_a_restart() {
    use pombo_correio_net::relay_link;
    let dir = folder("remembered");
    let (at, _serving) = relay_at(&dir).await;
    let gone = tokio::net::TcpSocket::new_v4().unwrap();
    gone.bind(([127, 0, 0, 1], 0).into()).unwrap();
    let old = RelayAt { address: gone.local_addr().unwrap(), ..at };
    let beacons = beacon::Beacons::load(dir.join("relay-beacons.json"));
    beacons.keep(&old, announce::load_or_create(&dir.join("relay")).unwrap().beacon());
    beacons.found(&old, at.address);

    relay_link::moved(at.fingerprint, old.address);
    assert!(relay_link::link(&old).await.is_err());
    beacon::Beacons::load(dir.join("relay-beacons.json"));
    assert_eq!(relay_link::link(&old).await.unwrap().identity.fingerprint(), at.fingerprint);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_relay_with_a_domain_is_found_by_its_name_when_its_address_no_longer_answers() {
    use pombo_correio_core::family::{FamilyKey, List};
    use pombo_correio_net::relay_link;
    let dir = folder("domain");
    let (at, _serving) = relay_at(&dir).await;
    let name = format!("localhost:{}", at.address.port());
    let found = relay_link::who_is_at(&name).await.unwrap();
    assert_eq!((found.at.fingerprint, found.domain.as_deref()), (at.fingerprint, Some(name.as_str())));
    assert_eq!(relay_link::who_is_at(&at.address.to_string()).await.unwrap().domain, None);
    let refused = relay_link::who_is_at("at home").await.err().unwrap().to_string();
    assert!(refused.contains("is like"), "the person is not told what an address looks like: {refused}");

    let gone = tokio::net::TcpSocket::new_v4().unwrap();
    gone.bind(([127, 0, 0, 1], 0).into()).unwrap();
    let old = RelayAt { address: gone.local_addr().unwrap(), ..at };
    assert!(relay_link::link(&old).await.is_err(), "nothing tells where the relay is yet");

    let (root, admin) = (FamilyKey::generate(), FamilyKey::generate());
    let mut list = List::new(root.public_key());
    list.sign(&root, Action::Appoint { admin: admin.public(), name: "admin".into(), device: None }, 1).unwrap();
    let family = Family::none();
    family.follow(list).unwrap();
    let place = |domain: Option<String>| Action::Relay {
        relay: Some(RelayPlace { fingerprint: at.fingerprint, address: old.address.to_string(), domain }),
    };
    family.sign(&admin, place(Some(name.clone()))).unwrap();
    assert_eq!(family.relay().unwrap(), old);
    assert_eq!(relay_link::link(&old).await.unwrap().identity.fingerprint(), at.fingerprint);
    let me = Identity::generate("me").public();
    assert_eq!(family.panel(&dir.join("no-admin-key"), &me).unwrap().relay.unwrap().address, name, "the person sees the name");

    family.sign(&admin, place(None)).unwrap();
    family.relay().unwrap();
    assert!(relay_link::link(&old).await.is_err(), "the domain the admin took away still counts");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_relay_that_is_nowhere_is_looked_for_once_and_then_only_now_and_then() {
    let dir = folder("nowhere");
    let public_list = tokio::task::spawn_blocking(|| mainline::Testnet::builder(3).build().unwrap()).await.unwrap();
    let gone = tokio::net::TcpSocket::new_v4().unwrap();
    gone.bind(([127, 0, 0, 1], 0).into()).unwrap();
    let nowhere = RelayAt { address: gone.local_addr().unwrap(), fingerprint: Identity::generate("nowhere").public().fingerprint() };
    beacon::Beacons::load(dir.join("receiver/relay-beacons.json")).keep(&nowhere, pombo_correio_core::beacon::Keeper::generate().beacon());
    let family = Arc::new(Family::load(dir.join("receiver/family.json")));
    let destination = receive::Destination::from(dir.join("receiver/received")).collecting_from(nowhere).looking_for_the_relay_from(public_list.bootstrap.clone());
    let _receiving = tokio::spawn(receive::serve_in_family(
        Identity::generate("receiver"),
        destination,
        Arc::new(|_| Ok(pombo_correio_net::trusted::Admission::Revoked)),
        0,
        pombo_correio_net::silence(),
        Default::default(),
        Metrics::in_dir(&dir),
        family,
    ));
    let log = common::until("four failed links", || {
        let log = std::fs::read_to_string(dir.join("metrics/events.jsonl")).unwrap_or_default();
        std::future::ready((log.matches("\"relay_not_proven\"").count() >= 4).then_some(log))
    })
    .await;
    assert_eq!(log.matches("\"relay_looked_for\"").count(), 1, "the public list is searched on every failed link");
}
