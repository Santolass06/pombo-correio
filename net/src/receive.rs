//! The receiver's side: HTTP server.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail};
use axum::{
    Json, Router,
    body::Body,
    extract::{ConnectInfo, DefaultBodyLimit, Path, Query, State},
    http::StatusCode,
    routing::{get, post, put},
};
use futures_util::StreamExt;
use pombo_correio_core::{
    chunk::Manifest,
    crypto::{SEAL_OVERHEAD, TransferKey, open_chunk, open_manifest},
    identity::{Identity, PublicIdentity},
};
use tokio::io::{AsyncSeekExt, AsyncWriteExt};

use crate::{
    Cancellables, Event, Metrics, Listener, Deadlines,
    trusted::Admission,
    metrics::{Phases, time_it},
    protocol::{Cancellation, Side, sign_cancellation},
    registry::Warned,
    protocol::{Acceptance, OFFER_LIMIT, Offer, Rejection, RejectionBody, VERSION},
    protocol::{ROUTE_CANCEL, ROUTE_CHUNKS, ROUTE_EXCHANGE, ROUTE_IDENTITY, ROUTE_INVITATION, ROUTE_TRANSFER},
    texts,
};

/// Decides whether an offer from a device passes. In production it is
/// [`crate::trusted::Trusted::item`].
pub type Gatekeeper = Arc<dyn Fn(&PublicIdentity) -> Result<Admission> + Send + Sync>;

/// A rejection, ready to send: the code in the body and the matching HTTP
/// status. The status only serves those who do not read the body (an old
/// app).
type Rejected = (StatusCode, Json<RejectionBody>);

/// Only the code travels: a failure's detail may contain paths and errors of
/// this device, which are none of the sender's business.
fn rejection(code: Rejection) -> Rejected {
    let state = match code {
        Rejection::DifferentVersion => StatusCode::UPGRADE_REQUIRED,
        Rejection::InvalidSignature | Rejection::NotForMe | Rejection::Revoked | Rejection::NotMember => {
            StatusCode::FORBIDDEN
        }
        Rejection::NotYetAccepted => StatusCode::FORBIDDEN,
        Rejection::Busy => StatusCode::LOCKED,
        Rejection::Full => StatusCode::SERVICE_UNAVAILABLE,
        Rejection::Cancelled | Rejection::AlreadyInFamily => StatusCode::CONFLICT,
        Rejection::NotSaved | Rejection::Internal => StatusCode::INTERNAL_SERVER_ERROR,
        Rejection::InvalidManifest
        | Rejection::Unknown
        | Rejection::Changed
        | Rejection::Mismatch
        | Rejection::OutOfOrder
        | Rejection::Dropped
        | Rejection::WentSilent
        | Rejection::UnknownCode => StatusCode::BAD_REQUEST,
    };
    (state, Json(RejectionBody { code }))
}

/// The code of a reception failure, set by `context` or `bail!`; without one,
/// it is internal. The error's own `downcast_ref` is what reaches a context
/// (the chain only shows the errors, wrapped).
fn code_of(e: &anyhow::Error) -> Rejection {
    e.downcast_ref::<Rejection>()
        .or_else(|| e.chain().find_map(|c| c.downcast_ref::<Rejection>()))
        .copied()
        .unwrap_or(Rejection::Internal)
}

/// What stage a reception is at. At most one per identifier.
enum Phase {
    /// The offer arrived and is being prepared.
    Verifying,
    /// Accepted, waiting for the chunks.
    Pending(Box<Proposal>),
    /// A `PUT` is writing to the partial file.
    Receiving,
}

struct Proposal {
    /// See [`Acceptance::session`].
    session: String,
    /// Verified chunks on disk when the offer was accepted.
    have: u32,
    /// How the partial file was at that moment; `None` if there was none.
    stamp: Option<Stamp>,
    manifest: Manifest,
    key: TransferKey,
    /// Port of the sender's server, announced in the offer. Zero = no server, do
    /// not send cancellation notices.
    reply_port: u16,
    /// Where the offer came from: where the cancellation notice goes.
    sender_ip: std::net::IpAddr,
    /// The cancel button already closed the card and notified the sender; the
    /// offer only stays to answer "cancelled" to a `PUT` that may still arrive.
    announced: bool,
    /// Cancellation signal of this transfer. Created when the offer is accepted,
    /// not when the PUT starts. Otherwise there is a window between the two in
    /// which a /cancel notice arrives and finds no token, and the cancellation
    /// is lost (that was the early-sender-cancel bug).
    cancel: crate::Cancel,
}

struct ServerState {
    me: Identity,
    destination: std::path::PathBuf,
    /// Synchronous lock, never held across an `await`.
    in_progress: Mutex<HashMap<String, Phase>>,
    publication: Arc<tokio::sync::Mutex<()>>,
    /// What was concluded from the last read of each partial file.
    verified: Mutex<HashMap<String, Verified>>,
    gatekeeper: Gatekeeper,
    cancellables: Cancellables,
    metrics: Metrics,
    listener: Listener,
    deadlines: Deadlines,
    family: Arc<crate::family::Family>,
    /// Rejected requests per address (see plan/sprints/s07/tidying.md).
    limit: crate::limit::Limit,
}

/// Ownership of an identifier. Only its holder touches the partial file, and
/// when it is dropped (by whatever path) the identifier becomes free.
///
/// It belongs to the **task** doing the work, not to the HTTP request: if the
/// request is dropped midway, nobody starts a second job on the same partial
/// file.
struct Standby {
    state: Arc<ServerState>,
    id: String,
    /// The signal registered for this transfer, once there is one.
    signal_value: Option<crate::Cancel>,
    delivered: bool,
}

impl Standby {
    /// Rejects if someone is working on this identifier, or if there are already
    /// too many. A still pending offer is replaced: the most recent one wins.
    fn for_offer(state: &Arc<ServerState>, id: &str) -> Result<Self, Rejected> {
        let mut map = state.in_progress.lock().unwrap();
        match map.get(id) {
            Some(Phase::Verifying | Phase::Receiving) => {
                return Err(rejection(Rejection::Busy));
            }
            // Each offer keeps the manifest in memory, and anyone on the network can
            // make them.
            None if map.len() >= MAX_IN_PROGRESS => {
                return Err(rejection(Rejection::Full));
            }
            _ => {}
        }
        if let Some(Phase::Pending(old)) = map.insert(id.to_string(), Phase::Verifying) {
            state.cancellables.remove(&old.cancel);
        }
        Ok(Self { state: state.clone(), id: id.to_string(), signal_value: None, delivered: false })
    }

