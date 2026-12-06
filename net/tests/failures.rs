//! Failures midway through a reception.
//!
//! Each test asserts the correct behaviour when something goes wrong: a
//! broken partial file, a dropped connection, a side that goes silent, two
//! connections for the same file.
//!
//! All on loopback.
#![allow(clippy::disallowed_methods, reason = "os testes releem os ficheiros que eles próprios escreveram")]

mod common;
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
    chunk::{CHUNK_SIZE, ChunkHash, Manifest, merkle_root},
    crypto::{Envelope, TransferKey, seal_chunk, seal_manifest},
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

/// Transfer tests are not about acceptance: everyone is accepted.
fn accept_all() -> receive::Gatekeeper {
    Arc::new(|_| Ok(pombo_correio_net::trusted::Admission::Acceptance { previous_name: None }))
}

const CHUNK: usize = CHUNK_SIZE;

/// A running receiver, with its folder and the events it emitted.
struct Receiver {
    root: PathBuf,
    port: u16,
    public: PublicIdentity,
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

    /// `rejection`: presses cancel as soon as the offer arrives, as in the app.
    async fn with(name: &str, deadlines: Deadlines, rejection: bool) -> Self {
        let root = Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("falhas-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("received")).unwrap();

        let me = Identity::generate("recetor");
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
                record(e)
            }),
            cancellables,
            Metrics::in_dir(&root),
            deadlines,
            Arc::new(pombo_correio_net::family::Family::none()),
        ));

        let port = events.port().await;
        Self { root, port, public, events }
    }

    async fn wait(&self, wants: impl Fn(&Event) -> bool, seconds: u64) -> bool {
        timeout(Duration::from_secs(seconds), self.events.until_any("an event", wants)).await.is_ok()
    }

    fn received(&self) -> usize {
        self.events.all().iter().filter(|e| matches!(e, Event::Received { .. })).count()
    }

    /// How many times the receiver reread a partial file with good chunks.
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

    /// The partial file the receiver would use for this content.
    fn partial(&self, name: &str, data: &[u8]) -> PathBuf {
        let root = Manifest::from_bytes(name, data).root;
        self.dir().join(format!("{}.partial", hex::encode(root)))
    }

    /// Sends 100 bytes and returns the sender's outcome.
    async fn outcome(&self, name: &str) -> anyhow::Result<send::Outcome> {
        let source_path = self.root.join(name);
        std::fs::write(&source_path, [9u8; 100]).unwrap();
        send::send(
            &Identity::generate("emissor"),
            &source_path,
            ([127, 0, 0, 1], self.port).into(),
            pombo_correio_net::silence(),
            no_cancellation(),
            &Metrics::off(),
            0,
            &|_| Ok(()),
        )
        .await
    }

    /// Sends through the production path and requires the sender to report it as
    /// sent: if the file is then missing, it was a false success.
    async fn send(&self, name: &str, data: &[u8]) {
        let source_path = self.root.join("origem");
        std::fs::create_dir_all(&source_path).unwrap();
        std::fs::write(source_path.join(name), data).unwrap();
        let seen_devices: Arc<Mutex<Vec<Event>>> = Default::default();
        let guard = seen_devices.clone();
        let before = self.received();
        send::send(
            &Identity::generate("emissor"),
            &source_path.join(name),
            ([127, 0, 0, 1], self.port).into(),
            Arc::new(move |e| guard.lock().unwrap().push(e)),
            no_cancellation(),
            &Metrics::off(),
            0,
            &|_| Ok(()),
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
    }

    async fn make_offer(&self, offer: &Offer) -> reqwest::Response {
        reqwest::Client::new()
            .post(format!("http://127.0.0.1:{}/transfer", self.port))
            .json(offer)
            .send()
            .await
            .unwrap()
    }

    /// Makes an offer and returns how many chunks the receiver says it already
    /// has.
    #[cfg(unix)]
    async fn have(&self, name: &str, data: &[u8]) -> u32 {
        let (target, _) = self.propose(name, data).await;
        let from = target.split("from=").nth(1).unwrap();
        from.split('&').next().unwrap().parse().unwrap()
    }

    /// Only makes the offer and returns the `PUT` path and the already sealed
    /// chunks, so the test controls it by hand.
    async fn propose(&self, name: &str, data: &[u8]) -> (String, Vec<Vec<u8>>) {
        self.propose_from(&Identity::generate("emissor"), name, data).await
    }

    async fn propose_from(&self, me: &Identity, name: &str, data: &[u8]) -> (String, Vec<Vec<u8>>) {
        let manifest = Manifest::from_bytes(name, data);
        let key = TransferKey::generate();
        let sealed = seal_manifest(&key, &serde_json::to_vec(&manifest).unwrap());
        let reply = self.make_offer(&offer(me, &key, &self.public, sealed)).await;
        let accepted: Acceptance = reply.json().await.unwrap();
        let chunks = data
            .chunks(CHUNK)
            .enumerate()
            .map(|(i, b)| seal_chunk(&key, i as u32, b))
            .collect();
        let target = format!("{}/chunks?from={}&session={}", accepted.id, accepted.have, accepted.session);
        (target, chunks)
    }

    /// Opens a raw `PUT`, with the announced size and no body yet.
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

fn offer(me: &Identity, key: &TransferKey, to: &PublicIdentity, sealed: Vec<u8>) -> Offer {
    Offer {
        version: VERSION,
        from: me.public(),
        envelope: Envelope::seal(key, to).unwrap(),
        signature: me.sign(&sealed),
        sealed_manifest: sealed,
        reply_port: 0,
    }
}

/// Bytes that do not repeat from chunk to chunk, so a shift is noticed.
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
            x as u8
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

// --- Controls: they must pass ------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn partial_with_another_files_content_does_not_contaminate() {
    let r = Receiver::new("alheio").await;
    let d = data(2 * CHUNK + 100, 20);
    // Larger than the file, and without a single usable chunk.
    std::fs::write(r.partial("f.bin", &d), data(4 * CHUNK, 21)).unwrap();
    r.send("f.bin", &d).await;
    equal(&r.dir().join("f.bin"), &d);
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
    // Only the offer: the manifest of a large file must fit in the request.
    let r = Receiver::new("grande").await;
    let me = Identity::generate("emissor");
    let chunks = vec![ChunkHash([7; 32]); 20 * 1024];
    let manifest = Manifest {
        name: "filme.mkv".into(),
        size: chunks.len() as u64 * CHUNK as u64,
        chunk_size: CHUNK as u32,
        root: merkle_root(&chunks),
        chunks,
    };
    let key = TransferKey::generate();
    let sealed = seal_manifest(&key, &serde_json::to_vec(&manifest).unwrap());
    let reply = r.make_offer(&offer(&me, &key, &r.public, sealed)).await;
    assert_eq!(reply.status(), 200, "{}", reply.text().await.unwrap());
}

