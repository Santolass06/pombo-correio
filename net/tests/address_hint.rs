mod common;
use std::sync::Arc;
use std::time::{Duration, Instant};

use pombo_correio_core::identity::Identity;
use pombo_correio_net::{Metrics, discovery, receive};

fn accept_all() -> receive::Gatekeeper {
    Arc::new(|_| Ok(pombo_correio_net::trusted::Admission::Acceptance { previous_name: None }))
}

struct Temp(std::path::PathBuf);
impl Temp {
    fn new(n: &str) -> Self {
        let d = std::env::temp_dir().join(format!("pombo-hint-{n}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        Self(d)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

async fn receiver_up(dir: &Temp, name: &str) -> (std::net::SocketAddr, String) {
    let me = Identity::generate(name);
    let fingerprint = discovery::short_fingerprint(&me.public());

    let destination = dir.0.join(format!("received-{name}"));
    let events = common::Events::new();
    let listener = events.listener();
    tokio::spawn(async move {
        let _ = receive::serve(me, destination, accept_all(), 0, listener, Default::default(), Metrics::off()).await;
    });
    let port = events.port().await;

    (format!("127.0.0.1:{port}").parse().unwrap(), fingerprint)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn right_hint_skips_the_search() {
    let dir = Temp::new("right");
    let (address, fingerprint) = receiver_up(&dir, "receiver").await;

    let clock = Instant::now();
    let obtained = discovery::resolve_with_hint(
        Some(address),
        "a name that does not exist on the network",
        Some(&fingerprint),
        53318,
        None,
        std::sync::Arc::new(pombo_correio_net::family::Family::none()),
    )
    .await
    .expect("the hint was good and still did not resolve");
    let took = clock.elapsed();

    assert_eq!(obtained, address, "did not return the hint's address");
    assert!(
        took < Duration::from_secs(1),
        "took {took:?}: a sign it searched the network instead of using the hint"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn hint_to_the_wrong_device_is_rejected() {
    let dir = Temp::new("wrong");
    let (address, _) = receiver_up(&dir, "other").await;

    let expected = discovery::short_fingerprint(&Identity::generate("the-one-i-wanted").public());

    let result_of = discovery::resolve_with_hint(
        Some(address),
        "a name that does not exist on the network",
        Some(&expected),
        53318,
        None,
        std::sync::Arc::new(pombo_correio_net::family::Family::none()),
    )
    .await;

    assert!(
        result_of.is_err(),
        "accepted an address where another device is: {result_of:?}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn dead_hint_does_not_hang() {
    let reserved = tokio::net::TcpSocket::new_v4().unwrap();
    reserved.bind(([127, 0, 0, 1], 0).into()).unwrap();
    let dead: std::net::SocketAddr = reserved.local_addr().unwrap();

    let clock = Instant::now();
    let _ = discovery::resolve_with_hint(
        Some(dead),
        "a name that does not exist on the network",
        Some("0123456789abcdef"),
        53318,
        None,
        std::sync::Arc::new(pombo_correio_net::family::Family::none()),
    )
    .await;

    assert!(
        clock.elapsed() < Duration::from_secs(10),
        "was stuck {:?} on a dead hint",
        clock.elapsed()
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_address_counts_only_if_it_answers_with_the_wanted_identity() {
    let dir = Temp::new("candidates");
    let (other, _) = receiver_up(&dir, "other").await;
    let (wanted, fingerprint) = receiver_up(&dir, "wanted").await;
    let reserved = tokio::net::TcpSocket::new_v4().unwrap();
    reserved.bind(([127, 0, 0, 1], 0).into()).unwrap();
    let dead = reserved.local_addr().unwrap();

    let answers = tokio::task::spawn_blocking(move || {
        [dead, other, wanted].map(|a| discovery::answers_as(a, Some(&fingerprint)))
    });
    assert_eq!(answers.await.unwrap(), [false, false, true], "a dead address or another device's counted as the destination");
}