    /// Takes this session's pending offer, to receive the chunks.
    fn for_chunks(
        state: &Arc<ServerState>,
        id: &str,
        session: &str,
    ) -> Result<(Self, Box<Proposal>), Rejected> {
        let busy = || rejection(Rejection::Busy);
        let mut map = state.in_progress.lock().unwrap();
        match map.remove(id) {
            // Already cancelled by the button: the sender recognizes the 409 as a
            // cancellation, even if the notice did not reach it.
            Some(Phase::Pending(p)) if p.session == session && p.announced => Err(rejection(Rejection::Cancelled)),
            Some(Phase::Pending(p)) if p.session == session => {
                map.insert(id.to_string(), Phase::Receiving);
                let standby = Self {
                    state: state.clone(),
                    id: id.to_string(),
                    signal_value: Some(p.cancel.clone()),
                    delivered: false,
                };
                Ok((standby, p))
            }
            Some(other) => {
                map.insert(id.to_string(), other);
                Err(busy())
            }
            None => Err(rejection(Rejection::Unknown)),
        }
    }

    /// Leaves the offer waiting for the chunks, and gives it a deadline. The
    /// cancel button closes it at once: the signal is checked in 100 ms slices,
    /// as in the chunk loop, instead of waiting for the whole deadline.
    fn pending(mut self, proposal: Proposal) {
        let (state, id, session) = (self.state.clone(), self.id.clone(), proposal.session.clone());
        let signal_value = proposal.cancel.clone();
        state
            .in_progress
            .lock()
            .unwrap()
            .insert(id.clone(), Phase::Pending(Box::new(proposal)));
        self.delivered = true;
        tokio::spawn(async move {
            let end = tokio::time::Instant::now() + state.deadlines.pending_offer;
            while !signal_value.load(std::sync::atomic::Ordering::Relaxed) {
                let missing = end.saturating_duration_since(tokio::time::Instant::now());
                if missing.is_zero() {
                    break;
                }
                tokio::time::sleep(missing.min(std::time::Duration::from_millis(100))).await;
            }
            if signal_value.load(std::sync::atomic::Ordering::Relaxed) {
                announce_cancellation(&state, &id, &session).await;
                tokio::time::sleep_until(end).await;
            }
            // If the chunks already started, it is no longer pending and this does
            // nothing.
            close_pending(&state, &id, Some(&session));
        });
    }
}

impl Drop for Standby {
    fn drop(&mut self) {
        if !self.delivered {
            self.state.in_progress.lock().unwrap().remove(&self.id);
            if let Some(signal_value) = &self.signal_value {
                self.state.cancellables.remove(signal_value);
            }
        }
    }
}

/// Transfers open at once, between waiting offers and receptions.
const MAX_IN_PROGRESS: usize = 32;

/// The cancel button on an offer with no chunks yet: the card closes at once
/// and the sender is notified. The offer stays, marked, until the deadline:
/// if the notice is lost (the sender had not registered the send yet), the
/// `PUT` that comes gets a 409, which also says "cancelled". It leaves the
/// registry of cancellables, so a notice arriving later does not produce a
/// second "cancelled".
async fn announce_cancellation(state: &ServerState, id: &str, session: &str) {
    let (signal_value, destination) = {
        let mut map = state.in_progress.lock().unwrap();
        // If a notice from the sender already closed it, everything has been said.
        let Some(Phase::Pending(p)) = map.get_mut(id) else { return };
        if p.session != session || p.announced {
            return;
        }
        p.announced = true;
        let destination = (p.reply_port != 0).then(|| std::net::SocketAddr::new(p.sender_ip, p.reply_port));
        (p.cancel.clone(), destination)
    };
    state.cancellables.remove(&signal_value);
    (state.listener)(Event::Cancelled { id: id.to_string() });
    if let Some(destination) = destination {
        let notice = sign_cancellation(&state.me, Side::Reception, id, session);
        crate::notify_cancellation(&format!("http://{destination}"), id, session, &notice).await;
    }
}

/// Closes an offer that will not be followed by chunks, so the card does not
/// wait forever. With `session`, only closes that one. An offer already
/// announced as cancelled leaves with nothing more.
fn close_pending(state: &ServerState, id: &str, session: Option<&str>) {
    let signal_value = {
        let mut map = state.in_progress.lock().unwrap();
        let Some(Phase::Pending(p)) = map.get(id) else { return };
        if session.is_some_and(|s| s != p.session) {
            return;
        }
        let (signal_value, announced) = (p.cancel.clone(), p.announced);
        map.remove(id);
        if announced {
            return;
        }
        signal_value
    };
    state.cancellables.remove(&signal_value);
    let cancelled = signal_value.load(std::sync::atomic::Ordering::Relaxed);
    let id = id.to_string();
    (state.listener)(if cancelled {
        Event::Cancelled { id }
    } else {
        Event::Failed { id, error: "quem enviava não chegou a mandar o ficheiro".into() }
    });
}

/// Reduces the received name to its last component.
///
/// The name comes from another machine and can never be used as a path: `..`
/// or a leading slash would write outside the destination folder. Keeping
/// only the file name closes that, on both systems: Windows `Path` treats `/`
/// and `\` as separators, Unix only `/`, and neither lets a whole `..`
/// through.
fn safe_name(raw: &str) -> String {
    let base = std::path::Path::new(raw)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .filter(|n| !n.is_empty() && n != "." && n != "..")
        .unwrap_or_else(|| "recebido".into())
        // No system accepts the null byte in a name: reception would always fail.
        .replace('\0', "_");

    // Windows only. On Unix these characters are legitimate and replacing them
    // would spoil perfectly valid names.
    #[cfg(windows)]
    let base = acceptable_on_windows(&base);

    // `.partial` belongs to partial files, which live in the same folder: the
    // sender picks the name, and with this one it would delete its own file or
    // touch another transfer's.
    if base.to_ascii_lowercase().ends_with(PARTIAL_SUFFIX) {
        return format!("{base}_");
    }
    base
}

const PARTIAL_SUFFIX: &str = ".partial";

/// Makes a name acceptable to the Windows file system.
///
/// A name from Linux or Android often carries `:` (timestamps like
/// `2026-06-22 23:04:58.mkv` are the common case) and Windows rejects it on
/// saving. Without this, the transfer ran to the end, verified every chunk,
/// and only failed at the final `rename`.
///
/// Compiled on every platform so it can be tested on all of them; only
/// applied on Windows. Without this, this logic would only have test coverage
/// on the machine where running them is most awkward.
#[cfg_attr(not(windows), allow(dead_code))]
fn acceptable_on_windows(name: &str) -> String {
    const FORBIDDEN_CHARS: &[char] = &['<', '>', ':', '"', '/', '\\', '|', '?', '*'];

    let clean: String = name
        .chars()
        .map(|c| {
            // Control characters are rejected too, and go unnoticed.
            if FORBIDDEN_CHARS.contains(&c) || (c as u32) < 0x20 {
                '_'
            } else {
                c
            }
        })
        .collect();

    // Trailing dots and spaces are silently removed by Windows, which would make
    // the file appear under a different name from the one confirmed.
    let clean = clean.trim_end_matches(['.', ' ']);

    // Device names inherited from MS-DOS. Still reserved, with or without an
    // extension: `CON.txt` is as unusable as `CON`.
    const RESERVED: &[&str] = &[
        "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
        "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
    ];

    let root = clean.split('.').next().unwrap_or("");
    if RESERVED.iter().any(|r| root.eq_ignore_ascii_case(r)) {
        return format!("_{clean}");
    }

    if clean.is_empty() {
        return "recebido".into();
    }
    clean.to_string()
}

