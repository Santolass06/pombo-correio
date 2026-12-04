//! The address hint the list already carries, and when it cannot be trusted.
//!
//! What matters to prove:
//!
//! 1. A good hint **avoids the network search**. That is the reason all this
//!    exists: searching again cost the whole mDNS window (3 s) before each
//!    send, and on Android before the file picker even opened.
//! 2. A hint pointing to **another device is rejected**. Storing addresses
//!    brings the risk of an IP having changed owner since the list was made,
//!    and handing the file to the wrong party is far worse than taking
//!    longer.
//!
//! Proven on loopback: enough for what is at stake here, which is the decision
//! to use or drop the hint. The fallback path (the mDNS search when the hint
//! does not work) is not exercised here, because it depends on multicast on
//! the network; it only counts as validated between real machines.

use std::sync::Arc;
use std::time::{Duration, Instant};

use pombo_correio_core::identity::Identity;
use pombo_correio_net::{Metrics, discovery, receive};

/// Temporary directory that cleans itself up.
/// Transfer tests are not about acceptance: everyone is accepted.
fn accept_all() -> receive::Gatekeeper {
    Arc::new(|_| Ok(pombo_correio_net::trusted::Admission::Acceptance { previous_name: None }))
}

struct Temp(std::path::PathBuf);
impl Temp {
    fn new(n: &str) -> Self {
        let d = std::env::temp_dir().join(format!("pombo-dica-{n}-{}", std::process::id()));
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

/// Brings up a receiver on a free port and returns the address and the
/// fingerprint it presents.
async fn receiver_up(dir: &Temp, name: &str) -> (std::net::SocketAddr, String) {
    let me = Identity::generate(name);
    let fingerprint = discovery::short_fingerprint(&me.public());

    let tcp_listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let port = tcp_listener.local_addr().unwrap().port();
    drop(tcp_listener);

    let destination = dir.0.join(format!("recebidos-{name}"));
    tokio::spawn(async move {
        let _ = receive::serve(
            me,
            destination,
            accept_all(),
            port,
            Arc::new(|_| {}),
            Default::default(),
            Metrics::off(),
        )
        .await;
    });
    tokio::time::sleep(Duration::from_millis(300)).await;

    (format!("127.0.0.1:{port}").parse().unwrap(), fingerprint)
}

/// A correct hint is accepted, and quickly.
///
/// The time limit is the assertion that matters: the search window is 3
/// seconds, so anything close to that means it went searching the network
/// instead of using what was already known. This is the test that fails if
/// someone puts back the direct call to `resolver`.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn right_hint_skips_the_search() {
    let dir = Temp::new("certa");
    let (address, fingerprint) = receiver_up(&dir, "recetor").await;

    let clock = Instant::now();
    let obtained = discovery::resolve_with_hint(
        Some(address),
        "um nome que não existe na rede",
        Some(&fingerprint),
        53318,
        None,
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

/// A hint pointing to another device is not used.
///
/// The given name does not exist on the network, so the fallback search fails,
/// and that is exactly what we want to see: failing, instead of handing the
/// file to whoever was at that address.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn hint_to_the_wrong_device_is_rejected() {
    let dir = Temp::new("errada");
    let (address, _) = receiver_up(&dir, "outro").await;

    // The fingerprint of someone other than whoever is at that address.
    let expected = discovery::short_fingerprint(&Identity::generate("quem-eu-queria").public());

    let result_of = discovery::resolve_with_hint(
        Some(address),
        "um nome que não existe na rede",
        Some(&expected),
        53318,
        None,
    )
    .await;

    assert!(
        result_of.is_err(),
        "accepted an address where another device is: {result_of:?}"
    );
}

/// A hint pointing at nobody is abandoned quickly.
///
/// Without a connection timeout, a silent IP holds the send for the minutes
/// the system takes to give up, far worse than the search being avoided.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn dead_hint_does_not_hang() {
    // Free port: the connection is refused, or stays silent. Either way it must
    // not take longer than the short limit.
    let tcp_listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let dead: std::net::SocketAddr = tcp_listener.local_addr().unwrap();
    drop(tcp_listener);

    let clock = Instant::now();
    let _ = discovery::resolve_with_hint(
        Some(dead),
        "um nome que não existe na rede",
        Some("0123456789abcdef"),
        53318,
        None,
    )
    .await;

    // Generous: what we want to rule out are the minutes of the system timeout.
    assert!(
        clock.elapsed() < Duration::from_secs(10),
        "was stuck {:?} on a dead hint",
        clock.elapsed()
    );
}