/// An offer that passes the gate but finds no room (`cheio`: 32 in progress)
/// did not end in accepted work: it spends its token, so repeating it runs
/// into the per-address limit (503 with `Retry-After`) instead of going on
/// forever (review P8).
#[tokio::test(flavor = "multi_thread")]
async fn an_offer_without_room_spends_its_token() {
    let r = Receiver::new("sem-lugar").await;
    let me = Identity::generate("emissor");
    let make = |i: u32| {
        let key = TransferKey::generate();
        let manifest = Manifest::from_bytes(format!("f{i}"), &i.to_le_bytes());
        let sealed = seal_manifest(&key, &serde_json::to_vec(&manifest).unwrap());
        offer(&me, &key, &r.public, sealed)
    };
    // 32 accepted offers, left pending: they fill the table and give their
    // tokens back.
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
    let me = Identity::generate("emissor");
    let key = TransferKey::generate();
    let manifest = Manifest::from_bytes("f.bin", b"ola");
    let sealed = seal_manifest(&key, &serde_json::to_vec(&manifest).unwrap());
    for version in [0, VERSION + 1] {
        let mut o = offer(&me, &key, &r.public, sealed.clone());
        o.version = version;
        let reply = r.make_offer(&o).await;
        assert_eq!(reply.status(), 426);
        // Rejection by code, so each side shows it in its own language.
        let body: pombo_correio_net::protocol::RejectionBody = reply.json().await.unwrap();
        assert_eq!(body.code, pombo_correio_net::protocol::Rejection::DifferentVersion);
    }
    assert!(!r.events.any(|e| matches!(e, Event::Offer { .. })));
}