fn partial(state: &ServerState, id: &str) -> std::path::PathBuf {
    state.destination.join(format!("{id}{PARTIAL_SUFFIX}"))
}

/// Enough to recognize a partial file that is no longer what it was.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Stamp {
    size: u64,
    altered: Option<std::time::SystemTime>,
    /// Device and inode, which give away a swap for another file. On Windows
    /// there is no portable way to get them.
    file: (u64, u64),
    /// The status change time, which changes on every write and cannot be
    /// restored without privileges, unlike the modification time. Unix only.
    state: (i64, i64),
}

impl Stamp {
    fn from(m: &std::fs::Metadata) -> Self {
        #[cfg(unix)]
        let (file, state) = {
            use std::os::unix::fs::MetadataExt;
            ((m.dev(), m.ino()), (m.ctime(), m.ctime_nsec()))
        };
        #[cfg(not(unix))]
        let (file, state) = ((0, 0), (0, 0));
        Self { size: m.len(), altered: m.modified().ok(), file, state }
    }

    /// That of whatever is at `path`, without following links; `None` if there
    /// is nothing.
    fn read(path: &std::path::Path) -> std::io::Result<Option<Self>> {
        match std::fs::symlink_metadata(path) {
            Ok(m) => Ok(Some(Self::from(&m))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }
}

/// How many chunks, from the start, match the manifest.
fn good_chunks(mut reader: impl std::io::Read, manifest: &Manifest) -> std::io::Result<u32> {
    let mut buf = vec![0u8; manifest.chunk_size as usize];
    let mut good = 0;
    while let Some(size) = manifest.plain_len(good) {
        match reader.read_exact(&mut buf[..size]) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(e) => return Err(e),
        }
        if manifest.verify_chunk(good, &buf[..size]).is_err() {
            break;
        }
        good += 1;
    }
    Ok(good)
}

/// Leaves the partial file in a state it can be continued from: only chunks
/// that match, and nothing after them. Returns how many there are.
///
/// What is on disk is not trusted: a power cut leaves half a chunk, and the
/// file may have been changed in the meantime. An empty file has no chunks to
/// receive, so the partial file is created right here.
fn prepare_partial(path: &std::path::Path, manifest: &Manifest) -> std::io::Result<u32> {
    // A symbolic link in place of the partial file would truncate and write to
    // the target.
    if std::fs::symlink_metadata(path).is_ok_and(|m| !m.is_file()) {
        std::fs::remove_file(path)?;
    }
    let file = match std::fs::OpenOptions::new().read(true).write(true).open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            if manifest.size == 0 {
                std::fs::File::create(path)?;
            }
            return Ok(0);
        }
        Err(e) => return Err(e),
    };
    let good = good_chunks(&file, manifest)?;
    let bytes = (good as u64 * manifest.chunk_size as u64).min(manifest.size);
    if file.metadata()?.len() != bytes {
        file.set_len(bytes)?;
    }
    Ok(good)
}

/// The result of reading the partial file, valid as long as it does not
/// change.
#[derive(Debug, Clone, Copy)]
struct Verified {
    stamp: Stamp,
    size: u64,
    chunk_size_of: u32,
    good: u32,
}

/// What is in the partial file, ready to continue.
struct Partial {
    good: u32,
    stamp: Option<Stamp>,
    /// It had to be read.
    parsed: bool,
    /// What is worth remembering for the next offer.
    remember: Option<Verified>,
}

/// Like [`prepare_partial`], without rereading what was already read and has
/// not changed since: each offer costs its sender a few kilobytes, and the
/// read can cost gigabytes.
///
/// On Windows it always reads: without the status change time, a program that
/// restored the modification time would go unnoticed, and publication does
/// not check again.
fn verify_partial(
    path: &std::path::Path,
    manifest: &Manifest,
    previous: Option<Verified>,
) -> std::io::Result<Partial> {
    let before = Stamp::read(path)?;
    if let Some(v) = previous
        && Some(v.stamp) == before
        && v.size == manifest.size
        && v.chunk_size_of == manifest.chunk_size
    {
        return Ok(Partial { good: v.good, stamp: before, parsed: false, remember: previous });
    }
    let good = prepare_partial(path, manifest)?;
    let stamp = Stamp::read(path)?;
    // Only remembers what did not change during the read itself (nor because of
    // it, since it truncates what does not match).
    let remember = stamp
        .filter(|m| cfg!(unix) && good > 0 && Some(*m) == before)
        .map(|stamp| Verified {
            stamp,
            size: manifest.size,
            chunk_size_of: manifest.chunk_size,
            good,
        });
    Ok(Partial { good, stamp, parsed: true, remember })
}

/// The name to try on the `n`-th attempt: `foto.jpg`, `foto (1).jpg`, …
/// Shortens the name if needed to fit the file systems' limit.
fn alternative_name(name: &str, n: u32) -> String {
    // 255 bytes is the common limit.
    const LIMIT: usize = 255;
    let path = std::path::Path::new(name);
    let (mut root, mut extension) = match (path.file_stem(), path.extension()) {
        (Some(r), Some(e)) => (r.to_string_lossy().into_owned(), format!(".{}", e.to_string_lossy())),
        _ => (name.to_string(), String::new()),
    };
    // An oversized "extension" is part of the name.
    if extension.len() > 32 {
        root = name.to_string();
        extension.clear();
    }
    let suffix = if n == 0 { String::new() } else { format!(" ({n})") };
    let leftover = LIMIT - suffix.len() - extension.len();
    if root.len() > leftover {
        let mut end = leftover;
        while !root.is_char_boundary(end) {
            end -= 1;
        }
        root.truncate(end);
    }
    format!("{root}{suffix}{extension}")
}

/// Only a regular file: a symbolic link, even to a file with the same
/// content, does not count (the target may change later, outside the folder).
fn same_content(path: &std::path::Path, manifest: &Manifest) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.is_file() && m.len() == manifest.size)
        && std::fs::File::open(path)
            .and_then(|f| good_chunks(f, manifest))
            .is_ok_and(|n| n == manifest.expected_chunks())
}

