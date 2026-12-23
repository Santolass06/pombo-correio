#![allow(clippy::disallowed_methods, reason = "tests read back the files they wrote themselves")]

mod common;
use pombo_correio_core::xwing::XWingPublic;
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};

use axum::{
    Json, Router,
    body::Body,
    extract::DefaultBodyLimit,
    routing::{get, post, put},
};
use pombo_correio_core::{
    chunk::{ChunkHash, Manifest, SMALL_FILE_CHUNK as CHUNK_SIZE, merkle_root},
    crypto::{Context, Envelope, TransferKey, seal_chunk},
    identity::{Identity, PublicIdentity},
};
use pombo_correio_net::{
    Event, PathSource, Metrics, Deadlines, send, receive, no_cancellation,
    protocol::{Acceptance, Cancellation, Side, Offer, VERSION, sign_cancellation},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
    sync::Notify,
    time::timeout,
};

fn accept_all() -> receive::Gatekeeper {
    Arc::new(|_| Ok(pombo_correio_net::trusted::Admission::Acceptance { previous_name: None }))
}

const CHUNK: usize = CHUNK_SIZE;

struct Receiver {
    root: PathBuf,
    port: u16,
    public: PublicIdentity,
    daily: XWingPublic,
    events: Arc<common::Events>,
}

impl Drop for Receiver {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

impl Receiver {
    async fn new(name: &str) -> Self {
        Self::with_deadlines(name, Deadlines::default()).await
    }

    async fn with_deadlines(name: &str, deadlines: Deadlines) -> Self {
        Self::with(name, deadlines, false).await
    }

    async fn with(name: &str, deadlines: Deadlines, rejection: bool) -> Self {
        let root = Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("failures-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("received")).unwrap();

        let me = Identity::generate("receiver");
        let public = me.public();
        let events = common::Events::new();
        let record = events.listener();
        let cancellables: pombo_correio_net::Cancellables = Default::default();
        let button = cancellables.clone();
        tokio::spawn(receive::serve_with_deadlines(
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
            cancellables,
            Metrics::in_dir(&root),
            deadlines,
            Arc::new(pombo_correio_net::family::Family::none()),
        ));

        let port = events.port().await;
        let daily = common::daily_key(port, &public).await;
        Self { root, port, public, daily, events }
    }

    async fn wait(&self, wants: impl Fn(&Event) -> bool) -> bool {
        timeout(common::PATIENCE, self.events.until_any("an event", wants)).await.is_ok()
    }

    async fn within(&self, seconds: u64, wants: impl Fn(&Event) -> bool) -> bool {
        timeout(Duration::from_secs(seconds), self.events.until_any("an event", wants)).await.is_ok()
    }

    fn received(&self) -> usize {
        self.events.all().iter().filter(|e| matches!(e, Event::Received { .. })).count()
    }

    #[cfg(unix)]
    fn checks(&self) -> usize {
        std::fs::read_to_string(self.root.join("metrics/events.jsonl"))
            .unwrap_or_default()
            .lines()
            .filter(|l| l.contains("partial_verified"))
            .count()
    }

    fn dir(&self) -> PathBuf {
        self.root.join("received")
    }

    fn partial(&self, name: &str, data: &[u8]) -> PathBuf {
        let root = Manifest::from_bytes(name, data).root;
        self.dir().join(format!("{}.partial", hex::encode(root)))
    }

    async fn outcome(&self, name: &str) -> anyhow::Result<send::Outcome> {
        let source_path = self.root.join(name);
        std::fs::write(&source_path, [9u8; 100]).unwrap();
        send::send_source_with_deadlines(
            &Identity::generate("sender"),
            &PathSource(source_path),
            ([127, 0, 0, 1], self.port).into(),
            pombo_correio_net::silence(),
            no_cancellation(),
            &Metrics::off(),
            0,
            &|_| Ok(()),
            common::patient_deadlines(),
        )
        .await
    }

    async fn send(&self, name: &str, data: &[u8]) -> Vec<Event> {
        let source_path = self.root.join("source");
        std::fs::create_dir_all(&source_path).unwrap();
        std::fs::write(source_path.join(name), data).unwrap();
        let seen_devices: Arc<Mutex<Vec<Event>>> = Default::default();
        let guard = seen_devices.clone();
        let before = self.received();
        send::send_source_with_deadlines(
            &Identity::generate("sender"),
            &PathSource(source_path.join(name)),
            ([127, 0, 0, 1], self.port).into(),
            Arc::new(move |e| guard.lock().unwrap().push(e)),
            no_cancellation(),
            &Metrics::in_dir(&self.root.join("sender")),
            0,
            &|_| Ok(()),
            common::patient_deadlines(),
        )
        .await
        .unwrap();
        assert!(
            seen_devices.lock().unwrap().iter().any(|e| matches!(e, Event::Sent { .. })),
            "the sender did not report the file as sent"
        );
        self.events
            .until("the receiver to finish", |seen| {
                (seen.iter().filter(|e| matches!(e, Event::Received { .. })).count() > before).then_some(())
            })
            .await;
        std::mem::take(&mut *seen_devices.lock().unwrap())
    }

    async fn make_offer(&self, offer: &Offer) -> reqwest::Response {
        reqwest::Client::new()
            .post(format!("http://127.0.0.1:{}/transfer", self.port))
            .json(offer)
            .send()
            .await
            .unwrap()
    }

    #[cfg(unix)]
    async fn have(&self, name: &str, data: &[u8]) -> u32 {
        let (target, _) = self.propose(name, data).await;
        let from = target.split("from=").nth(1).unwrap();
        from.split('&').next().unwrap().parse().unwrap()
    }

    async fn propose(&self, name: &str, data: &[u8]) -> (String, Vec<Vec<u8>>) {
        self.propose_from(&Identity::generate("sender"), name, data).await
    }

    async fn propose_from(&self, me: &Identity, name: &str, data: &[u8]) -> (String, Vec<Vec<u8>>) {
        let manifest = Manifest::from_bytes(name, data);
        let key = TransferKey::generate();
        let sealed = serde_json::to_vec(&manifest).unwrap();
        let reply = self.make_offer(&offer(me, &key, &self.daily, &sealed)).await;
        let accepted: Acceptance = reply.json().await.unwrap();
        let chunks = data
            .chunks(CHUNK)
            .enumerate()
            .map(|(i, b)| seal_chunk(&key, u32::try_from(i).unwrap(), b))
            .collect();
        let target = format!("{}/chunks?from={}", accepted.session, accepted.have);
        (target, chunks)
    }

    async fn open_put(&self, target: &str, size: usize) -> TcpStream {
        let mut s = TcpStream::connect(("127.0.0.1", self.port)).await.unwrap();
        s.write_all(
            format!(
                "PUT /transfer/{target} HTTP/1.1\r\nHost: x\r\n\
                 Content-Length: {size}\r\nConnection: close\r\n\r\n"
            )
            .as_bytes(),
        )
        .await
        .unwrap();
        s
    }
}

fn offer(me: &Identity, key: &TransferKey, to: &XWingPublic, manifest: &[u8]) -> Offer {
    Offer::signed(me, key, to, Envelope::seal_to(key, to, Context::File), manifest, 0)
}

fn age(path: &Path) {
    let an_hour_ago = std::time::SystemTime::now() - Duration::from_secs(3600);
    std::fs::OpenOptions::new().write(true).open(path).unwrap().set_modified(an_hour_ago).unwrap();
}

fn data(size: usize, seed: u64) -> Vec<u8> {
    let mut x = seed | 1;
    (0..size)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x.to_le_bytes()[0]
        })
        .collect()
}