// --- Failures -----------------------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn partial_with_half_a_chunk_extra_arrives_identical() {
    // What is left after a full disk or a power cut midway through a chunk.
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

/// Repeating the offer costs its sender little; rereading the partial file on
/// each one would cost the receiver a lot.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn repeated_offers_do_not_reread_an_unchanged_partial() {
    let r = Receiver::new("releitura").await;
    let d = data(2 * CHUNK + 100, 31);
    std::fs::write(r.partial("f.bin", &d), &d[..CHUNK]).unwrap();
    age(&r.partial("f.bin", &d));
    for _ in 0..5 {
        assert_eq!(r.have("f.bin", &d).await, 1);
    }
    assert_eq!(r.checks(), 1);
    // And what is remembered still serves to receive the rest.
    r.send("f.bin", &d).await;
    equal(&r.dir().join("f.bin"), &d);
    assert_eq!(r.checks(), 1);
}

/// The modification time is restored; the status change time is not.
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
    let r = Receiver::new("nome").await;
    let (a, b) = (data(1000, 7), data(1000, 8));
    r.send("foto.jpg", &a).await;
    r.send("foto.jpg", &b).await;
    let saved: Vec<Vec<u8>> = std::fs::read_dir(r.dir())
        .unwrap()
        .map(|f| std::fs::read(f.unwrap().path()).unwrap())
        .collect();
    assert!(saved.contains(&b), "the second did not arrive");
    assert!(saved.contains(&a), "the first one was deleted");
    // Repeating one of them does not create a third.
    r.send("foto.jpg", &b).await;
    r.send("foto.jpg", &a).await;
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
    // The cut only counts after the first chunk is on disk.
    let partial = r.partial("f.bin", &d);
    common::eventually("the first chunk on disk", || std::fs::metadata(&partial).map_or(0, |m| m.len()) >= CHUNK as u64)
        .await;
    drop(put);
    assert!(r.wait(failed, 5).await, "the card would be stuck \"in progress\"");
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
    assert!(r.wait(failed, 5).await, "the card would be stuck \"in progress\"");
}

#[tokio::test(flavor = "multi_thread")]
async fn two_simultaneous_sends_do_not_corrupt() {
    let r = Receiver::new("duplo").await;
    let d = data(3 * CHUNK, 11);
    let (target, chunks) = r.propose("f.bin", &d).await;
    let total: usize = chunks.iter().map(Vec::len).sum();
    // Both open with the partial file empty, so both pass the check.
    let mut a = r.open_put(&target, total).await;
    let mut b = r.open_put(&target, total).await;
    // A correct receiver rejects one of them at once; the other carries on. It
    // waits for the rejection, not a fixed time: with the machine busy it
    // arrives later.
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
    // A correct receiver already rejected the second and may close its connection.
    let _ = b.write_all(&chunks[0]).await;
    a.write_all(&chunks[1]).await.unwrap();
    a.write_all(&chunks[2]).await.unwrap();
    assert!(r.wait(|e| matches!(e, Event::Received { .. }), 5).await);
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
    assert!(r.wait(failed, 5).await, "the receiver waited forever");
    drop(put);
}

fn cancelled(e: &Event) -> bool {
    matches!(e, Event::Cancelled { .. })
}

#[tokio::test(flavor = "multi_thread")]
async fn offer_without_chunks_expires() {
    let deadlines = Deadlines { pending_offer: Duration::from_millis(500), ..Default::default() };
    let r = Receiver::with_deadlines("expira", deadlines).await;
    let (target, chunks) = r.propose("f.bin", &data(100, 13)).await;
    assert!(r.wait(failed, 5).await, "the card would wait forever");
    // Arriving late no longer counts.
    let mut put = r.open_put(&target, chunks[0].len()).await;
    let mut reply = [0u8; 12];
    put.read_exact(&mut reply).await.unwrap();
    assert_eq!(&reply, b"HTTP/1.1 400");
}

/// Sends a cancellation notice; returns the HTTP status.
async fn notify(r: &Receiver, id: &str, session: &str, notice: Option<&Cancellation>) -> u16 {
    let request = reqwest::Client::new().post(format!("http://127.0.0.1:{}/cancel/{id}?session={session}", r.port));
    let request = match notice {
        Some(a) => request.json(a),
        None => request,
    };
    request.send().await.unwrap().status().as_u16()
}