/// Gives the complete partial file a final name **without ever replacing** a
/// file.
///
/// If the name already exists with the same content, that one stays and the
/// partial file is deleted; if the content is different, it moves on to the
/// next name.
fn save_without_replacing(
    source_path: &std::path::Path,
    destination: &std::path::Path,
    manifest: &Manifest,
) -> std::io::Result<std::path::PathBuf> {
    // On disk before appearing under the final name: a power cut must not leave
    // a file with a complete name and half its content. And a partial file
    // without the declared size is never published.
    let partial = std::fs::OpenOptions::new().write(true).open(source_path)?;
    if partial.metadata()?.len() != manifest.size {
        return Err(std::io::Error::other("o parcial não tem o tamanho do ficheiro"));
    }
    partial.sync_all()?;
    drop(partial);

    let name = safe_name(&manifest.name);
    for n in 0..10_000 {
        let target = destination.join(alternative_name(&name, n));
        match publish_at(source_path, &target) {
            Ok(()) => {
                // The new entry on disk: without this, a power cut could undo the
                // publication after announcing it.
                crate::disk::sync_dir(&target);
                return Ok(target);
            }
            // Anything with that name, including a broken symbolic link (which
            // `exists()` reported as free while it blocked the name).
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                if same_content(&target, manifest) {
                    std::fs::remove_file(source_path)?;
                    crate::disk::sync_dir(&target);
                    return Ok(target);
                }
            }
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::other("há demasiados ficheiros com este nome"))
}

/// Gives `source_path` the name `target` without replacing anything;
/// `AlreadyExists` if the name is taken.
///
/// A hard link is atomic and leaves no trace if it fails. Where there are
/// none (Android, FAT on a USB stick), the name is reserved exclusively and
/// renamed over what is ours: `rename` alone would replace whatever was
/// there. Only on this path does a process killed between the two steps
/// leave an empty file with the final name.
fn publish_at(source_path: &std::path::Path, target: &std::path::Path) -> std::io::Result<()> {
    match std::fs::hard_link(source_path, target) {
        Ok(()) => return std::fs::remove_file(source_path),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => return Err(e),
        Err(_) => {}
    }
    std::fs::OpenOptions::new().write(true).create_new(true).open(target)?;
    std::fs::rename(source_path, target).inspect_err(|_| {
        let _ = std::fs::remove_file(target);
    })
}

/// Publishes one at a time: two files with the same name must not compete for
/// the same candidate (an empty marker would look like an already received
/// empty file).
async fn publish(state: &ServerState, id: &str, manifest: &Manifest) -> Result<std::path::PathBuf> {
    let turn = state.publication.clone().lock_owned().await;
    let (source_path, destination, manifest) = (partial(state, id), state.destination.clone(), manifest.clone());
    let path = tokio::task::spawn_blocking(move || {
        let _turn = turn;
        save_without_replacing(&source_path, &destination, &manifest)
    })
    .await??;
    state.verified.lock().unwrap().remove(id);
    Ok(path)
}

async fn identity(State(e): State<Arc<ServerState>>) -> Json<pombo_correio_core::identity::PublicIdentity> {
    Json(e.me.public())
}

/// Checks and opens an offer up to the decision to accept it: everything done
/// before reserving. An error here spends from the address's limit.
fn open_offer(state: &ServerState, offer: &Offer) -> Result<(Manifest, TransferKey, Option<String>), Rejected> {
    if offer.version != VERSION {
        return Err(rejection(Rejection::DifferentVersion));
    }

    // Authenticate before opening anything: the signature proves the manifest
    // really comes from who it claims.
    offer
        .from
        .verify(&offer.sealed_manifest, &offer.signature)
        .map_err(|_| rejection(Rejection::InvalidSignature))?;

    let key = offer
        .envelope
        .open(&state.me)
        .map_err(|_| rejection(Rejection::NotForMe))?;

    let raw = open_manifest(&key, &offer.sealed_manifest)
        .map_err(|_| rejection(Rejection::InvalidManifest))?;
    let manifest: Manifest = serde_json::from_slice(&raw)
        .map_err(|_| rejection(Rejection::InvalidManifest))?;

    // Validate before allocating anything based on it.
    manifest
        .validate()
        .map_err(|_| rejection(Rejection::InvalidManifest))?;

    // Before reserving or reading anything: nothing is left waiting from a
    // device not yet accepted, only the request in the window.
    let previous_name = match (state.gatekeeper)(&offer.from) {
        Ok(Admission::Acceptance { previous_name }) => previous_name,
        Ok(Admission::NotYetAccepted) => {
            (state.listener)(Event::NotYetAccepted {
                from: offer.from.clone(),
                file: manifest.name.clone(),
                size: manifest.size,
            });
            return Err(rejection(Rejection::NotYetAccepted));
        }
        // No question and no card: the family already decided.
        Ok(Admission::Revoked) => return Err(rejection(Rejection::Revoked)),
        Err(e) => {
            // For instance, it could not save the acceptance: the sender only learns it
            // failed on this side; the detail stays here.
            (state.listener)(Event::Failed { id: hex::encode(manifest.root), error: format!("{e:#}") });
            return Err(rejection(Rejection::Internal));
        }
    };
    Ok((manifest, key, previous_name))
}

/// Reserves a token from the per-address limit before the request goes on
/// (and before the body is read). No token: 503 `cheio`, with `Retry-After`.
async fn per_address(
    State(state): State<Arc<ServerState>>,
    ConnectInfo(who): ConnectInfo<std::net::SocketAddr>,
    request: axum::extract::Request,
    next_one: axum::middleware::Next,
) -> axum::response::Response {
    use axum::response::IntoResponse;
    if !state.limit.reserve(who.ip()) {
        let mut r = rejection(Rejection::Full).into_response();
        r.headers_mut().insert(axum::http::header::RETRY_AFTER, axum::http::HeaderValue::from_static("6"));
        return r;
    }
    next_one.run(request).await
}

async fn propose(
    State(state): State<Arc<ServerState>>,
    ConnectInfo(sender): ConnectInfo<std::net::SocketAddr>,
    Json(offer): Json<Offer>,
) -> Result<Json<Acceptance>, Rejected> {
    // The token reserved on entry (`per_address`) comes back once the offer is
    // accepted work: the sender passed the gate and the identifier was
    // reserved. A rejection, `ocupado` and `cheio` included, spends it.
    let (manifest, key, previous_name) = open_offer(&state, &offer)?;
    let id = hex::encode(manifest.root);
    let standby = Standby::for_offer(&state, &id)?;
    state.limit.refund(sender.ip());

    // In its own task: verifying a large partial file takes time, and if the
    // sender gives up meanwhile, the reservation is only released when the work
    // ends.
    tokio::spawn(prepare(standby, offer, sender.ip(), manifest, key, previous_name))
        .await
        .map_err(|_| rejection(Rejection::Internal))?
        .map(Json)
}