fn equal(path: &Path, expected: &[u8]) {
    let parsed = std::fs::read(path)
        .unwrap_or_else(|e| panic!("{} does not exist: {e}", path.display()));
    assert!(
        parsed == expected,
        "different content: {} bytes on disk, {} expected",
        parsed.len(),
        expected.len()
    );
}

fn failed(e: &Event) -> bool {
    matches!(e, Event::Failed { .. })
}

#[tokio::test(flavor = "multi_thread")]
async fn an_app_says_which_versions_it_speaks() {
    use pombo_correio_net::protocol::{ROUTE_VERSIONS, SPOKEN, Versions};
    let r = Receiver::new("versions").await;
    let said: Versions = reqwest::get(format!("http://127.0.0.1:{}{ROUTE_VERSIONS}", r.port)).await.unwrap().json().await.unwrap();
    assert_eq!(said, SPOKEN);
}

#[tokio::test(flavor = "multi_thread")]
async fn partial_with_another_files_content_does_not_contaminate() {
    let r = Receiver::new("foreign").await;
    let d = data(2 * CHUNK + 100, 20);
    std::fs::write(r.partial("f.bin", &d), data(4 * CHUNK, 21)).unwrap();
    r.send("f.bin", &d).await;
    equal(&r.dir().join("f.bin"), &d);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_metrics_on_either_side_never_hold_the_file_name() {
    let r = Receiver::new("metrics-names").await;
    let d = data(2 * CHUNK + 7, 30);
    r.send("tax-return-2026.pdf", &d).await;
    equal(&r.dir().join("tax-return-2026.pdf"), &d);
    for side in [r.root.join("metrics/events.jsonl"), r.root.join("sender/metrics/events.jsonl")] {
        let written = std::fs::read_to_string(&side).unwrap();
        assert!(written.contains("_start"), "{} recorded no transfer", side.display());
        assert!(!written.contains("tax-return"), "{} holds the file name", side.display());
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn exact_multiple_of_the_chunk_arrives_identical() {
    let r = Receiver::new("multiplo").await;
    let d = data(3 * CHUNK, 1);
    r.send("exato.bin", &d).await;
    equal(&r.dir().join("exato.bin"), &d);
}

#[tokio::test(flavor = "multi_thread")]
async fn resume_from_aligned_partial_arrives_identical() {
    let r = Receiver::new("alinhado").await;
    let d = data(2 * CHUNK + 100, 2);
    std::fs::write(r.partial("f.bin", &d), &d[..CHUNK]).unwrap();
    r.send("f.bin", &d).await;
    equal(&r.dir().join("f.bin"), &d);
}

#[tokio::test(flavor = "multi_thread")]
async fn offer_of_a_20_gib_file_is_accepted() {
    let r = Receiver::new("large").await;
    let me = Identity::generate("sender");
    let chunk_size = pombo_correio_core::chunk::chunk_size_for(20 << 30);
    let chunks = vec![ChunkHash([7; 32]); (20 << 30) / chunk_size as usize];
    let manifest = Manifest {
        name: "film.mkv".into(),
        size: 20 << 30,
        chunk_size,
        root: merkle_root(&chunks),
        chunks,
        modified: None,
    };
    let key = TransferKey::generate();
    let sealed = serde_json::to_vec(&manifest).unwrap();
    let reply = r.make_offer(&offer(&me, &key, &r.daily, &sealed)).await;
    assert_eq!(reply.status(), 200, "{}", reply.text().await.unwrap());
}

#[tokio::test(flavor = "multi_thread")]
async fn an_offer_without_room_spends_its_token() {
    let r = Receiver::new("no-room").await;
    let me = Identity::generate("sender");
    let make = |i: u32| {
        let key = TransferKey::generate();
        let manifest = Manifest::from_bytes(format!("f{i}"), &i.to_le_bytes());
        let sealed = serde_json::to_vec(&manifest).unwrap();
        offer(&me, &key, &r.daily, &sealed)
    };
    for i in 0..32 {
        assert_eq!(r.make_offer(&make(i)).await.status(), 200);
    }
    let mut limited = false;
    for i in 32..44 {
        let reply = r.make_offer(&make(i)).await;
        assert_eq!(reply.status(), 503);
        if reply.headers().get("retry-after").is_some() {
            limited = true;
            break;
        }
    }
    assert!(limited, "offers without room kept their tokens");
}

#[tokio::test(flavor = "multi_thread")]
async fn offer_from_another_version_is_rejected_without_a_card() {
    let r = Receiver::new("versao").await;
    let me = Identity::generate("sender");
    let key = TransferKey::generate();
    let manifest = Manifest::from_bytes("f.bin", b"ola");
    let sealed = serde_json::to_vec(&manifest).unwrap();
    for version in [0, VERSION + 1] {
        let mut o = offer(&me, &key, &r.daily, &sealed);
        o.version = version;
        let reply = r.make_offer(&o).await;
        assert_eq!(reply.status(), 426);
        let body: pombo_correio_net::protocol::RejectionBody = reply.json().await.unwrap();
        assert_eq!(body.code, pombo_correio_net::protocol::Rejection::DifferentVersion);
    }
    assert!(!r.events.any(|e| matches!(e, Event::Offer { .. })));
}

#[tokio::test(flavor = "multi_thread")]
async fn partial_with_half_a_chunk_extra_arrives_identical() {
    let r = Receiver::new("meio").await;
    let d = data(3 * CHUNK, 3);
    std::fs::write(r.partial("f.bin", &d), &d[..CHUNK + CHUNK / 2]).unwrap();
    r.send("f.bin", &d).await;
    equal(&r.dir().join("f.bin"), &d);
}

#[tokio::test(flavor = "multi_thread")]
async fn complete_partial_not_yet_renamed_arrives_identical() {
    let r = Receiver::new("completo").await;
    let d = data(2 * CHUNK + 100, 4);
    std::fs::write(r.partial("f.bin", &d), &d).unwrap();
    r.send("f.bin", &d).await;
    equal(&r.dir().join("f.bin"), &d);
}

#[tokio::test(flavor = "multi_thread")]
async fn complete_partial_of_exact_size_is_published() {
    let r = Receiver::new("completo-exato").await;
    let d = data(2 * CHUNK, 5);
    std::fs::write(r.partial("f.bin", &d), &d).unwrap();
    r.send("f.bin", &d).await;
    equal(&r.dir().join("f.bin"), &d);
}

#[tokio::test(flavor = "multi_thread")]
async fn altered_byte_in_partial_does_not_reach_the_file() {
    let r = Receiver::new("alterado").await;
    let d = data(2 * CHUNK + 100, 6);
    let mut broken = d[..CHUNK].to_vec();
    broken[1000] ^= 1;
    std::fs::write(r.partial("f.bin", &d), broken).unwrap();
    r.send("f.bin", &d).await;
    equal(&r.dir().join("f.bin"), &d);
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn repeated_offers_do_not_reread_an_unchanged_partial() {
    let r = Receiver::new("reread").await;
    let d = data(2 * CHUNK + 100, 31);
    std::fs::write(r.partial("f.bin", &d), &d[..CHUNK]).unwrap();
    age(&r.partial("f.bin", &d));
    for _ in 0..5 {
        assert_eq!(r.have("f.bin", &d).await, 1);
    }
    assert_eq!(r.checks(), 1);
    r.send("f.bin", &d).await;
    equal(&r.dir().join("f.bin"), &d);
    assert_eq!(r.checks(), 1);
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_partial_altered_with_its_time_restored_is_read_again() {
    let r = Receiver::new("hora").await;
    let d = data(2 * CHUNK + 100, 32);
    let partial = r.partial("f.bin", &d);
    std::fs::write(&partial, &d[..CHUNK]).unwrap();
    age(&partial);
    assert_eq!(r.have("f.bin", &d).await, 1);

    let hour = std::fs::metadata(&partial).unwrap().modified().unwrap();
    let mut broken = d[..CHUNK].to_vec();
    broken[1000] ^= 1;
    std::fs::write(&partial, broken).unwrap();
    std::fs::File::options().write(true).open(&partial).unwrap().set_modified(hour).unwrap();

    assert_eq!(r.have("f.bin", &d).await, 0, "accepted a chunk that no longer checks out");
    r.send("f.bin", &d).await;
    equal(&r.dir().join("f.bin"), &d);
}

#[tokio::test(flavor = "multi_thread")]
async fn same_name_with_other_content_does_not_erase_the_previous() {
    let r = Receiver::new("name").await;
    let (a, b) = (data(1000, 7), data(1000, 8));
    r.send("photo.jpg", &a).await;
    r.send("photo.jpg", &b).await;
    let saved: Vec<Vec<u8>> = std::fs::read_dir(r.dir())
        .unwrap()
        .map(|f| std::fs::read(f.unwrap().path()).unwrap())
        .collect();
    assert!(saved.contains(&b), "the second did not arrive");
    assert!(saved.contains(&a), "the first one was deleted");
    r.send("photo.jpg", &b).await;
    r.send("photo.jpg", &a).await;
    assert_eq!(std::fs::read_dir(r.dir()).unwrap().count(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn empty_file_arrives() {
    let r = Receiver::new("vazio").await;
    r.send("vazio.txt", &[]).await;
    equal(&r.dir().join("vazio.txt"), &[]);
}

#[tokio::test(flavor = "multi_thread")]
async fn connection_cut_midway_emits_failed() {
    let r = Receiver::new("corte").await;
    let d = data(3 * CHUNK, 9);
    let (target, chunks) = r.propose("f.bin", &d).await;
    let total: usize = chunks.iter().map(Vec::len).sum();
    let mut put = r.open_put(&target, total).await;
    put.write_all(&chunks[0]).await.unwrap();
    let partial = r.partial("f.bin", &d);
    common::eventually("the first chunk on disk", || std::fs::metadata(&partial).map_or(0, |m| m.len()) >= CHUNK as u64)
        .await;
    drop(put);
    assert!(r.wait(failed).await, "the card would be stuck \"in progress\"");
}

#[tokio::test(flavor = "multi_thread")]
async fn tampered_chunk_emits_failed() {
    let r = Receiver::new("adulterado").await;
    let d = data(CHUNK, 10);
    let (target, mut chunks) = r.propose("f.bin", &d).await;
    *chunks[0].last_mut().unwrap() ^= 1;
    let mut put = r.open_put(&target, chunks[0].len()).await;
    put.write_all(&chunks[0]).await.unwrap();
    let mut reply = [0u8; 12];
    put.read_exact(&mut reply).await.unwrap();
    assert_eq!(&reply, b"HTTP/1.1 400");
    assert!(r.wait(failed).await, "the card would be stuck \"in progress\"");
}

#[tokio::test(flavor = "multi_thread")]
async fn two_simultaneous_sends_do_not_corrupt() {
    let r = Receiver::new("duplo").await;
    let d = data(3 * CHUNK, 11);
    let (target, chunks) = r.propose("f.bin", &d).await;
    let total: usize = chunks.iter().map(Vec::len).sum();
    let mut a = r.open_put(&target, total).await;
    let mut b = r.open_put(&target, total).await;
    let a_rejected = timeout(Duration::from_secs(5), async {
        tokio::select! { _ = a.readable() => true, _ = b.readable() => false }
    })
    .await
    .expect("neither of the two connections was rejected");
    if a_rejected {
        std::mem::swap(&mut a, &mut b);
    }
    a.write_all(&chunks[0]).await.unwrap();
    let partial = r.partial("f.bin", &d);
    common::eventually("the first chunk on disk", || std::fs::metadata(&partial).map_or(0, |m| m.len()) >= CHUNK as u64)
        .await;
    let _ = b.write_all(&chunks[0]).await;
    a.write_all(&chunks[1]).await.unwrap();
    a.write_all(&chunks[2]).await.unwrap();
    assert!(r.wait(|e| matches!(e, Event::Received { .. })).await);
    equal(&r.dir().join("f.bin"), &d);
}

#[tokio::test(flavor = "multi_thread")]
async fn stalled_sender_frees_the_receiver() {
    let deadlines = Deadlines { inactivity: Duration::from_secs(1), ..Default::default() };
    let r = Receiver::with_deadlines("parado", deadlines).await;
    let d = data(2 * CHUNK, 12);
    let (target, chunks) = r.propose("f.bin", &d).await;
    let mut put = r.open_put(&target, chunks.iter().map(Vec::len).sum()).await;
    put.write_all(&chunks[0]).await.unwrap();
    assert!(r.wait(failed).await, "the receiver waited forever");
    drop(put);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_pause_shorter_than_the_inactivity_deadline_is_waited_out() {
    let deadlines = Deadlines { inactivity: Duration::from_secs(2), ..Default::default() };
    let r = Receiver::with_deadlines("pause", deadlines).await;
    let d = data(2 * CHUNK, 17);
    let (target, chunks) = r.propose("f.bin", &d).await;
    let mut put = r.open_put(&target, chunks.iter().map(Vec::len).sum()).await;
    let (start, rest) = chunks[0].split_at(chunks[0].len() / 2);
    put.write_all(start).await.unwrap();
    common::nothing_within(Duration::from_millis(500)).await;
    assert!(!r.events.any(failed), "a half-second pause in the middle of a chunk ended the reception");
    put.write_all(rest).await.unwrap();
    put.write_all(&chunks[1]).await.unwrap();
    assert!(r.wait(|e| matches!(e, Event::Received { .. })).await);
    equal(&r.dir().join("f.bin"), &d);
    assert!(r.events.any(|e| matches!(e, Event::Progress { done: 2, total: 2, .. })), "the last chunk was never shown");
}

fn cancelled(e: &Event) -> bool {
    matches!(e, Event::Cancelled { .. })
}

#[tokio::test(flavor = "multi_thread")]
async fn offer_without_chunks_expires() {
    let deadlines = Deadlines { pending_offer: Duration::from_millis(500), ..Default::default() };
    let r = Receiver::with_deadlines("expira", deadlines).await;
    let (target, chunks) = r.propose("f.bin", &data(100, 13)).await;
    assert!(r.wait(failed).await, "the card would wait forever");
    let mut put = r.open_put(&target, chunks[0].len()).await;
    let mut reply = [0u8; 12];
    put.read_exact(&mut reply).await.unwrap();
    assert_eq!(&reply, b"HTTP/1.1 400");
}

async fn notify(r: &Receiver, session: &str, notice: Option<&Cancellation>) -> u16 {
    let request = reqwest::Client::new().post(format!("http://127.0.0.1:{}/cancel/{session}", r.port));
    let request = match notice {
        Some(a) => request.json(a),
        None => request,
    };
    request.send().await.unwrap().status().as_u16()
}

#[tokio::test(flavor = "multi_thread")]
async fn only_the_sender_cancels_the_offer_and_by_signing() {
    let r = Receiver::new("pending").await;
    let sender = Identity::generate("sender");
    let (target, _) = r.propose_from(&sender, "f.bin", &data(100, 14)).await;
    let session = target.split('/').next().unwrap();

    assert_ne!(notify(&r, session, None).await, 200);
    let intruder = sign_cancellation(&Identity::generate("intruder"), Side::Sending, session);
    assert_eq!(notify(&r, session, Some(&intruder)).await, 403);
    let reversed = sign_cancellation(&sender, Side::Reception, session);
    assert_eq!(notify(&r, session, Some(&reversed)).await, 403);
    let other = sign_cancellation(&sender, Side::Sending, "00");
    assert_eq!(notify(&r, "00", Some(&other)).await, 200);
    common::nothing_within(Duration::from_millis(100)).await;
    assert!(!r.events.any(cancelled), "a fake notice closed the offer");

    let right = sign_cancellation(&sender, Side::Sending, session);
    assert_eq!(notify(&r, session, Some(&right)).await, 200);
    assert!(r.wait(cancelled).await);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_button_on_a_pending_offer_closes_at_once() {
    let r = Receiver::with("button-pending", Deadlines::default(), true).await;
    let (target, chunks) = r.propose_from(&Identity::generate("sender"), "f.bin", &data(100, 16)).await;
    assert!(r.within(2, cancelled).await, "the card waited for the deadline");
    assert_eq!(send_it(&r, &target, &chunks).await.as_deref(), Some("HTTP/1.1 409"));
    common::nothing_within(Duration::from_millis(200)).await;
    assert_eq!(r.events.all().iter().filter(|e| cancelled(e)).count(), 1);
    assert!(!r.dir().join("f.bin").exists());
}

async fn sender_that_hears_cancellations() -> (u16, tokio::sync::mpsc::UnboundedReceiver<(String, Cancellation)>) {
    let (told, notices) = tokio::sync::mpsc::unbounded_channel();
    let app = Router::new().route(
        pombo_correio_net::protocol::ROUTE_CANCEL,
        post(move |axum::extract::Path(id): axum::extract::Path<String>, Json(notice): Json<Cancellation>| async move {
            let _ = told.send((id, notice));
        }),
    );
    let tcp_listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let reply_port = tcp_listener.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(tcp_listener, app).await });
    (reply_port, notices)
}

async fn offer_answered_at(
    r: &Receiver,
    me: &Identity,
    key: &TransferKey,
    data: &[u8],
    reply_port: u16,
) -> Acceptance {
    let manifest = Manifest::from_bytes("f.bin", data);
    let sealed = serde_json::to_vec(&manifest).unwrap();
    let envelope = Envelope::seal_to(key, &r.daily, Context::File);
    let offer = Offer::signed(me, key, &r.daily, envelope, &sealed, reply_port);
    r.make_offer(&offer).await.json().await.unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn cancelling_a_pending_offer_tells_the_sender_at_its_reply_port() {
    let (reply_port, mut notices) = sender_that_hears_cancellations().await;
    let r = Receiver::with("button-notice", Deadlines::default(), true).await;
    let me = Identity::generate("sender");
    let accepted = offer_answered_at(&r, &me, &TransferKey::generate(), &data(100, 17), reply_port).await;

    let (session, notice) = timeout(common::PATIENCE, notices.recv()).await.expect("the sender was not told").unwrap();
    assert_eq!(session, accepted.session);
    assert!(notice.verify(&r.public, Side::Reception, &session));
}

#[tokio::test(flavor = "multi_thread")]
async fn cancelling_midway_tells_the_sender_at_its_reply_port() {
    let (reply_port, mut notices) = sender_that_hears_cancellations().await;
    let r = Receiver::new("midway-notice").await;
    let (me, key, d) = (Identity::generate("sender"), TransferKey::generate(), data(2 * CHUNK, 18));
    let Acceptance { session, .. } = offer_answered_at(&r, &me, &key, &d, reply_port).await;
    let first = seal_chunk(&key, 0, &d[..CHUNK]);
    let mut put = r.open_put(&format!("{session}/chunks?from=0"), 2 * first.len()).await;
    put.write_all(&first).await.unwrap();
    let partial = r.partial("f.bin", &d);
    common::eventually("the first chunk on disk", || std::fs::metadata(&partial).map_or(0, |m| m.len()) >= CHUNK as u64)
        .await;

    assert_eq!(notify(&r, &session, Some(&sign_cancellation(&me, Side::Sending, &session))).await, 200);
    let (told, notice) = timeout(common::PATIENCE, notices.recv()).await.expect("the sender was not told").unwrap();
    assert_eq!(told, session);
    assert!(notice.verify(&r.public, Side::Reception, &session));
    assert!(r.wait(cancelled).await);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refused_sender_can_still_read_why_while_its_file_is_on_the_way() {
    for (name, cancels) in [("refused-before", true), ("refused-midway", false)] {
        let r = Receiver::with(name, Deadlines::default(), cancels).await;
        let (target, _) = r.propose("f.bin", &data(100, 19)).await;
        assert!(!cancels || r.wait(cancelled).await);
        let mut put = r.open_put(&target, 64 << 20).await;
        put.write_all(&[0; 1000]).await.unwrap();
        let mut reply = [0u8; 10];
        put.read_exact(&mut reply).await.unwrap();
        assert_eq!(&reply, b"HTTP/1.1 4", "{name}");
        for _ in 0..16 {
            put.write_all(&vec![0; 1 << 20]).await.unwrap_or_else(|e| panic!("{name}: closed on a sender still sending: {e}"));
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_second_offer_during_reception_does_not_spoil_it() {
    let r = Receiver::new("ocupado").await;
    let d = data(2 * CHUNK, 15);
    let (target, chunks) = r.propose("f.bin", &d).await;
    let mut put = r.open_put(&target, chunks.iter().map(Vec::len).sum()).await;
    put.write_all(&chunks[0]).await.unwrap();
    let partial = r.partial("f.bin", &d);
    common::eventually("the first chunk on disk", || std::fs::metadata(&partial).map_or(0, |m| m.len()) >= CHUNK as u64)
        .await;

    let me = Identity::generate("other");
    let key = TransferKey::generate();
    let manifest = serde_json::to_vec(&Manifest::from_bytes("f.bin", &d)).unwrap();
    let o = offer(&me, &key, &r.daily, &manifest);
    assert_eq!(r.make_offer(&o).await.status(), 423);

    put.write_all(&chunks[1]).await.unwrap();
    assert!(r.wait(|e| matches!(e, Event::Received { .. })).await);
    equal(&r.dir().join("f.bin"), &d);
    assert!(!r.events.any(failed));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_larger_file_with_the_same_beginning_does_not_count_as_equal() {
    let r = Receiver::new("beginning").await;
    let d = data(1000, 31);
    let largest = [&d[..], b"more"].concat();
    std::fs::write(r.dir().join("photo.jpg"), &largest).unwrap();
    r.send("photo.jpg", &d).await;
    equal(&r.dir().join("photo.jpg"), &largest);
    equal(&r.dir().join("photo (1).jpg"), &d);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_last_progress_covers_the_whole_file() {
    let r = Receiver::new("progress").await;
    let d = data(3 * CHUNK + 7, 32);
    r.send("f.bin", &d).await;
    let events = r.events.all();
    let last = events.iter().rev().find_map(|e| match e {
        Event::Progress { done, total, bytes, bytes_per_sec, .. } => {
            Some((*done, *total, *bytes, *bytes_per_sec))
        }
        _ => None,
    });
    let (done, total, bytes, pace) = last.expect("no progress");
    assert_eq!((done, total, bytes), (4, 4, d.len() as u64));
    assert!(pace.is_finite() && pace > 0.0, "throughput {pace}");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_files_root_never_names_the_transfer_on_the_network() {
    let r = Receiver::new("root-off-the-wire").await;
    let d = data(2 * CHUNK + 5, 32);
    let (target, chunks) = r.propose("f.bin", &d).await;
    let root = hex::encode(Manifest::from_bytes("f.bin", &d).root);
    assert!(!target.contains(&root), "the chunks travel under the file's root: {target}");
    assert_eq!(send_it(&r, &target, &chunks).await.as_deref(), Some("HTTP/1.1 200"));
    equal(&r.dir().join("f.bin"), &d);
}

#[tokio::test(flavor = "multi_thread")]
async fn wrong_session_does_not_touch_the_offer() {
    let r = Receiver::new("sessao").await;
    let d = data(100, 30);
    let (target, chunks) = r.propose("f.bin", &d).await;
    let fake = format!("00{target}");
    let mut intruder = r.open_put(&fake, chunks[0].len()).await;
    let mut reply = [0u8; 12];
    intruder.read_exact(&mut reply).await.unwrap();
    assert_eq!(&reply, b"HTTP/1.1 400");
    let mut put = r.open_put(&target, chunks[0].len()).await;
    put.write_all(&chunks[0]).await.unwrap();
    assert!(r.wait(|e| matches!(e, Event::Received { .. })).await);
    equal(&r.dir().join("f.bin"), &d);
}

#[tokio::test(flavor = "multi_thread")]
async fn cancel_by_the_receiver_arrives_as_cancellation_not_failure() {
    let r = Receiver::with("cancela", Deadlines::default(), true).await;
    assert_eq!(r.outcome("f.bin").await.unwrap(), send::Outcome::Cancelled);
    assert!(r.wait(cancelled).await);
}

#[tokio::test(flavor = "multi_thread")]
async fn closed_port_is_explained_in_english() {
    let reserved = tokio::net::TcpSocket::new_v4().unwrap();
    reserved.bind(([127, 0, 0, 1], 0).into()).unwrap();
    let mut r = Receiver::new("closed").await;
    r.port = reserved.local_addr().unwrap().port();
    let error = r.outcome("f.bin").await.unwrap_err();
    assert!(error.to_string().contains("could not reach the destination"), "{error}");
}

#[tokio::test(flavor = "multi_thread")]
async fn cancel_with_a_stuck_destination_does_not_wait_for_the_deadline() {
    let stuck = Arc::new(Notify::new());
    let addr = destination_that_stalls_saying(stuck.clone()).await;
    let source_path = Path::new(env!("CARGO_TARGET_TMPDIR")).join("failures-stuck.bin");
    std::fs::write(&source_path, vec![1u8; 64 * CHUNK]).unwrap();
    let cancel = no_cancellation();
    let trigger = cancel.clone();
    tokio::spawn(async move {
        stuck.notified().await;
        trigger.cancel();
    });
    let me = Identity::generate("sender");
    let source = PathSource(source_path.clone());
    let metrics = Metrics::off();
    let outgoing = send::send_source_with_deadlines(
        &me,
        &source,
        addr,
        pombo_correio_net::silence(),
        cancel,
        &metrics,
        0,
        &|_| Ok(()),
        Deadlines { reply: Duration::from_secs(1), ..Default::default() },
    );
    let outcome = timeout(Duration::from_secs(10), outgoing).await;
    let _ = std::fs::remove_file(&source_path);
    assert_eq!(outcome.expect("got stuck").unwrap(), send::Outcome::Cancelled);
}

async fn short_send(name: &str, addr: std::net::SocketAddr, size: usize) -> (bool, Vec<Event>) {
    let source_path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("failures-{name}.bin"));
    std::fs::write(&source_path, vec![1u8; size]).unwrap();
    let seen_devices: Arc<Mutex<Vec<Event>>> = Default::default();
    let guard = seen_devices.clone();
    let me = Identity::generate("sender");
    let source = PathSource(source_path.clone());
    let metrics = Metrics::off();
    let outgoing = send::send_source_with_deadlines(
        &me,
        &source,
        addr,
        Arc::new(move |e| guard.lock().unwrap().push(e)),
        no_cancellation(),
        &metrics,
        0,
        &|_| Ok(()),
        Deadlines {
            reply: Duration::from_secs(1),
            inactivity: Duration::from_millis(500),
            ..Default::default()
        },
    );
    let finished = timeout(Duration::from_secs(10), outgoing).await.is_ok();
    let _ = std::fs::remove_file(&source_path);
    let seen_devices = seen_devices.lock().unwrap().clone();
    (finished, seen_devices)
}

#[tokio::test(flavor = "multi_thread")]
async fn silent_destination_does_not_hold_the_sender() {
    let tcp_listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let addr = tcp_listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _opened = tcp_listener.accept().await;
        std::future::pending::<()>().await;
    });
    let (finished, _) = short_send("silent", addr, 1).await;
    assert!(finished, "the sender got stuck");
}

async fn destination_that_stalls() -> std::net::SocketAddr {
    destination_that_stalls_saying(Arc::new(Notify::new())).await
}

async fn destination_that_stalls_saying(stuck: Arc<Notify>) -> std::net::SocketAddr {
    destination_with_chunks(
        put(move |body: Body| async move {
            stuck.notify_one();
            std::future::pending::<()>().await;
            drop(body);
        }),
    )
    .await
}

async fn destination_with_chunks(chunks: axum::routing::MethodRouter) -> std::net::SocketAddr {
    let me = Identity::generate("stalled");
    let public = me.public();
    let app = Router::new()
        .route(pombo_correio_net::protocol::ROUTE_IDENTITY, get(move || async move { Json(public) }))
        .route(pombo_correio_net::protocol::ROUTE_KEY, common::a_daily_key_of(&me))
        .route(
            "/transfer",
            post(move |Json(offer): Json<pombo_correio_net::protocol::Offer>| async move {
                Json(Acceptance::signed(&me, &offer, 0, offer.session()))
            })
            .layer(DefaultBodyLimit::disable()),
        )
        .route("/transfer/{id}/chunks", chunks);
    let tcp_listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let addr = tcp_listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(tcp_listener, app).await });
    addr
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_the_destination_refuses_at_the_end_is_not_reported_as_sent() {
    let refuses = put(|_: axum::body::Bytes| async {
        (axum::http::StatusCode::INTERNAL_SERVER_ERROR, r#"{"code":"not_saved","detail":""}"#)
    });
    let (finished, events) = short_send("refused", destination_with_chunks(refuses).await, 100).await;
    assert!(finished);
    assert!(events.iter().any(failed), "{events:?}");
    assert!(!events.iter().any(|e| matches!(e, Event::Sent { .. })), "{events:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn destination_that_stops_reading_or_answering_ends_in_failed() {
    for (name, size) in [("no-reply", 100), ("no-read", 64 * CHUNK)] {
        let start = std::time::Instant::now();
        let (finished, seen_devices) = short_send(name, destination_that_stalls().await, size).await;
        assert!(finished, "{name}: the sender got stuck");
        assert!(start.elapsed() >= Duration::from_millis(950), "{name}: desistiu cedo demais");
        assert!(seen_devices.iter().any(failed), "{name}: no failure event");
    }
}

async fn send_it(r: &Receiver, target: &str, chunks: &[Vec<u8>]) -> Option<String> {
    let body = chunks.concat();
    let mut put = r.open_put(target, body.len()).await;
    let _ = put.write_all(&body).await;
    let mut state = [0u8; 12];
    put.read_exact(&mut state).await.ok()?;
    Some(String::from_utf8_lossy(&state).into_owned())
}

async fn partial_touched_after_the_offer(name: &str, breaks: impl Fn(&Path)) {
    let r = Receiver::new(name).await;
    let d = data(3 * CHUNK + 100, 31);
    let partial = r.partial("f.bin", &d);
    std::fs::write(&partial, &d[..CHUNK]).unwrap();
    let (target, chunks) = r.propose("f.bin", &d).await;
    assert!(target.ends_with("from=1"), "the offer should count the chunk on disk");
    age(&partial);
    breaks(&partial);
    if let Some(state) = send_it(&r, &target, &chunks[1..]).await {
        assert_eq!(state, "HTTP/1.1 400");
    }
    assert!(r.wait(failed).await);
    assert!(!r.dir().join("f.bin").exists(), "published a wrong file");
}

#[tokio::test(flavor = "multi_thread")]
async fn partial_deleted_after_the_offer_is_not_published() {
    partial_touched_after_the_offer("apagado", |p| std::fs::remove_file(p).unwrap()).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn partial_rewritten_after_the_offer_is_not_published() {
    partial_touched_after_the_offer("reescrito", |p| std::fs::write(p, vec![0u8; CHUNK]).unwrap()).await;
}

async fn partial_swapped_during_reception(name: &str, size: usize) {
    let r = Receiver::new(name).await;
    let d = data(3 * CHUNK, 32);
    let (target, chunks) = r.propose("f.bin", &d).await;
    let mut put = r.open_put(&target, chunks.iter().map(Vec::len).sum()).await;
    put.write_all(&chunks[0]).await.unwrap();
    let partial = r.partial("f.bin", &d);
    common::eventually("the first chunk on disk", || std::fs::metadata(&partial).map_or(0, |m| m.len()) >= CHUNK as u64)
        .await;
    std::fs::rename(&partial, r.root.join("levado")).unwrap();
    std::fs::write(&partial, vec![0u8; size]).unwrap();
    put.write_all(&chunks[1]).await.unwrap();
    put.write_all(&chunks[2]).await.unwrap();
    assert!(r.wait(failed).await, "reported as received a file other than the one it wrote");
    assert!(!r.dir().join("f.bin").exists(), "published a wrong file");
}

#[tokio::test(flavor = "multi_thread")]
async fn partial_swapped_midway_for_a_shorter_one_is_not_published() {
    partial_swapped_during_reception("swapped-short", CHUNK).await;
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn partial_swapped_midway_for_one_of_the_same_size_is_not_published() {
    partial_swapped_during_reception("swapped-equal", 3 * CHUNK).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_partials_name_is_not_a_received_file_name() {
    let r = Receiver::new("partial-name").await;
    let d = data(CHUNK + 100, 33);
    let own = r.partial("", &d);
    let name = own.file_name().unwrap().to_str().unwrap().to_string();
    r.send(&name, &d).await;
    assert!(!own.exists(), "a file with a partial file's name was left");
    equal(&r.dir().join(format!("{name}_")), &d);
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn symlink_in_place_of_the_partial_does_not_touch_the_target() {
    let r = Receiver::new("ligacao").await;
    let d = data(CHUNK + 100, 34);
    let foreign = r.root.join("foreign");
    std::fs::write(&foreign, b"do not touch").unwrap();
    std::os::unix::fs::symlink(&foreign, r.partial("f.bin", &d)).unwrap();
    r.send("f.bin", &d).await;
    equal(&foreign, b"do not touch");
    equal(&r.dir().join("f.bin"), &d);
}

struct OpensOnce(PathBuf, std::sync::atomic::AtomicBool);

impl pombo_correio_net::Source for OpensOnce {
    fn name(&self) -> String {
        "some.bin".into()
    }
    fn open(&self) -> std::io::Result<std::fs::File> {
        if self.1.swap(true, std::sync::atomic::Ordering::Relaxed) {
            return Err(std::io::ErrorKind::NotFound.into());
        }
        std::fs::File::open(&self.0)
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn file_that_vanishes_before_leaving_does_not_leave_the_send_open() {
    let r = Receiver::new("some").await;
    let source_path = r.root.join("some.bin");
    std::fs::write(&source_path, [1u8; 100]).unwrap();
    let seen_devices: Arc<Mutex<Vec<Event>>> = Default::default();
    let guard = seen_devices.clone();
    let outcome = common::send_source_patiently(
        &Identity::generate("sender"),
        &OpensOnce(source_path, Default::default()),
        ([127, 0, 0, 1], r.port).into(),
        Arc::new(move |e| guard.lock().unwrap().push(e)),
        no_cancellation(),
        &Metrics::off(),
        0,
        &|_| Ok(()),
    )
    .await;
    assert!(outcome.is_err());
    let seen_devices = seen_devices.lock().unwrap();
    assert!(!seen_devices.iter().any(|e| matches!(e, Event::Offer { .. })), "a send was left \"in progress\"");
}

#[tokio::test(flavor = "multi_thread")]
async fn offers_without_chunks_have_a_limit() {
    let r = Receiver::new("limite").await;
    let me = Identity::generate("sender");
    let make_offer = async |n: u64| {
        let manifest = Manifest::from_bytes("f.bin", &data(64, 1001 + 2 * n));
        let key = TransferKey::generate();
        let sealed = serde_json::to_vec(&manifest).unwrap();
        r.make_offer(&offer(&me, &key, &r.daily, &sealed)).await.status().as_u16()
    };
    for n in 0..32 {
        assert_eq!(make_offer(n).await, 200, "offer {n}");
    }
    assert_eq!(make_offer(32).await, 503);
    assert_eq!(make_offer(0).await, 200);
}

fn resumed_from(events: &[Event]) -> Option<(u32, u32)> {
    events.iter().find_map(|e| match e {
        Event::Offer { resume, total, .. } => Some((*resume, *total)),
        _ => None,
    })
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_already_here_does_not_cross_again_and_an_iteration_of_it_does() {
    let r = Receiver::new("already-here").await;
    let first = data(3 * CHUNK + 5, 7);
    r.send("report.pdf", &first).await;

    let (resume, total) = resumed_from(&r.send("report.pdf", &first).await).unwrap();
    assert_eq!(resume, total, "the same content crossed the network again");
    assert!(!r.dir().join("report (1).pdf").exists(), "the same content was saved twice");

    let iteration = data(first.len(), 8);
    let (resume, _) = resumed_from(&r.send("report.pdf", &iteration).await).unwrap();
    assert_eq!(resume, 0, "an iteration with the same name and size was taken for the file already here");
    equal(&r.dir().join("report.pdf"), &first);
    equal(&r.dir().join("report (1).pdf"), &iteration);

    let (resume, total) = resumed_from(&r.send("report.pdf", &iteration).await).unwrap();
    assert_eq!(resume, total, "the iteration, already here as report (1).pdf, crossed again");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_offer_sealed_to_the_identity_and_not_to_a_daily_key_is_refused() {
    let r = Receiver::new("identity-key").await;
    let (me, key) = (Identity::generate("sender"), TransferKey::generate());
    let sealed = serde_json::to_vec(&Manifest::from_bytes("f.bin", &data(100, 3))).unwrap();
    let to_identity = Offer::signed(&me, &key, &r.public.encrypting, Envelope::seal(&key, &r.public, Context::File), &sealed, 0);
    assert_eq!(r.make_offer(&to_identity).await.status().as_u16(), 403);
    let other_key = pombo_correio_core::xwing::XWingSecret::generate().public().clone();
    let to_a_key_not_held = offer(&me, &key, &other_key, &sealed);
    assert_eq!(r.make_offer(&to_a_key_not_held).await.status().as_u16(), 403);
    assert!(r.make_offer(&offer(&me, &key, &r.daily, &sealed)).await.status().is_success());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_daily_key_not_signed_by_the_destination_sends_nothing() {
    let (shown, signer) = (Identity::generate("shown"), Identity::generate("someone else"));
    let public = shown.public();
    let offers = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counted = offers.clone();
    let app = Router::new()
        .route(pombo_correio_net::protocol::ROUTE_IDENTITY, get(move || async move { Json(public) }))
        .route(pombo_correio_net::protocol::ROUTE_KEY, common::a_daily_key_of(&signer))
        .route(
            "/transfer",
            post(move || async move {
                counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                axum::http::StatusCode::IM_A_TEAPOT
            }),
        );
    let tcp_listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let addr = tcp_listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(tcp_listener, app).await });
    let source_path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("failures-unproven-key-{}.bin", std::process::id()));
    std::fs::write(&source_path, data(100, 5)).unwrap();
    let error = common::send_patiently(&Identity::generate("sender"), &source_path, addr, pombo_correio_net::silence(), no_cancellation(), &Metrics::off(), 0, &|_| Ok(()))
        .await
        .unwrap_err();
    let _ = std::fs::remove_file(&source_path);
    assert_eq!(format!("{error:#}"), pombo_correio_net::texts::KEY_NOT_PROVEN);
    assert_eq!(offers.load(std::sync::atomic::Ordering::SeqCst), 0, "an offer went out under an unproven key");
}