#[tokio::test(flavor = "multi_thread")]
async fn only_the_sender_cancels_the_offer_and_by_signing() {
    let r = Receiver::new("pendente").await;
    let sender = Identity::generate("emissor");
    let (target, _) = r.propose_from(&sender, "f.bin", &data(100, 14)).await;
    let id = target.split('/').next().unwrap();
    let session = target.split("session=").nth(1).unwrap();

    // Unsigned, or signed by someone who saw the identifier and the session.
    assert_ne!(notify(&r, id, session, None).await, 200);
    let intruder = sign_cancellation(&Identity::generate("intruso"), Side::Sending, id, session);
    assert_eq!(notify(&r, id, session, Some(&intruder)).await, 403);
    // A notice from the receiver does not work as if it came from the sender.
    let reversed = sign_cancellation(&sender, Side::Reception, id, session);
    assert_eq!(notify(&r, id, session, Some(&reversed)).await, 403);
    // From the sender, but for another session: there is nothing to stop.
    let other = sign_cancellation(&sender, Side::Sending, id, "00");
    assert_eq!(notify(&r, id, "00", Some(&other)).await, 200);
    common::nothing_within(Duration::from_millis(100)).await;
    assert!(!r.events.any(cancelled), "a fake notice closed the offer");

    let right = sign_cancellation(&sender, Side::Sending, id, session);
    assert_eq!(notify(&r, id, session, Some(&right)).await, 200);
    assert!(r.wait(cancelled, 5).await);
}