/// The second half of the offer, with the identifier already reserved.
async fn prepare(
    mut standby: Standby,
    offer: Offer,
    sender_ip: std::net::IpAddr,
    manifest: Manifest,
    key: TransferKey,
    previous_name: Option<String>,
) -> Result<Acceptance, Rejected> {
    let state = standby.state.clone();
    let id = standby.id.clone();
    let total = manifest.expected_chunks();

    let start = Instant::now();
    let path = partial(&state, &id);
    let previous = state.verified.lock().unwrap().get(&id).copied();
    let (found, manifest) = tokio::task::spawn_blocking(move || {
        Ok((verify_partial(&path, &manifest, previous)?, manifest))
    })
    .await
    .map_err(std::io::Error::other)
    .and_then(|r| r)
    .map_err(|e| {
        state.metrics.register_it("reception_failed", serde_json::json!({ "id": id, "error": format!("não consegui verificar o que já tinha chegado: {e}") }));
        rejection(Rejection::Internal)
    })?;
    let Partial { good: already, stamp, parsed, remember } = found;
    {
        let mut verified = state.verified.lock().unwrap();
        match remember {
            Some(v) => verified.insert(id.clone(), v),
            None => verified.remove(&id),
        };
    }
    if parsed && already > 0 {
        state.metrics.register_it(
            "partial_verified",
            serde_json::json!({ "id": id, "chunks": already, "ms": start.elapsed().as_millis() as u64 }),
        );
    }

    // If everything is already here there is no session: no `PUT` will come.
    let session = if already == total { String::new() } else { hex::encode(&offer.signature[..16]) };
    let cancel: crate::Cancel = Default::default();
    // The sender is who may say stop: the identity that signed the offer.
    state.cancellables.enroll(Side::Reception, &id, &session, &offer.from, &cancel);
    standby.signal_value = Some(cancel.clone());

    (state.listener)(Event::Offer {
        id: id.clone(),
        session: session.clone(),
        from: offer.from.clone(),
        file: manifest.name.clone(),
        size: manifest.size,
        previous_name,
        resume: already,
        total,
    });

    // Everything is already here: it is published now, because no `PUT` will
    // come.
    if already == total {
        let published = publish(&state, &id, &manifest).await;
        drop(standby);
        return match published {
            Ok(path) => {
                (state.listener)(Event::Received { id: id.clone(), path });
                Ok(Acceptance { version: VERSION, id, have: already, session })
            }
            Err(e) => {
                state.metrics.register_it("reception_failed", serde_json::json!({ "id": id, "error": e.to_string() }));
                let error = texts::for_receiver(Rejection::NotSaved).to_string();
                (state.listener)(Event::Failed { id, error });
                Err(rejection(Rejection::NotSaved))
            }
        };
    }

    standby.pending(Proposal {
        session: session.clone(),
        have: already,
        stamp,
        manifest,
        key,
        reply_port: offer.reply_port,
        sender_ip,
        announced: false,
        cancel,
    });

    Ok(Acceptance { version: VERSION, id, have: already, session })
}

#[derive(serde::Deserialize)]
struct Request {
    from: u32,
    #[serde(default)]
    session: String,
}

#[derive(serde::Deserialize)]
struct Notice {
    session: String,
}

/// The other side of a transfer says it cancelled it. Only counts if signed
/// by them, and for this session: fires the local signal (of a send or of a
/// reception) and the rest is handled in the respective loop. An offer with
/// no chunks yet is closed at once.
async fn cancel_endpoint(
    State(state): State<Arc<ServerState>>,
    Path(id): Path<String>,
    Query(Notice { session }): Query<Notice>,
    Json(notice): Json<Cancellation>,
) -> Result<StatusCode, Rejected> {
    match state.cancellables.warned(&id, &session, &notice) {
        Warned::Stopped => close_pending(&state, &id, Some(&session)),
        Warned::Mismatch => return Err(rejection(Rejection::InvalidSignature)),
        // Already over: there is nothing to stop.
        Warned::Nobody => {}
    }
    Ok(StatusCode::OK)
}

/// An admin invites this device: it is checked and shown; accepting is up to
/// the person. 202: delivered, pending a decision.
async fn invitation(
    State(state): State<Arc<ServerState>>,
    Json(body): Json<crate::protocol::EncryptedList>,
) -> Result<StatusCode, Rejected> {
    // The inviter is nobody to this device yet: the token reserved on entry does
    // not come back.
    // Decrypting and verifying each entry of the list (up to 16 MiB): off the
    // executor, like the exchange, so a large invitation does not stall the
    // server.
    let e = state.clone();
    let invitation = tokio::task::spawn_blocking(move || {
        let body = body.open(&e.me).ok_or(Rejection::NotForMe)?;
        crate::exchange::verify_invitation(&e.me.public(), &e.family, &body)
    })
    .await
    .map_err(|_| rejection(Rejection::Internal))?
    .map_err(rejection)?;
    (state.listener)(Event::Invitation(invitation));
    Ok(StatusCode::ACCEPTED)
}

/// A member exchanges lists: theirs is merged and this device's is returned;
/// 204 when there is no exchange (no family, another one, or the requester is
/// not a member).
async fn exchange(
    State(state): State<Arc<ServerState>>,
    ConnectInfo(who): ConnectInfo<std::net::SocketAddr>,
    Json(body): Json<crate::protocol::EncryptedList>,
) -> Result<axum::response::Response, Rejected> {
    use axum::response::IntoResponse;
    // Decrypts, merges, saves to disk and encrypts the reply: off the executor.
    let e = state.clone();
    let reply = tokio::task::spawn_blocking(move || {
        let sealed = body.sealed.clone();
        let opened = body.open(&e.me).ok_or(Rejection::NotForMe)?;
        let from = opened.from.clone();
        match crate::exchange::serve_exchange(&e.me, &e.family, &opened)? {
            Some(list) => list.encrypt(&from).map(Ok).map_err(|_| Rejection::Internal),
            // "Not a member in my view", signed over what was just sent (see
            // `ExchangeRefusal`): an unsigned refusal could be faked by anyone
            // on the network.
            None => Ok(Err(crate::protocol::ExchangeRefusal::sign(&e.me, &from, &sealed))),
        }
    })
    .await
    .map_err(|_| rejection(Rejection::Internal))?;
    // Only an exchange between members (or one that ends between members)
    // returns the token.
    if matches!(reply, Ok(Ok(_))) {
        state.limit.refund(who.ip());
    }
    Ok(match reply.map_err(rejection)? {
        Ok(list) => Json(list).into_response(),
        Err(refusal) => (StatusCode::FORBIDDEN, Json(refusal)).into_response(),
    })
}

async fn chunks(
    State(state): State<Arc<ServerState>>,
    Path(id): Path<String>,
    Query(Request { from, session }): Query<Request>,
    ConnectInfo(sender): ConnectInfo<std::net::SocketAddr>,
    body: Body,
) -> Result<&'static str, Rejected> {
    // The button was pressed and the offer loop has not seen it yet (it only
    // checks every 100 ms): it is announced here, and **before** replying. The
    // 409 goes out while the sender is still sending the body, and the
    // connection may drop before it reads it; with the notice already delivered,
    // its signal is set and it concludes "cancelled" instead of "failed".
    let to_announce = matches!(
        state.in_progress.lock().unwrap().get(&id),
        Some(Phase::Pending(p)) if p.session == session && !p.announced && p.cancel.load(std::sync::atomic::Ordering::Relaxed)
    );
    if to_announce {
        announce_cancellation(&state, &id, &session).await;
    }
    let (standby, proposal) = Standby::for_chunks(&state, &id, &session)?;
    // In its own task: if the connection drops, hyper drops this request, and
    // the reception must still reach its end and say so.
    tokio::spawn(receive(standby, proposal, from, sender.ip(), body))
        .await
        .map_err(|_| rejection(Rejection::Internal))?
}

