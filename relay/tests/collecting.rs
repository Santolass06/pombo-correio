#![allow(clippy::disallowed_methods, reason = "the answers of this test's own local relay, which is not a device on the LAN")]

use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use pombo_correio_core::identity::Identity;
use pombo_correio_net::{
    Event, Metrics, PathSource, no_cancellation,
    outbox::Outbox,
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
    family: common::Family,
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
    relay_taking(dir, pombo_relay::Limits::default().largest_deposit).await
}

fn taking(largest_deposit: u64) -> pombo_relay::Limits {
    pombo_relay::Limits { keep_free: 0, hold: 2 * common::PATIENCE, largest_deposit, ..pombo_relay::Limits::default() }
}

async fn relay_taking(dir: &Path, largest_deposit: u64) -> Relay {
    let family = common::Family::admitted_at(&dir.join("relay"));
    let (address, serving) = pombo_relay::bind(dir.join("relay"), ([127, 0, 0, 1], 0).into(), taking(largest_deposit)).await.unwrap();
    let task = tokio::spawn(serving);
    let me = pombo_correio_net::send::relay_identity_at(address).await.unwrap();
    Relay { address, at: pombo_correio_net::relayed::RelayAt { address, fingerprint: me.fingerprint() }, task, family }
}

type Seen = Arc<Mutex<Vec<Event>>>;

fn start_receiver(dir: &Path, me: Identity, relay: pombo_correio_net::relayed::RelayAt) -> (Seen, tokio::task::JoinHandle<anyhow::Result<()>>) {
    let destination = receive::Destination::from(dir.join("receiver/received")).collecting_from(relay);
    start_receiver_that(dir, me, destination, || pombo_correio_net::trusted::Admission::Acceptance { previous_name: None })
}