/// The receiver's button on an offer that has no chunks yet closes the card
/// at once, not only at the end of the offer's deadline (60 s).
#[tokio::test(flavor = "multi_thread")]
async fn the_button_on_a_pending_offer_closes_at_once() {
    let r = Receiver::with("botao-pendente", Deadlines::default(), true).await;
    let (target, chunks) = r.propose_from(&Identity::generate("emissor"), "f.bin", &data(100, 16)).await;
    assert!(r.wait(cancelled, 2).await, "the card waited for the deadline");
    // If the notice was lost, the `PUT` that may still come gets 409, which the
    // sender reads as a cancellation; and the card does not get a second
    // "cancelled".
    assert_eq!(send_it(&r, &target, &chunks).await.as_deref(), Some("HTTP/1.1 409"));
    common::nothing_within(Duration::from_millis(200)).await;
    assert_eq!(r.events.all().iter().filter(|e| cancelled(e)).count(), 1);
    assert!(!r.dir().join("f.bin").exists());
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

    let me = Identity::generate("outro");
    let key = TransferKey::generate();
    let manifest = serde_json::to_vec(&Manifest::from_bytes("f.bin", &d)).unwrap();
    let o = offer(&me, &key, &r.public, seal_manifest(&key, &manifest));
    assert_eq!(r.make_offer(&o).await.status(), 423);

    put.write_all(&chunks[1]).await.unwrap();
    assert!(r.wait(|e| matches!(e, Event::Received { .. }), 5).await);
    equal(&r.dir().join("f.bin"), &d);
    assert!(!r.events.any(failed));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_larger_file_with_the_same_beginning_does_not_count_as_equal() {
    let r = Receiver::new("principio").await;
    let d = data(1000, 31);
    let largest = [&d[..], b"mais"].concat();
    std::fs::write(r.dir().join("foto.jpg"), &largest).unwrap();
    r.send("foto.jpg", &d).await;
    equal(&r.dir().join("foto.jpg"), &largest);
    equal(&r.dir().join("foto (1).jpg"), &d);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_last_progress_covers_the_whole_file() {
    let r = Receiver::new("progresso").await;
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
async fn wrong_session_does_not_touch_the_offer() {
    let r = Receiver::new("sessao").await;
    let d = data(100, 30);
    let (target, chunks) = r.propose("f.bin", &d).await;
    let fake = target.replace("session=", "session=00");
    let mut intruder = r.open_put(&fake, chunks[0].len()).await;
    let mut reply = [0u8; 12];
    intruder.read_exact(&mut reply).await.unwrap();
    assert_eq!(&reply, b"HTTP/1.1 423");
    // The offer stays up for whoever made it.
    let mut put = r.open_put(&target, chunks[0].len()).await;
    put.write_all(&chunks[0]).await.unwrap();
    assert!(r.wait(|e| matches!(e, Event::Received { .. }), 5).await);
    equal(&r.dir().join("f.bin"), &d);
}

#[tokio::test(flavor = "multi_thread")]
async fn cancel_by_the_receiver_arrives_as_cancellation_not_failure() {
    let r = Receiver::with("cancela", Deadlines::default(), true).await;
    assert_eq!(r.outcome("f.bin").await.unwrap(), send::Outcome::Cancelled);
    assert!(r.wait(cancelled, 5).await);
}

#[tokio::test(flavor = "multi_thread")]
async fn closed_port_is_explained_in_portuguese() {
    let port = {
        let s = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        s.local_addr().unwrap().port()
    };
    let mut r = Receiver::new("fechada").await;
    r.port = port;
    let error = r.outcome("f.bin").await.unwrap_err();
    assert!(error.to_string().contains("não consegui falar com o destino"), "{error}");
}

#[tokio::test(flavor = "multi_thread")]
async fn cancel_with_a_stuck_destination_does_not_wait_for_the_deadline() {
    let stuck = Arc::new(Notify::new());
    let addr = destination_that_stalls_saying(64 * CHUNK, stuck.clone()).await;
    let source_path = Path::new(env!("CARGO_TARGET_TMPDIR")).join("falhas-encravado.bin");
    std::fs::write(&source_path, vec![1u8; 64 * CHUNK]).unwrap();
    let cancel = no_cancellation();
    let trigger = cancel.clone();
    tokio::spawn(async move {
        stuck.notified().await;
        trigger.cancel();
    });
    let me = Identity::generate("emissor");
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

/// Sends `size` bytes to `addr` with short deadlines, and says what was seen.
async fn short_send(name: &str, addr: std::net::SocketAddr, size: usize) -> (bool, Vec<Event>) {
    let source_path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("falhas-{name}.bin"));
    std::fs::write(&source_path, vec![1u8; size]).unwrap();
    let seen_devices: Arc<Mutex<Vec<Event>>> = Default::default();
    let guard = seen_devices.clone();
    let me = Identity::generate("emissor");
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
    // Accepts the connection and never answers.
    let tcp_listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let addr = tcp_listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _opened = tcp_listener.accept().await;
        std::future::pending::<()>().await;
    });
    let (finished, _) = short_send("mudo", addr, 1).await;
    assert!(finished, "the sender got stuck");
}

/// A destination that accepts the offer and then ignores the chunks. It
/// accepts with the right root (that of a file of `size` bytes set to 1,
/// which the tests send), or the sender rejects the `Acceptance` before
/// sending anything.
async fn destination_that_stalls(size: usize) -> std::net::SocketAddr {
    destination_that_stalls_saying(size, Arc::new(Notify::new())).await
}

async fn destination_that_stalls_saying(size: usize, stuck: Arc<Notify>) -> std::net::SocketAddr {
    let public = Identity::generate("encravado").public();
    let id = hex::encode(Manifest::from_bytes("f", &vec![1u8; size]).root);
    let app = Router::new()
        .route("/identity", get(move || async move { Json(public) }))
        .route(
            "/transfer",
            post(move || async move { Json(Acceptance { version: VERSION, id, have: 0, session: "ab".into() }) })
            .layer(DefaultBodyLimit::disable()),
        )
        .route(
            "/transfer/{id}/chunks",
            put(move |body: Body| async move {
                stuck.notify_one();
                std::future::pending::<()>().await;
                drop(body);
            }),
        );
    let tcp_listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let addr = tcp_listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(tcp_listener, app).await });
    addr
}

#[tokio::test(flavor = "multi_thread")]
async fn destination_that_stops_reading_or_answering_ends_in_failed() {
    // Small: everything goes out and the reply never comes. Large: it jams
    // midway.
    for (name, size) in [("sem-resposta", 100), ("sem-ler", 64 * CHUNK)] {
        let start = std::time::Instant::now();
        let (finished, seen_devices) = short_send(name, destination_that_stalls(size).await, size).await;
        assert!(finished, "{name}: the sender got stuck");
        // The sender holds out twice the receiver's deadline (here 500 ms), so the
        // other side's explanation arrives first.
        assert!(start.elapsed() >= Duration::from_millis(950), "{name}: desistiu cedo demais");
        assert!(seen_devices.iter().any(failed), "{name}: no failure event");
    }
}