/// How a reception that did not fail ended.
enum End {
    Complete(std::path::PathBuf),
    Cancelled { chunks: u32 },
}

/// The **only exit** of a reception: whatever happens, the identifier
/// becomes free and the transfer closes with an event.
async fn receive(
    standby: Standby,
    proposal: Box<Proposal>,
    from: u32,
    sender_ip: std::net::IpAddr,
    body: Body,
) -> Result<&'static str, Rejected> {
    let state = standby.state.clone();
    let id = standby.id.clone();
    let end = receive_chunks(&state, &id, &proposal, from, body).await;
    drop(standby);

    match end {
        Ok(End::Complete(path)) => {
            (state.listener)(Event::Received { id, path });
            Ok("ok")
        }
        // The partial file stays on disk (resuming still works). The sender is
        // notified over a new connection, and 409 is returned (which it recognizes)
        // in case the reply still reaches it despite being midway through the
        // upload.
        Ok(End::Cancelled { chunks }) => {
            state.metrics.register_it("reception_cancelled", serde_json::json!({ "id": id, "chunks": chunks }));
            // Only if the sender has a server (port announced in the offer).
            if proposal.reply_port != 0 {
                let base = format!("http://{}", std::net::SocketAddr::new(sender_ip, proposal.reply_port));
                let notice = sign_cancellation(&state.me, Side::Reception, &id, &proposal.session);
                crate::notify_cancellation(&base, &id, &proposal.session, &notice).await;
            }
            (state.listener)(Event::Cancelled { id });
            Err(rejection(Rejection::Cancelled))
        }
        Err(e) => {
            state.metrics.register_it("reception_failed", serde_json::json!({ "id": id, "error": format!("{e:#}") }));
            let code = code_of(&e);
            (state.listener)(Event::Failed { id, error: texts::for_receiver(code).into() });
            Err(rejection(code))
        }
    }
}


async fn receive_chunks(
    state: &ServerState,
    id: &str,
    proposal: &Proposal,
    from: u32,
    body: Body,
) -> Result<End> {
    let Proposal { have: already, stamp, manifest, key, cancel, .. } = proposal;

    if from != *already {
        return Err(anyhow::Error::new(Rejection::OutOfOrder).context(format!("pediu o bloco {from}, tenho {already}")));
    }

    // The offer checked what was on disk and promised `already` chunks. If that
    // changed meanwhile (cleanup, antivirus, another program), writing on would
    // publish a wrong file. The sender offers again, and whatever is there is
    // verified anew.
    let path = partial(state, id);
    if Stamp::read(&path).context(Rejection::NotSaved)? != *stamp {
        bail!(Rejection::Changed);
    }
    // What existed is never recreated, nor is what appeared meanwhile opened.
    let mut file = tokio::fs::OpenOptions::new()
        .write(true)
        .create_new(stamp.is_none())
        .open(&path)
        .await
        .context(Rejection::NotSaved)?;
    // At the position of chunk `from`, not at whatever end the file has.
    let start = (from as u64 * manifest.chunk_size as u64).min(manifest.size);
    file.seek(std::io::SeekFrom::Start(start)).await.context(Rejection::NotSaved)?;

    let total = manifest.expected_chunks();
    let mut index = from;
    let mut stream = body.into_data_stream();
    let mut leftover: Vec<u8> = Vec::new();
    let mut moved: u64 = 0;
    // Same cadence as the sending side, for the same reason: one event per chunk
    // would flood the IPC and the displayed throughput would lag behind the
    // real one.
    let mut last_event = std::time::Instant::now();
    let mut bytes_at_last_event: u64 = 0;

    // Diagnosis: time per phase, and one sample per second with the accumulated
    // breakdown. This is what says where speed is lost.
    let beginning = std::time::Instant::now();
    let mut phases = Phases::default();
    let mut last_sample = std::time::Instant::now();
    state.metrics.register_it(
        "reception_start",
        serde_json::json!({ "id": id, "file": manifest.name, "size": manifest.size, "from_chunk": from, "total_chunks": total }),
    );

    let cancelled = std::sync::atomic::Ordering::Relaxed;
    'blocos: while index < total {
        // Cancelled locally (the interface pressed cancel) or by the sender's notice
        // (the /cancel endpoint fired the same signal).
        if cancel.load(cancelled) {
            break 'blocos;
        }

        let expected = manifest.plain_len(index).context("índice fora do manifesto")? + SEAL_OVERHEAD;

        // Fill up until there is a whole sealed chunk. The stream arrives in pieces
        // of arbitrary size, which do not line up with chunk boundaries.
        // The time here is "network", but it includes waiting for the other side to
        // send; if it dominates, the bottleneck may be the connection or the sender,
        // not this disk.
        let t_network = std::time::Instant::now();
        let mut last_piece = Instant::now();
        while leftover.len() < expected {
            if cancel.load(cancelled) {
                break 'blocos;
            }
            // In short slices, so the cancellation does not wait for the deadline.
            let slice = Duration::from_millis(100).min(state.deadlines.inactivity);
            match tokio::time::timeout(slice, stream.next()).await {
                Err(_) if last_piece.elapsed() >= state.deadlines.inactivity => bail!(Rejection::WentSilent),
                Err(_) => {}
                Ok(Some(Ok(piece))) => {
                    leftover.extend_from_slice(&piece);
                    last_piece = Instant::now();
                }
                Ok(Some(Err(_)) | None) => {
                    // The stream ended early. It may be a cancellation from the sender whose
                    // notice is still on its way: some slack is given to see if the signal
                    // arrives. 2 s covers a notice delayed by load; in a real cancellation it
                    // arrives in milliseconds.
                    for _ in 0..20 {
                        if cancel.load(cancelled) {
                            break 'blocos;
                        }
                        tokio::time::sleep(Duration::from_millis(100)).await;
                    }
                    bail!(Rejection::Dropped);
                }
            }
        }
        phases.network += t_network.elapsed();

        let sealed: Vec<u8> = leftover.drain(..expected).collect();
        let plain = time_it(&mut phases.decrypts, || open_chunk(key, index, &sealed))
            .context(Rejection::Mismatch)?;
        time_it(&mut phases.verifies, || manifest.verify_chunk(index, &plain))
            .context(Rejection::Mismatch)?;

        let t_disk = std::time::Instant::now();
        file.write_all(&plain).await.context(Rejection::NotSaved)?;
        phases.disk += t_disk.elapsed();

        index += 1;
        moved += plain.len() as u64;

        if index >= total || last_event.elapsed().as_millis() >= 100 {
            let dt = last_event.elapsed().as_secs_f64();
            let bytes_per_sec = if dt > 0.0 { (moved - bytes_at_last_event) as f64 / dt } else { 0.0 };
            last_event = std::time::Instant::now();
            bytes_at_last_event = moved;
            (state.listener)(Event::Progress {
                id: id.to_string(),
                done: index,
                total,
                bytes: moved,
                bytes_per_sec,
            });
        }

        if last_sample.elapsed().as_secs_f64() >= 1.0 {
            last_sample = std::time::Instant::now();
            let s = beginning.elapsed().as_secs_f64();
            let mut sample = phases.json();
            sample["chunks"] = index.into();
            sample["bytes"] = moved.into();
            sample["mb_per_s"] = (moved as f64 / 1e6 / s.max(1e-9)).into();
            state.metrics.register_it("reception_sample", sample);
        }
    }

    file.flush().await.context(Rejection::NotSaved)?;
    let written = Stamp::from(&file.metadata().await.context(Rejection::NotSaved)?);
    drop(file);

    // Left the loop without reaching the end: it was a cancellation.
    if index < total {
        return Ok(End::Cancelled { chunks: index });
    }

    // What will be published is what is at the path: it must be the file that
    // was written to, whole.
    let no_disk = Stamp::read(&path).context(Rejection::NotSaved)?;
    if !no_disk.is_some_and(|m| m.file == written.file && m.size == manifest.size) {
        bail!(Rejection::Changed);
    }

    let final_ = publish(state, id, manifest).await.context(Rejection::NotSaved)?;

    let s = beginning.elapsed().as_secs_f64();
    let mut summary = phases.json();
    summary["id"] = id.into();
    summary["bytes"] = moved.into();
    summary["seconds"] = s.into();
    summary["mb_per_s"] = (moved as f64 / 1e6 / s.max(1e-9)).into();
    state.metrics.register_it("reception_end", summary);

    Ok(End::Complete(final_))
}

