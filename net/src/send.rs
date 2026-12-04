//! The sender's side.

use anyhow::{Context, Result, bail};
use pombo_correio_core::{
    chunk::Manifest,
    crypto::{Envelope, TransferKey, seal_chunk, seal_manifest},
    identity::{Identity, PublicIdentity},
};
use tokio::io::{AsyncReadExt, AsyncSeekExt};

use std::{
    sync::{Arc, Mutex, atomic::Ordering::Relaxed},
    time::{Duration, Instant},
};

use crate::{
    Cancel, Event, Listener, Deadlines,
    protocol::{Acceptance, Offer, Rejection, RejectionBody, VERSION},
    texts,
};

/// Turns a network error into a sentence someone without technical knowledge
/// understands. The raw `reqwest` error ("error sending request for url
/// ...") says nothing to someone who only wants to know whether the file
/// arrived.
fn friendly(e: &reqwest::Error) -> String {
    if e.is_connect() {
        texts::NO_CONNECTION.into()
    } else if e.is_timeout() {
        texts::TOOK.into()
    } else {
        // Midway through an upload, a dropped connection may be the network or the
        // other side cancelling; HTTP cannot tell them apart. The message is neutral
        // and invites resuming, which is safe: the partial file stayed on the other
        // side.
        texts::CONNECTION_ENDED.into()
    }
}

/// What the destination answered in a rejection: the code, if it brings one;
/// an old app only sends text, and then that is what is shown.
async fn rejection_of(reply: reqwest::Response) -> (Option<Rejection>, String) {
    read_rejection(&reply.text().await.unwrap_or_default())
}

fn read_rejection(body: &str) -> (Option<Rejection>, String) {
    match serde_json::from_str::<RejectionBody>(body) {
        Ok(r) => (Some(r.code), texts::for_sender(r.code).into()),
        Err(_) if body.trim().is_empty() => (None, texts::for_sender(Rejection::UnknownCode).into()),
        Err(_) => (None, crate::readable(body)),
    }
}

/// The proposal was rejected because the destination does not accept this
/// device yet: by the code, or by the code-less 401 of an app from before the
/// codes.
fn is_awaiting_acceptance(state: u16, code: Option<Rejection>) -> bool {
    code == Some(Rejection::NotYetAccepted) || (code.is_none() && state == 401)
}

/// An `Acceptance` must match what was offered: the same root, no more chunks
/// than the file has, and a session that can go in a URL. Otherwise it is a
/// lying destination or a forged reply, and saying "sent" would be false.
/// The legitimate "I already have everything" is left out; only a signed
/// receipt tells it apart from a lie (enviar-3).
fn verify_acceptance(accepted: &Acceptance, manifest: &Manifest) -> Result<()> {
    if accepted.version != VERSION {
        bail!(texts::for_sender(Rejection::DifferentVersion));
    }
    let good_session = accepted.session.len() <= 64 && accepted.session.chars().all(|c| c.is_ascii_hexdigit());
    if accepted.id != hex::encode(manifest.root) || accepted.have > manifest.expected_chunks() || !good_session {
        bail!(texts::INVALID_ACCEPTANCE);
    }
    Ok(())
}

#[cfg(test)]
mod rejection_tests {
    use super::*;

    #[test]
    fn a_401_without_a_code_is_awaiting_acceptance_as_in_old_apps() {
        // With the new code, with the previous version's text, with no body at all.
        assert!(is_awaiting_acceptance(401, Some(Rejection::NotYetAccepted)));
        assert!(is_awaiting_acceptance(401, read_rejection("o destino ainda não aceitou este aparelho").0));
        assert!(is_awaiting_acceptance(401, read_rejection("").0));
        // Another code wins, even with 401; and another status without a code does
        // not count.
        assert!(!is_awaiting_acceptance(401, Some(Rejection::Revoked)));
        assert!(!is_awaiting_acceptance(403, None));
    }

    /// Tripwire: the 401 is compatibility debt (RFC 9110 reserves it for
    /// credentials and requires `WWW-Authenticate`). It only lives until the
    /// one-time reinstall, which changes the protocol version. When this test
    /// fails, the 401 goes (it becomes 403, with the code) and this test with it.
    #[test]
    fn the_old_401_goes_at_the_reinstall() {
        assert_eq!(VERSION, 2, "the version changed: this is the reinstall; remove the \"awaiting acceptance\" 401 (PLANO, Transição)");
    }

