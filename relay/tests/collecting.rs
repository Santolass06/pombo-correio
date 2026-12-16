#![allow(clippy::disallowed_methods, reason = "the answers of this test's own local relay, which is not a device on the LAN")]

use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};

use pombo_correio_core::identity::Identity;
use pombo_correio_net::{
    Event, Metrics, PathSource, no_cancellation,
    protocol::route_for,
    receive,
    relayed::{DepositState, Deposited, ROUTE_DEPOSIT, ROUTE_DEPOSIT_CHUNKS, ROUTE_DEPOSITS, ROUTE_WAITING, Status, Waiting},
    send::{self, Outcome},
};

const PATIENCE: Duration = Duration::from_secs(120);

struct Relay {
    address: std::net::SocketAddr,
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
    let limits = pombo_relay::Limits { keep_free: 0, ..pombo_relay::Limits::default() };
    let (address, serving) = pombo_relay::bind(dir.join("relay"), ([127, 0, 0, 1], 0).into(), limits).await.unwrap();
    Relay { address, task: tokio::spawn(serving) }
}

type Seen = Arc<Mutex<Vec<Event>>>;

fn start_receiver(dir: &Path, me: Identity, relay: std::net::SocketAddr) -> (Seen, tokio::task::JoinHandle<anyhow::Result<()>>) {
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
    tokio::time::timeout(PATIENCE, async {
        loop {
            if let Some(found) = f() {
                return found;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("never: {what}"))
}

async fn status(relay: std::net::SocketAddr, id: &str) -> Status {
    reqwest::get(format!("http://{relay}{}", route_for(ROUTE_DEPOSIT, id))).await.unwrap().json().await.unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_that_comes_back_collects_its_file_whole_and_the_relay_forgets_it() {
    let dir = folder("back");
    let r = relay(&dir).await;
    let (sender, receiver) = (Identity::generate("sender"), Identity::generate("receiver"));
    let receiver_public = receiver.public();

    let (_, first_run) = start_receiver(&dir, receiver.clone(), r.address);
    let fingerprint = hex::encode(receiver_public.fingerprint());
    eventually("the receiver to publish its key", || {
        std::fs::read_to_string(dir.join("relay/keys.json")).ok().filter(|k| k.contains(&fingerprint))
    })
    .await;
    first_run.abort();
    let _ = first_run.await;

    let data: Vec<u8> = (0..900_000u32).map(|i| u8::try_from(i % 241).unwrap()).collect();
    std::fs::write(dir.join("report.pdf"), &data).unwrap();
    let outcome = send::deposit(&sender, &PathSource(dir.join("report.pdf")), r.address, &receiver_public, pombo_correio_net::silence(), no_cancellation())
        .await
        .unwrap();
    assert_eq!(outcome, Outcome::Kept);

    let http = reqwest::Client::new();
    let waiting: Vec<Waiting> =
        http.get(format!("http://{}{}", r.address, route_for(ROUTE_WAITING, &fingerprint))).send().await.unwrap().json().await.unwrap();
    let deposit_id = waiting[0].id.clone();
    let sealed = http
        .get(format!("http://{}{}?from=0", r.address, route_for(ROUTE_DEPOSIT_CHUNKS, &deposit_id)))
        .send()
        .await
        .unwrap()
        .bytes()
        .await
        .unwrap();

    let (seen, _second_run) = start_receiver(&dir, receiver.clone(), r.address);
    let path = eventually("the file to arrive", || {
        seen.lock().unwrap().iter().find_map(|e| if let Event::Received { path, .. } = e { Some(path.clone()) } else { None })
    })
    .await;
    assert_eq!(std::fs::read(&path).unwrap(), data);
    assert_eq!(path.file_name().unwrap(), "report.pdf");
    let delivered = tokio::time::timeout(PATIENCE, async {
        loop {
            let s = status(r.address, &deposit_id).await;
            if s.state != DepositState::Open {
                return s;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(delivered.state, DepositState::Delivered);

    let again: Deposited = http
        .post(format!("http://{}{}", r.address, route_for(ROUTE_DEPOSITS, &fingerprint)))
        .json(&waiting[0].deposit)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let put = http
        .put(format!("http://{}{}?from=0", r.address, route_for(ROUTE_DEPOSIT_CHUNKS, &again.id)))
        .body(sealed.to_vec())
        .send()
        .await
        .unwrap();
    assert!(put.status().is_success());
    let replay = tokio::time::timeout(PATIENCE, async {
        loop {
            let s = status(r.address, &again.id).await;
            if s.state != DepositState::Open {
                return s;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(replay.state, DepositState::Delivered, "the same offer deposited again was not confirmed");
    let received: Vec<_> = std::fs::read_dir(dir.join("receiver/received")).unwrap().flatten().map(|e| e.file_name()).collect();
    assert_eq!(received.len(), 1, "the same offer arrived twice: {received:?}");
    let arrivals = seen.lock().unwrap().iter().filter(|e| matches!(e, Event::Received { .. })).count();
    assert_eq!(arrivals, 1);
}