pub async fn serve(
    me: Identity,
    destination: std::path::PathBuf,
    gatekeeper: Gatekeeper,
    port: u16,
    listener: Listener,
    cancellables: Cancellables,
    metrics: Metrics,
) -> Result<()> {
    serve_in_family(me, destination, gatekeeper, port, listener, cancellables, metrics, Arc::new(crate::family::Family::none()))
        .await
}

/// Like [`serve`], in a family: handles invitations and list exchanges.
#[allow(clippy::too_many_arguments)]
pub async fn serve_in_family(
    me: Identity,
    destination: std::path::PathBuf,
    gatekeeper: Gatekeeper,
    port: u16,
    listener: Listener,
    cancellables: Cancellables,
    metrics: Metrics,
    family: Arc<crate::family::Family>,
) -> Result<()> {
    serve_with_deadlines(me, destination, gatekeeper, port, listener, cancellables, metrics, Deadlines::default(), family).await
}

/// Like [`serve`], with deadlines chosen by the caller.
#[allow(clippy::too_many_arguments)]
pub async fn serve_with_deadlines(
    me: Identity,
    destination: std::path::PathBuf,
    gatekeeper: Gatekeeper,
    port: u16,
    listener: Listener,
    cancellables: Cancellables,
    metrics: Metrics,
    deadlines: Deadlines,
    family: Arc<crate::family::Family>,
) -> Result<()> {
    tokio::fs::create_dir_all(&destination).await?;

    let state = Arc::new(ServerState {
        me,
        destination: destination.clone(),
        in_progress: Default::default(),
        publication: Default::default(),
        verified: Default::default(),
        gatekeeper,
        cancellables,
        metrics,
        listener: listener.clone(),
        deadlines,
        family,
        limit: Default::default(),
    });

    // The per-address limit admits on entry, before reading the body.
    let limited = || axum::middleware::from_fn_with_state(state.clone(), per_address);
    let app = Router::new()
        .route(ROUTE_IDENTITY, get(identity))
        .route(ROUTE_TRANSFER, post(propose).layer(DefaultBodyLimit::max(OFFER_LIMIT)).layer(limited()))
        .route(ROUTE_CHUNKS, put(chunks))
        .route(ROUTE_CANCEL, post(cancel_endpoint))
        .route(
            ROUTE_INVITATION,
            post(invitation).layer(DefaultBodyLimit::max(crate::exchange::DELIVERY_LIMIT)).layer(limited()),
        )
        .route(
            ROUTE_EXCHANGE,
            post(exchange).layer(DefaultBodyLimit::max(crate::exchange::DELIVERY_LIMIT)).layer(limited()),
        )
        .with_state(state.clone());

    let tcp_listener = tokio::net::TcpListener::bind(("0.0.0.0", port))
        .await
        .with_context(|| format!("não consegui escutar na porta {port} — já está em uso?"))?;
    let real_port = tcp_listener.local_addr()?.port();

    // Failing to announce is no reason not to receive: on a network that blocks
    // multicast, typing the address by hand still works.
    let announcement = crate::discovery::announce(&state.me.public(), real_port).ok();

    listener(Event::Listening {
        port: real_port,
        announced: announcement.is_some(),
    });
    let _announcement = announcement;

    // `into_make_service_with_connect_info` so `chunks` knows the sender's
    // address, and can notify it on a cancellation.
    axum::serve(
        tcp_listener,
        app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The HTTP status says the kind of failure, for proxies and logs; what
    /// counts is the code, the only thing the body carries.
    #[test]
    fn each_code_has_its_status_and_the_body_only_carries_the_code() {
        let table = [
            (Rejection::DifferentVersion, 426),
            (Rejection::InvalidSignature, 403),
            (Rejection::NotForMe, 403),
            (Rejection::Revoked, 403),
            (Rejection::NotYetAccepted, 403),
            (Rejection::Busy, 423),
            (Rejection::Full, 503),
            (Rejection::Cancelled, 409),
            (Rejection::AlreadyInFamily, 409),
            (Rejection::NotMember, 403),
            (Rejection::NotSaved, 500),
            (Rejection::Internal, 500),
            (Rejection::InvalidManifest, 400),
            (Rejection::Unknown, 400),
            (Rejection::Changed, 400),
            (Rejection::Mismatch, 400),
            (Rejection::OutOfOrder, 400),
            (Rejection::Dropped, 400),
            (Rejection::WentSilent, 400),
        ];
        for (code, state) in table {
            let (s, Json(body)) = rejection(code);
            assert_eq!(s.as_u16(), state, "{code:?}");
            assert_eq!(serde_json::to_value(&body).unwrap(), serde_json::json!({ "code": code }));
        }
    }

    /// A broken symbolic link with the final name is a taken name: it moves on to
    /// the next, instead of failing forever (receber-7). And what is published is
    /// the content, not an empty marker.
    #[cfg(unix)]
    #[test]
    fn a_broken_link_at_the_name_moves_to_the_next() {
        let d = std::env::temp_dir().join(format!("pombo-publicar-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let content = vec![7u8; 3000];
        let manifest = Manifest::from_reader("foto.jpg", std::io::Cursor::new(content.clone())).unwrap();
        std::os::unix::fs::symlink(d.join("nao-existe"), d.join("foto.jpg")).unwrap();
        let source_path = d.join("x.partial");
        std::fs::write(&source_path, &content).unwrap();
        let published = save_without_replacing(&source_path, &d, &manifest).unwrap();
        assert_eq!(published, d.join("foto (1).jpg"));
        assert_eq!(std::fs::read(&published).unwrap(), content);
        assert!(!source_path.exists());
        assert!(std::fs::symlink_metadata(d.join("foto.jpg")).unwrap().file_type().is_symlink(), "what was there is not touched");
        // The same file again: what is already there stays.
        std::fs::write(&source_path, &content).unwrap();
        assert_eq!(save_without_replacing(&source_path, &d, &manifest).unwrap(), published);
        assert!(!source_path.exists());
        // A valid link, to a file with the same content, does not serve as the final
        // name either: it moves on to the next.
        std::fs::write(d.join("fora.jpg"), &content).unwrap();
        std::os::unix::fs::symlink(d.join("fora.jpg"), d.join("outra.jpg")).unwrap();
        let manifest = Manifest::from_reader("outra.jpg", std::io::Cursor::new(content.clone())).unwrap();
        std::fs::write(&source_path, &content).unwrap();
        let published = save_without_replacing(&source_path, &d, &manifest).unwrap();
        assert_eq!(published, d.join("outra (1).jpg"));
        assert!(std::fs::symlink_metadata(&published).unwrap().is_file());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_code_survives_context_above_and_below() {
        let io = || Err::<(), _>(std::io::Error::other("disco cheio"));
        assert_eq!(code_of(&io().context(Rejection::NotSaved).unwrap_err()), Rejection::NotSaved);
        let outsider = anyhow::Error::new(Rejection::OutOfOrder).context("pediu o bloco 3");
        assert_eq!(code_of(&outsider), Rejection::OutOfOrder);
        assert_eq!(code_of(&anyhow::anyhow!("outra coisa")), Rejection::Internal);
    }

    #[test]
    fn name_is_reduced_to_the_last_component() {
        assert_eq!(safe_name("ferias.mp4"), "ferias.mp4");
        assert_eq!(safe_name("com espaços.mkv"), "com espaços.mkv");
    }

    #[test]
    fn path_traversal_is_neutralized() {
        // The name comes from another machine; without this it would write outside
        // the folder.
        assert_eq!(safe_name("/etc/passwd"), "passwd");
        assert_eq!(safe_name("../../../etc/passwd"), "passwd");
        assert_eq!(safe_name(".."), "recebido");
        assert_eq!(safe_name("/"), "recebido");
        assert_eq!(safe_name(""), "recebido");
    }

    #[test]
    fn a_linux_timestamp_becomes_writable_on_windows() {
        // The real case: names like this come from screen recorders on Linux and
        // Android, and Windows rejects them on saving.
        assert_eq!(
            acceptable_on_windows("2026-06-22 23:04:58.mkv"),
            "2026-06-22 23_04_58.mkv"
        );
    }

    #[test]
    fn characters_forbidden_on_windows_are_replaced() {
        assert_eq!(acceptable_on_windows(r#"a<b>c:d"e|f?g*h"#), "a_b_c_d_e_f_g_h");
        assert_eq!(acceptable_on_windows("com\u{1}controlo"), "com_controlo");
    }

    #[test]
    fn trailing_dot_or_space_is_removed() {
        // Windows silently removed them, and the file ended up with a different name
        // from the one confirmed in the offer.
        assert_eq!(acceptable_on_windows("nota."), "nota");
        assert_eq!(acceptable_on_windows("nota "), "nota");
    }

    #[test]
    fn ms_dos_device_names_are_avoided() {
        // Still reserved, with or without an extension.
        assert_eq!(acceptable_on_windows("CON"), "_CON");
        assert_eq!(acceptable_on_windows("con.txt"), "_con.txt");
        assert_eq!(acceptable_on_windows("COM1.log"), "_COM1.log");
        assert_eq!(acceptable_on_windows("console.txt"), "console.txt");
    }

    #[test]
    fn alternative_names_keep_the_extension_and_fit_the_limit() {
        assert_eq!(alternative_name("foto.jpg", 0), "foto.jpg");
        assert_eq!(alternative_name("foto.jpg", 2), "foto (2).jpg");
        assert_eq!(alternative_name(".bashrc", 1), ".bashrc (1)");
        assert_eq!(alternative_name("LEIAME", 1), "LEIAME (1)");
        let long = format!("{}.mkv", "á".repeat(130));
        let short = alternative_name(&long, 7);
        assert!(short.len() <= 255 && short.ends_with(" (7).mkv"), "{short}");
    }

    proptest::proptest! {
        /// The name comes from another machine: whatever comes, what is saved is a
        /// single component, usable and within the limit.
        #[test]
        fn any_received_name_gives_a_file_inside_the_folder(
            raw in proptest::prop_oneof![
                "\\PC*",
                ".{0,400}",
                r"(\.\.|/|\\|\x00|\n| |\.|a|á){0,300}",
            ],
            n in 0u32..10_000,
        ) {
            let name = alternative_name(&safe_name(&raw), n);
            proptest::prop_assert!(!name.is_empty() && name.len() <= 255, "{name:?}");
            proptest::prop_assert!(!name.contains('\0'), "{name:?}");
            let components: Vec<_> = std::path::Path::new(&name).components().collect();
            proptest::prop_assert!(
                matches!(components[..], [std::path::Component::Normal(c)] if c == name.as_str()),
                "{name:?} → {components:?}"
            );
        }
    }

    #[test]
    fn a_read_error_does_not_pass_for_end_of_partial() {
        // Treating it as the end would truncate good chunks.
        struct Broken;
        impl std::io::Read for Broken {
            fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
                Err(std::io::Error::other("setor ilegível"))
            }
        }
        assert!(good_chunks(Broken, &Manifest::from_bytes("f", b"ola")).is_err());
    }

    #[test]
    fn an_oversized_extension_counts_as_part_of_the_name() {
        let fair = format!("f.{}", "x".repeat(31));
        assert_eq!(alternative_name(&fair, 1), format!("f (1).{}", "x".repeat(31)));
        let oversized = format!("f.{}", "x".repeat(32));
        assert_eq!(alternative_name(&oversized, 1), format!("{oversized} (1)"));
    }

    #[test]
    fn a_name_that_vanishes_entirely_has_a_fallback() {
        assert_eq!(acceptable_on_windows("..."), "recebido");
    }
}
