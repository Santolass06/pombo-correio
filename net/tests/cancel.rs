//! Cancelling a send midway, and what is left afterwards.
//!
//! What matters to prove: cancelling really stops, is reported as a
//! cancellation and not as a failure, and what already went through stays on
//! disk; resuming must keep working.
#![allow(clippy::disallowed_methods)]

use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering::Relaxed},
};
use std::time::Duration;

use pombo_correio_core::identity::Identity;
use pombo_correio_net::{Event, Metrics, receive, send};

/// Temporary directory that cleans itself up.
/// Transfer tests are not about acceptance: everyone is accepted.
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

/// Collects the events by kind, so the test can query them.
#[derive(Default)]
struct Log {
    kinds: Mutex<Vec<String>>,
}
impl Log {
    fn listener(self: &Arc<Self>) -> pombo_correio_net::Listener {
        let me = self.clone();
        Arc::new(move |e: Event| {
            if let Event::Failed { error, .. } = &e {
                me.kinds.lock().unwrap().push(format!("falhou: {error}"));
            }
            let name = match e {
                Event::Listening { .. } => "a_escutar",
                Event::Offer { .. } => "oferta",
                Event::NotYetAccepted { .. } => "por_aceitar",
                Event::Destination { .. } => "destino",
                Event::Progress { .. } => "progresso",
                Event::Received { .. } => "recebido",
                Event::Sent { .. } => "enviado",
                Event::Cancelled { .. } => "cancelado",
                Event::Failed { .. } => "falhou",
                Event::Invitation(_) => "convite",
            };
            me.kinds.lock().unwrap().push(name.into());
        })
    }
    fn saw(&self, kind: &str) -> bool {
        self.kinds.lock().unwrap().iter().any(|t| t == kind)
    }
}

