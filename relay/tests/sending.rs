#![allow(clippy::disallowed_methods, reason = "the answers of this test's own local relay, which is not a device on the LAN")]

use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
};

use pombo_correio_core::{chunk::Manifest, identity::Identity, keyring::Keyring};
use pombo_correio_net::{
    Event, PathSource, no_cancellation,
    protocol::route_for,
    relayed::{DepositState, PublishedKey, ROUTE_DEPOSIT, ROUTE_KEY, Status, Waiting},
    send::{self, Outcome},
    texts,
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
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("sending-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

async fn relay(dir: PathBuf) -> Relay {
    let limits = pombo_relay::Limits { keep_free: 0, hold: std::time::Duration::from_secs(2), ..pombo_relay::Limits::default() };
    let family = common::Family::admitted_at(&dir.join("relay"));
    let (address, serving) = pombo_relay::bind(dir.join("relay"), ([127, 0, 0, 1], 0).into(), limits).await.unwrap();
    let task = tokio::spawn(serving);
    let me = pombo_correio_net::send::relay_identity_at(address).await.unwrap();
    Relay { address, at: pombo_correio_net::relayed::RelayAt { address, fingerprint: me.fingerprint() }, task, family }
}

async fn publish(r: &Relay, owner: &Identity, signer: &Identity, times: &[u64]) -> reqwest::StatusCode {
    let mut ring = Keyring::empty();
    for &at in times {
        ring.refresh(at);
    }
    let key = ring.newest(signer).unwrap();
    let l = common::link(r.address).await;
    l.client
        .put(format!("{}{ROUTE_KEY}", l.base))
        .json(&PublishedKey { identity: owner.public(), key })
        .send()
        .await
        .unwrap()
        .status()
}

fn recorder() -> (pombo_correio_net::Listener, Arc<Mutex<Vec<Event>>>) {
    let seen: Arc<Mutex<Vec<Event>>> = Arc::default();
    let kept = seen.clone();
    (Arc::new(move |e| kept.lock().unwrap().push(e)), seen)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_sent_to_a_device_that_is_away_is_kept_whole_at_the_relay() {
    let dir = folder("kept");
    let r = relay(dir.clone()).await;
    let (sender, receiver) = (Identity::generate("sender"), Identity::generate("receiver"));
    r.family.admit_at(r.address, &[&sender, &receiver]).await;
    assert_eq!(publish(&r, &receiver, &receiver, &[pombo_correio_net::keys::now()]).await, 204);
    let data: Vec<u8> = (0..700_000u32).map(|i| u8::try_from(i % 253).unwrap()).collect();
    let path = dir.join("photo.jpg");
    std::fs::write(&path, &data).unwrap();

    let (listener, seen) = recorder();
    let outcome = send::deposit(&sender, &PathSource(path), &r.at, &receiver.public().fingerprint(), listener, no_cancellation(), &|_| Ok(())).await.unwrap();
    assert_eq!(outcome, Outcome::Kept);
    let manifest = Manifest::from_bytes("photo.jpg", &data);
    let id = hex::encode(manifest.root);
    assert!(seen.lock().unwrap().iter().any(|e| matches!(e, Event::Kept { id: kept } if *kept == id)));

    let pombo_correio_net::relay_link::Link { client: http, base, identity: relay_me } = common::link(r.address).await;
    let waiting: Vec<Waiting> = common::waiting(&http, &base, &receiver, &relay_me).await;
    assert_eq!(waiting.len(), 1);
    let deposit = &waiting[0].deposit;
    let overhead = pombo_correio_core::crypto::SEAL_OVERHEAD as u64;
    assert_eq!(deposit.sealed_len, data.len() as u64 + u64::from(manifest.expected_chunks()) * overhead);
    let nonce = pombo_correio_net::relayed::new_nonce();
    let url = format!("{base}{}?nonce={}", route_for(ROUTE_DEPOSIT, &waiting[0].id), hex::encode(nonce));
    let status: Status = http.get(url).send().await.unwrap().json::<pombo_correio_net::relayed::Signed<Status>>().await.unwrap().body;
    assert_eq!((status.state, status.kept, status.total), (DepositState::Open, manifest.expected_chunks(), manifest.expected_chunks()));
    let bytes = common::chunks(&http, &base, &receiver, &relay_me, &waiting[0].id, 0)
        .await
        .bytes()
        .await
        .unwrap();
    assert_eq!(bytes.len() as u64, deposit.sealed_len);
    assert!(!bytes.windows(64).any(|w| data.windows(64).next() == Some(w)), "the relay holds the file in the clear");
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_is_deposited_without_a_fresh_key_signed_by_the_destination() {
    let dir = folder("refused");
    let r = relay(dir.clone()).await;
    let (sender, receiver, stranger) = (Identity::generate("sender"), Identity::generate("receiver"), Identity::generate("stranger"));
    r.family.admit_at(r.address, &[&sender, &receiver]).await;
    let path = dir.join("a.txt");
    std::fs::write(&path, b"hello").unwrap();
    let (source, to) = (PathSource(path.clone()), receiver.public().fingerprint());
    let send = || send::deposit(&sender, &source, &r.at, &to, pombo_correio_net::silence(), no_cancellation(), &|_| Ok(()));

    assert_eq!(format!("{:#}", send().await.unwrap_err()), texts::NOT_AT_THE_RELAY);

    assert_eq!(publish(&r, &receiver, &stranger, &[pombo_correio_net::keys::now()]).await, 403, "the relay took a key signed by another");
    let week_and_a_bit = pombo_correio_net::relayed::OLDEST_KEY_TO_SEAL_TO + 60;
    let (then, now) = (pombo_correio_net::keys::now() - week_and_a_bit, pombo_correio_net::keys::now());
    assert_eq!(publish(&r, &receiver, &receiver, &[then]).await, 204);
    assert_eq!(format!("{:#}", send().await.unwrap_err()), texts::AWAY_TOO_LONG);
    assert_eq!(publish(&r, &receiver, &receiver, &[then, now]).await, 204);
    assert_eq!(send().await.unwrap(), Outcome::Kept);
    let refused = send::deposit(&sender, &source, &r.at, &to, pombo_correio_net::silence(), no_cancellation(), &|_| anyhow::bail!("revoked"));
    assert_eq!(format!("{:#}", refused.await.unwrap_err()), "revoked");
    let l = common::link(r.address).await;
    let waiting = common::waiting(&l.client, &l.base, &receiver, &l.identity).await;
    assert_eq!(waiting.len(), 1, "a deposit went out to a device the gate refused");
}

async fn posing_relay(handed: PublishedKey) -> (pombo_correio_net::relayed::RelayAt, Arc<std::sync::atomic::AtomicUsize>) {
    let deposits = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counted = deposits.clone();
    let posing = Identity::generate("posing relay");
    let me = posing.public();
    let fingerprint = me.fingerprint();
    let app = axum::Router::new()
        .route(
            pombo_correio_net::relayed::ROUTE_IDENTITY,
            axum::routing::get(move || {
                let me = me.clone();
                async move { axum::Json(me) }
            }),
        )
        .route(
            pombo_correio_net::relayed::ROUTE_KEY_OF,
            axum::routing::get(move || {
                let handed = handed.clone();
                async move { axum::Json(handed) }
            }),
        )
        .route(
            pombo_correio_net::relayed::ROUTE_DEPOSITS,
            axum::routing::post(move || async move {
                counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                axum::http::StatusCode::IM_A_TEAPOT
            }),
        );
    let address = common::serve_tls(app, posing).await;
    (pombo_correio_net::relayed::RelayAt { address, fingerprint }, deposits)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_relay_that_hands_out_a_key_not_signed_by_the_destination_gets_nothing() {
    let dir = folder("posing");
    let (sender, receiver, stranger) = (Identity::generate("sender"), Identity::generate("receiver"), Identity::generate("stranger"));
    let mut ring = Keyring::empty();
    ring.refresh(pombo_correio_net::keys::now());
    let path = dir.join("a.txt");
    std::fs::write(&path, b"hello").unwrap();
    let signed_by_another = PublishedKey { identity: receiver.public(), key: ring.newest(&stranger).unwrap() };
    let another_device = PublishedKey { identity: stranger.public(), key: ring.newest(&stranger).unwrap() };
    for handed in [signed_by_another, another_device] {
        let (at, deposits) = posing_relay(handed).await;
        let error = send::deposit(&sender, &PathSource(path.clone()), &at, &receiver.public().fingerprint(), pombo_correio_net::silence(), no_cancellation(), &|_| Ok(()))
            .await
            .unwrap_err();
        assert_eq!(format!("{error:#}"), texts::KEY_NOT_PROVEN);
        assert_eq!(deposits.load(std::sync::atomic::Ordering::SeqCst), 0, "a deposit went out under a key the destination did not prove");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_pass_that_changed_since_it_was_asked_for_is_asked_for_again() {
    let receiver = Identity::generate("receiver");
    let (at, asked) = scripted_relay(&receiver, Script { stale_passes: 1, ..plain() }).await;
    let path = folder("stale-pass").join("a");
    std::fs::write(&path, b"a").unwrap();
    let sender = Identity::generate("sender");
    let outcome = send::deposit(&sender, &PathSource(path), &at, &receiver.public().fingerprint(), pombo_correio_net::silence(), no_cancellation(), &|_| Ok(())).await;
    assert_eq!((outcome.unwrap(), asked.deposits.load(std::sync::atomic::Ordering::SeqCst)), (Outcome::Kept, 2));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_relay_other_than_the_one_confirmed_gets_nothing() {
    let dir = folder("not-pinned");
    let r = relay(dir.clone()).await;
    let (sender, receiver) = (Identity::generate("sender"), Identity::generate("receiver"));
    r.family.admit_at(r.address, &[&sender, &receiver]).await;
    assert_eq!(publish(&r, &receiver, &receiver, &[pombo_correio_net::keys::now()]).await, 204);
    let path = dir.join("a.txt");
    std::fs::write(&path, b"hello").unwrap();
    let elsewhere = pombo_correio_net::relayed::RelayAt { address: r.address, fingerprint: Identity::generate("the confirmed relay").public().fingerprint() };
    let error = send::deposit(&sender, &PathSource(path), &elsewhere, &receiver.public().fingerprint(), pombo_correio_net::silence(), no_cancellation(), &|_| Ok(()))
        .await
        .unwrap_err();
    assert_eq!(format!("{error:#}"), texts::RELAY_NOT_PROVEN);
    let l = common::link(r.address).await;
    let waiting = common::waiting(&l.client, &l.base, &receiver, &l.identity).await;
    assert!(waiting.is_empty(), "a deposit went to a relay that was not the one confirmed");
}

async fn relay_signing_with(shown: &Identity, deposits_by: Identity, kept_by: Identity, receiver: &Identity) -> pombo_correio_net::relayed::RelayAt {
    use pombo_correio_net::relayed::{Asked, Deposited, Signed};
    let me = shown.public();
    let fingerprint = me.fingerprint();
    let mut ring = Keyring::empty();
    ring.refresh(pombo_correio_net::keys::now());
    let key = PublishedKey { identity: receiver.public(), key: ring.newest(receiver).unwrap() };
    let (deposits_by, kept_by) = (Arc::new(deposits_by), Arc::new(kept_by));
    let kept_too = kept_by.clone();
    let app = axum::Router::new()
        .route(pombo_correio_net::relayed::ROUTE_IDENTITY, axum::routing::get(move || { let me = me.clone(); async move { axum::Json(me) } }))
        .route(pombo_correio_net::relayed::ROUTE_KEY_OF, axum::routing::get(move || { let key = key.clone(); async move { axum::Json(key) } }))
        .route(pombo_correio_net::relayed::ROUTE_LIMITS, axum::routing::get(|| async { axum::Json(pombo_correio_net::relayed::RelayLimits { largest_deposit: 1 << 30 }) }))
        .route(
            pombo_correio_net::relayed::ROUTE_DEPOSITS,
            axum::routing::post(move |axum::extract::Query(asked): axum::extract::Query<Asked>| {
                let by = deposits_by.clone();
                async move { axum::Json(Signed::sign(&by, &asked.bytes().unwrap(), Deposited { id: "d".into() })) }
            }),
        )
        .route(
            pombo_correio_net::relayed::ROUTE_DEPOSIT,
            axum::routing::get(move |axum::extract::Query(asked): axum::extract::Query<Asked>| {
                let by = kept_by.clone();
                async move { axum::Json(Signed::sign(&by, &asked.bytes().unwrap(), Status { state: DepositState::Open, kept: 1, total: 1, has: 0 })) }
            }),
        )
        .route(
            pombo_correio_net::relayed::ROUTE_DEPOSIT_CHUNKS,
            axum::routing::put(move |axum::extract::Query(asked): axum::extract::Query<Asked>, _: axum::body::Bytes| {
                let by = kept_too.clone();
                async move { axum::Json(Signed::sign(&by, &asked.bytes().unwrap(), Status { state: DepositState::Open, kept: 1, total: 1, has: 0 })) }
            }),
        );
    let address = common::serve_tls(app, shown.clone()).await;
    pombo_correio_net::relayed::RelayAt { address, fingerprint }
}

#[tokio::test(flavor = "multi_thread")]
async fn kept_is_believed_only_signed_by_the_confirmed_relay() {
    let dir = folder("forged-answers");
    let path = dir.join("a.txt");
    std::fs::write(&path, b"hello").unwrap();
    let (sender, receiver, relay_key, other) = (Identity::generate("sender"), Identity::generate("receiver"), Identity::generate("relay"), Identity::generate("other"));
    let to = receiver.public().fingerprint();

    let forged_deposit = relay_signing_with(&relay_key, other.clone(), relay_key.clone(), &receiver).await;
    let (listener, seen) = recorder();
    let error = send::deposit(&sender, &PathSource(path.clone()), &forged_deposit, &to, listener, no_cancellation(), &|_| Ok(())).await.unwrap_err();
    assert_eq!(format!("{error:#}"), texts::RELAY_NOT_PROVEN);
    assert!(!seen.lock().unwrap().iter().any(|e| matches!(e, Event::Kept { .. })));

    let forged_kept = relay_signing_with(&relay_key, relay_key.clone(), other, &receiver).await;
    let (listener, seen) = recorder();
    let outcome = send::deposit(&sender, &PathSource(path), &forged_kept, &to, listener, no_cancellation(), &|_| Ok(())).await;
    assert!(!matches!(outcome, Ok(Outcome::Kept)), "a kept signed by another key was believed: {outcome:?}");
    assert!(!seen.lock().unwrap().iter().any(|e| matches!(e, Event::Kept { .. })));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_middleman_who_cannot_sign_the_certificate_with_the_relays_identity_gets_nothing() {
    let (relay_key, middleman) = (Identity::generate("relay"), Identity::generate("middleman"));
    let shown = relay_key.public();
    let deposits = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counted = deposits.clone();
    let app = axum::Router::new()
        .route(pombo_correio_net::relayed::ROUTE_IDENTITY, axum::routing::get(move || { let shown = shown.clone(); async move { axum::Json(shown) } }))
        .route(
            pombo_correio_net::relayed::ROUTE_DEPOSITS,
            axum::routing::post(move || async move {
                counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                axum::http::StatusCode::IM_A_TEAPOT
            }),
        );
    let address = common::serve_tls(app, middleman).await;
    let pinned = pombo_correio_net::relayed::RelayAt { address, fingerprint: relay_key.public().fingerprint() };
    let refused = pombo_correio_net::relay_link::link(&pinned).await.err().expect("a certificate the relay never signed was believed");
    assert_eq!(format!("{refused:#}"), texts::RELAY_NOT_PROVEN);

    let dir = folder("middleman");
    let path = dir.join("a.txt");
    std::fs::write(&path, b"hello").unwrap();
    let to = Identity::generate("receiver").public().fingerprint();
    let error = send::deposit(&Identity::generate("sender"), &PathSource(path), &pinned, &to, pombo_correio_net::silence(), no_cancellation(), &|_| Ok(()))
        .await
        .unwrap_err();
    assert_eq!(format!("{error:#}"), texts::RELAY_NOT_PROVEN);
    assert_eq!(deposits.load(std::sync::atomic::Ordering::SeqCst), 0, "something was left with the middleman");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_link_talks_only_to_the_certificate_it_proved() {
    let dir = folder("one-certificate");
    let r = relay(dir.clone()).await;
    let other = relay(dir.join("other")).await;
    let l = common::link(r.address).await;
    let ours = l.client.get(format!("{}{}", l.base, pombo_correio_net::relayed::ROUTE_IDENTITY)).send().await;
    assert!(ours.is_ok_and(|reply| reply.status().is_success()));
    let elsewhere = l.client.get(format!("https://{}{}", other.address, pombo_correio_net::relayed::ROUTE_IDENTITY)).send().await;
    assert!(elsewhere.is_err(), "the link accepted a certificate it never proved");
    let in_clear = l.client.get(format!("http://{}{}", r.address, pombo_correio_net::relayed::ROUTE_IDENTITY)).send().await;
    assert!(in_clear.is_err(), "the link spoke to the relay in clear");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_part_declined_before_or_while_it_is_sent_makes_the_sender_start_over() {
    use axum::{Json, extract::{Path, Query}, http::StatusCode, routing};
    use pombo_correio_net::relayed::{Asked, Deposit, Deposited, ROUTE_DEPOSIT_CHUNKS, ROUTE_DEPOSITS, ROUTE_KEY_OF, ROUTE_LIMITS, RelayLimits, Signed};
    const CHUNK: u64 = pombo_correio_core::chunk::SMALL_FILE_CHUNK as u64;
    let dir = folder("declined-early");
    let path = dir.join("film.mkv");
    std::fs::write(&path, vec![7u8; usize::try_from(4 * CHUNK).unwrap()]).unwrap();
    for declined_before_sending in [true, false] {
        let (relay_key, receiver) = (Identity::generate("relay"), Identity::generate("receiver"));
        let mut ring = Keyring::empty();
        ring.refresh(pombo_correio_net::keys::now());
        let key = PublishedKey { identity: receiver.public(), key: ring.newest(&receiver).unwrap() };
        let left: Arc<Mutex<Vec<(Deposit, bool)>>> = Arc::default();
        let (at_deposit, at_status, at_chunks) = (left.clone(), left.clone(), left.clone());
        let (by_deposit, by_status, me) = (relay_key.clone(), relay_key.clone(), relay_key.public());
        let app = axum::Router::new()
            .route(pombo_correio_net::relayed::ROUTE_IDENTITY, routing::get(move || { let me = me.clone(); async move { Json(me) } }))
            .route(ROUTE_KEY_OF, routing::get(move || { let key = key.clone(); async move { Json(key) } }))
            .route(ROUTE_LIMITS, routing::get(|| async { Json(RelayLimits { largest_deposit: 2 * (CHUNK + pombo_correio_core::crypto::SEAL_OVERHEAD as u64) }) }))
            .route(ROUTE_DEPOSITS, routing::post(move |Query(asked): Query<Asked>, Json(deposit): Json<Deposit>| {
                let mut left = at_deposit.lock().unwrap();
                left.push((deposit, false));
                let answer = Json(Signed::sign(&by_deposit, &asked.bytes().unwrap(), Deposited { id: (left.len() - 1).to_string() }));
                async move { answer }
            }))
            .route(ROUTE_DEPOSIT, routing::get(move |Path(id): Path<usize>, Query(asked): Query<Asked>| {
                let (deposit, tried) = at_status.lock().unwrap()[id].clone();
                let total = deposit.total().unwrap();
                let status = match (id, tried) {
                    (1, tried) if tried || declined_before_sending => Status { state: DepositState::Declined, kept: 0, total, has: 0 },
                    (_, true) => Status { state: DepositState::Delivered, kept: total, total, has: deposit.first + total },
                    (_, false) => Status { state: DepositState::Open, kept: 0, total, has: 0 },
                };
                let answer = Json(Signed::sign(&by_status, &asked.bytes().unwrap(), status));
                async move { answer }
            }))
            .route(ROUTE_DEPOSIT_CHUNKS, routing::put(move |Path(id): Path<usize>, body: axum::body::Bytes| {
                at_chunks.lock().unwrap()[id].1 = true;
                drop(body);
                async move { if id == 1 { pombo_correio_net::receive::rejection(pombo_correio_net::protocol::Rejection::Unknown) } else { (StatusCode::OK, Json(pombo_correio_net::protocol::RejectionBody { code: pombo_correio_net::protocol::Rejection::Unknown })) } }
            }).layer(axum::extract::DefaultBodyLimit::disable()));
        let fingerprint = relay_key.public().fingerprint();
        let address = common::serve_tls(app, relay_key).await;
        let at = pombo_correio_net::relayed::RelayAt { address, fingerprint };
        let outcome = send::deposit(&Identity::generate("sender"), &PathSource(path.clone()), &at, &receiver.public().fingerprint(), pombo_correio_net::silence(), no_cancellation(), &|_| Ok(())).await;
        assert!(matches!(outcome, Ok(Outcome::Kept)), "declined before sending: {declined_before_sending}, {outcome:?}");
        let firsts: Vec<u32> = left.lock().unwrap().iter().map(|(d, _)| d.first).collect();
        assert_eq!(firsts, [0, 2, 0, 2]);
    }
}

type Found = std::pin::Pin<Box<dyn Future<Output = send::Route> + Send>>;

fn found(address: Option<std::net::SocketAddr>, relay: Option<(pombo_correio_net::relayed::RelayAt, [u8; 32])>) -> Found {
    Box::pin(std::future::ready(send::Route { address, relay }))
}

#[tokio::test(flavor = "multi_thread")]
async fn a_send_waits_until_the_relay_answers_and_can_be_cancelled_meanwhile() {
    let dir = folder("waits");
    let path = dir.join("a.txt");
    std::fs::write(&path, b"patience").unwrap();
    let r = relay(dir.join("relay")).await;
    let (sender, receiver) = (Identity::generate("sender"), Identity::generate("receiver"));
    r.family.admit_at(r.address, &[&receiver, &sender]).await;
    assert!(publish(&r, &receiver, &receiver, &[pombo_correio_net::keys::now()]).await.is_success());
    let to = receiver.public().fingerprint();
    let nobody: std::net::SocketAddr = {
        let held = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        held.local_addr().unwrap()
    };
    let at = r.at;
    let gone = pombo_correio_net::relayed::RelayAt { address: nobody, ..at };
    let metrics = pombo_correio_net::Metrics::off();
    let source = PathSource(path);

    let tries = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let find = move || {
        let first = tries.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0;
        found(Some(nobody), Some((if first { gone } else { at }, to)))
    };
    let (listener, events) = recorder();
    let start = std::time::Instant::now();
    let outcome = send::send_when_reachable(&sender, &source, &find, listener, no_cancellation(), &metrics, 0, &|_| Ok(())).await;
    assert!(matches!(outcome, Ok(Outcome::Kept)), "{outcome:?}");
    assert!(start.elapsed() >= pombo_correio_net::receive::retry_a_deposit_after(1), "it tried again without waiting");
    let waited = events.lock().unwrap().iter().filter(|e| matches!(e, Event::Waiting { file, .. } if file == "a.txt")).count();
    assert_eq!(waited, 1);

    let never = move || found(None, Some((gone, to)));
    let cancel = pombo_correio_net::Cancel::default();
    let (seen, stop) = (Arc::new(Mutex::new(Vec::new())), cancel.clone());
    let record = seen.clone();
    let listener: pombo_correio_net::Listener = Arc::new(move |e| {
        if matches!(e, Event::Waiting { .. }) {
            stop.cancel();
        }
        record.lock().unwrap().push(e);
    });
    let outcome = send::send_when_reachable(&sender, &source, &never, listener, cancel, &metrics, 0, &|_| Ok(())).await;
    assert!(matches!(outcome, Ok(Outcome::Cancelled)), "{outcome:?}");
    assert!(matches!(seen.lock().unwrap().last(), Some(Event::Cancelled { .. })));

    let without_a_relay = || found(None, None);
    let outcome = send::send_when_reachable(&sender, &source, &without_a_relay, pombo_correio_net::silence(), no_cancellation(), &metrics, 0, &|_| Ok(())).await;
    let error = outcome.unwrap_err();
    assert!(error.is::<send::Unreachable>(), "with no relay there is nothing to wait for");
    assert_eq!(error.to_string(), texts::NO_CONNECTION);
}

#[tokio::test(flavor = "multi_thread")]
async fn another_device_at_the_address_of_the_one_meant_gets_nothing_and_the_file_goes_to_the_relay() {
    let dir = folder("another");
    let path = dir.join("a.txt");
    std::fs::write(&path, b"not for you").unwrap();
    let r = relay(dir.join("relay")).await;
    let (sender, receiver, other) = (Identity::generate("sender"), Identity::generate("receiver"), Identity::generate("other"));
    r.family.admit_at(r.address, &[&receiver, &sender]).await;
    assert!(publish(&r, &receiver, &receiver, &[pombo_correio_net::keys::now()]).await.is_success());
    let (listener, events) = recorder();
    tokio::spawn(pombo_correio_net::receive::serve(
        other,
        dir.join("other/received"),
        Arc::new(|_| Ok(pombo_correio_net::trusted::Admission::Acceptance { previous_name: None })),
        0,
        listener,
        Default::default(),
        pombo_correio_net::Metrics::off(),
    ));
    let port = common::until("the other device to listen", || {
        std::future::ready(events.lock().unwrap().iter().find_map(|e| if let Event::Listening { port, .. } = e { Some(*port) } else { None }))
    })
    .await;
    let at = r.at;
    let route = send::Route { address: Some(([127, 0, 0, 1], port).into()), relay: Some((at, receiver.public().fingerprint())) };
    let outcome = send::send_or_leave(&sender, &PathSource(path), route, pombo_correio_net::silence(), no_cancellation(), &pombo_correio_net::Metrics::off(), 0, &|_| Ok(())).await;
    assert!(matches!(outcome, Ok(Outcome::Kept)), "{outcome:?}");
    assert_eq!(std::fs::read_dir(dir.join("other/received")).unwrap().count(), 0, "a device that was not the one meant got the file");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_deposit_whose_network_drops_waits_for_it_and_goes_on_from_where_it_was() {
    let dir = folder("drops");
    let path = dir.join("film.mkv");
    std::fs::write(&path, vec![5u8; 3_000_000]).unwrap();
    let r = relay(dir.join("relay")).await;
    let (sender, receiver) = (Identity::generate("sender"), Identity::generate("receiver"));
    r.family.admit_at(r.address, &[&receiver, &sender]).await;
    assert!(publish(&r, &receiver, &receiver, &[pombo_correio_net::keys::now()]).await.is_success());
    let open = tokio::sync::watch::Sender::new(true);
    let through = common::gated(r.address, open.subscribe()).await;
    let at = pombo_correio_net::relayed::RelayAt { address: through, ..r.at };
    let waited = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let count = waited.clone();
    let listener: pombo_correio_net::Listener = Arc::new(move |e| match e {
        Event::Progress { .. } if count.load(std::sync::atomic::Ordering::SeqCst) == 0 => {
            open.send_replace(false);
        }
        Event::Waiting { .. } => {
            count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            open.send_replace(true);
        }
        _ => {}
    });
    let outcome = send::deposit(&sender, &PathSource(path), &at, &receiver.public().fingerprint(), listener, no_cancellation(), &|_| Ok(())).await;
    assert!(matches!(outcome, Ok(Outcome::Kept)), "{outcome:?}");
    assert_eq!(waited.load(std::sync::atomic::Ordering::SeqCst), 1, "the network never dropped, or it was said more than once");
}

enum Told {
    Says(Status),
    HangsUp,
}

struct Script {
    largest_deposit: u64,
    deposits_cut: usize,
    stale_passes: usize,
    status: fn(usize) -> Told,
    upload: Option<pombo_correio_net::protocol::Rejection>,
}

#[derive(Default)]
struct Asked {
    deposits: std::sync::atomic::AtomicUsize,
    statuses: std::sync::atomic::AtomicUsize,
    uploads: std::sync::atomic::AtomicUsize,
}

fn says(state: DepositState, kept: u32) -> Told {
    Told::Says(Status { state, kept, total: 1, has: 0 })
}

fn hangs_up() -> axum::response::Response {
    let cut = futures_util::stream::iter([Err::<bytes::Bytes, _>(std::io::Error::other("cut"))]);
    axum::response::Response::new(axum::body::Body::from_stream(cut))
}

async fn scripted_relay(receiver: &Identity, script: Script) -> (pombo_correio_net::relayed::RelayAt, Arc<Asked>) {
    use axum::{Json, extract::Query, response::IntoResponse, routing::{get, post, put}};
    use pombo_correio_net::relayed::{self, Asked as Nonce, Deposited, RelayLimits, Signed};
    use std::sync::atomic::Ordering::SeqCst;
    let me = Identity::generate("scripted relay");
    let (shown, by, script) = (me.public(), Arc::new(me.clone()), Arc::new(script));
    let fingerprint = shown.fingerprint();
    let mut ring = Keyring::empty();
    ring.refresh(pombo_correio_net::keys::now());
    let key = PublishedKey { identity: receiver.public(), key: ring.newest(receiver).unwrap() };
    let asked = Arc::new(Asked::default());
    let limits = RelayLimits { largest_deposit: script.largest_deposit };
    let app = axum::Router::new()
        .route(relayed::ROUTE_IDENTITY, get(async move || Json(shown.clone())))
        .route(relayed::ROUTE_KEY_OF, get(async move || Json(key.clone())))
        .route(relayed::ROUTE_LIMITS, get(async move || Json(limits)))
        .route(relayed::ROUTE_DEPOSITS, post({
            let (asked, by, script) = (asked.clone(), by.clone(), script.clone());
            async move |Query(nonce): Query<Nonce>| {
                let before = asked.deposits.fetch_add(1, SeqCst);
                if before < script.stale_passes {
                    let code = pombo_correio_net::protocol::Rejection::InvalidSignature;
                    return (axum::http::StatusCode::FORBIDDEN, Json(pombo_correio_net::protocol::RejectionBody { code })).into_response();
                }
                if before < script.deposits_cut {
                    return hangs_up();
                }
                Json(Signed::sign(&by, &nonce.bytes().unwrap(), Deposited { id: "d".into() })).into_response()
            }
        }))
        .route(ROUTE_DEPOSIT, get({
            let (asked, script) = (asked.clone(), script.clone());
            async move |Query(nonce): Query<Nonce>| match (script.status)(asked.statuses.fetch_add(1, SeqCst)) {
                Told::Says(status) => Json(Signed::sign(&by, &nonce.bytes().unwrap(), status)).into_response(),
                Told::HangsUp => std::panic::resume_unwind(Box::new("the relay hangs up")),
            }
        }))
        .route(relayed::ROUTE_DEPOSIT_CHUNKS, put({
            let asked = asked.clone();
            async move |_: axum::body::Bytes| {
                asked.uploads.fetch_add(1, SeqCst);
                match script.upload {
                    Some(code) => (axum::http::StatusCode::CONFLICT, Json(pombo_correio_net::protocol::RejectionBody { code })).into_response(),
                    None => axum::http::StatusCode::NO_CONTENT.into_response(),
                }
            }
        }).layer(axum::extract::DefaultBodyLimit::disable()));
    let address = common::serve_tls(app, me).await;
    (pombo_correio_net::relayed::RelayAt { address, fingerprint }, asked)
}

struct Went {
    outcome: anyhow::Result<Outcome>,
    seen: Vec<Event>,
    deposits: usize,
    uploads: usize,
}

impl Went {
    fn failure(&self) -> Option<&str> {
        self.seen.iter().find_map(|e| if let Event::Failed { error, .. } = e { Some(error.as_str()) } else { None })
    }
}

async fn deposit_with(name: &str, chunks: usize, script: Script) -> Went {
    use std::sync::atomic::Ordering::SeqCst;
    let path = folder(name).join("a.bin");
    std::fs::write(&path, vec![7; chunks * pombo_correio_core::chunk::SMALL_FILE_CHUNK]).unwrap();
    let (sender, receiver) = (Identity::generate("sender"), Identity::generate("receiver"));
    let (at, asked) = scripted_relay(&receiver, script).await;
    let (listener, seen) = recorder();
    let outcome = send::deposit(&sender, &PathSource(path), &at, &receiver.public().fingerprint(), listener, no_cancellation(), &|_| Ok(())).await;
    let seen = seen.lock().unwrap().clone();
    Went { outcome, seen, deposits: asked.deposits.load(SeqCst), uploads: asked.uploads.load(SeqCst) }
}

fn plain() -> Script {
    Script { largest_deposit: 1 << 30, deposits_cut: 0, stale_passes: 0, status: |_| says(DepositState::Open, 1), upload: None }
}

const TRIES: usize = send::RESUMES_AT_THE_RELAY as usize;

#[tokio::test(flavor = "multi_thread")]
async fn a_deposit_whose_answer_is_lost_is_asked_again_a_few_times_and_no_more() {
    let (taken, lost) = tokio::join!(
        deposit_with("lost-answers", 1, Script { deposits_cut: TRIES, ..plain() }),
        deposit_with("lost-for-good", 1, Script { deposits_cut: usize::MAX, ..plain() }),
    );
    assert_eq!((taken.outcome.unwrap(), taken.deposits), (Outcome::Kept, TRIES + 1));
    assert_eq!((format!("{:#}", lost.outcome.unwrap_err()).as_str(), lost.deposits), (texts::CONNECTION_ENDED, TRIES + 1));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_receiver_that_keeps_losing_the_file_ends_the_send_after_a_few_starts() {
    let went = deposit_with("started-over", 1, Script { status: |_| says(DepositState::Declined, 0), ..plain() }).await;
    assert_eq!((went.failure(), went.deposits), (Some(texts::STARTED_OVER_TOO_OFTEN), TRIES + 1));
    assert_eq!(went.outcome.unwrap(), Outcome::Failed);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_upload_that_moves_nothing_is_tried_a_few_times_and_one_that_moves_is_never_given_up() {
    use pombo_correio_net::protocol::Rejection;
    let (stuck, moving) = tokio::join!(
        deposit_with("stuck", 1, Script { status: |_| says(DepositState::Open, 0), ..plain() }),
        deposit_with("moving", 9, Script { status: |n| says(DepositState::Open, u32::try_from(n).unwrap()), upload: Some(Rejection::Dropped), ..plain() }),
    );
    assert_eq!((stuck.failure(), stuck.uploads), (Some(texts::CONNECTION_ENDED), TRIES + 1));
    assert_eq!(stuck.outcome.unwrap(), Outcome::Failed);
    assert_eq!((moving.outcome.unwrap(), moving.uploads), (Outcome::Kept, 9));
}

#[tokio::test(flavor = "multi_thread")]
async fn an_upload_the_relay_refuses_ends_there_with_its_reason() {
    use pombo_correio_net::protocol::Rejection;
    let went = deposit_with("upload-refused", 1, Script { status: |_| says(DepositState::Open, 0), upload: Some(Rejection::NoSpace), ..plain() }).await;
    assert_eq!((went.failure(), went.uploads), (Some(texts::for_sender(Rejection::NoSpace)), 1));
    assert_eq!(went.outcome.unwrap(), Outcome::Failed);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_relay_that_goes_away_halfway_is_said_once_and_waited_for() {
    let went = deposit_with("hangs-up", 1, Script { status: |n| if n < 3 { Told::HangsUp } else { says(DepositState::Open, 1) }, ..plain() }).await;
    assert_eq!(went.outcome.unwrap(), Outcome::Kept);
    assert_eq!(went.seen.iter().filter(|e| matches!(e, Event::Waiting { .. })).count(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_confirmed_before_it_was_whole_at_the_relay_is_not_a_failure() {
    use pombo_correio_net::protocol::Rejection;
    let status = |n| if n == 0 { says(DepositState::Open, 0) } else { says(DepositState::Delivered, 0) };
    let went = deposit_with("confirmed-early", 1, Script { status, upload: Some(Rejection::Unknown), ..plain() }).await;
    assert_eq!((went.failure(), went.uploads), (None, 1));
    assert_eq!(went.outcome.unwrap(), Outcome::Kept);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_part_refused_or_never_collected_ends_the_send_with_that_reason() {
    use pombo_correio_net::protocol::Rejection;
    let then = |status: fn(usize) -> Told| Script { largest_deposit: 1, status, ..plain() };
    let (refused, gone) = tokio::join!(
        deposit_with("part-refused", 2, then(|n| if n == 0 { says(DepositState::Open, 1) } else { says(DepositState::Refused, 1) })),
        deposit_with("part-gone", 2, then(|n| if n == 0 { says(DepositState::Open, 1) } else { says(DepositState::Gone, 1) })),
    );
    assert_eq!((refused.failure(), refused.deposits), (Some(texts::for_sender(Rejection::Declined)), 1));
    assert_eq!((gone.failure(), gone.deposits), (Some(texts::NOT_COLLECTED), 1));
    assert_eq!((refused.outcome.unwrap(), gone.outcome.unwrap()), (Outcome::Failed, Outcome::Failed));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_that_answers_wrongly_does_not_send_the_file_through_the_relay() {
    let (sender, receiver) = (Identity::generate("sender"), Identity::generate("receiver"));
    let path = folder("wrong-answer").join("a.txt");
    std::fs::write(&path, b"hello").unwrap();
    let (at, asked) = scripted_relay(&receiver, plain()).await;
    let device = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let address = device.local_addr().unwrap();
    let app = axum::Router::new().fallback(async || "not a Pombo-Correio");
    tokio::spawn(async move { axum::serve(device, app).await });
    let route = send::Route { address: Some(address), relay: Some((at, receiver.public().fingerprint())) };
    let outcome = send::send_or_leave(&sender, &PathSource(path), route, pombo_correio_net::silence(), no_cancellation(), &pombo_correio_net::Metrics::off(), 0, &|_| Ok(())).await;
    assert!(outcome.is_err(), "{outcome:?}");
    assert_eq!(asked.deposits.load(std::sync::atomic::Ordering::SeqCst), 0, "the relay got a file the device itself should have answered for");
}