    #[test]
    fn an_acceptance_that_does_not_match_the_offer_is_rejected() {
        let manifest = Manifest::from_reader("f", std::io::Cursor::new(vec![1u8; 3 << 20])).unwrap();
        let good = Acceptance {
            version: VERSION,
            id: hex::encode(manifest.root),
            have: 1,
            session: "ab".repeat(16),
        };
        verify_acceptance(&good, &manifest).unwrap();
        // "I already have everything" passes (without a receipt, it cannot be told
        // from a lie).
        let total = manifest.expected_chunks();
        verify_acceptance(&Acceptance { have: total, session: String::new(), ..good.clone() }, &manifest).unwrap();
        for bad in [
            Acceptance { have: total + 1, ..good.clone() },
            Acceptance { id: "nao-e-a-raiz".into(), ..good.clone() },
            Acceptance { session: "../../x".into(), ..good.clone() },
            Acceptance { version: VERSION + 1, ..good.clone() },
        ] {
            assert!(verify_acceptance(&bad, &manifest).is_err(), "passou: {bad:?}");
        }
    }

    #[test]
    fn shows_the_codes_text_and_copes_with_old_and_new_apps() {
        let (c, t) = read_rejection(r#"{"codigo":"ocupado","detalhe":"x"}"#);
        assert_eq!((c, t.as_str()), (Some(Rejection::Busy), texts::for_sender(Rejection::Busy)));
        // Newer: a code this one does not know.
        assert_eq!(read_rejection(r#"{"codigo":"de_amanha"}"#).0, Some(Rejection::UnknownCode));
        // Older: text only, shown cleaned.
        assert_eq!(read_rejection("assinatura inválida\u{1b}[2J"), (None, "assinatura inválida?[2J".into()));
        assert_eq!(read_rejection("").1, texts::for_sender(Rejection::UnknownCode));
    }
}

/// How a transfer that got as far as being proposed ended. Errors before the
/// proposal (connecting, opening the file, being rejected) come as `Err`.
///
/// Whoever has an interface learns from the events; this is for those who
/// need a result, like the terminal's exit code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Sent,
    Cancelled,
    Failed,
}

/// Reads from `inner` until `cancel` is set; from then on, it errors.
struct CancellableReader<R> {
    inside: R,
    cancel: Cancel,
}

impl<R: std::io::Read> std::io::Read for CancellableReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.cancel.load(Relaxed) {
            return Err(std::io::Error::other("cancelado"));
        }
        self.inside.read(buf)
    }
}

/// Decides whether it may encrypt for the identity the destination presented.
/// In production it is [`crate::destinations::Destinations::verify`]; an
/// `Err` stops the send before anything goes out.
pub type Gatekeeper<'a> = &'a (dyn Fn(&PublicIdentity) -> Result<()> + Sync);

/// The destination has not accepted this device yet. Nothing went out; once
/// it accepts, the send is repeated.
#[derive(Debug, Clone)]
pub struct NotYetAccepted {
    pub destination: PublicIdentity,
}

impl std::fmt::Display for NotYetAccepted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "«{}» ainda não aceitou este aparelho", crate::displayable(&self.destination.label))
    }
}

impl std::error::Error for NotYetAccepted {}

/// When the send last made progress.
struct Pulse {
    last: Instant,
    /// Everything has gone out: what is missing is the reply.
    all_left: bool,
}

/// Only returns when the send should be given up: nothing has moved for too
/// long, or it was cancelled and the request is still stuck.
async fn no_progress(
    pulse: &Mutex<Pulse>,
    cancel: &Cancel,
    sending: Duration,
    at_end: Duration,
    after_cancel: Duration,
) {
    let slice = Duration::from_millis(100).min(sending / 4);
    let mut cancelled_since = None;
    loop {
        tokio::time::sleep(slice).await;
        {
            let p = pulse.lock().unwrap();
            let limit = if p.all_left { at_end } else { sending };
            if p.last.elapsed() >= limit {
                return;
            }
        }
        if cancel.load(Relaxed)
            && cancelled_since.get_or_insert_with(Instant::now).elapsed() >= after_cancel
        {
            return;
        }
    }
}

/// Pins down the type of the stream the macro produces.
///
/// `try_stream!` does not allow annotating types and `wrap_stream` is too
/// generic to infer them. A typed identity function solves it at no cost.
fn type_it<S: futures_util::Stream<Item = std::io::Result<bytes::Bytes>>>(s: S) -> S {
    s
}