// --- The partial file changes under the receiver's feet ---------------------

/// Sends the chunks all at once and returns the reply's status line, if it
/// arrives: the receiver rejects without reading the body, and on Windows
/// that cuts the connection before the reply is read.
async fn send_it(r: &Receiver, target: &str, chunks: &[Vec<u8>]) -> Option<String> {
    let body = chunks.concat();
    let mut put = r.open_put(target, body.len()).await;
    // The receiver may reject and close before the whole body goes out.
    let _ = put.write_all(&body).await;
    let mut state = [0u8; 12];
    put.read_exact(&mut state).await.ok()?;
    Some(String::from_utf8_lossy(&state).into_owned())
}

/// There is a good chunk on disk, the offer counts on it, and `breaks`
/// touches the partial file before the rest arrive. Nothing may be
/// published.
async fn partial_touched_after_the_offer(name: &str, breaks: impl Fn(&Path)) {
    let r = Receiver::new(name).await;
    let d = data(3 * CHUNK + 100, 31);
    let partial = r.partial("f.bin", &d);
    std::fs::write(&partial, &d[..CHUNK]).unwrap();
    let (target, chunks) = r.propose("f.bin", &d).await;
    assert!(target.contains("from=1&"), "the offer should count the chunk on disk");
    age(&partial);
    breaks(&partial);
    if let Some(state) = send_it(&r, &target, &chunks[1..]).await {
        assert_eq!(state, "HTTP/1.1 400");
    }
    assert!(r.wait(failed, 5).await);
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

/// Swaps the partial file for another file, of `size` bytes, with chunks
/// already arriving.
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
    assert!(r.wait(failed, 5).await, "reported as received a file other than the one it wrote");
    assert!(!r.dir().join("f.bin").exists(), "published a wrong file");
}

#[tokio::test(flavor = "multi_thread")]
async fn partial_swapped_midway_for_a_shorter_one_is_not_published() {
    partial_swapped_during_reception("trocado-curto", CHUNK).await;
}

// On Windows only the size gives away the swap.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn partial_swapped_midway_for_one_of_the_same_size_is_not_published() {
    partial_swapped_during_reception("trocado-igual", 3 * CHUNK).await;
}

/// The sender picks the name, and may pick a partial file's: its own (the
/// file was deleted and reported as received) or another transfer's.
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
    let foreign = r.root.join("alheio");
    std::fs::write(&foreign, b"nao mexer").unwrap();
    std::os::unix::fs::symlink(&foreign, r.partial("f.bin", &d)).unwrap();
    r.send("f.bin", &d).await;
    equal(&foreign, b"nao mexer");
    equal(&r.dir().join("f.bin"), &d);
}

/// Opens once (for the manifest) and fails when it is time to send.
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
    let outcome = send::send_source(
        &Identity::generate("emissor"),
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
    // A card opened by the offer would have to be closed; without an offer there
    // is no card.
    let seen_devices = seen_devices.lock().unwrap();
    assert!(!seen_devices.iter().any(|e| matches!(e, Event::Offer { .. })), "a send was left \"in progress\"");
}

#[tokio::test(flavor = "multi_thread")]
async fn offers_without_chunks_have_a_limit() {
    let r = Receiver::new("limite").await;
    let me = Identity::generate("emissor");
    let make_offer = async |n: u64| {
        let manifest = Manifest::from_bytes("f.bin", &data(64, 1001 + 2 * n)); // odd seeds: different data
        let key = TransferKey::generate();
        let sealed = seal_manifest(&key, &serde_json::to_vec(&manifest).unwrap());
        r.make_offer(&offer(&me, &key, &r.public, sealed)).await.status().as_u16()
    };
    for n in 0..32 {
        assert_eq!(make_offer(n).await, 200, "oferta {n}");
    }
    assert_eq!(make_offer(32).await, 503);
    // Repeating one that is already waiting does not count as new.
    assert_eq!(make_offer(0).await, 200);
}
