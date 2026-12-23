#![allow(clippy::disallowed_methods, reason = "tests read back the files they wrote themselves")]

mod common;
use std::sync::Arc;
use std::time::Duration;

use pombo_correio_core::identity::Identity;
use pombo_correio_net::{Cancel, Event, Metrics, receive};

fn accept_all() -> receive::Gatekeeper {
    Arc::new(|_| Ok(pombo_correio_net::trusted::Admission::Acceptance { previous_name: None }))
}

struct Temp(std::path::PathBuf);
impl Temp {
    fn new(n: &str) -> Self {
        let d = std::env::temp_dir().join(format!("pombo-cancel-{n}-{}", std::process::id()));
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

fn kind(e: &Event) -> &'static str {
    match e {
        Event::Listening { .. } => "listening",
        Event::Offer { .. } => "offer",
        Event::NotYetAccepted { .. } => "not_yet_accepted",
        Event::Destination { .. } => "destination",
        Event::Progress { .. } => "progress",
        Event::Received { .. } => "received",
        Event::Sent { .. } => "sent",
        Event::Kept { .. } => "kept",
        Event::PartKept { .. } => "part_kept",
        Event::Cancelled { .. } => "cancelled",
        Event::Failed { .. } => "failed",
        Event::Invitation(_) => "invitation",
        Event::Deposited { .. } => "deposited",
        Event::ThroughRelay => "through_relay",
        Event::Waiting { .. } => "waiting",
        Event::AwaitingAnswer { .. } => "awaiting_answer",
        Event::Asked(_) => "asked",
        Event::AskEnded { .. } => "ask_ended",
    }
}

#[derive(Default)]
struct Log(Arc<common::Events>);
impl Log {
    fn listener(self: &Arc<Self>) -> pombo_correio_net::Listener {
        self.0.listener()
    }
    fn saw(&self, k: &str) -> bool {
        self.0.any(|e| kind(e) == k)
    }
    async fn sees(&self, k: &str) {
        self.0.until_any(k, |e| kind(e) == k).await;
    }
    async fn port(&self) -> u16 {
        self.0.port().await
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn cancel_stops_and_keeps_what_already_arrived() {
    let dir = Temp::new("meio");
    let receiver = Identity::generate("receiver");
    let reg_r = Arc::new(Log::default());
    let reg_e = Arc::new(Log::default());

    let destination_dir = dir.0.join("received");
    let listener_r = reg_r.listener();
    tokio::spawn(async move {
        let _ = receive::serve(
            receiver,
            destination_dir,
            accept_all(),
            0,
            listener_r,
            Default::default(),
            pombo_correio_net::Metrics::off(),
        )
        .await;
    });
    let port = reg_r.port().await;

    let source_path = dir.0.join("large.bin");
    std::fs::write(&source_path, vec![7u8; 150_000_000]).unwrap();

    let sender = Identity::generate("sender");
    let cancel = Cancel::default();

    let trigger = cancel.clone();
    let received = dir.0.join("received");
    tokio::spawn(async move {
        common::eventually("the first chunk on disk", || {
            std::fs::read_dir(&received).is_ok_and(|d| {
                d.filter_map(Result::ok)
                    .any(|e| std::fs::metadata(e.path()).is_ok_and(|m| m.len() >= 1 << 20))
            })
        })
        .await;
        trigger.cancel();
    });

    let addr = format!("127.0.0.1:{port}").parse().unwrap();
    common::send_patiently(&sender, &source_path, addr, reg_e.listener(), cancel, &Metrics::off(), 0, &|_| Ok(()))
        .await
        .unwrap();

    assert!(reg_e.saw("cancelled"), "did not report a cancellation");
    assert!(!reg_e.saw("sent"), "reported the send complete despite the cancellation");
    assert!(!reg_e.saw("failed"), "reported a failure instead of a cancellation");

    reg_r.sees("cancelled").await;
    assert!(!reg_r.saw("received"), "the receiver reported the file complete despite the cancellation");

    assert!(
        !dir.0.join("received/large.bin").exists(),
        "the file appeared complete despite being cancelled"
    );
    let has_partial = std::fs::read_dir(dir.0.join("received"))
        .is_ok_and(|d| d.filter_map(Result::ok).any(|e| e.path().extension().is_some_and(|x| x == "partial")));
    assert!(has_partial, "did not keep what already went through: resuming stops working");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cancel_on_the_receiver_stops_the_sender() {
    let dir = Temp::new("receiver");
    let receiver = Identity::generate("receiver");
    let reg_e = Arc::new(Log::default());

    let cancellables: pombo_correio_net::Cancellables = Default::default();

    let dd = dir.0.join("received");
    let button = cancellables.clone();
    let reg_r = Arc::new(Log::default());
    let record = reg_r.listener();
    let listener: pombo_correio_net::Listener = Arc::new(move |e: Event| {
        if let Event::Offer { id, .. } = &e {
            button.cancel_reception(id);
        }
        record(e);
    });
    let canc_server = cancellables.clone();
    tokio::spawn(async move {
        let _ = receive::serve(
            receiver,
            dd,
            accept_all(),
            0,
            listener,
            canc_server,
            Metrics::off(),
        )
        .await;
    });
    let port = reg_r.port().await;

    let source_path = dir.0.join("large.bin");
    std::fs::write(&source_path, vec![3u8; 200_000_000]).unwrap();

    let addr = format!("127.0.0.1:{port}").parse().unwrap();
    let r = tokio::time::timeout(
        Duration::from_secs(10),
        common::send_patiently(&Identity::generate("e"), &source_path, addr, reg_e.listener(), Default::default(), &Metrics::off(), 0, &|_| Ok(())),
    )
    .await;
    assert!(r.is_ok(), "the send did not end: it got stuck despite the receiver's cancellation");

    assert!(!reg_e.saw("sent"), "reported the send complete despite the receiver's cancellation");
    assert!(
        reg_e.saw("cancelled") || reg_e.saw("failed"),
        "the sender never reached a terminal state"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn cancel_reaches_both_sides_through_the_channel() {
    let dir = Temp::new("canal");

    let b = Identity::generate("B");
    let canc_b: pombo_correio_net::Cancellables = Default::default();
    let dd_b = dir.0.join("b/received");
    let canc_b_srv = canc_b.clone();
    let button_b = canc_b.clone();
    let reg_b = Arc::new(Log::default());
    let record_b = reg_b.listener();
    let listener_b: pombo_correio_net::Listener = Arc::new(move |e: Event| {
        if let Event::Offer { id, .. } = &e {
            button_b.cancel_reception(id);
        }
        record_b(e);
    });
    tokio::spawn(async move {
        let _ = receive::serve(b, dd_b, accept_all(), 0, listener_b, canc_b_srv, Metrics::off()).await;
    });
    let port_b = reg_b.port().await;

    let a = Identity::generate("A");
    let canc_a: pombo_correio_net::Cancellables = Default::default();
    let dd_a = dir.0.join("a/received");
    let canc_a_srv = canc_a.clone();
    let server_a = Arc::new(Log::default());
    let listener_server_a = server_a.listener();
    tokio::spawn(async move {
        let _ = receive::serve(a, dd_a, accept_all(), 0, listener_server_a, canc_a_srv, Metrics::off()).await;
    });
    let port_a = server_a.port().await;

    let source_path = dir.0.join("large.bin");
    std::fs::write(&source_path, vec![9u8; 200_000_000]).unwrap();

    let reg_a = Arc::new(Log::default());
    let token_a = Cancel::default();
    let listener_a = canc_a.follow_send(token_a.clone(), reg_a.listener());

    let addr_b = format!("127.0.0.1:{port_b}").parse().unwrap();
    let a_id = Identity::generate("A-envio");
    let r = tokio::time::timeout(
        Duration::from_secs(15),
        common::send_patiently(&a_id, &source_path, addr_b, listener_a, token_a, &Metrics::off(), port_a, &|_| Ok(())),
    )
    .await;
    assert!(r.is_ok(), "the send got stuck");

    assert!(reg_a.saw("cancelled"), "the sender did not notice the other side's cancellation: {:?}", reg_a.0.kinds());
    assert!(!reg_a.saw("sent"), "the sender reported done despite being cancelled");
}

#[tokio::test(flavor = "multi_thread")]
async fn cancel_before_start_does_not_crash() {
    let dir = Temp::new("cedo");
    let receiver = Identity::generate("r");
    let reg = Arc::new(Log::default());

    let dd = dir.0.join("received");
    let server = Arc::new(Log::default());
    let listener = server.listener();
    tokio::spawn(async move {
        let _ = receive::serve(receiver, dd, accept_all(), 0, listener, Default::default(), Metrics::off()).await;
    });
    let port = server.port().await;

    let source_path = dir.0.join("f.bin");
    std::fs::write(&source_path, vec![7u8; 5_000_000]).unwrap();

    let addr = format!("127.0.0.1:{port}").parse().unwrap();
    let already = Cancel::default();
    already.cancel();
    common::send_patiently(&Identity::generate("e"), &source_path, addr, reg.listener(), already, &Metrics::off(), 0, &|_| Ok(()))
        .await
        .unwrap();

    assert!(reg.saw("cancelled"));
    assert!(!reg.saw("sent"));
    assert!(!reg.saw("offer"), "the offer went out after cancelling");
}