/// Reads a whole chunk, insisting until it is full.
///
/// The same care as for the manifest: `read` may return less than requested
/// without being at the end. Without this, chunks would come out with sizes
/// that do not match the manifest and nothing would open on the other side.
async fn read_chunk<R: AsyncReadExt + Unpin>(r: &mut R, buf: &mut [u8]) -> std::io::Result<usize> {
    let mut full = 0;
    while full < buf.len() {
        match r.read(&mut buf[full..]).await? {
            0 => break,
            n => full += n,
        }
    }
    Ok(full)
}

/// Sends a file identified by a path on disk (desktop, CLI).
///
/// Thin wrapper over [`send_source`]: it only wraps the path in a
/// [`crate::PathSource`]. It exists so the long-standing callers do not
/// change.
#[allow(clippy::too_many_arguments)]
pub async fn send(
    me: &Identity,
    file: &std::path::Path,
    destination: std::net::SocketAddr,
    listener: Listener,
    cancel: Cancel,
    metrics: &crate::Metrics,
    reply_port: u16,
    gatekeeper: Gatekeeper<'_>,
) -> Result<Outcome> {
    let source = crate::PathSource(file.to_owned());
    send_source(me, &source, destination, listener, cancel, metrics, reply_port, gatekeeper).await
}

/// Sends whatever a [`crate::Source`] describes: on Android, a `content://`
/// URI; on desktop, a path.
#[allow(clippy::too_many_arguments)]
pub async fn send_source(
    me: &Identity,
    source: &dyn crate::Source,
    destination: std::net::SocketAddr,
    listener: Listener,
    cancel: Cancel,
    metrics: &crate::Metrics,
    reply_port: u16,
    gatekeeper: Gatekeeper<'_>,
) -> Result<Outcome> {
    let deadlines = Deadlines::default();
    send_source_with_deadlines(me, source, destination, listener, cancel, metrics, reply_port, gatekeeper, deadlines).await
}

