mod common;
use pombo_correio_core::xwing::XWingPublic;
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use axum::{
    Json, Router,
    body::Body,
    extract::DefaultBodyLimit,
    routing::{get, post, put},
};
use pombo_correio_core::{
    chunk::Manifest,
    crypto::{Context, Envelope, TransferKey, seal_chunk},
    identity::Identity,
};
use pombo_correio_net::{
    Cancellables, Cancel, Event, Metrics, send, receive,
    protocol::{Acceptance, Side, Offer, sign_cancellation},
};
use tokio::{sync::Notify, task::JoinHandle};

fn accept_all() -> receive::Gatekeeper {
    Arc::new(|_| Ok(pombo_correio_net::trusted::Admission::Acceptance { previous_name: None }))
}

const DATA_DIR: &[u8] = &[5u8; 4096];

struct App {
    root: PathBuf,
    port: u16,
    daily: XWingPublic,
    log: Cancellables,
    events: Arc<common::Events>,
}

impl Drop for App {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

impl App {
    async fn new(name: &str, rejection: bool) -> Self {
        let root = Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("same-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("received")).unwrap();
        std::fs::write(root.join("source.bin"), DATA_DIR).unwrap();

        let me = Identity::generate(name);
        let public = me.public();
        let log = Cancellables::default();
        let events = common::Events::new();
        let (record, button) = (events.listener(), log.clone());
        tokio::spawn(receive::serve(
            me,
            root.join("received"),
            accept_all(),
            0,
            Arc::new(move |e| {
                if rejection && let Event::Offer { id, .. } = &e {
                    button.cancel_reception(id);
                }
                record(e);
            }),
            log.clone(),
            Metrics::off(),
        ));
        let port = events.port().await;
        let daily = common::daily_key(port, &public).await;
        Self { root, port, daily, log, events }
    }

    fn send_to(&self, port: u16) -> Sending {
        let signal_value: Cancel = Default::default();
        let events = common::Events::new();
        let listener = self.log.follow_send(signal_value.clone(), events.listener());
        let (source_path, reply_port, s) = (self.root.join("source.bin"), self.port, signal_value.clone());
        let task = tokio::spawn(async move {
            common::send_patiently(
                &Identity::generate("sender"),
                &source_path,
                ([127, 0, 0, 1], port).into(),
                listener,
                s,
                &Metrics::off(),
                reply_port,
                &|_| Ok(()),
            )
            .await
            .unwrap()
        });
        Sending { signal_value, events, task }
    }

    async fn notify(&self, who: &Identity, side: Side, session: &str) {
        let state = reqwest::Client::new()
            .post(format!("http://127.0.0.1:{}/cancel/{session}", self.port))
            .json(&sign_cancellation(who, side, session))
            .send()
            .await
            .unwrap()
            .status();
        assert!(state.is_success(), "notice refused: {state}");
    }
}

struct Sending {
    signal_value: Cancel,
    events: Arc<common::Events>,
    task: JoinHandle<send::Outcome>,
}

impl Sending {
    async fn ends(self) -> send::Outcome {
        tokio::time::timeout(Duration::from_secs(15), self.task).await.expect("the send got stuck").unwrap()
    }
}

async fn stuck_destination() -> (u16, Arc<Notify>, Identity) {
    let me = Identity::generate("stuck");
    let public = me.public();
    let signer = me.clone();
    let release = Arc::new(Notify::new());
    let trigger = release.clone();
    let routes = Router::new()
        .route(pombo_correio_net::protocol::ROUTE_IDENTITY, get(move || async move { Json(public) }))
        .route(pombo_correio_net::protocol::ROUTE_KEY, common::a_daily_key_of(&me))
        .route(
            "/transfer",
            post(move |Json(offer): Json<pombo_correio_net::protocol::Offer>| async move {
                Json(Acceptance::signed(&signer, &offer, 0, offer.session()))
            }),
        )
        .route(
            "/transfer/{id}/chunks",
            put(move |body: Body| async move {
                trigger.notified().await;
                let _ = axum::body::to_bytes(body, usize::MAX).await;
                "ok"
            }),
        )
        .layer(DefaultBodyLimit::disable());
    let tcp_listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let port = tcp_listener.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(tcp_listener, routes).await });
    (port, release, me)
}

fn offered_offer(e: &Event) -> bool {
    matches!(e, Event::Offer { .. })
}

