#![allow(clippy::disallowed_methods, reason = "the answers of this test's own local relay, which is not a device on the LAN")]

use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use pombo_correio_core::identity::Identity;
use pombo_correio_net::{
    Event, Metrics, PathSource, no_cancellation,
    protocol::route_for,
    receive,
    relayed::{DepositState, Deposited, ROUTE_DEPOSIT, ROUTE_DEPOSIT_CHUNKS, ROUTE_DEPOSITS, Status, Waiting},
    send::{self, Outcome},
};

mod common;

struct Relay {
    address: std::net::SocketAddr,
    at: pombo_correio_net::relayed::RelayAt,
    task: tokio::task::JoinHandle<std::io::Result<()>>,
}

impl Drop for Relay {
    fn drop(&mut self) {
        self.task.abort();
    }
}

fn folder(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("collecting-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("receiver/received")).unwrap();
    dir
}

async fn relay(dir: &Path) -> Relay {
    let limits = pombo_relay::Limits { keep_free: 0, hold: std::time::Duration::from_secs(2), ..pombo_relay::Limits::default() };
    let (address, serving) = pombo_relay::bind(dir.join("relay"), ([127, 0, 0, 1], 0).into(), limits).await.unwrap();
    let task = tokio::spawn(serving);
    let me = pombo_correio_net::send::relay_identity_at(address).await.unwrap();
    Relay { address, at: pombo_correio_net::relayed::RelayAt { address, fingerprint: me.fingerprint() }, task }
}

type Seen = Arc<Mutex<Vec<Event>>>;

fn start_receiver(dir: &Path, me: Identity, relay: pombo_correio_net::relayed::RelayAt) -> (Seen, tokio::task::JoinHandle<anyhow::Result<()>>) {
    let seen: Seen = Arc::default();
    let record = seen.clone();
    let destination = receive::Destination::from(dir.join("receiver/received")).collecting_from(relay);
    let task = tokio::spawn(receive::serve(
        me,
        destination,
        Arc::new(|_| Ok(pombo_correio_net::trusted::Admission::Acceptance { previous_name: None })),
        0,
        Arc::new(move |e| record.lock().unwrap().push(e)),
        Default::default(),
        Metrics::off(),
    ));
    (seen, task)
}

async fn eventually<T>(what: &str, f: impl Fn() -> Option<T>) -> T {
    common::until(what, || std::future::ready(f())).await
}

async fn settled(relay: std::net::SocketAddr, id: &str) -> Status {
    common::until("the relay to settle the deposit", || async {
        let s = status(relay, id).await;
        (s.state != DepositState::Open).then_some(s)
    })
    .await
}

async fn status(relay: std::net::SocketAddr, id: &str) -> Status {
    let nonce = pombo_correio_net::relayed::new_nonce();
    let url = format!("http://{relay}{}?nonce={}", route_for(ROUTE_DEPOSIT, id), hex::encode(nonce));
    reqwest::get(url).await.unwrap().json::<pombo_correio_net::relayed::Signed<Status>>().await.unwrap().body
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_that_comes_back_collects_its_file_whole_and_the_relay_forgets_it() {
    let dir = folder("back");
    let r = relay(&dir).await;
    let (sender, receiver) = (Identity::generate("sender"), Identity::generate("receiver"));
    let receiver_public = receiver.public();

    let (_, first_run) = start_receiver(&dir, receiver.clone(), r.at);
    let fingerprint = hex::encode(receiver_public.fingerprint());
    let keys = eventually("the receiver to publish its key", || {
        std::fs::read_to_string(dir.join("relay/keys.json")).ok().filter(|k| k.contains(&fingerprint))
    })
    .await;
    let held: serde_json::Value = serde_json::from_str(&keys).unwrap();
    assert_eq!(held[&fingerprint]["identity"]["label"], "", "the relay was told the device's name");
    first_run.abort();
    let _ = first_run.await;

    let data: Vec<u8> = (0..900_000u32).map(|i| u8::try_from(i % 241).unwrap()).collect();
    std::fs::write(dir.join("report.pdf"), &data).unwrap();
    let outcome = send::deposit(&sender, &PathSource(dir.join("report.pdf")), &r.at, &receiver_public.fingerprint(), pombo_correio_net::silence(), no_cancellation(), &|_| Ok(()))
        .await
        .unwrap();
    assert_eq!(outcome, Outcome::Kept);

    let http = reqwest::Client::new();
    let base = format!("http://{}", r.address);
    let relay_me = pombo_correio_net::send::relay_identity_at(r.address).await.unwrap();
    let waiting: Vec<Waiting> = common::waiting(&http, &base, &receiver, &relay_me).await;
    let deposit_id = waiting[0].id.clone();
    let sealed = common::chunks(&http, &base, &receiver, &relay_me, &deposit_id, 0)
        .await
        .bytes()
        .await
        .unwrap();

    let (seen, _second_run) = start_receiver(&dir, receiver.clone(), r.at);
    let path = eventually("the file to arrive", || {
        seen.lock().unwrap().iter().find_map(|e| if let Event::Received { path, .. } = e { Some(path.clone()) } else { None })
    })
    .await;
    assert_eq!(std::fs::read(&path).unwrap(), data);
    assert_eq!(path.file_name().unwrap(), "report.pdf");
    let delivered = settled(r.address, &deposit_id).await;
    assert_eq!(delivered.state, DepositState::Delivered);

    let again: Deposited = http
        .post(format!("http://{}{}?nonce={}", r.address, route_for(ROUTE_DEPOSITS, &fingerprint), hex::encode(pombo_correio_net::relayed::new_nonce())))
        .json(&waiting[0].deposit)
        .send()
        .await
        .unwrap()
        .json::<pombo_correio_net::relayed::Signed<Deposited>>()
        .await
        .unwrap()
        .body;
    let put = http
        .put(format!("http://{}{}?from=0&nonce={}", r.address, route_for(ROUTE_DEPOSIT_CHUNKS, &again.id), hex::encode(pombo_correio_net::relayed::new_nonce())))
        .body(sealed.to_vec())
        .send()
        .await
        .unwrap();
    let replay = settled(r.address, &again.id).await;
    assert!(
        put.status().is_success() || replay.state == DepositState::Delivered,
        "the chunks were refused ({}) and the deposit was not confirmed either",
        put.status()
    );
    assert_eq!(replay.state, DepositState::Delivered, "the same offer deposited again was not confirmed");
    let received: Vec<_> = std::fs::read_dir(dir.join("receiver/received")).unwrap().flatten().map(|e| e.file_name()).collect();
    assert_eq!(received.len(), 1, "the same offer arrived twice: {received:?}");
    let arrivals = seen.lock().unwrap().iter().filter(|e| matches!(e, Event::Received { .. })).count();
    assert_eq!(arrivals, 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_deposit_cut_anywhere_still_arrives_whole() {
    let data: Vec<u8> = (0..3_000_000u32).map(|i| u8::try_from(i % 251).unwrap()).collect();
    let cuts = [
        (common::Toward::Relay, 60),
        (common::Toward::Relay, 3_000),
        (common::Toward::Relay, 9_000),
        (common::Toward::Relay, 40_000),
        (common::Toward::Relay, 700_000),
        (common::Toward::Relay, 2_000_000),
        (common::Toward::Device, 200),
        (common::Toward::Device, 4_000),
        (common::Toward::Device, 9_000),
        (common::Toward::Device, 14_000),
        (common::Toward::Device, 20_000),
    ]
    .into_iter()
    .chain((14_000..19_000).step_by(500).map(|b| (common::Toward::Device, b)));
    for (n, (toward, after)) in cuts.enumerate() {
        let dir = folder(&format!("cut-{n}"));
        let r = relay(&dir).await;
        let (sender, receiver) = (Identity::generate("sender"), Identity::generate("receiver"));
        let http = reqwest::Client::new();
        let (_, first_run) = start_receiver(&dir, receiver.clone(), r.at);
        let fingerprint = hex::encode(receiver.public().fingerprint());
        eventually("the receiver to publish its key", || {
            std::fs::read_to_string(dir.join("relay/keys.json")).ok().filter(|k| k.contains(&fingerprint))
        })
        .await;
        first_run.abort();
        let _ = first_run.await;
        std::fs::write(dir.join("report.pdf"), &data).unwrap();
        let through = common::cutting_once(r.address, toward, after).await;
        let cutting = pombo_correio_net::relayed::RelayAt { address: through, ..r.at };
        let to = receiver.public().fingerprint();
        let source = PathSource(dir.join("report.pdf"));
        let send = || send::deposit(&sender, &source, &cutting, &to, pombo_correio_net::silence(), no_cancellation(), &|_| Ok(()));
        let first = send().await;
        if let Err(e) = &first {
            let said = format!("{e:#}");
            assert!(!said.contains("prove") && !said.contains("answer like"), "a cut toward {toward:?} after {after} bytes read as a forgery: {said}");
        }
        if !matches!(first, Ok(Outcome::Kept)) {
            assert!(matches!(send().await, Ok(Outcome::Kept)), "cut toward {toward:?} after {after} bytes, then sent again: {first:?}");
        }
        let relay_me = pombo_correio_net::send::relay_identity_at(r.address).await.unwrap();
        let waiting = common::waiting(&http, &format!("http://{}", r.address), &receiver, &relay_me).await;
        assert_eq!(waiting.len(), 1, "cut toward {toward:?} after {after} bytes ({first:?}) left {} deposits at the relay", waiting.len());

        eprintln!("case {n}: cut toward {toward:?} after {after} bytes, first try {first:?}");
        let (seen, _collecting) = start_receiver(&dir, receiver, r.at);
        let path = eventually("the file to arrive", || {
            seen.lock().unwrap().iter().find_map(|e| if let Event::Received { path, .. } = e { Some(path.clone()) } else { None })
        })
        .await;
        assert_eq!(std::fs::read(&path).unwrap(), data, "cut toward {toward:?} after {after} bytes");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_collection_cut_anywhere_resumes_and_arrives_whole() {
    let data: Vec<u8> = (0..3_000_000u32).map(|i| u8::try_from(i % 239).unwrap()).collect();
    let cuts = [
        (common::Toward::Device, 3_000),
        (common::Toward::Device, 60_000),
        (common::Toward::Device, 900_000),
        (common::Toward::Device, 2_600_000),
        (common::Toward::Relay, 2_000),
        (common::Toward::Relay, 9_000),
        (common::Toward::Relay, 30_000),
    ];
    for (n, (toward, after)) in cuts.into_iter().enumerate() {
        let dir = folder(&format!("collect-cut-{n}"));
        let r = relay(&dir).await;
        let (sender, receiver) = (Identity::generate("sender"), Identity::generate("receiver"));
        let (_, first_run) = start_receiver(&dir, receiver.clone(), r.at);
        let fingerprint = hex::encode(receiver.public().fingerprint());
        eventually("the receiver to publish its key", || {
            std::fs::read_to_string(dir.join("relay/keys.json")).ok().filter(|k| k.contains(&fingerprint))
        })
        .await;
        first_run.abort();
        let _ = first_run.await;
        std::fs::write(dir.join("report.pdf"), &data).unwrap();
        let to = receiver.public().fingerprint();
        let outcome = send::deposit(&sender, &PathSource(dir.join("report.pdf")), &r.at, &to, pombo_correio_net::silence(), no_cancellation(), &|_| Ok(())).await;
        assert!(matches!(outcome, Ok(Outcome::Kept)), "{outcome:?}");
        let relay_me = pombo_correio_net::send::relay_identity_at(r.address).await.unwrap();
        let id = common::waiting(&reqwest::Client::new(), &format!("http://{}", r.address), &receiver, &relay_me).await[0].id.clone();

        let through = common::cutting_once(r.address, toward, after).await;
        let (seen, _collecting) = start_receiver(&dir, receiver, pombo_correio_net::relayed::RelayAt { address: through, ..r.at });
        let path = eventually("the file to arrive", || {
            seen.lock().unwrap().iter().find_map(|e| if let Event::Received { path, .. } = e { Some(path.clone()) } else { None })
        })
        .await;
        assert_eq!(std::fs::read(&path).unwrap(), data, "cut toward {toward:?} after {after} bytes");
        assert_eq!(settled(r.address, &id).await.state, DepositState::Delivered, "cut toward {toward:?} after {after} bytes");
        let received: Vec<_> = std::fs::read_dir(dir.join("receiver/received")).unwrap().flatten().map(|e| e.file_name()).collect();
        assert_eq!(received, ["report.pdf"], "cut toward {toward:?} after {after} bytes");
    }
}