// Several threads, and more than the minimum: sender and receiver share one
// runtime here (in real life they are separate machines, with their own
// cores), and the transfer saturates it with cryptography. Without slack,
// the watcher and the /cancel handler were starved and the notice arrived
// late, contention that only exists in the test.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn cancel_stops_and_keeps_what_already_arrived() {
    let dir = Temp::new("meio");
    let receiver = Identity::generate("recetor");
    let reg_r = Arc::new(Log::default());
    let reg_e = Arc::new(Log::default());

    // Server on a port chosen by the system.
    let tcp_listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let port = tcp_listener.local_addr().unwrap().port();
    drop(tcp_listener);

    let destination_dir = dir.0.join("received");
    let listener_r = reg_r.listener();
    tokio::spawn(async move {
        let _ = receive::serve(
            receiver,
            destination_dir,
            accept_all(),
            port,
            listener_r,
            Default::default(),
            pombo_correio_net::Metrics::off(),
        )
        .await;
    });
    tokio::time::sleep(Duration::from_millis(300)).await;

    // Large enough to last well beyond the reaction to the first chunk;
    // otherwise, on loopback, it would finish first.
    let source_path = dir.0.join("grande.bin");
    std::fs::write(&source_path, vec![7u8; 150_000_000]).unwrap();

    let sender = Identity::generate("emissor");
    let cancel = Arc::new(AtomicBool::new(false));

    // Fires the cancellation as soon as the first chunk is on disk on the other
    // side. A fixed delay was not enough: with the machine busy it fired before
    // there was a send, and then there is no partial file to keep.
    let trigger = cancel.clone();
    let received = dir.0.join("received");
    tokio::spawn(async move {
        loop {
            let already_passed = std::fs::read_dir(&received).is_ok_and(|d| {
                // Ask the file itself: on Windows, the size the folder listing reports lags
                // while the file is open.
                d.filter_map(Result::ok)
                    .any(|e| std::fs::metadata(e.path()).is_ok_and(|m| m.len() >= 1 << 20))
            });
            if already_passed {
                break;
            }
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        trigger.store(true, Relaxed);
    });

    let addr = format!("127.0.0.1:{port}").parse().unwrap();
    send::send(&sender, &source_path, addr, reg_e.listener(), cancel, &Metrics::off(), 0, &|_| Ok(()))
        .await
        .unwrap();

    // It was reported as a cancellation, not as a failure or a success.
    assert!(reg_e.saw("cancelado"), "did not report a cancellation");
    assert!(!reg_e.saw("enviado"), "reported the send complete despite the cancellation");
    assert!(!reg_e.saw("falhou"), "reported a failure instead of a cancellation");

    // The final file does not exist (it was interrupted) but the partial file
    // stayed, which is what makes resuming possible.
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(
        !dir.0.join("received/grande.bin").exists(),
        "the file appeared complete despite being cancelled"
    );
    let has_partial = std::fs::read_dir(dir.0.join("received"))
        .map(|d| d.filter_map(Result::ok).any(|e| e.path().extension().is_some_and(|x| x == "partial")))
        .unwrap_or(false);
    assert!(has_partial, "did not keep what already went through: resuming stops working");

    // And (the missing hole) the RECEIVER noticed. The sender's notice reached
    // it over a new connection while it was still waiting for the stream, and it
    // shows a cancellation instead of a truncation failure. This is the
    // direction that was broken: the sender cancelled, the receiver kept
    // receiving.
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(
        reg_r.saw("cancelado"),
        "the receiver did not notice the sender's cancellation: it kept receiving"
    );
    assert!(!reg_r.saw("recebido"), "the receiver reported the file complete despite the cancellation");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cancel_on_the_receiver_stops_the_sender() {
    // The hole found testing on the ARM board: cancelling on the receiver's side
    // did not stop the sender. Now the receiver registers a signal per transfer,
    // and firing it closes the connection, which makes the send end.
    let dir = Temp::new("recetor");
    let receiver = Identity::generate("recetor");
    let reg_e = Arc::new(Log::default());

    // Registry of cancellables shared with the server, as the app does.
    let cancellables: pombo_correio_net::Cancellables = Default::default();

    let tcp_listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let port = tcp_listener.local_addr().unwrap().port();
    drop(tcp_listener);

    let dd = dir.0.join("received");
    // As soon as the transfer appears, it fires the cancellation: that is what
    // the app's button does, by identifier.
    let button = cancellables.clone();
    let listener: pombo_correio_net::Listener = Arc::new(move |e: Event| {
        if let Event::Offer { id, .. } = &e {
            button.cancel_reception(id);
        }
    });
    let canc_server = cancellables.clone();
    tokio::spawn(async move {
        let _ = receive::serve(
            receiver,
            dd,
            accept_all(),
            port,
            listener,
            canc_server,
            Metrics::off(),
        )
        .await;
    });
    tokio::time::sleep(Duration::from_millis(300)).await;

    // Large enough for the transfer to last well beyond the cancellation's
    // latency; otherwise, on loopback, it would finish before the watcher fired.
    let source_path = dir.0.join("grande.bin");
    std::fs::write(&source_path, vec![3u8; 200_000_000]).unwrap();


    let addr = format!("127.0.0.1:{port}").parse().unwrap();
    // The send must END: that is what failed, it stayed stuck communicating.
    let r = tokio::time::timeout(
        Duration::from_secs(10),
        send::send(&Identity::generate("e"), &source_path, addr, reg_e.listener(), Default::default(), &Metrics::off(), 0, &|_| Ok(())),
    )
    .await;
    assert!(r.is_ok(), "the send did not end: it got stuck despite the receiver's cancellation");

    // What matters: it did not get stuck (already proven by the timeout) and
    // did not report success. The sender reaches a terminal state: cancelled, if
    // the receiver's 409 reached it, or failed, if the connection dropped first
    // (the usual case midway through a large upload). Both are acceptable;
    // hanging or reporting it as sent are not.
    assert!(!reg_e.saw("enviado"), "reported the send complete despite the receiver's cancellation");
    assert!(
        reg_e.saw("cancelado") || reg_e.saw("falhou"),
        "the sender never reached a terminal state"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn cancel_reaches_both_sides_through_the_channel() {
    // The scenario the user described: cancelling on one side did not show on
    // the other, because the notice went over the transfer's connection, which
    // was being cut. Now whoever cancels opens a NEW connection to the other's
    // server (/cancel). Here both sides run a server, like the app: A sends to
    // B, B cancels, and A must notice.
    let dir = Temp::new("canal");

    // B's server (the receiver).
    let b = Identity::generate("B");
    let canc_b: pombo_correio_net::Cancellables = Default::default();
    let tcp_listener_b = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let port_b = tcp_listener_b.local_addr().unwrap().port();
    drop(tcp_listener_b);
    let dd_b = dir.0.join("b/received");
    let canc_b_srv = canc_b.clone();
    // B cancels as soon as it sees the transfer.
    let button_b = canc_b.clone();
    let listener_b: pombo_correio_net::Listener = Arc::new(move |e: Event| {
        if let Event::Offer { id, .. } = &e {
            button_b.cancel_reception(id);
        }
    });
    tokio::spawn(async move {
        let _ = receive::serve(b, dd_b, accept_all(), port_b, listener_b, canc_b_srv, Metrics::off()).await;
    });

    // A's server (the sender, which also runs a server, so it can be notified).
    // The shared registry links the received /cancel to the send's token, as
    // in the app.
    let a = Identity::generate("A");
    let canc_a: pombo_correio_net::Cancellables = Default::default();
    let tcp_listener_a = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let port_a = tcp_listener_a.local_addr().unwrap().port();
    drop(tcp_listener_a);
    let dd_a = dir.0.join("a/received");
    let canc_a_srv = canc_a.clone();
    tokio::spawn(async move {
        let _ = receive::serve(a, dd_a, accept_all(), port_a, pombo_correio_net::silence(), canc_a_srv, Metrics::off()).await;
    });
    tokio::time::sleep(Duration::from_millis(400)).await;

    let source_path = dir.0.join("grande.bin");
    std::fs::write(&source_path, vec![9u8; 200_000_000]).unwrap();

    // A's listener which, like the app, registers the send in A's registry.
    let reg_a = Arc::new(Log::default());
    let token_a = Arc::new(AtomicBool::new(false));
    let listener_a = canc_a.follow_send(token_a.clone(), reg_a.listener());

    let addr_b = format!("127.0.0.1:{port_b}").parse().unwrap();
    let a_id = Identity::generate("A-envio");
    // A sends to B, announcing ITS server port so B can notify it.
    let r = tokio::time::timeout(
        Duration::from_secs(15),
        send::send(&a_id, &source_path, addr_b, listener_a, token_a, &Metrics::off(), port_a, &|_| Ok(())),
    )
    .await;
    assert!(r.is_ok(), "the send got stuck");

    // The essential part: A learned it was cancelled, through the separate
    // channel, not through the cut connection. Exactly what was missing.
    assert!(reg_a.saw("cancelado"), "the sender did not notice the other side's cancellation: {:?}", reg_a.kinds.lock().unwrap());
    assert!(!reg_a.saw("enviado"), "the sender reported done despite being cancelled");
}

#[tokio::test(flavor = "multi_thread")]
async fn cancel_before_start_does_not_crash() {
    // Cancelling with the signal already set must not blow up or send anything.
    let dir = Temp::new("cedo");
    let receiver = Identity::generate("r");
    let reg = Arc::new(Log::default());

    let tcp_listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let port = tcp_listener.local_addr().unwrap().port();
    drop(tcp_listener);
    let dd = dir.0.join("received");
    tokio::spawn(async move {
        let _ = receive::serve(
            receiver,
            dd,
            accept_all(),
            port,
            pombo_correio_net::silence(),
            Default::default(),
            Metrics::off(),
        )
        .await;
    });
    tokio::time::sleep(Duration::from_millis(300)).await;

    let source_path = dir.0.join("f.bin");
    std::fs::write(&source_path, vec![7u8; 5_000_000]).unwrap();

    let addr = format!("127.0.0.1:{port}").parse().unwrap();
    let already = Arc::new(AtomicBool::new(true));
    send::send(&Identity::generate("e"), &source_path, addr, reg.listener(), already, &Metrics::off(), 0, &|_| Ok(()))
        .await
        .unwrap();

    assert!(reg.saw("cancelado"));
    assert!(!reg.saw("enviado"));
    // It stopped at hashing the file: the offer never went out.
    assert!(!reg.saw("oferta"), "the offer went out after cancelling");
}