impl Sending {
    async fn session(&self) -> String {
        self.events.until_any("the offer", offered_offer).await;
        self.events.all().into_iter().find_map(|e| if let Event::Offer { session, .. } = e { Some(session) } else { None }).unwrap()
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn cancel_to_one_destination_does_not_stop_the_send_to_another() {
    let a = App::new("a-two", false).await;
    let b = App::new("b-two", true).await;
    let (port_c, release_c, _) = stuck_destination().await;

    let to_c = a.send_to(port_c);
    to_c.events.until_any("the offer", offered_offer).await;
    let to_b = a.send_to(b.port);
    assert_eq!(to_b.ends().await, send::Outcome::Cancelled);

    assert!(!to_c.signal_value.is_cancelled(), "B's cancellation stopped the send to C");
    release_c.notify_one();
    assert_eq!(to_c.ends().await, send::Outcome::Sent);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_notice_reaches_the_right_send() {
    let a = App::new("a-notice", false).await;
    let (port_b, _release_b, b) = stuck_destination().await;
    let (port_c, release_c, _) = stuck_destination().await;
    let to_b = a.send_to(port_b);
    let session_b = to_b.session().await;
    let to_c = a.send_to(port_c);
    to_c.events.until_any("the offer", offered_offer).await;

    let fake = reqwest::Client::new()
        .post(format!("http://127.0.0.1:{}/cancel/{session_b}", a.port))
        .json(&sign_cancellation(&Identity::generate("intruder"), Side::Reception, &session_b))
        .send()
        .await
        .unwrap();
    assert_eq!(fake.status().as_u16(), 403);
    assert!(!to_b.signal_value.is_cancelled(), "an intruder's notice stopped the send");

    a.notify(&b, Side::Reception, &session_b).await;
    let pressed = std::time::Instant::now();
    assert_eq!(to_b.ends().await, send::Outcome::Cancelled);
    assert!(
        pressed.elapsed() < Duration::from_secs(3),
        "a cancelled send waited {:?}, more than the 2 s notice deadline",
        pressed.elapsed()
    );
    assert!(!to_c.signal_value.is_cancelled());
    release_c.notify_one();
    assert_eq!(to_c.ends().await, send::Outcome::Sent);
}

fn signed_offer(app: &App, me: &Identity) -> (Offer, TransferKey) {
    let manifest = Manifest::from_bytes("source.bin", DATA_DIR);
    let key = TransferKey::generate();
    let envelope = Envelope::seal_to(&key, &app.daily, Context::File);
    (Offer::signed(me, &key, &app.daily, envelope, &serde_json::to_vec(&manifest).unwrap(), 0), key)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_file_that_moved_on_is_not_received_again_unless_it_changed() {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("same-moved-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let (received, moved) = (root.join("received"), root.join("Downloads.bin"));
    std::fs::create_dir_all(&received).unwrap();
    std::fs::write(root.join("source.bin"), DATA_DIR).unwrap();
    let there = moved.clone();
    let find: receive::FindMoved = Arc::new(move |id| {
        assert_eq!(id, hex::encode(Manifest::from_bytes("source.bin", DATA_DIR).root));
        let file = pombo_correio_core::regular::open(&there).ok()?;
        Some(receive::Moved { path: there.clone(), file })
    });
    let destination = receive::Destination::whose_files_move_on(received.clone(), find);
    let events = common::Events::new();
    tokio::spawn(receive::serve(
        Identity::generate("receiver"), destination, accept_all(), 0, events.listener(), Default::default(), Metrics::off(),
    ));
    let port = events.port().await;
    let send = || async {
        common::send_patiently(
            &Identity::generate("sender"), &root.join("source.bin"), ([127, 0, 0, 1], port).into(),
            Arc::new(|_| {}), Default::default(), &Metrics::off(), 0, &|_| Ok(()),
        )
        .await
        .unwrap()
    };

    assert_eq!(send().await, send::Outcome::Sent);
    std::fs::rename(received.join("source.bin"), &moved).unwrap();
    assert_eq!(send().await, send::Outcome::Sent);
    assert!(!received.join("source.bin").exists(), "a file already delivered was received again");

    let mut altered = DATA_DIR.to_vec();
    altered[9] ^= 1;
    std::fs::write(&moved, altered).unwrap();
    assert_eq!(send().await, send::Outcome::Sent);
    assert!(received.join("source.bin").exists(), "a delivered file that changed counted as the original");
    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_file_that_does_not_fit_is_refused_before_any_chunk_and_says_how_much_is_missing() {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("same-space-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("received")).unwrap();
    std::fs::write(root.join("source.bin"), DATA_DIR).unwrap();
    let start = |free_space: fn(&Path) -> Option<u64>| {
        let events = common::Events::new();
        let destination = receive::Destination::from(root.join("received")).measuring_free_space_with(free_space);
        tokio::spawn(receive::serve(
            Identity::generate("receiver"), destination, accept_all(), 0, events.listener(), Default::default(), Metrics::off(),
        ));
        events
    };
    let send = |port: u16| {
        let source = root.join("source.bin");
        async move {
            common::send_patiently(
                &Identity::generate("sender"), &source, ([127, 0, 0, 1], port).into(),
                Arc::new(|_| {}), Default::default(), &Metrics::off(), 0, &|_| Ok(()),
            )
            .await
        }
    };

    let full = start(|_| Some(receive::KEPT_FREE));
    let error = send(full.port().await).await.unwrap_err();
    assert_eq!(format!("{error:#}"), pombo_correio_net::texts::for_sender(pombo_correio_net::protocol::Rejection::NoSpace));
    let told = full
        .until("the refusal", |seen| seen.iter().find_map(|e| if let Event::Failed { error, .. } = e { Some(error.clone()) } else { None }))
        .await;
    assert!(told.contains("free 1 MB more"), "{told}");
    assert!(std::fs::read_dir(root.join("received")).unwrap().next().is_none(), "something was written");

    let room = start(|_| Some(receive::KEPT_FREE + DATA_DIR.len() as u64));
    assert_eq!(send(room.port().await).await.unwrap(), send::Outcome::Sent);
    let full_but_here = start(|_| Some(0));
    assert_eq!(send(full_but_here.port().await).await.unwrap(), send::Outcome::Sent, "a file already here needs no space");
    let unknown = start(|_| None);
    std::fs::remove_file(root.join("received/source.bin")).unwrap();
    assert_eq!(send(unknown.port().await).await.unwrap(), send::Outcome::Sent, "not knowing the space must not block");
    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_same_signed_offer_is_taken_once() {
    let app = App::new("a-replay", false).await;
    let (offer, _) = signed_offer(&app, &Identity::generate("third"));
    let post = || reqwest::Client::new().post(format!("http://127.0.0.1:{}/transfer", app.port)).json(&offer).send();
    let first = post().await.unwrap();
    assert!(first.status().is_success(), "{}", first.status());
    let again = post().await.unwrap();
    assert!(!again.status().is_success(), "a replayed offer was taken again");
    #[expect(clippy::disallowed_methods, reason = "the answer of this test's own local server")]
    let body = again.text().await.unwrap();
    assert!(body.contains("\"unknown\""), "{body}");
}

async fn make_offer(app: &App) -> (Acceptance, Vec<u8>, Identity) {
    let me = Identity::generate("third");
    let manifest = Manifest::from_bytes("source.bin", DATA_DIR);
    let key = TransferKey::generate();
    let envelope = Envelope::seal_to(&key, &app.daily, Context::File);
    let offer = Offer::signed(&me, &key, &app.daily, envelope, &serde_json::to_vec(&manifest).unwrap(), 0);
    #[expect(clippy::disallowed_methods, reason = "the answer of this test's own local server")]
    let accepted = reqwest::Client::new()
        .post(format!("http://127.0.0.1:{}/transfer", app.port))
        .json(&offer)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    (accepted, seal_chunk(&key, 0, DATA_DIR), me)
}

async fn send_it(app: &App, accepted: &Acceptance, chunks: Vec<u8>) -> u16 {
    reqwest::Client::new()
        .put(format!(
            "http://127.0.0.1:{}/transfer/{}/chunks?from=0",
            app.port, accepted.session
        ))
        .body(chunks)
        .send()
        .await
        .unwrap()
        .status()
        .as_u16()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn sending_and_receiving_the_same_content_cancel_separately() {
    let a = App::new("a-button", false).await;
    let (port_c, release_c, _) = stuck_destination().await;
    let (accepted, chunks, _) = make_offer(&a).await;
    let to_c = a.send_to(port_c);
    to_c.events.until_any("the offer", offered_offer).await;
    a.log.cancel_reception(&hex::encode(Manifest::from_bytes("source.bin", DATA_DIR).root));
    assert!(!to_c.signal_value.is_cancelled(), "the reception's button stopped the send");
    assert_eq!(send_it(&a, &accepted, chunks).await, 409);
    release_c.notify_one();
    assert_eq!(to_c.ends().await, send::Outcome::Sent);

    let b = App::new("a-aviso2", false).await;
    let (port_c, _release, c) = stuck_destination().await;
    let (accepted, chunks, _) = make_offer(&b).await;
    let to_c = b.send_to(port_c);
    let session_c = to_c.session().await;
    b.notify(&c, Side::Reception, &session_c).await;
    assert_eq!(to_c.ends().await, send::Outcome::Cancelled);
    assert_eq!(send_it(&b, &accepted, chunks).await, 200);
    b.events.until_any("the file received", |e| matches!(e, Event::Received { .. })).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_notice_of_a_replaced_offer_does_not_close_the_new_one() {
    let a = App::new("a-subst", false).await;
    let (old, _, who_old) = make_offer(&a).await;
    let (new, chunks, _) = make_offer(&a).await;
    assert_ne!(old.session, new.session);

    a.notify(&who_old, Side::Sending, &old.session).await;
    assert_eq!(send_it(&a, &new, chunks).await, 200);
    a.events.until_any("the file received", |e| matches!(e, Event::Received { .. })).await;
}