fn start_receiver_that(
    dir: &Path,
    me: Identity,
    destination: receive::Destination,
    admits: fn() -> pombo_correio_net::trusted::Admission,
) -> (Seen, tokio::task::JoinHandle<anyhow::Result<()>>) {
    let seen: Seen = Arc::default();
    let record = seen.clone();
    let task = tokio::spawn(receive::serve(
        me,
        destination,
        Arc::new(move |_| Ok(admits())),
        0,
        Arc::new(move |e| record.lock().unwrap().push(e)),
        Default::default(),
        Metrics::in_dir(&dir.join("receiver")),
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
    let l = common::link(relay).await;
    let url = format!("{}{}?nonce={}", l.base, route_for(ROUTE_DEPOSIT, id), hex::encode(nonce));
    l.client.get(url).send().await.unwrap().json::<pombo_correio_net::relayed::Signed<Status>>().await.unwrap().body
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_that_comes_back_collects_its_file_whole_and_the_relay_forgets_it() {
    let dir = folder("back");
    let r = relay(&dir).await;
    let (sender, receiver) = (Identity::generate("sender"), Identity::generate("receiver"));
    r.family.admit_at(r.address, &[&sender, &receiver]).await;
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

    let pombo_correio_net::relay_link::Link { client: http, base, identity: relay_me } = common::link(r.address).await;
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

    let pass = common::pass(&http, &base, &receiver, &relay_me).await;
    let again: Deposited = http
        .post(format!("{base}{}?nonce={}", route_for(ROUTE_DEPOSITS, &fingerprint), hex::encode(pombo_correio_net::relayed::new_nonce())))
        .header(pombo_correio_net::relayed::PASS_HEADER, pass)
        .json(&pombo_correio_net::relayed::Deposit { withdraw: pombo_correio_net::relayed::Withdrawal::hash(&[4; 32]), ..waiting[0].deposit.clone() })
        .send()
        .await
        .unwrap()
        .json::<pombo_correio_net::relayed::Signed<Deposited>>()
        .await
        .unwrap()
        .body;
    let put = http
        .put(format!("{base}{}?from=0&nonce={}", route_for(ROUTE_DEPOSIT_CHUNKS, &again.id), hex::encode(pombo_correio_net::relayed::new_nonce())))
        .header(pombo_correio_net::relayed::WRITING_HEADER, hex::encode([4; 32]))
        .body(sealed.to_vec())
        .send()
        .await
        .and_then(reqwest::Response::error_for_status);
    let replay = settled(r.address, &again.id).await;
    assert!(
        put.is_ok() || replay.state == DepositState::Delivered,
        "the chunks were refused ({put:?}) and the deposit was not confirmed either"
    );
    assert_eq!(replay.state, DepositState::Delivered, "the same offer deposited again was not confirmed");
    let received: Vec<_> = std::fs::read_dir(dir.join("receiver/received")).unwrap().flatten().map(|e| e.file_name()).collect();
    assert_eq!(received.len(), 1, "the same offer arrived twice: {received:?}");
    let arrivals = seen.lock().unwrap().iter().filter(|e| matches!(e, Event::Received { .. })).count();
    assert_eq!(arrivals, 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_deposit_cut_anywhere_still_arrives_whole() {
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
    let mut cases = tokio::task::JoinSet::new();
    for (n, (toward, after)) in cuts.enumerate() {
        cases.spawn(deposit_cut(n, toward, after));
    }
    cases.join_all().await;
}

async fn deposit_cut(n: usize, toward: common::Toward, after: u64) {
    let data: Vec<u8> = (0..3_000_000u32).map(|i| u8::try_from(i % 251).unwrap()).collect();
    let dir = folder(&format!("cut-{n}"));
    let r = relay(&dir).await;
    let (sender, receiver) = (Identity::generate("sender"), Identity::generate("receiver"));
    r.family.admit_at(r.address, &[&sender, &receiver]).await;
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
        assert!(!said.contains("prove") && !said.contains("answer like") && !said.contains(pombo_correio_net::texts::RELAY_NOT_PROVEN), "a cut toward {toward:?} after {after} bytes read as a forgery: {said}");
    }
    if !matches!(first, Ok(Outcome::Kept)) {
        assert!(matches!(send().await, Ok(Outcome::Kept)), "cut toward {toward:?} after {after} bytes, then sent again: {first:?}");
    }
    let l = common::link(r.address).await;
    let waiting = common::waiting(&l.client, &l.base, &receiver, &l.identity).await;
    assert_eq!(waiting.len(), 1, "cut toward {toward:?} after {after} bytes ({first:?}) left {} deposits at the relay", waiting.len());

    eprintln!("case {n}: cut toward {toward:?} after {after} bytes, first try {first:?}");
    let (seen, _collecting) = start_receiver(&dir, receiver, r.at);
    let path = eventually("the file to arrive", || {
        seen.lock().unwrap().iter().find_map(|e| if let Event::Received { path, .. } = e { Some(path.clone()) } else { None })
    })
    .await;
    assert_eq!(std::fs::read(&path).unwrap(), data, "cut toward {toward:?} after {after} bytes");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_collection_cut_anywhere_resumes_and_arrives_whole() {
    let cuts = [
        (common::Toward::Device, 3_000),
        (common::Toward::Device, 60_000),
        (common::Toward::Device, 900_000),
        (common::Toward::Device, 2_600_000),
        (common::Toward::Relay, 2_000),
        (common::Toward::Relay, 9_000),
        (common::Toward::Relay, 30_000),
    ];
    let mut cases = tokio::task::JoinSet::new();
    for (n, (toward, after)) in cuts.into_iter().enumerate() {
        cases.spawn(collection_cut(n, toward, after));
    }
    cases.join_all().await;
}

async fn collection_cut(n: usize, toward: common::Toward, after: u64) {
    let data: Vec<u8> = (0..3_000_000u32).map(|i| u8::try_from(i % 239).unwrap()).collect();
    let dir = folder(&format!("collect-cut-{n}"));
    let r = relay(&dir).await;
    let (sender, receiver) = (Identity::generate("sender"), Identity::generate("receiver"));
    r.family.admit_at(r.address, &[&sender, &receiver]).await;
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
    let l = common::link(r.address).await;
    let id = common::waiting(&l.client, &l.base, &receiver, &l.identity).await[0].id.clone();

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

const SMALL_CHUNK: u64 = pombo_correio_core::chunk::SMALL_FILE_CHUNK as u64;
const TWO_SEALED_CHUNKS: u64 = 2 * (SMALL_CHUNK + pombo_correio_core::crypto::SEAL_OVERHEAD as u64);

async fn published(dir: &Path, r: &Relay, receiver: &Identity) {
    let (_, run) = start_receiver(dir, receiver.clone(), r.at);
    let fingerprint = hex::encode(receiver.public().fingerprint());
    eventually("the receiver to publish its key", || {
        std::fs::read_to_string(dir.join("relay/keys.json")).ok().filter(|k| k.contains(&fingerprint))
    })
    .await;
    run.abort();
    let _ = run.await;
}

fn sending(dir: &Path, sender: Identity, r: &Relay, to: [u8; 32]) -> (Seen, tokio::task::JoinHandle<anyhow::Result<Outcome>>) {
    let seen: Seen = Arc::default();
    let record = seen.clone();
    let (path, at) = (dir.join("film.mkv"), r.at);
    let task = tokio::spawn(async move {
        send::deposit(&sender, &PathSource(path), &at, &to, Arc::new(move |e| record.lock().unwrap().push(e)), no_cancellation(), &|_| Ok(())).await
    });
    (seen, task)
}

fn parts_kept(seen: &Seen) -> Vec<(u32, u32)> {
    seen.lock().unwrap().iter().filter_map(|e| if let Event::PartKept { part, parts, .. } = e { Some((*part, *parts)) } else { None }).collect()
}

fn arrived(seen: &Seen) -> Option<PathBuf> {
    seen.lock().unwrap().iter().find_map(|e| if let Event::Received { path, .. } = e { Some(path.clone()) } else { None })
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_larger_than_the_relay_takes_goes_in_parts_and_arrives_whole() {
    let dir = folder("parts");
    let r = relay_taking(&dir, TWO_SEALED_CHUNKS).await;
    let (sender, receiver) = (Identity::generate("sender"), Identity::generate("receiver"));
    r.family.admit_at(r.address, &[&sender, &receiver]).await;
    let data: Vec<u8> = (0..(4 * SMALL_CHUNK + 1000)).map(|i| u8::try_from(i % 239).unwrap()).collect();
    std::fs::write(dir.join("film.mkv"), &data).unwrap();
    published(&dir, &r, &receiver).await;

    let (sent, task) = sending(&dir, sender, &r, receiver.public().fingerprint());
    eventually("the first part to be kept", || parts_kept(&sent).first().copied()).await;
    let held: u64 = walk(&dir.join("relay")).iter().filter(|p| p.ends_with("sealed")).map(|p| std::fs::metadata(p).unwrap().len()).sum();
    assert!(held <= TWO_SEALED_CHUNKS, "the relay holds {held} bytes, more than its largest deposit");

    let (seen, _collecting) = start_receiver(&dir, receiver, r.at);
    let path = eventually("the file to arrive", || arrived(&seen)).await;
    assert_eq!(std::fs::read(&path).unwrap(), data);
    assert!(matches!(task.await.unwrap(), Ok(Outcome::Kept)));
    assert_eq!(parts_kept(&sent), [(1, 3), (2, 3)]);
    assert_eq!(sent.lock().unwrap().iter().filter(|e| matches!(e, Event::Offer { .. })).count(), 1, "one file was shown as several");
    let failures: Vec<String> = seen.lock().unwrap().iter().filter_map(|e| if let Event::Failed { error, .. } = e { Some(error.clone()) } else { None }).collect();
    assert!(failures.is_empty(), "the receiver showed failures between parts: {failures:?}");
    let received: Vec<_> = std::fs::read_dir(dir.join("receiver/received")).unwrap().flatten().map(|e| e.file_name()).collect();
    assert_eq!(received, ["film.mkv"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_receiver_that_lost_its_partial_file_between_parts_gets_the_file_from_the_start() {
    let dir = folder("parts-lost");
    let r = relay_taking(&dir, TWO_SEALED_CHUNKS).await;
    let (sender, receiver) = (Identity::generate("sender"), Identity::generate("receiver"));
    r.family.admit_at(r.address, &[&sender, &receiver]).await;
    let data: Vec<u8> = (0..(6 * SMALL_CHUNK)).map(|i| u8::try_from(i % 233).unwrap()).collect();
    std::fs::write(dir.join("film.mkv"), &data).unwrap();
    published(&dir, &r, &receiver).await;

    let (sent, task) = sending(&dir, sender, &r, receiver.public().fingerprint());
    eventually("the first part to be kept", || parts_kept(&sent).first().copied()).await;
    let l = common::link(r.address).await;
    let first = common::waiting(&l.client, &l.base, &receiver, &l.identity).await[0].id.clone();

    let (seen, _collecting) = start_receiver(&dir, receiver, r.at);
    assert_eq!(settled(r.address, &first).await.state, DepositState::Delivered);
    let partials: Vec<PathBuf> = walk(&dir.join("receiver/received")).into_iter().filter(|p| p.to_string_lossy().ends_with(".partial")).collect();
    assert_eq!(partials.len(), 1, "{partials:?}");
    std::fs::remove_file(&partials[0]).unwrap();

    let path = eventually("the file to arrive", || {
        assert!(!task.is_finished() || matches!(sent.lock().unwrap().last(), Some(Event::Kept { .. })), "the sender gave up: {:?}", sent.lock().unwrap());
        arrived(&seen)
    })
    .await;
    assert_eq!(std::fs::read(&path).unwrap(), data);
    assert!(matches!(task.await.unwrap(), Ok(Outcome::Kept)));
    let firsts = parts_kept(&sent).iter().filter(|(part, _)| *part == 1).count();
    assert_eq!(firsts, 2, "the sender did not start over: {:?}", parts_kept(&sent));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_relay_that_moves_between_parts_is_followed_and_the_file_arrives_whole() {
    let dir = folder("parts-moved");
    let old_machine = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
    let there = dir.clone();
    let r = old_machine.spawn(async move { relay_taking(&there, TWO_SEALED_CHUNKS).await }).await.unwrap();
    let (sender, receiver) = (Identity::generate("sender"), Identity::generate("receiver"));
    r.family.admit_at(r.address, &[&sender, &receiver]).await;
    let data: Vec<u8> = (0..(4 * SMALL_CHUNK)).map(|i| u8::try_from(i % 229).unwrap()).collect();
    std::fs::write(dir.join("film.mkv"), &data).unwrap();
    published(&dir, &r, &receiver).await;

    let (sent, task) = sending(&dir, sender, &r, receiver.public().fingerprint());
    eventually("the first part to be kept", || parts_kept(&sent).first().copied()).await;
    old_machine.shutdown_background();
    let (address, serving) = pombo_relay::bind(dir.join("relay"), ([127, 0, 0, 1], 0).into(), taking(TWO_SEALED_CHUNKS)).await.unwrap();
    let _serving = tokio::spawn(serving);
    assert_ne!(address, r.address);
    pombo_correio_net::relay_link::moved(r.at.fingerprint, address);

    let (seen, _collecting) = start_receiver(&dir, receiver, pombo_correio_net::relayed::RelayAt { address, ..r.at });
    let path = eventually("the file to arrive", || {
        assert!(!task.is_finished() || matches!(sent.lock().unwrap().last(), Some(Event::Kept { .. })), "the sender gave up: {:?}", sent.lock().unwrap());
        arrived(&seen)
    })
    .await;
    assert_eq!(std::fs::read(&path).unwrap(), data);
    assert!(matches!(task.await.unwrap(), Ok(Outcome::Kept)));
}

#[tokio::test(flavor = "multi_thread")]
async fn what_waits_at_the_relay_is_asked_about_and_a_no_reaches_the_sender_and_deletes_it() {
    use pombo_correio_net::asks::{Answer, Asks};
    let dir = folder("asked");
    let r = relay(&dir).await;
    let (sender, receiver) = away_member(&dir, &r).await;
    let to = receiver.public().fingerprint();
    let outbox = Arc::new(Outbox::load(dir.join("outbox.json")));
    for name in ["wanted", "unwanted"] {
        let source = PathSource(dir.join(name));
        std::fs::write(&source.0, name).unwrap();
        outbox.add(name, &source, to, "receiver");
        let listener = outbox.follow(name.into(), pombo_correio_net::silence());
        assert_eq!(send::deposit(&sender, &source, &r.at, &to, listener, no_cancellation(), &|_| Ok(())).await.unwrap(), Outcome::Kept);
    }

    let asks = Asks::unless(Arc::new(|_| false));
    let destination = receive::Destination::from(dir.join("receiver/received")).collecting_from(r.at).asking_first(asks.clone());
    let _receiving = tokio::spawn(receive::serve(
        receiver,
        destination,
        Arc::new(|_| Ok(pombo_correio_net::trusted::Admission::Acceptance { previous_name: None })),
        0,
        pombo_correio_net::silence(),
        Default::default(),
        Metrics::off(),
    ));
    let asked = eventually("both to be asked about", || Some(asks.pending()).filter(|a| a.len() == 2)).await;
    let received = dir.join("receiver/received");
    assert!(walk(&received).is_empty(), "something was written before the answer");
    for ask in &asked {
        assert_eq!(ask.from.fingerprint(), sender.public().fingerprint());
        assert!(asks.answer(&ask.id, if ask.file == "wanted" { Answer::Yes } else { Answer::No }));
    }
    let (told, now) = (Told::new(), pombo_correio_net::keys::now());
    let outbox = Outbox::load(dir.join("outbox.json"));
    common::until("the sender to learn both", || async {
        assert!(told.look(&outbox, now).await.is_empty(), "what was refused is sent again");
        outbox.all().is_empty().then_some(())
    })
    .await;
    let mut told = told.take();
    told.sort_by(|a, b| a.0.cmp(&b.0));
    let declined = pombo_correio_net::texts::for_sender(pombo_correio_net::protocol::Rejection::Declined);
    assert!(matches!(&told[..], [(no, Event::Failed { error, .. }), (yes, Event::Sent { .. })] if no == "unwanted" && yes == "wanted" && error == declined), "{told:?}");
    assert_eq!(walk(&received), [received.join("wanted")]);
    let left: Vec<PathBuf> = walk(&dir.join("relay")).into_iter().filter(|p| p.ends_with("sealed")).collect();
    assert!(left.is_empty(), "the relay kept what was refused: {left:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn only_the_collector_can_refuse_a_deposit() {
    let dir = folder("forged-refusal");
    let r = relay(&dir).await;
    let (sender, receiver) = away_member(&dir, &r).await;
    let source = PathSource(dir.join("a"));
    std::fs::write(&source.0, "a").unwrap();
    send::deposit(&sender, &source, &r.at, &receiver.public().fingerprint(), pombo_correio_net::silence(), no_cancellation(), &|_| Ok(())).await.unwrap();
    let l = common::link(r.address).await;
    let waits = common::waiting(&l.client, &l.base, &receiver, &l.identity).await.remove(0);
    let refuse = async |who: &Identity| {
        let url = format!("{}{}", l.base, route_for(pombo_correio_net::relayed::ROUTE_REFUSED, &waits.id));
        let mut no = pombo_correio_net::relayed::Refused::signed(who, &waits.deposit.offer);
        if who.public() != receiver.public() {
            no.identity = receiver.public();
        }
        l.client.post(url).json(&no).send().await.unwrap().status().as_u16()
    };
    assert_eq!(refuse(&sender).await, 403);
    assert_eq!(status(r.address, &waits.id).await.state, DepositState::Open);
    assert_eq!(refuse(&receiver).await, 204);
    assert_eq!(status(r.address, &waits.id).await.state, DepositState::Refused);
}

fn walk(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            found.extend(walk(&path));
        } else {
            found.push(path);
        }
    }
    found
}

#[tokio::test(flavor = "multi_thread")]
async fn an_admins_device_hands_its_family_to_the_relay_and_a_device_it_revokes_is_refused_there() {
    use pombo_correio_core::family::Action;
    use pombo_correio_net::family::{Family, Founding, load_admin_key};
    let dir = folder("handed");
    let (sender, receiver, tablet) = (Identity::generate("sender"), Identity::generate("receiver"), Identity::generate("tablet"));
    let admin_path = dir.join("receiver/admin-key");
    let family = Arc::new(Family::load(dir.join("receiver/family.json")));
    let founding = Founding::new(&receiver.public()).unwrap();
    let root = founding.root().public();
    family.create(founding, &admin_path).unwrap();
    let admin = load_admin_key(&admin_path, &root).unwrap();
    for (who, name) in [(&tablet, "tablet"), (&sender, "sender")] {
        family.sign(&admin, Action::Enroll { fingerprint: who.public().fingerprint(), name: name.into() }).unwrap();
    }
    pombo_relay::admit_family(&dir.join("relay"), root).unwrap();
    let r = relay(&dir).await;

    let destination = receive::Destination::from(dir.join("receiver/received")).collecting_from(r.at).handing_the_family_with(admin_path);
    let seen: Seen = Arc::default();
    let record = seen.clone();
    let _receiving = tokio::spawn(receive::serve_in_family(
        receiver.clone(),
        destination,
        Arc::new(|_| Ok(pombo_correio_net::trusted::Admission::Acceptance { previous_name: None })),
        0,
        Arc::new(move |e| record.lock().unwrap().push(e)),
        Default::default(),
        Metrics::off(),
        family.clone(),
    ));
    let l = common::link(r.address).await;
    let tablet_key = {
        let mut ring = pombo_correio_core::keyring::Keyring::empty();
        ring.refresh(pombo_correio_net::keys::now());
        pombo_correio_net::relayed::PublishedKey { identity: tablet.public(), key: ring.newest(&tablet).unwrap() }
    };
    let put_tablet_key = || async { l.client.put(format!("{}{}", l.base, pombo_correio_net::relayed::ROUTE_KEY)).json(&tablet_key).send().await.unwrap().status() };
    common::until("the admin's device to hand the family over", || async { put_tablet_key().await.is_success().then_some(()) }).await;
    let fingerprint = hex::encode(receiver.public().fingerprint());
    eventually("the receiver to publish its key", || std::fs::read_to_string(dir.join("relay/keys.json")).ok().filter(|k| k.contains(&fingerprint))).await;

    let path = dir.join("a.txt");
    std::fs::write(&path, b"for the family").unwrap();
    let sent = send::deposit(&sender, &PathSource(path.clone()), &r.at, &receiver.public().fingerprint(), pombo_correio_net::silence(), no_cancellation(), &|_| Ok(())).await;
    assert!(matches!(sent, Ok(Outcome::Kept)), "{sent:?}");

    family.sign(&admin, Action::Revoke { fingerprint: tablet.public().fingerprint(), name: "tablet".into() }).unwrap();
    common::until("the relay to learn of the revocation", || async { (put_tablet_key().await == 403).then_some(()) }).await;
    let refused = send::deposit(&sender, &PathSource(path), &r.at, &tablet.public().fingerprint(), pombo_correio_net::silence(), no_cancellation(), &|_| Ok(())).await;
    assert_eq!(format!("{:#}", refused.unwrap_err()), pombo_correio_net::texts::RELAY_DOES_NOT_KNOW_THE_FAMILY);
    let to = receiver.public().fingerprint();
    let path = PathSource(dir.join("a.txt"));
    let from_the_revoked = send::deposit(&tablet, &path, &r.at, &to, pombo_correio_net::silence(), no_cancellation(), &|_| Ok(())).await;
    assert_eq!(format!("{:#}", from_the_revoked.unwrap_err()), pombo_correio_net::texts::RELAY_DOES_NOT_KNOW_THIS_DEVICE);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_member_follows_the_relay_the_family_chooses_and_moves_with_it() {
    use pombo_correio_core::family::{Action, FamilyKey, List};
    use pombo_correio_net::{family::Family, relayed::RelayAt};
    let dir = folder("chosen");
    let (sender, receiver) = (Identity::generate("sender"), Identity::generate("receiver"));
    let (first, second) = (relay(&dir.join("first")).await, relay(&dir.join("second")).await);
    for r in [&first, &second] {
        r.family.admit_at(r.address, &[&sender, &receiver]).await;
    }
    let (root, admin) = (FamilyKey::generate(), FamilyKey::generate());
    let mut list = List::new(root.public_key());
    list.sign(&root, Action::Appoint { admin: admin.public(), name: "admin".into(), device: None }, 1).unwrap();
    let family = Arc::new(Family::none());
    let seen: Seen = Arc::default();
    let record = seen.clone();
    let _receiving = tokio::spawn(receive::serve_in_family(
        receiver.clone(),
        dir.join("receiver/received"),
        Arc::new(|_| Ok(pombo_correio_net::trusted::Admission::Acceptance { previous_name: None })),
        0,
        Arc::new(move |e| record.lock().unwrap().push(e)),
        Default::default(),
        Metrics::off(),
        family.clone(),
    ));
    family.follow(list).unwrap();
    let to = receiver.public().fingerprint();
    let place = |at: &RelayAt| Action::Relay { relay: Some(pombo_correio_core::family::RelayPlace { fingerprint: at.fingerprint, address: at.address.to_string(), domain: None }) };
    for (r, name) in [(&first, "one.txt"), (&second, "two.txt")] {
        family.sign(&admin, place(&r.at)).unwrap();
        let path = dir.join(name);
        std::fs::write(&path, name).unwrap();
        common::until("the member to reach the relay the family chose", || async {
            let sent = send::deposit(&sender, &PathSource(path.clone()), &r.at, &to, pombo_correio_net::silence(), no_cancellation(), &|_| Ok(())).await;
            matches!(sent, Ok(Outcome::Kept)).then_some(())
        })
        .await;
        eventually("the file to arrive", || {
            seen.lock().unwrap().iter().find(|e| matches!(e, Event::Received { path, .. } if path.ends_with(name))).map(|_| ())
        })
        .await;
    }
}

struct Told(Arc<Mutex<Vec<(String, Event)>>>);

impl Told {
    fn new() -> Self {
        Self(Arc::default())
    }
    fn take(&self) -> Vec<(String, Event)> {
        std::mem::take(&mut self.0.lock().unwrap())
    }
    async fn look(&self, outbox: &Outbox, now: u64) -> Vec<(String, pombo_correio_net::outbox::Outgoing)> {
        let told = self.0.clone();
        outbox.look(now, &move |key: &str, e: Event| told.lock().unwrap().push((key.into(), e))).await
    }
}

async fn away_member(dir: &Path, r: &Relay) -> (Identity, Identity) {
    let (sender, receiver) = (Identity::generate("sender"), Identity::generate("receiver"));
    r.family.admit_at(r.address, &[&sender, &receiver]).await;
    let (_, run) = start_receiver(dir, receiver.clone(), r.at);
    let fingerprint = hex::encode(receiver.public().fingerprint());
    eventually("the receiver to publish its key", || {
        std::fs::read_to_string(dir.join("relay/keys.json")).ok().filter(|k| k.contains(&fingerprint))
    })
    .await;
    run.abort();
    let _ = run.await;
    (sender, receiver)
}

#[tokio::test(flavor = "multi_thread")]
async fn the_sender_learns_after_a_restart_what_became_of_a_kept_file() {
    let dir = folder("aftermath");
    let r = relay(&dir).await;
    let (sender, receiver) = away_member(&dir, &r).await;
    let to = receiver.public().fingerprint();
    let now = pombo_correio_net::keys::now();
    let outbox = Arc::new(Outbox::load(dir.join("outbox.json")));
    for name in ["collected", "withdrawn"] {
        let source = PathSource(dir.join(name));
        std::fs::write(&source.0, name).unwrap();
        outbox.add(name, &source, to, "receiver");
        let listener = outbox.follow(name.into(), pombo_correio_net::silence());
        let outcome = send::deposit(&sender, &source, &r.at, &to, listener, no_cancellation(), &|_| Ok(())).await.unwrap();
        assert_eq!(outcome, Outcome::Kept);
    }

    let outbox = Outbox::load(dir.join("outbox.json"));
    let told = Told::new();
    assert!(told.look(&outbox, now).await.is_empty());
    assert!(told.take().is_empty(), "both still wait at the relay: there is nothing to tell");

    let withdrawn = outbox.all().into_iter().find(|(key, _)| key == "withdrawn").unwrap().1.left.unwrap();
    send::withdraw(&withdrawn).await.unwrap();
    let (seen, _run) = start_receiver(&dir, receiver.clone(), r.at);
    eventually("the file to arrive", || seen.lock().unwrap().iter().any(|e| matches!(e, Event::Received { .. })).then_some(())).await;
    common::until("the sender to learn both ends", || async {
        assert!(told.look(&outbox, now).await.is_empty(), "nothing is to be sent again");
        outbox.all().is_empty().then_some(())
    })
    .await;
    let mut told = told.take();
    told.sort_by(|a, b| a.0.cmp(&b.0));
    assert!(matches!(&told[..], [(a, Event::Sent { .. }), (b, Event::Failed { error, .. })]
        if a == "collected" && b == "withdrawn" && error == pombo_correio_net::texts::NOT_COLLECTED), "{told:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_send_cut_by_closing_the_app_is_sent_again_and_leaves_nothing_behind() {
    let dir = folder("closed");
    let r = relay(&dir).await;
    let (sender, receiver) = away_member(&dir, &r).await;
    let to = receiver.public().fingerprint();
    let now = pombo_correio_net::keys::now();
    let source = PathSource(dir.join("long.bin"));
    std::fs::write(&source.0, vec![5u8; 3 << 20]).unwrap();
    let (gate, open) = tokio::sync::watch::channel(true);
    let gate = Arc::new(gate);
    let through = pombo_correio_net::relayed::RelayAt { address: common::gated(r.address, open).await, ..r.at };

    let outbox = Arc::new(Outbox::load(dir.join("outbox.json")));
    outbox.add("k", &source, to, "receiver");
    let (close, closed) = (gate.clone(), Arc::new(tokio::sync::Notify::new()));
    let at_deposit = closed.clone();
    let listener = outbox.follow("k".into(), Arc::new(move |e| {
        if matches!(e, Event::Deposited { .. }) {
            close.send_replace(false);
            at_deposit.notify_one();
        }
    }));
    let sending = tokio::spawn(async move {
        send::deposit(&sender, &source, &through, &to, listener, no_cancellation(), &|_| Ok(())).await.map(|_| ())
    });
    closed.notified().await;
    sending.abort();
    let _ = sending.await;

    let outbox = Arc::new(Outbox::load(dir.join("outbox.json")));
    let first = outbox.all()[0].1.left.clone().expect("the deposit was not written down");
    let told = Told::new();
    let again = told.look(&outbox, now).await;
    assert_eq!(again.len(), 1);
    assert!(matches!(&told.take()[..], [(key, Event::Waiting { file, .. })] if key == "k" && file == "long.bin"));
    assert!(told.look(&outbox, now).await.is_empty(), "a send already going on was started twice");
    assert_eq!(status(r.address, &first.deposit).await.state, DepositState::Open, "the relay was out of reach");

    gate.send_replace(true);
    told.look(&outbox, now).await;
    assert_eq!(status(r.address, &first.deposit).await.state, DepositState::Gone, "the abandoned deposit stayed at the relay");
    let written = || std::fs::read_to_string(dir.join("outbox.json")).unwrap();
    assert!(!written().contains(&first.deposit), "a deposit already withdrawn is still to be withdrawn");

    outbox.follow("k".into(), pombo_correio_net::silence())(Event::Deposited { left: first.clone() });
    let outbox = Outbox::load(dir.join("outbox.json"));
    told.take();
    assert_eq!(told.look(&outbox, now).await.len(), 1, "what the relay never said it kept is sent again when it is gone");
    assert!(matches!(&told.take()[..], [(_, Event::Waiting { .. })]));
}

#[tokio::test(flavor = "multi_thread")]
async fn what_waits_at_the_relay_is_cancelled_there_too_even_if_the_relay_answers_only_later() {
    let dir = folder("cancel-kept");
    let r = relay(&dir).await;
    let (sender, receiver) = away_member(&dir, &r).await;
    let to = receiver.public().fingerprint();
    let now = pombo_correio_net::keys::now();
    let (gate, open) = tokio::sync::watch::channel(true);
    let through = pombo_correio_net::relayed::RelayAt { address: common::gated(r.address, open).await, ..r.at };
    let source = PathSource(dir.join("a"));
    std::fs::write(&source.0, b"a").unwrap();
    let outbox = Arc::new(Outbox::load(dir.join("outbox.json")));
    outbox.add("k", &source, to, "receiver");
    assert!(!outbox.give_up_at_rest("k"), "a send still going on is stopped by its own signal");
    let listener = outbox.follow("k".into(), pombo_correio_net::silence());
    send::deposit(&sender, &source, &through, &to, listener, no_cancellation(), &|_| Ok(())).await.unwrap();
    let left = outbox.all()[0].1.left.clone().unwrap();

    gate.send_replace(false);
    assert!(outbox.give_up_at_rest("k") && outbox.all().is_empty());
    outbox.withdraw_what_was_abandoned(now).await;
    assert_eq!(status(r.address, &left.deposit).await.state, DepositState::Open, "the relay was out of reach");

    gate.send_replace(true);
    let outbox = Outbox::load(dir.join("outbox.json"));
    let told = Told::new();
    assert!(told.look(&outbox, now).await.is_empty() && told.take().is_empty());
    assert_eq!(status(r.address, &left.deposit).await.state, DepositState::Gone, "what was cancelled still waits for the other device");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_relay_that_never_answers_again_is_given_up_after_a_week() {
    let dir = folder("never");
    let nobody = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
    let relay = pombo_correio_net::relayed::RelayAt { address: nobody, fingerprint: [1; 32] };
    let outbox = Arc::new(Outbox::load(dir.join("outbox.json")));
    outbox.add("k", &PathSource(dir.join("a")), [2; 32], "receiver");
    let tell = outbox.follow("k".into(), pombo_correio_net::silence());
    let left = pombo_correio_net::outbox::Left { relay, deposit: "d".into(), withdraw: [0; 32], last: true, at: 1000 };
    tell(Event::Deposited { left });
    tell(Event::Kept { id: String::new() });
    let told = Told::new();
    let day = 24 * 60 * 60;
    assert!(told.look(&outbox, 1000 + 7 * day).await.is_empty() && told.take().is_empty());
    assert!(told.look(&outbox, 1000 + 8 * day).await.is_empty());
    assert!(matches!(&told.take()[..], [(_, Event::Failed { error, .. })] if error == pombo_correio_net::texts::NEVER_KNOWN));
    assert!(outbox.all().is_empty());
}

fn measured(dir: &Path, kind: &str) -> usize {
    let quoted = format!("\"{kind}\"");
    std::fs::read_to_string(dir.join("receiver/metrics/events.jsonl")).unwrap_or_default().lines().filter(|line| line.contains(&quoted)).count()
}

async fn left_for(dir: &Path, r: &Relay, name: &str, content: &[u8], sender: &Identity, to: [u8; 32]) -> String {
    let path = dir.join(name);
    std::fs::write(&path, content).unwrap();
    let id: Arc<Mutex<Option<String>>> = Arc::default();
    let hears = id.clone();
    let listener = Arc::new(move |e| if let Event::Deposited { left } = e { *hears.lock().unwrap() = Some(left.deposit) });
    let sent = send::deposit(sender, &PathSource(path), &r.at, &to, listener, no_cancellation(), &|_| Ok(())).await;
    assert_eq!(sent.unwrap(), Outcome::Kept);
    let id = id.lock().unwrap().take();
    id.expect("the deposit was not said")
}

#[tokio::test(flavor = "multi_thread")]
async fn a_blocked_sender_is_told_no_and_a_revoked_one_leaves_the_deposit_where_it_is() {
    use pombo_correio_net::trusted::Admission;
    let dir = folder("blocked");
    let r = relay(&dir).await;
    let (sender, receiver) = away_member(&dir, &r).await;
    let id = left_for(&dir, &r, "a", b"a", &sender, receiver.public().fingerprint()).await;
    let destination = || receive::Destination::from(dir.join("receiver/received")).collecting_from(r.at);
    let (_, run) = start_receiver_that(&dir, receiver.clone(), destination(), || Admission::Revoked);
    eventually("the collection to fail", || (measured(&dir, "collection_failed") > 0).then_some(())).await;
    assert_eq!(status(r.address, &id).await.state, DepositState::Open);
    run.abort();
    let _ = run.await;
    let _receiving = start_receiver_that(&dir, receiver, destination(), || Admission::Blocked);
    assert_eq!(settled(r.address, &id).await.state, DepositState::Refused);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_already_here_is_confirmed_when_it_is_left_again() {
    let dir = folder("left-twice");
    let r = relay(&dir).await;
    let (sender, receiver) = away_member(&dir, &r).await;
    let to = receiver.public().fingerprint();
    let _receiving = start_receiver(&dir, receiver, r.at);
    for _ in 0..2 {
        let id = left_for(&dir, &r, "a", b"the same", &sender, to).await;
        assert_eq!(settled(r.address, &id).await.state, DepositState::Delivered);
    }
    assert_eq!(walk(&dir.join("receiver/received")).len(), 1);
    assert_eq!(measured(&dir, "collection_failed"), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_deposit_whose_confirmation_was_lost_is_confirmed_without_asking_again() {
    use pombo_correio_net::asks::Asks;
    let dir = folder("confirmed-again");
    let r = relay(&dir).await;
    let (sender, receiver) = away_member(&dir, &r).await;
    let to = receiver.public().fingerprint();
    left_for(&dir, &r, "a", b"once", &sender, to).await;
    let l = common::link(r.address).await;
    let waits = common::waiting(&l.client, &l.base, &receiver, &l.identity).await.remove(0);
    let (seen, run) = start_receiver(&dir, receiver.clone(), r.at);
    eventually("the file to arrive", || arrived(&seen)).await;
    assert_eq!(settled(r.address, &waits.id).await.state, DepositState::Delivered);
    run.abort();
    let _ = run.await;

    let nonce = pombo_correio_net::relayed::new_nonce();
    let url = format!("{}{}?nonce={}", l.base, route_for(ROUTE_DEPOSITS, &hex::encode(to)), hex::encode(nonce));
    let pass = common::pass(&l.client, &l.base, &sender, &l.identity).await;
    let again = l.client.post(url).header(pombo_correio_net::relayed::PASS_HEADER, pass).json(&waits.deposit).send().await.unwrap().json::<pombo_correio_net::relayed::Signed<Deposited>>().await.unwrap().body.id;
    assert_ne!(again, waits.id);
    let asks = Asks::unless(Arc::new(|_| false));
    let destination = receive::Destination::from(dir.join("receiver/received")).collecting_from(r.at).asking_first(asks);
    let (seen, _receiving) = start_receiver_that(&dir, receiver, destination, || pombo_correio_net::trusted::Admission::Acceptance { previous_name: None });
    let asked = |seen: &Seen| seen.lock().unwrap().iter().any(|e| matches!(e, Event::Asked(_)));
    let end = common::until("the second deposit to be confirmed or asked about", || async {
        let state = status(r.address, &again).await.state;
        (state != DepositState::Open || asked(&seen)).then_some(state)
    })
    .await;
    assert_eq!(end, DepositState::Delivered, "what already arrived was asked about again");
}

#[tokio::test(flavor = "multi_thread")]
async fn waiting_for_an_answer_is_not_a_failure() {
    use pombo_correio_net::asks::{Answer, Asks};
    let dir = folder("unanswered");
    let r = relay(&dir).await;
    let (sender, receiver) = away_member(&dir, &r).await;
    let id = left_for(&dir, &r, "a", b"a", &sender, receiver.public().fingerprint()).await;
    let asks = Asks::unless(Arc::new(|_| false));
    let destination = receive::Destination::from(dir.join("receiver/received")).collecting_from(r.at).asking_first(asks.clone());
    let _receiving = start_receiver_that(&dir, receiver, destination, || pombo_correio_net::trusted::Admission::Acceptance { previous_name: None });
    let ask = eventually("the question", || asks.pending().pop()).await;
    assert!(asks.answer(&ask.id, Answer::Yes));
    assert_eq!(settled(r.address, &id).await.state, DepositState::Delivered);
    assert_eq!(measured(&dir, "collection_failed"), 0, "a question with no answer yet counted as a failure");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_relay_that_answers_with_errors_is_asked_ever_less_often() {
    use axum::routing::{get, put};
    use pombo_correio_net::relayed;
    let dir = folder("erring");
    let (receiver, posing) = (Identity::generate("receiver"), Identity::generate("posing relay"));
    let me = posing.public();
    let fingerprint = me.fingerprint();
    let asked: Arc<Mutex<Vec<std::time::Instant>>> = Arc::default();
    let counts = asked.clone();
    let app = axum::Router::new()
        .route(relayed::ROUTE_IDENTITY, get(async move || axum::Json(me.clone())))
        .route(relayed::ROUTE_KEY, put(async || axum::http::StatusCode::NO_CONTENT))
        .route(relayed::ROUTE_WAITING, get(async move || {
            counts.lock().unwrap().push(std::time::Instant::now());
            axum::http::StatusCode::SERVICE_UNAVAILABLE
        }));
    let address = common::serve_tls(app, posing).await;
    let _receiving = start_receiver(&dir, receiver, relayed::RelayAt { address, fingerprint });
    let times = eventually("three questions", || Some(asked.lock().unwrap().clone()).filter(|t| t.len() >= 3)).await;
    assert!(times[2] - times[0] >= std::time::Duration::from_millis(2900), "a relay in trouble was asked again at once: {:?}", times[2] - times[0]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_receiver_that_stops_leaves_nothing_of_it_running() {
    let dir = folder("stopped");
    let heard: Arc<()> = Arc::default();
    let held = heard.clone();
    let (starts, mut started) = tokio::sync::mpsc::unbounded_channel();
    let run = tokio::spawn(receive::serve(
        Identity::generate("receiver"),
        dir.join("receiver/received"),
        Arc::new(|_| Ok(pombo_correio_net::trusted::Admission::Revoked)),
        0,
        Arc::new(move |e| {
            let _ = &held;
            if matches!(e, Event::Listening { .. }) {
                let _ = starts.send(());
            }
        }),
        Default::default(),
        Metrics::off(),
    ));
    started.recv().await.unwrap();
    run.abort();
    let _ = run.await;
    eventually("everything that told of it to stop", || (Arc::strong_count(&heard) == 1).then_some(())).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_receiver_that_stopped_collects_nothing_more() {
    let dir = folder("stopped-collecting");
    let r = relay(&dir).await;
    let (sender, receiver) = away_member(&dir, &r).await;
    let to = receiver.public().fingerprint();
    let (seen, run) = start_receiver(&dir, receiver, r.at);
    let first = left_for(&dir, &r, "first", b"first", &sender, to).await;
    assert_eq!(settled(r.address, &first).await.state, DepositState::Delivered);
    assert!(arrived(&seen).is_some());
    run.abort();
    let _ = run.await;
    let second = left_for(&dir, &r, "second", b"second", &sender, to).await;
    let taken = tokio::time::timeout(std::time::Duration::from_secs(1), settled(r.address, &second)).await;
    assert!(taken.is_err(), "a receiver that was stopped took the next file");
}