/// Like [`send_source`], with deadlines chosen by the caller.
#[allow(clippy::too_many_arguments)]
pub async fn send_source_with_deadlines(
    me: &Identity,
    source: &dyn crate::Source,
    destination: std::net::SocketAddr,
    listener: Listener,
    cancel: Cancel,
    metrics: &crate::Metrics,
    reply_port: u16,
    gatekeeper: Gatekeeper<'_>,
    deadlines: Deadlines,
) -> Result<Outcome> {
    // The `Display` of an IPv6 address already brings the square brackets the
    // URL requires, so it needs no special handling.
    let base = format!("http://{destination}");

    // No overall timeout: a large file takes as long as it takes. Deadlines are
    // per phase.
    let client = reqwest::Client::builder()
        .connect_timeout(deadlines.link)
        .build()?;

    // The receiver publishes its public key; that is what the transfer key gets
    // wrapped for.
    let theirs: PublicIdentity = client
        .get(format!("{base}/identidade"))
        .timeout(deadlines.reply)
        .send()
        .await
        .context("não consegui falar com o destino")?
        .json()
        .await?;

    // Before sealing anything, and on this very identity: that is what the key
    // gets wrapped for. Rejected here, the destination has seen no more than
    // the identity request.
    gatekeeper(&theirs)?;
    listener(Event::Destination { who: theirs.clone() });

    // Only now is the whole file read for the manifest, which does not depend on
    // the destination: for a large file, reading earlier delayed the
    // confirmation request.
    let name = source.name();
    let opened = source.open().context("não consegui abrir o ficheiro a enviar")?;
    // A file that is too large is reported at once, without reading all of it.
    if opened.metadata().is_ok_and(|m| !Manifest::fits(m.len())) {
        bail!("o ficheiro tem mais de 128 GiB: não se envia");
    }
    // Hashing reads the whole file: off the executor, and stopping if cancelled
    // (there is no card yet, but the send can already be cancelled).
    let reader = CancellableReader { inside: opened, cancel: cancel.clone() };
    let n = name.clone();
    let summary = tokio::task::spawn_blocking(move || Manifest::from_reader(&n, reader)).await?;
    if cancel.load(Relaxed) {
        listener(Event::Cancelled { id: String::new() });
        return Ok(Outcome::Cancelled);
    }
    let manifest = summary?;

    let key = TransferKey::generate();
    let sealed_manifest = seal_manifest(&key, &serde_json::to_vec(&manifest)?);

    let offer = Offer {
        version: VERSION,
        from: me.public(),
        envelope: Envelope::seal(&key, &theirs)?,
        signature: me.sign(&sealed_manifest),
        sealed_manifest,
        reply_port,
    };

    // Before replying, the receiver checks what it already has of this file.
    let reply = client
        .post(format!("{base}/transferencia"))
        .timeout(deadlines.reply + deadlines.disk_slack(manifest.size))
        .json(&offer)
        .send()
        .await
        .map_err(|e| anyhow::anyhow!(friendly(&e)))?;

    if !reply.status().is_success() {
        let state = reply.status().as_u16();
        let (code, text) = rejection_of(reply).await;
        if is_awaiting_acceptance(state, code) {
            return Err(NotYetAccepted { destination: theirs }.into());
        }
        bail!("{text}");
    }
    let accepted: Acceptance = reply.json().await?;
    verify_acceptance(&accepted, &manifest)?;

    let total = manifest.expected_chunks();
    // The source is opened again (fresh handle) and wrapped in async I/O. Before
    // announcing the transfer: if it fails, nothing is left to close.
    let mut source_path = tokio::fs::File::from_std(source.open()?);
    source_path
        .seek(std::io::SeekFrom::Start(
            accepted.have as u64 * manifest.chunk_size as u64,
        ))
        .await?;

    listener(Event::Offer {
        id: accepted.id.clone(),
        session: accepted.session.clone(),
        from: me.public(),
        file: name.clone(),
        size: manifest.size,
        previous_name: None,
        resume: accepted.have,
        total,
    });

    if accepted.have >= total {
        listener(Event::Sent { id: accepted.id.clone() });
        return Ok(Outcome::Sent);
    }

    metrics.register_it(
        "envio_inicio",
        serde_json::json!({ "id": accepted.id, "ficheiro": name, "tamanho": manifest.size, "de_bloco": accepted.have, "total_blocos": total, "destino": destination.to_string() }),
    );
    let beginning = std::time::Instant::now();

    // A single request, with the chunks streaming out. One request per chunk
    // would mean a round trip per MiB and would cap throughput at the link's
    // latency.

    // Separate watcher: waits for the cancellation to fire and notifies the
    // receiver over a new connection, the moment it happens, in parallel with
    // the send, without depending on the stream's timing. While the receiver is
    // still processing the chunks in flight, the notice arrives and it stops at
    // the check at the top of the loop. Aborted as soon as the send ends.
    let watch = {
        let cancel = cancel.clone();
        let base = base.clone();
        let id = accepted.id.clone();
        let session = accepted.session.clone();
        // Signed now: the identity does not go into the task.
        let notice = crate::protocol::sign_cancellation(me, crate::protocol::Side::Sending, &id, &session);
        tokio::spawn(async move {
            loop {
                if cancel.load(Relaxed) {
                    crate::notify_cancellation(&base, &id, &session, &notice).await;
                    return;
                }
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
    };

    let pulse = Arc::new(Mutex::new(Pulse { last: Instant::now(), all_left: false }));
    let pulse_stream = pulse.clone();

    let m = manifest.clone();
    let stream_listener = listener.clone();
    let stream_id = accepted.id.clone();
    let cancel_stream = cancel.clone();
    let stream = type_it(async_stream::try_stream! {
        let mut buf = vec![0u8; m.chunk_size as usize];
        let mut moved: u64 = 0;
        // One event per chunk would flood the Tauri IPC at over a hundred per
        // second, and events piled up to the point where the displayed throughput
        // got stuck far below the real one. A 100 ms cadence is enough for the eye
        // and keeps the channel free; the last chunk is always drawn, so the bar
        // closes.
        let mut last_event = std::time::Instant::now();
        let mut bytes_at_last_event: u64 = 0;

        for index in accepted.have..total {
            // We only get here when the connection asks for more: a sign that it is
            // moving.
            pulse_stream.lock().unwrap().last = Instant::now();
            // Stop before reading the next chunk: what already went out stays on disk
            // on the other side, so cancelling does not throw away the work done.
            if cancel_stream.load(Relaxed) {
                // Stops sending. The receiver is notified by a separate watcher task (see
                // below), so it does not depend on this stream's timing.
                break;
            }

            let expected = m.plain_len(index).expect("index within the total");
            let parsed = read_chunk(&mut source_path, &mut buf[..expected]).await?;
            if parsed != expected {
                Err(std::io::Error::other(format!(
                    "o ficheiro mudou de tamanho a meio: esperava {expected} bytes no bloco {index}, li {parsed}"
                )))?;
            }
            yield bytes::Bytes::from(seal_chunk(&key, index, &buf[..expected]));

            // After the `yield`: the stream is lazy and only gets here when the previous
            // chunk really went out over the connection. Counting earlier would show
            // the pace of reading from disk, not what is going onto the network.
            moved += expected as u64;
            let done = index + 1;
            if done >= total || last_event.elapsed().as_millis() >= 100 {
                let dt = last_event.elapsed().as_secs_f64();
                let bytes_per_sec = if dt > 0.0 { (moved - bytes_at_last_event) as f64 / dt } else { 0.0 };
                last_event = std::time::Instant::now();
                bytes_at_last_event = moved;
                stream_listener(Event::Progress { id: stream_id.clone(), done, total, bytes: moved, bytes_per_sec });
            }
        }
        *pulse_stream.lock().unwrap() = Pulse { last: Instant::now(), all_left: true };
    });

    let request = client
        .put(format!(
            "{base}/transferencia/{}/blocos?de={}&sessao={}",
            accepted.id, accepted.have, accepted.session
        ))
        .body(reqwest::Body::wrap_stream(stream))
        .send();
    let stalled = deadlines.inactivity * 2;
    // `None` = gave up; dropping the request cuts the connection.
    let outgoing = tokio::select! {
        r = request => Some(r),
        _ = no_progress(
            &pulse,
            &cancel,
            stalled,
            // At the end, the receiver still syncs and publishes the file.
            stalled + deadlines.disk_slack(manifest.size),
            deadlines.reply,
        ) => None,
    };

    // The send ended (however it did): the watcher is no longer needed. If it
    // was cancelled, it already fired the notice; if not, it was just waiting.
    watch.abort();

    // Cancellation comes first: interrupting the stream leaves the server
    // receiving less than it expected, which it reports as an error; but that is
    // the consequence of the cancellation, not a failure to show as such.
    if cancel.load(Relaxed) {
        metrics.register_it("envio_cancelado", serde_json::json!({ "id": accepted.id }));
        // The receiver was notified by the watcher, the moment it was cancelled.
        listener(Event::Cancelled { id: accepted.id });
        return Ok(Outcome::Cancelled);
    }

    let s = beginning.elapsed().as_secs_f64();
    let sent = manifest.size - accepted.have as u64 * manifest.chunk_size as u64;

    // From here on errors no longer propagate: there is a transfer card that
    // needs closing, and letting the error propagate would leave it stuck
    // forever. It is reported through the event and the outcome.
    let failed = |id: String, error: String| {
        listener(Event::Failed { id, error });
        Ok(Outcome::Failed)
    };
    let Some(outgoing) = outgoing else {
        metrics.register_it("envio_falhou", serde_json::json!({ "id": accepted.id, "erro": "sem andamento" }));
        return failed(accepted.id, texts::STOPPED.into());
    };
    match outgoing {
        Err(e) => {
            metrics.register_it("envio_falhou", serde_json::json!({ "id": accepted.id, "erro": e.to_string() }));
            failed(accepted.id, friendly(&e))
        }
        // 409: the other side cancelled. It is a cancellation, not a failure: both
        // sides show the same state.
        Ok(r) if r.status() == reqwest::StatusCode::CONFLICT => {
            metrics.register_it("envio_cancelado_pelo_destino", serde_json::json!({ "id": accepted.id }));
            listener(Event::Cancelled { id: accepted.id });
            Ok(Outcome::Cancelled)
        }
        Ok(r) if !r.status().is_success() => {
            let (_, error) = rejection_of(r).await;
            metrics.register_it("envio_falhou", serde_json::json!({ "id": accepted.id, "erro": error }));
            failed(accepted.id, error)
        }
        Ok(_) => {
            metrics.register_it(
                "envio_fim",
                serde_json::json!({ "id": accepted.id, "bytes": sent, "segundos": s, "mb_por_s": sent as f64 / 1e6 / s.max(1e-9) }),
            );
            listener(Event::Sent { id: accepted.id });
            Ok(Outcome::Sent)
        }
    }
}
