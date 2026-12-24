use crate::limit::AcceptedWork;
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
    crypto::{SEAL_OVERHEAD, TransferKey, open_chunk},
    identity::{Identity, PublicIdentity},
};
use tokio::io::{AsyncSeekExt, AsyncWriteExt};

use crate::{
    Cancellables, Event, Metrics, Listener, Deadlines,
    trusted::Admission,
    metrics::{Every, Pace, Phases, time_it},
    protocol::{Cancellation, Side, sign_cancellation},
    registry::Warned,
    protocol::{Acceptance, OFFER_LIMIT, Offer, Rejection, RejectionBody, VERSION, route_for},
    settings::SettingsFile,
    asks::{Asks, Said, Through, Verdict},
    protocol::{ROUTE_ANSWER, ROUTE_CANCEL, ROUTE_CHUNKS, ROUTE_EXCHANGE, ROUTE_IDENTITY, ROUTE_INVITATION, ROUTE_KEY, ROUTE_TRANSFER, ROUTE_VERSIONS, SPOKEN},
    texts,
};

pub type Gatekeeper = Arc<dyn Fn(&PublicIdentity) -> Result<Admission> + Send + Sync>;

pub type Rejected = (StatusCode, Json<RejectionBody>);

pub fn rejection(code: Rejection) -> Rejected {
    let state = match code {
        Rejection::DifferentVersion => StatusCode::UPGRADE_REQUIRED,
        Rejection::InvalidSignature | Rejection::NotForMe | Rejection::Revoked | Rejection::Suspended | Rejection::NotMember => {
            StatusCode::FORBIDDEN
        }
        Rejection::NotYetAccepted | Rejection::Asking | Rejection::Declined => StatusCode::FORBIDDEN,
        Rejection::Busy => StatusCode::LOCKED,
        Rejection::Full => StatusCode::SERVICE_UNAVAILABLE,
        Rejection::NoSpace => StatusCode::INSUFFICIENT_STORAGE,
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

fn code_of(e: &anyhow::Error) -> Rejection {
    e.downcast_ref::<Rejection>()
        .or_else(|| e.chain().find_map(|c| c.downcast_ref::<Rejection>()))
        .copied()
        .unwrap_or(Rejection::Internal)
}

enum Phase {
    Verifying,
    Pending(Box<Proposal>),
    Receiving(String),
}

struct Proposal {
    session: String,
    have: u32,
    stamp: Option<Stamp>,
    manifest: Manifest,
    key: TransferKey,
    reply_port: u16,
    sender_ip: std::net::IpAddr,
    announced: bool,
    cancel: crate::Cancel,
}

impl Proposal {
    fn first_announcement(&mut self, session: &str) -> bool {
        if self.session != session || self.announced {
            return false;
        }
        self.announced = true;
        true
    }
}

pub struct Moved {
    pub path: std::path::PathBuf,
    pub file: std::fs::File,
}

pub type FindMoved = Arc<dyn Fn(&str) -> Option<Moved> + Send + Sync>;

pub const KEPT_FREE: u64 = 64 << 20;

#[derive(Clone)]
pub struct Destination {
    folder: std::path::PathBuf,
    find_moved: Option<FindMoved>,
    free_space: fn(&std::path::Path) -> Option<u64>,
    relay: Option<crate::relayed::RelayAt>,
    admin_key: Option<std::path::PathBuf>,
    public_list: crate::beacon::Bootstrap,
    asks: Arc<Asks>,
    settings: Arc<SettingsFile>,
    deliver_to: Option<std::path::PathBuf>,
}

impl From<std::path::PathBuf> for Destination {
    fn from(folder: std::path::PathBuf) -> Self {
        Self { folder, find_moved: None, free_space: crate::disk::free_space, relay: None, admin_key: None, public_list: None, asks: Asks::nobody(), settings: Arc::new(SettingsFile::in_memory(Default::default())), deliver_to: None }
    }
}

impl Destination {
    pub fn whose_files_move_on(folder: std::path::PathBuf, find_moved: FindMoved) -> Self {
        Self { find_moved: Some(find_moved), ..Self::from(folder) }
    }

    pub fn collecting_from(self, relay: crate::relayed::RelayAt) -> Self {
        Self { relay: Some(relay), ..self }
    }

    pub fn handing_the_family_with(self, admin_key: std::path::PathBuf) -> Self {
        Self { admin_key: Some(admin_key), ..self }
    }

    pub fn looking_for_the_relay_from(self, nodes: Vec<String>) -> Self {
        Self { public_list: Some(nodes), ..self }
    }

    pub fn delivering_to(self, folder: std::path::PathBuf) -> Self {
        Self { deliver_to: Some(folder), ..self }
    }

    fn delivery(&self) -> std::path::PathBuf {
        let Some(usual) = &self.deliver_to else { return self.folder.clone() };
        self.settings.now().folder.map_or_else(|| usual.clone(), |chosen| chosen.place.into())
    }

    pub fn obeying(self, settings: Arc<SettingsFile>) -> Self {
        Self { settings, ..self }
    }

    pub fn asking_first(self, asks: Arc<Asks>) -> Self {
        Self { asks, ..self }
    }

    pub fn measuring_free_space_with(self, free_space: fn(&std::path::Path) -> Option<u64>) -> Self {
        Self { free_space, ..self }
    }

    fn space_missing(&self, manifest: &Manifest, already: u32) -> Option<u64> {
        let left = manifest.size.saturating_sub(u64::from(already) * u64::from(manifest.chunk_size));
        let copy_on_the_way = if self.find_moved.is_some() { manifest.size } else { 0 };
        let needed = left + copy_on_the_way + KEPT_FREE;
        let missing = |folder: &std::path::Path, needed: u64| needed.checked_sub((self.free_space)(folder)?).filter(|&missing| missing > 0);
        missing(&self.folder, needed).or_else(|| missing(&self.delivery(), manifest.size + KEPT_FREE).filter(|_| self.delivery() != self.folder))
    }

    fn already_has(&self, manifest: &Manifest) -> Option<std::path::PathBuf> {
        already_here(&self.delivery(), manifest).or_else(|| already_here(&self.folder, manifest)).or_else(|| {
            let moved = self.find_moved.as_ref()?(&hex::encode(manifest.root))?;
            let whole = moved.file.metadata().is_ok_and(|m| m.len() == manifest.size)
                && good_chunks(&moved.file, manifest).is_ok_and(|n| n == manifest.expected_chunks());
            whole.then_some(moved.path)
        })
    }
}

struct ServerState {
    me: Identity,
    destination: Destination,
    in_progress: Mutex<HashMap<String, Phase>>,
    publication: Arc<tokio::sync::Mutex<()>>,
    verified: Mutex<HashMap<String, Verified>>,
    gatekeeper: Gatekeeper,
    cancellables: Cancellables,
    metrics: Metrics,
    listener: Listener,
    deadlines: Deadlines,
    family: Arc<crate::family::Family>,
    limit: crate::limit::Limit,
    seen_offers: Mutex<SeenOffers>,
    keys: crate::keys::Keys,
}

const OFFERS_REMEMBERED: usize = 4096;
const SEEN_OFFERS_FILE: &str = "seen-offers";

#[derive(Default)]
struct SeenOffers {
    order: std::collections::VecDeque<[u8; 16]>,
    set: std::collections::HashSet<[u8; 16]>,
    path: Option<std::path::PathBuf>,
}

impl SeenOffers {
    fn load(path: Option<std::path::PathBuf>) -> Self {
        let mut seen = Self { path, ..Self::default() };
        let Some(bytes) = seen.path.as_deref().and_then(crate::disk::read) else { return seen };
        let Ok(encoded) = serde_json::from_slice::<Vec<String>>(&bytes) else { return seen };
        for nonce in encoded {
            let Ok(nonce) = hex::decode(&nonce).and_then(|b| <[u8; 16]>::try_from(b).map_err(|_| hex::FromHexError::InvalidStringLength)) else {
                continue;
            };
            seen.remember(nonce);
        }
        seen
    }

    fn first_time(&mut self, nonce: [u8; 16]) -> bool {
        let new = self.remember(nonce);
        if new {
            self.save();
        }
        new
    }

    fn remember(&mut self, nonce: [u8; 16]) -> bool {
        if !self.set.insert(nonce) {
            return false;
        }
        self.order.push_back(nonce);
        if self.order.len() > OFFERS_REMEMBERED
            && let Some(oldest) = self.order.pop_front()
        {
            self.set.remove(&oldest);
        }
        true
    }

    fn has(&self, nonce: &[u8; 16]) -> bool {
        self.set.contains(nonce)
    }

    fn forget(&mut self, nonce: [u8; 16]) {
        if self.set.remove(&nonce) {
            self.order.retain(|n| *n != nonce);
            self.save();
        }
    }

    fn save(&self) {
        let Some(path) = &self.path else { return };
        let encoded: Vec<String> = self.order.iter().map(hex::encode).collect();
        if let Ok(bytes) = serde_json::to_vec(&encoded) {
            let _ = crate::disk::write_whole(path, &bytes);
        }
    }
}

pub(crate) struct Standby {
    state: Arc<ServerState>,
    id: String,
    signal_value: Option<crate::Cancel>,
    delivered: bool,
}

impl Standby {
    fn for_offer(state: &Arc<ServerState>, id: &str) -> Result<Self, Rejected> {
        let mut map = state.in_progress.lock().unwrap();
        match map.get(id) {
            Some(Phase::Verifying | Phase::Receiving(_)) => {
                return Err(rejection(Rejection::Busy));
            }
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

    fn for_chunks(
        state: &Arc<ServerState>,
        id: &str,
        session: &str,
    ) -> Result<(Self, Box<Proposal>), Rejected> {
        let busy = || rejection(Rejection::Busy);
        let mut map = state.in_progress.lock().unwrap();
        match map.remove(id) {
            Some(Phase::Pending(p)) if p.session == session && p.announced => Err(rejection(Rejection::Cancelled)),
            Some(Phase::Pending(p)) if p.session == session => {
                map.insert(id.to_string(), Phase::Receiving(p.session.clone()));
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
            if tokio::time::timeout_at(end, signal_value.cancelled()).await.is_ok() {
                announce_cancellation(&state, &id, &session).await;
                tokio::time::sleep_until(end).await;
            }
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

const MAX_IN_PROGRESS: usize = 32;

async fn announce_cancellation(state: &ServerState, id: &str, session: &str) {
    let (signal_value, destination) = {
        let mut map = state.in_progress.lock().unwrap();
        let Some(Phase::Pending(p)) = map.get_mut(id) else { return };
        if !p.first_announcement(session) {
            return;
        }
        let destination = (p.reply_port != 0).then(|| std::net::SocketAddr::new(p.sender_ip, p.reply_port));
        (p.cancel.clone(), destination)
    };
    state.cancellables.remove(&signal_value);
    (state.listener)(Event::Cancelled { id: id.to_string() });
    if let Some(destination) = destination {
        let notice = sign_cancellation(&state.me, Side::Reception, session);
        crate::notify_cancellation(&format!("http://{destination}"), session, &notice).await;
    }
}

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
    let cancelled = signal_value.is_cancelled();
    let id = id.to_string();
    (state.listener)(if cancelled {
        Event::Cancelled { id }
    } else {
        Event::Failed { id, error: "the sender never sent the file".into() }
    });
}

fn safe_name(raw: &str) -> String {
    let base = std::path::Path::new(raw)
        .file_name()
        .map_or_else(|| "received".into(), |n| n.to_string_lossy().into_owned())
        .replace('\0', "_");

    #[cfg(windows)]
    let base = acceptable_on_windows(&base);

    if base.to_ascii_lowercase().ends_with(PARTIAL_SUFFIX) {
        return format!("{base}_");
    }
    base
}

const PARTIAL_SUFFIX: &str = ".partial";

pub fn finished_files(received: &std::path::Path) -> Vec<std::path::PathBuf> {
    let Ok(entries) = std::fs::read_dir(received) else { return Vec::new() };
    let mut files: Vec<_> = entries
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .filter(|e| !e.file_name().to_string_lossy().ends_with(PARTIAL_SUFFIX))
        .map(|e| e.path())
        .collect();
    files.sort();
    files
}

pub const STILL_ARRIVING_WITHIN: Duration = Duration::from_secs(10 * 60);

pub fn unfinished_files(received: &std::path::Path, now: std::time::SystemTime) -> Vec<(std::path::PathBuf, u64)> {
    let Ok(entries) = std::fs::read_dir(received) else { return Vec::new() };
    entries
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().ends_with(PARTIAL_SUFFIX))
        .filter_map(|e| Some((e.path(), e.metadata().ok().filter(std::fs::Metadata::is_file)?)))
        .filter(|(_, m)| m.modified().is_ok_and(|at| now.duration_since(at).is_ok_and(|quiet| quiet >= STILL_ARRIVING_WITHIN)))
        .map(|(path, m)| (path, m.len()))
        .collect()
}

#[cfg_attr(not(windows), allow(dead_code))]
fn acceptable_on_windows(name: &str) -> String {
    const FORBIDDEN_CHARS: &[char] = &['<', '>', ':', '"', '/', '\\', '|', '?', '*'];

    let clean: String = name
        .chars()
        .map(|c| {
            if FORBIDDEN_CHARS.contains(&c) || (c as u32) < 0x20 {
                '_'
            } else {
                c
            }
        })
        .collect();

    let clean = clean.trim_end_matches(['.', ' ']);

    const RESERVED: &[&str] = &[
        "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
        "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
    ];

    let root = clean.split('.').next().unwrap_or("");
    if RESERVED.iter().any(|r| root.eq_ignore_ascii_case(r)) {
        return format!("_{clean}");
    }

    if clean.is_empty() {
        return "received".into();
    }
    clean.to_string()
}

fn partial(state: &ServerState, id: &str) -> std::path::PathBuf {
    state.destination.folder.join(format!("{id}{PARTIAL_SUFFIX}"))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Stamp {
    size: u64,
    altered: Option<std::time::SystemTime>,
    file: (u64, u64),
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

    fn read(path: &std::path::Path) -> std::io::Result<Option<Self>> {
        match std::fs::symlink_metadata(path) {
            Ok(m) => Ok(Some(Self::from(&m))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }
}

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

fn prepare_partial(path: &std::path::Path, manifest: &Manifest) -> std::io::Result<u32> {
    if std::fs::symlink_metadata(path).is_ok_and(|m| !m.is_file()) {
        std::fs::remove_file(path)?;
    }
    let file = match pombo_correio_core::regular::open_with(path, std::fs::OpenOptions::new().read(true).write(true)) {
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
    let bytes = (u64::from(good) * u64::from(manifest.chunk_size)).min(manifest.size);
    if file.metadata()?.len() != bytes {
        file.set_len(bytes)?;
    }
    Ok(good)
}

#[derive(Debug, Clone, Copy)]
struct Verified {
    stamp: Stamp,
    size: u64,
    chunk_size_of: u32,
    good: u32,
}

struct Partial {
    good: u32,
    stamp: Option<Stamp>,
    parsed: bool,
    remember: Option<Verified>,
}

#[expect(clippy::suspicious_operation_groupings, reason = "the remembered chunk size against the manifest's, field to its own field")]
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

fn alternative_name(name: &str, n: u32) -> String {
    const LIMIT: usize = 255;
    let path = std::path::Path::new(name);
    let (mut root, mut extension) = match (path.file_stem(), path.extension()) {
        (Some(r), Some(e)) => (r.to_string_lossy().into_owned(), format!(".{}", e.to_string_lossy())),
        _ => (name.to_string(), String::new()),
    };
    if extension.len() > 32 {
        root = name.to_string();
        extension.clear();
    }
    let suffix = if n == 0 { String::new() } else { format!(" ({n})") };
    let leftover = LIMIT - suffix.len() - extension.len();
    let mut end = leftover.min(root.len());
    while !root.is_char_boundary(end) {
        end -= 1;
    }
    root.truncate(end);
    format!("{root}{suffix}{extension}")
}

fn same_content(path: &std::path::Path, manifest: &Manifest) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.len() == manifest.size)
        && pombo_correio_core::regular::open(path)
            .and_then(|f| good_chunks(f, manifest))
            .is_ok_and(|n| n == manifest.expected_chunks())
}

const MISSING_IN_A_ROW: u32 = 100;

fn already_here(destination: &std::path::Path, manifest: &Manifest) -> Option<std::path::PathBuf> {
    let name = safe_name(&manifest.name);
    let mut missing = 0;
    (0..10_000)
        .map(|n| destination.join(alternative_name(&name, n)))
        .take_while(|target| {
            missing = if std::fs::symlink_metadata(target).is_ok() { 0 } else { missing + 1 };
            missing <= MISSING_IN_A_ROW
        })
        .find(|target| same_content(target, manifest))
}

fn save_without_replacing(
    source_path: &std::path::Path,
    destination: &std::path::Path,
    manifest: &Manifest,
) -> std::io::Result<std::path::PathBuf> {
    let partial = pombo_correio_core::regular::open_with(source_path, std::fs::OpenOptions::new().write(true))?;
    if partial.metadata()?.len() != manifest.size {
        return Err(std::io::Error::other("the partial file does not have the file's size"));
    }
    if let Some(when) = manifest.modified_at() {
        let _ = partial.set_modified(when);
    }
    partial.sync_all()?;
    drop(partial);

    match publish_in(source_path, destination, manifest) {
        Err(e) if e.kind() == std::io::ErrorKind::CrossesDevices => {
            let staged = destination.join(format!(".{}{PARTIAL_SUFFIX}", hex::encode(manifest.root)));
            let saved = copy_beside(source_path, &staged, manifest).and_then(|()| publish_in(&staged, destination, manifest));
            if saved.is_err() {
                let _ = std::fs::remove_file(&staged);
            } else {
                std::fs::remove_file(source_path)?;
            }
            saved
        }
        saved => saved,
    }
}

fn copy_beside(source_path: &std::path::Path, staged: &std::path::Path, manifest: &Manifest) -> std::io::Result<()> {
    let _ = std::fs::remove_file(staged);
    let mut source = pombo_correio_core::regular::open(source_path)?;
    let mut copy = pombo_correio_core::regular::open_with(staged, std::fs::OpenOptions::new().write(true).create_new(true))?;
    std::io::copy(&mut source, &mut copy)?;
    if let Some(when) = manifest.modified_at() {
        let _ = copy.set_modified(when);
    }
    copy.sync_all()
}

fn publish_in(source_path: &std::path::Path, destination: &std::path::Path, manifest: &Manifest) -> std::io::Result<std::path::PathBuf> {
    let name = safe_name(&manifest.name);
    for n in 0..10_000 {
        let target = destination.join(alternative_name(&name, n));
        match publish_at(source_path, &target) {
            Ok(()) => {
                crate::disk::sync_dir(&target);
                return Ok(target);
            }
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
    Err(std::io::Error::other("there are too many files with this name"))
}

fn publish_at(source_path: &std::path::Path, target: &std::path::Path) -> std::io::Result<()> {
    match std::fs::hard_link(source_path, target) {
        Ok(()) => return std::fs::remove_file(source_path),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => return Err(e),
        Err(_) => {}
    }
    pombo_correio_core::regular::open_with(target, std::fs::OpenOptions::new().write(true).create_new(true))?;
    std::fs::rename(source_path, target).inspect_err(|_| {
        let _ = std::fs::remove_file(target);
    })
}

async fn publish(state: &ServerState, id: &str, manifest: &Manifest) -> Result<std::path::PathBuf> {
    let turn = state.publication.clone().lock_owned().await;
    let (source_path, destination, manifest) = (partial(state, id), state.destination.clone(), manifest.clone());
    let path = tokio::task::spawn_blocking(move || {
        let _turn = turn;
        save_without_replacing(&source_path, &destination.delivery(), &manifest)
            .or_else(|_| save_without_replacing(&source_path, &destination.folder, &manifest))
    })
    .await??;
    state.verified.lock().unwrap().remove(id);
    Ok(path)
}

async fn identity(State(e): State<Arc<ServerState>>) -> Json<pombo_correio_core::identity::PublicIdentity> {
    let mut me = e.me.public();
    if e.destination.settings.now().hidden {
        me.label.clear();
    }
    Json(me)
}

async fn newest_key(State(e): State<Arc<ServerState>>) -> Json<pombo_correio_core::keyring::SignedKey> {
    Json(e.keys.newest(&e.me, crate::keys::now()))
}

struct Unsealed {
    manifest: Manifest,
    key: TransferKey,
    from: PublicIdentity,
    previous_name: Option<String>,
}

fn open_offer(state: &ServerState, offer: &Offer) -> Result<Unsealed, Rejected> {
    if offer.version != VERSION {
        return Err(rejection(Rejection::DifferentVersion));
    }

    let at = crate::keys::now();
    let Some(mine) = state.keys.holds(&offer.to, at) else {
        return Err(rejection(Rejection::NotForMe));
    };
    let key = state.keys.open(&offer.envelope, at).map_err(|_| rejection(Rejection::NotForMe))?;
    let opened = offer.open(&key, &mine).ok_or_else(|| rejection(Rejection::InvalidSignature))?;
    let from = opened.from;
    let manifest: Manifest = serde_json::from_slice(&opened.manifest)
        .map_err(|_| rejection(Rejection::InvalidManifest))?;

    manifest
        .validate()
        .map_err(|_| rejection(Rejection::InvalidManifest))?;

    let previous_name = match (state.gatekeeper)(&from) {
        Ok(Admission::Acceptance { previous_name }) => previous_name,
        Ok(Admission::NotYetAccepted) => {
            (state.listener)(Event::NotYetAccepted {
                from: from.clone(),
                file: manifest.name.clone(),
                size: manifest.size,
            });
            return Err(rejection(Rejection::NotYetAccepted));
        }
        Ok(Admission::Revoked) => return Err(rejection(Rejection::Revoked)),
        Ok(Admission::Suspended) => return Err(rejection(Rejection::Suspended)),
        Ok(Admission::Blocked) => return Err(rejection(Rejection::Declined)),
        Err(e) => {
            (state.listener)(Event::Failed { id: hex::encode(manifest.root), error: format!("{e:#}") });
            return Err(rejection(Rejection::Internal));
        }
    };
    Ok(Unsealed { manifest, key, from, previous_name })
}

async fn ask_first(state: &Arc<ServerState>, unsealed: &Unsealed, offer: &Offer, through: Through) -> Result<(), Rejected> {
    let begun = partial(state, &hex::encode(unsealed.manifest.root));
    if tokio::fs::symlink_metadata(begun).await.is_ok() {
        return Ok(());
    }
    match state.destination.asks.may_receive(&unsealed.from, &unsealed.manifest, &offer.session(), through) {
        Verdict::Go => Ok(()),
        Verdict::Ask { new } => {
            if let Some(ask) = new {
                (state.listener)(Event::Asked(ask));
            }
            Err(rejection(Rejection::Asking))
        }
        Verdict::Refused => Err(rejection(Rejection::Declined)),
        Verdict::Full => Err(rejection(Rejection::Full)),
    }
}

async fn answer_endpoint(State(state): State<Arc<ServerState>>, Path(session): Path<String>) -> Result<Json<Said>, Rejected> {
    let said = state.destination.asks.hold(&session, crate::send::HOLD_AN_ANSWER_FOR).await;
    said.map(Json).ok_or_else(|| rejection(Rejection::Unknown))
}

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
    let unsealed = open_offer(&state, &offer)?;
    ask_first(&state, &unsealed, &offer, Through::ThisNetwork).await?;
    let (remembering, nonce) = (state.clone(), offer.nonce);
    let first_time = tokio::task::spawn_blocking(move || remembering.seen_offers.lock().unwrap().first_time(nonce))
        .await
        .map_err(|_| rejection(Rejection::Internal))?;
    if !first_time {
        return Err(rejection(Rejection::Unknown));
    }
    let id = hex::encode(unsealed.manifest.root);
    let standby = Standby::for_offer(&state, &id)?;
    state.limit.refund(sender.ip(), AcceptedWork::offer(&standby));

    tokio::spawn(prepare(standby, offer, sender.ip(), unsealed))
        .await
        .map_err(|_| rejection(Rejection::Internal))?
        .map(Json)
}

async fn prepare(
    mut standby: Standby,
    offer: Offer,
    sender_ip: std::net::IpAddr,
    unsealed: Unsealed,
) -> Result<Acceptance, Rejected> {
    let Unsealed { manifest, key, from, previous_name } = unsealed;
    let state = standby.state.clone();
    let id = standby.id.clone();
    let total = manifest.expected_chunks();

    let start = Instant::now();
    let path = partial(&state, &id);
    let previous = state.verified.lock().unwrap().get(&id).copied();
    let destination = state.destination.clone();
    let (found, manifest, here) = tokio::task::spawn_blocking(move || {
        if std::fs::symlink_metadata(&path).is_err()
            && let Some(here) = destination.already_has(&manifest)
        {
            let all = Partial { good: manifest.expected_chunks(), stamp: None, parsed: false, remember: None };
            return Ok((all, manifest, Some(here)));
        }
        Ok((verify_partial(&path, &manifest, previous)?, manifest, None))
    })
    .await
    .map_err(std::io::Error::other)
    .and_then(|r| r)
    .map_err(|e| {
        state.metrics.register_it("reception_failed", serde_json::json!({ "id": id, "error": format!("could not verify what had already arrived: {e}") }));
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
            serde_json::json!({ "id": id, "chunks": already, "ms": u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX) }),
        );
    }

    if already < total
        && let Some(missing) = state.destination.space_missing(&manifest, already)
    {
        state.metrics.register_it("reception_refused_space", serde_json::json!({ "id": id, "missing": missing }));
        (state.listener)(Event::Failed { id, error: texts::not_enough_space(&manifest.name, missing) });
        return Err(rejection(Rejection::NoSpace));
    }

    let session = if already == total { String::new() } else { offer.session() };
    let cancel: crate::Cancel = Default::default();
    state.cancellables.enroll(Side::Reception, &id, &session, &from, &cancel);
    standby.signal_value = Some(cancel.clone());

    (state.listener)(Event::Offer {
        id: id.clone(),
        session: session.clone(),
        from,
        file: manifest.name.clone(),
        size: manifest.size,
        previous_name,
        resume: already,
        total,
    });

    if already == total {
        let published = match here {
            Some(path) => Ok(path),
            None => publish(&state, &id, &manifest).await,
        };
        drop(standby);
        return match published {
            Ok(path) => {
                (state.listener)(Event::Received { id: id.clone(), path });
                Ok(Acceptance::signed(&state.me, &offer, already, session))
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

    Ok(Acceptance::signed(&state.me, &offer, already, session))
}

#[derive(serde::Deserialize)]
struct Request {
    from: u32,
}

fn accepted_as(state: &ServerState, session: &str) -> String {
    if session.is_empty() {
        return String::new();
    }
    let map = state.in_progress.lock().unwrap();
    map.iter()
        .find_map(|(id, phase)| {
            let of = match phase {
                Phase::Pending(p) => p.session.as_str(),
                Phase::Receiving(s) => s.as_str(),
                Phase::Verifying => "",
            };
            (of == session).then(|| id.clone())
        })
        .unwrap_or_default()
}

async fn cancel_endpoint(
    State(state): State<Arc<ServerState>>,
    Path(session): Path<String>,
    Json(notice): Json<Cancellation>,
) -> Result<StatusCode, Rejected> {
    match state.cancellables.warned(&session, &notice) {
        Warned::Stopped => close_pending(&state, &accepted_as(&state, &session), Some(&session)),
        Warned::Mismatch => return Err(rejection(Rejection::InvalidSignature)),
        Warned::Nobody => {}
    }
    Ok(StatusCode::OK)
}

async fn invitation(
    State(state): State<Arc<ServerState>>,
    Json(body): Json<crate::protocol::EncryptedList>,
) -> Result<StatusCode, Rejected> {
    if body.version != crate::protocol::VERSION {
        return Err(rejection(Rejection::DifferentVersion));
    }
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

async fn exchange(
    State(state): State<Arc<ServerState>>,
    ConnectInfo(who): ConnectInfo<std::net::SocketAddr>,
    Json(body): Json<crate::protocol::EncryptedList>,
) -> Result<axum::response::Response, Rejected> {
    use axum::response::IntoResponse;
    if body.version != crate::protocol::VERSION {
        return Err(rejection(Rejection::DifferentVersion));
    }
    let e = state.clone();
    let reply = tokio::task::spawn_blocking(move || {
        let sealed = body.sealed.clone();
        let opened = body.open(&e.me).ok_or(Rejection::NotForMe)?;
        let from = opened.from.clone();
        match crate::exchange::serve_exchange(&e.me, &e.family, &opened)? {
            Some(list) => Ok(Ok(list.encrypt(&e.me, &from))),
            None => Ok(Err(crate::protocol::ExchangeRefusal::sign(&e.me, &from, &sealed))),
        }
    })
    .await
    .map_err(|_| rejection(Rejection::Internal))?;
    if let Ok(Ok(list)) = &reply {
        state.limit.refund(who.ip(), AcceptedWork::exchange(list));
    }
    Ok(match reply.map_err(rejection)? {
        Ok(list) => Json(list).into_response(),
        Err(refusal) => (StatusCode::FORBIDDEN, Json(refusal)).into_response(),
    })
}

async fn chunks(
    State(state): State<Arc<ServerState>>,
    Path(session): Path<String>,
    Query(Request { from }): Query<Request>,
    ConnectInfo(sender): ConnectInfo<std::net::SocketAddr>,
    body: Body,
) -> Result<&'static str, Rejected> {
    let id = accepted_as(&state, &session);
    let to_announce = matches!(
        state.in_progress.lock().unwrap().get(&id),
        Some(Phase::Pending(p)) if p.session == session && !p.announced && p.cancel.is_cancelled()
    );
    if to_announce {
        announce_cancellation(&state, &id, &session).await;
    }
    let body = pieces(body.into_data_stream());
    let (standby, proposal) = match Standby::for_chunks(&state, &id, &session) {
        Ok(accepted) => accepted,
        Err(refused) => {
            keep_reading_so_the_reply_arrives(body);
            return Err(refused);
        }
    };
    let until = proposal.manifest.expected_chunks();
    tokio::spawn(receive(standby, proposal, from, until, sender.ip(), body))
        .await
        .map_err(|_| rejection(Rejection::Internal))?
}

type Pieces = std::pin::Pin<Box<dyn futures_util::Stream<Item = Result<bytes::Bytes, Box<dyn std::error::Error + Send + Sync>>> + Send>>;

fn pieces<S, E>(stream: S) -> Pieces
where
    S: futures_util::Stream<Item = Result<bytes::Bytes, E>> + Send + 'static,
    E: Into<Box<dyn std::error::Error + Send + Sync>>,
{
    Box::pin(stream.map(|r| r.map_err(Into::into)))
}

fn keep_reading_so_the_reply_arrives(mut body: Pieces) {
    tokio::spawn(tokio::time::timeout(crate::NOTICE_DEADLINE, async move {
        while let Some(Ok(_)) = body.next().await {}
    }));
}

enum End {
    Complete(std::path::PathBuf),
    Part,
    Cancelled { chunks: u32 },
}

async fn receive(
    standby: Standby,
    proposal: Box<Proposal>,
    from: u32,
    until: u32,
    sender_ip: std::net::IpAddr,
    mut body: Pieces,
) -> Result<&'static str, Rejected> {
    let state = standby.state.clone();
    let id = standby.id.clone();
    let end = receive_chunks(&state, &id, &proposal, (from, until), &mut body).await;
    drop(standby);

    let reply = match end {
        Ok(End::Complete(path)) => {
            (state.listener)(Event::Received { id, path });
            Ok("ok")
        }
        Ok(End::Part) => Ok("part"),
        Ok(End::Cancelled { chunks }) => {
            state.metrics.register_it("reception_cancelled", serde_json::json!({ "id": id, "chunks": chunks }));
            if proposal.reply_port != 0 {
                let base = format!("http://{}", std::net::SocketAddr::new(sender_ip, proposal.reply_port));
                let notice = sign_cancellation(&state.me, Side::Reception, &proposal.session);
                crate::notify_cancellation(&base, &proposal.session, &notice).await;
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
    };
    if reply.is_err() {
        keep_reading_so_the_reply_arrives(body);
    }
    reply
}

async fn receive_chunks(
    state: &ServerState,
    id: &str,
    proposal: &Proposal,
    (from, until): (u32, u32),
    stream: &mut Pieces,
) -> Result<End> {
    let Proposal { have: already, stamp, manifest, key, cancel, .. } = proposal;

    if from != *already {
        return Err(anyhow::Error::new(Rejection::OutOfOrder).context(format!("asked for chunk {from}, have {already}")));
    }

    let path = partial(state, id);
    if Stamp::read(&path).context(Rejection::NotSaved)? != *stamp {
        bail!(Rejection::Changed);
    }
    let mut file = tokio::fs::OpenOptions::new()
        .write(true)
        .create_new(stamp.is_none())
        .open(&path)
        .await
        .context(Rejection::NotSaved)?;
    let start = (u64::from(from) * u64::from(manifest.chunk_size)).min(manifest.size);
    file.seek(std::io::SeekFrom::Start(start)).await.context(Rejection::NotSaved)?;

    let total = manifest.expected_chunks();
    let mut index = from;
    let mut leftover: Vec<u8> = Vec::new();
    let mut moved: u64 = 0;
    let mut pace = Pace::new(Instant::now());

    let beginning = std::time::Instant::now();
    let mut phases = Phases::default();
    let mut sampling = Every::new(Duration::from_secs(1), Instant::now());
    state.metrics.register_it(
        "reception_start",
        serde_json::json!({ "id": id, "size": manifest.size, "from_chunk": from, "total_chunks": total }),
    );

    let until = until.min(total);
    'chunks: while index < until {
        if cancel.is_cancelled() {
            break 'chunks;
        }

        let expected = manifest.plain_len(index).context("index outside the manifest")? + SEAL_OVERHEAD;

        let t_network = std::time::Instant::now();
        let mut last_piece = Instant::now();
        while leftover.len() < expected {
            if cancel.is_cancelled() {
                break 'chunks;
            }
            let slice = Duration::from_millis(100).min(state.deadlines.inactivity);
            match tokio::time::timeout(slice, stream.next()).await {
                Err(_) if last_piece.elapsed() >= state.deadlines.inactivity => bail!(Rejection::WentSilent),
                Err(_) => {}
                Ok(Some(Ok(piece))) => {
                    leftover.extend_from_slice(&piece);
                    last_piece = Instant::now();
                }
                Ok(Some(Err(_)) | None) => {
                    if tokio::time::timeout(Duration::from_secs(2), cancel.cancelled()).await.is_ok() {
                        break 'chunks;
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

        if let Some(bytes_per_sec) = pace.bytes_per_sec(Instant::now(), moved, index >= total) {
            (state.listener)(Event::Progress {
                id: id.to_string(),
                done: index,
                total,
                bytes: moved,
                bytes_per_sec,
            });
        }

        if sampling.due(Instant::now(), false).is_some() {
            let s = beginning.elapsed().as_secs_f64();
            let mut sample = phases.json();
            sample["chunks"] = index.into();
            sample["bytes"] = moved.into();
            sample["mb_per_s"] = mb_per_s(moved, s).into();
            state.metrics.register_it("reception_sample", sample);
        }
    }

    file.flush().await.context(Rejection::NotSaved)?;
    let written = Stamp::from(&file.metadata().await.context(Rejection::NotSaved)?);
    drop(file);

    if index < until {
        return Ok(End::Cancelled { chunks: index });
    }
    if until < total {
        return Ok(End::Part);
    }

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
    summary["mb_per_s"] = mb_per_s(moved, s).into();
    state.metrics.register_it("reception_end", summary);

    Ok(End::Complete(final_))
}

pub(crate) fn mb_per_s(bytes: u64, seconds: f64) -> f64 {
    bytes as f64 / 1e6 / seconds.max(1e-9)
}

fn refused((_, Json(body)): Rejected) -> anyhow::Error {
    anyhow::Error::new(body.code)
}

pub const RETRY_A_DEPOSIT_AFTER: Duration = Duration::from_secs(60);

pub fn retry_a_deposit_after(failures: u32) -> Duration {
    Duration::from_secs(1u64 << failures.saturating_sub(1).min(6)).min(RETRY_A_DEPOSIT_AFTER)
}
const LOOK_AGAIN_WHILE_ASKING: Duration = Duration::from_secs(15);
const RELAY_UNREACHABLE_AT_MOST: Duration = Duration::from_secs(60);
const LONGEST_WAITING_LIST: usize = 4 * crate::protocol::OFFER_LIMIT;

fn longer(unreachable: Duration) -> Duration {
    (unreachable * 2).min(RELAY_UNREACHABLE_AT_MOST)
}

#[derive(Default)]
struct Retries(HashMap<String, (u32, Instant)>);

impl Retries {
    fn keep_only(&mut self, waiting: &[crate::relayed::Waiting]) {
        self.0.retain(|id, _| waiting.iter().any(|w| &w.id == id));
    }

    fn failed(&mut self, id: &str, now: Instant) {
        let failures = self.0.get(id).map_or(0, |(failures, _)| *failures) + 1;
        self.0.insert(id.to_string(), (failures, now + retry_a_deposit_after(failures)));
    }

    fn may_try(&self, id: &str, now: Instant) -> bool {
        self.0.get(id).is_none_or(|(_, at)| *at <= now)
    }

    fn next(&self, now: Instant) -> Option<Duration> {
        self.0.values().map(|(_, at)| *at).filter(|at| *at > now).min().map(|at| at - now)
    }
}

fn proof(state: &ServerState, pinned: &crate::relayed::RelayAt, path: &str) -> String {
    crate::relayed::Proof::header(&state.me, &pinned.fingerprint, path, crate::keys::now())
}

async fn collect_one(
    state: &Arc<ServerState>,
    link: &crate::relay_link::Link,
    pinned: &crate::relayed::RelayAt,
    waiting: &crate::relayed::Waiting,
) -> Result<()> {
    let (http, relay) = (&link.client, &link.base);
    use crate::relayed::{Delivered, ROUTE_DELIVERED, ROUTE_DEPOSIT_CHUNKS};
    let offer = waiting.deposit.offer.clone();
    let unsealed = match open_offer(state, &offer).map_err(refused) {
        Err(e) if code_of(&e) == Rejection::Declined => return refuse_at_the_relay(state, link, &waiting.id, &offer).await,
        opened => opened?,
    };
    let id = hex::encode(unsealed.manifest.root);
    let first = waiting.deposit.first;
    let end = first.saturating_add(waiting.deposit.total().unwrap_or(0)).min(unsealed.manifest.expected_chunks());
    let mut confirmed = end;
    let (remembering, nonce) = (state.clone(), offer.nonce);
    if first == 0 && !state.seen_offers.lock().unwrap().has(&nonce) {
        match ask_first(state, &unsealed, &offer, Through::TheRelay).await.map_err(refused) {
            Err(e) if code_of(&e) == Rejection::Declined => return refuse_at_the_relay(state, link, &waiting.id, &offer).await,
            asked => asked?,
        }
    }
    let first_time = tokio::task::spawn_blocking(move || remembering.seen_offers.lock().unwrap().first_time(nonce)).await?;
    let half_here = std::fs::symlink_metadata(partial(state, &id)).is_ok();
    if first > 0 && !half_here {
        let forgetting = state.clone();
        tokio::task::spawn_blocking(move || forgetting.seen_offers.lock().unwrap().forget(nonce)).await?;
        confirmed = 0;
    } else if first_time || half_here {
        let relay_ip = pinned.address.ip();
        let standby = Standby::for_offer(state, &id).map_err(refused)?;
        let accepted = prepare(standby, offer.clone(), relay_ip, unsealed).await.map_err(refused)?;
        if accepted.have < first {
            confirmed = accepted.have;
        } else if accepted.have < end {
            let path = route_for(ROUTE_DEPOSIT_CHUNKS, &waiting.id);
            let reply = http
                .get(format!("{relay}{path}?from={}", accepted.have - first))
                .header(crate::relayed::PROOF_HEADER, proof(state, pinned, &path))
                .send()
                .await
                .context(Rejection::Dropped)?;
            if !reply.status().is_success() {
                bail!(Rejection::Dropped);
            }
            let (standby, proposal) = Standby::for_chunks(state, &id, &accepted.session).map_err(refused)?;
            receive(standby, proposal, accepted.have, end, relay_ip, pieces(reply.bytes_stream())).await.map_err(refused)?;
        }
    }
    let acceptance = Acceptance::signed(&state.me, &offer, confirmed, String::new());
    let reply = http
        .post(format!("{relay}{}", route_for(ROUTE_DELIVERED, &waiting.id)))
        .json(&Delivered { identity: state.me.public(), acceptance })
        .send()
        .await?;
    anyhow::ensure!(reply.status().is_success(), "the relay did not take the confirmation: {}", reply.status());
    Ok(())
}

async fn refuse_at_the_relay(state: &ServerState, link: &crate::relay_link::Link, id: &str, offer: &Offer) -> Result<()> {
    let route = route_for(crate::relayed::ROUTE_REFUSED, id);
    let no = crate::relayed::Refused::signed(&state.me, offer);
    let reply = link.client.post(format!("{}{route}", link.base)).json(&no).send().await?;
    anyhow::ensure!(reply.status().is_success(), "the relay did not take the refusal: {}", reply.status());
    Ok(())
}

async fn publish_key(state: &ServerState, http: &reqwest::Client, relay: &str, published: &mut Option<u64>) {
    let key = state.keys.newest(&state.me, crate::keys::now());
    if *published == Some(key.number) {
        return;
    }
    let nameless = PublicIdentity { label: String::new(), ..state.me.public() };
    let body = crate::relayed::PublishedKey { identity: nameless, key };
    let number = body.key.number;
    if http.put(format!("{relay}{}", crate::relayed::ROUTE_KEY)).json(&body).send().await.is_ok_and(|r| r.status().is_success()) {
        *published = Some(number);
    }
}

const HAND_AGAIN: Duration = Duration::from_secs(60 * 60);

struct HandedOver {
    version: crate::relayed::Version,
    again: Option<Instant>,
}

impl HandedOver {
    fn by(answer: StatusCode, version: crate::relayed::Version, now: Instant) -> Option<Self> {
        let again = (answer == StatusCode::ACCEPTED).then(|| now + HAND_AGAIN);
        answer.is_success().then_some(Self { version, again })
    }

    fn stands(&self, now: Instant) -> bool {
        self.again.is_none_or(|at| now < at)
    }
}

async fn hand_family(state: &ServerState, http: &reqwest::Client, relay: &str, handed: &mut Option<HandedOver>) {
    let Some(admin_key) = &state.destination.admin_key else { return };
    let Some((version, family)) = state.family.at_relay(admin_key, handed.as_ref().filter(|h| h.stands(Instant::now())).map(|h| &h.version)) else { return };
    let Ok(reply) = http.put(format!("{relay}{}", crate::relayed::ROUTE_FAMILY)).json(&family).send().await else { return };
    match HandedOver::by(reply.status(), version, Instant::now()) {
        Some(taken) => *handed = Some(taken),
        None => state.metrics.register_it("family_not_handed", serde_json::json!({ "status": reply.status().as_u16() })),
    }
}

async fn learn_the_beacon(state: &ServerState, pinned: &crate::relayed::RelayAt, link: &crate::relay_link::Link) -> bool {
    let path = route_for(crate::relayed::ROUTE_BEACON, &hex::encode(state.me.public().fingerprint()));
    let asking = link.client.get(format!("{}{path}", link.base)).header(crate::relayed::PROOF_HEADER, proof(state, pinned, &path));
    let Ok(reply) = asking.send().await else { return false };
    if !reply.status().is_success() {
        return false;
    }
    let Ok(beacon) = crate::json_within(reply, crate::ANSWER_LIMIT).await else { return false };
    if state.family.beacons.of(pinned).as_ref() != Some(&beacon) {
        state.family.beacons.keep(pinned, beacon);
    }
    true
}

const FIRST_SEARCH_PAUSE: Duration = Duration::from_secs(60);
const LONGEST_SEARCH_PAUSE: Duration = Duration::from_secs(30 * 60);

struct Search {
    next: Instant,
    pause: Duration,
}

impl Search {
    fn ready() -> Self {
        Self { next: Instant::now(), pause: FIRST_SEARCH_PAUSE }
    }

    fn due(&mut self, now: Instant) -> bool {
        if now < self.next {
            return false;
        }
        self.next = now + self.pause;
        self.pause = (self.pause * 2).min(LONGEST_SEARCH_PAUSE);
        true
    }
}

async fn worth_linking_again_after_a_search(
    state: Arc<ServerState>,
    pinned: &crate::relayed::RelayAt,
    changes: &mut tokio::sync::watch::Receiver<()>,
) -> bool {
    let Some(beacon) = state.family.beacons.of(pinned) else { return false };
    let (list, weak) = (state.destination.public_list.clone(), Arc::downgrade(&state));
    drop(state);
    let looking = async {
        let dht = crate::beacon::enter(&list).await.ok()?;
        crate::beacon::find(&dht, &beacon, pinned).await
    };
    let found = tokio::select! {
        found = looking => found,
        Ok(()) = changes.changed() => return true,
    };
    let Some(state) = weak.upgrade() else { return false };
    state.metrics.register_it("relay_looked_for", serde_json::json!({ "found": found.is_some() }));
    if let Some(address) = found {
        state.family.beacons.found(pinned, address);
    }
    found.is_some()
}

fn relay_of(state: &ServerState) -> Option<crate::relayed::RelayAt> {
    state.destination.relay.or_else(|| state.family.relay())
}

async fn pause_or_change(pause: Duration, changes: &mut tokio::sync::watch::Receiver<()>) {
    let until = tokio::time::Instant::now() + pause;
    tokio::select! {
        () = tokio::time::sleep_until(until) => {}
        Ok(()) = changes.changed() => {}
    }
}

async fn collect(weak: std::sync::Weak<ServerState>, mut changes: tokio::sync::watch::Receiver<()>) {
    loop {
        changes.borrow_and_update();
        let Some(state) = weak.upgrade() else { return };
        let relay = relay_of(&state);
        drop(state);
        match relay {
            Some(pinned) => collect_from(&weak, pinned, &mut changes).await,
            None if changes.changed().await.is_err() => return,
            None => {}
        }
    }
}

async fn collect_from(
    weak: &std::sync::Weak<ServerState>,
    pinned: crate::relayed::RelayAt,
    changes: &mut tokio::sync::watch::Receiver<()>,
) {
    let mut linked: Option<crate::relay_link::Link> = None;
    let mut published = None;
    let mut handed = None;
    let mut retries = Retries::default();
    let mut unreachable = Duration::from_secs(1);
    let mut search = Search::ready();
    let mut knows_the_beacon = false;
    loop {
        changes.borrow_and_update();
        let Some(state) = weak.upgrade() else { return };
        if relay_of(&state) != Some(pinned) {
            return;
        }
        let link = match linked.clone() {
            Some(link) => link,
            None => match crate::relay_link::link(&pinned).await {
                Ok(link) => {
                    linked = Some(link.clone());
                    link
                }
                Err(e) => {
                    state.metrics.register_it("relay_not_proven", serde_json::json!({ "error": format!("{e:#}") }));
                    if search.due(Instant::now()) && worth_linking_again_after_a_search(state, &pinned, changes).await {
                        continue;
                    }
                    pause_or_change(unreachable, changes).await;
                    unreachable = longer(unreachable);
                    continue;
                }
            },
        };
        let (http, relay) = (&link.client, &link.base);
        hand_family(&state, http, relay, &mut handed).await;
        publish_key(&state, http, relay, &mut published).await;
        knows_the_beacon = knows_the_beacon || learn_the_beacon(&state, &pinned, &link).await;
        let fingerprint = hex::encode(state.me.public().fingerprint());
        let path = route_for(crate::relayed::ROUTE_WAITING, &fingerprint);
        let asking = http.get(format!("{relay}{path}")).header(crate::relayed::PROOF_HEADER, proof(&state, &pinned, &path));
        drop(state);
        let asked = tokio::select! {
            asked = asking.send() => asked,
            Ok(()) = changes.changed() => continue,
        };
        let waiting: Vec<crate::relayed::Waiting> = match asked {
            Ok(reply) if reply.status().is_success() => crate::json_within(reply, LONGEST_WAITING_LIST).await.unwrap_or_default(),
            _ => {
                linked = None;
                pause_or_change(unreachable, changes).await;
                unreachable = longer(unreachable);
                continue;
            }
        };
        unreachable = Duration::from_secs(1);
        search = Search::ready();
        let now = Instant::now();
        retries.keep_only(&waiting);
        let Some(asks) = weak.upgrade().map(|s| s.destination.asks.clone()) else { return };
        let mut answers = asks.changes();
        let sessions: Vec<String> = waiting.iter().map(|w| w.deposit.offer.session()).collect();
        asks.relay_holds_only(&sessions.iter().map(String::as_str).collect::<Vec<_>>());
        let unanswered = |w: &crate::relayed::Waiting| asks.said(&w.deposit.offer.session()) == Some(Said::Nothing);
        let due: Vec<_> = waiting.iter().filter(|w| retries.may_try(&w.id, now)).filter(|w| !unanswered(w)).collect();
        if due.is_empty() {
            let asking = waiting.iter().any(unanswered).then_some(LOOK_AGAIN_WHILE_ASKING);
            if let Some(pause) = asking.into_iter().chain(retries.next(now)).min() {
                tokio::select! {
                    () = pause_or_change(pause, changes) => {}
                    _ = answers.changed() => {}
                }
            }
            continue;
        }
        for w in due {
            let Some(state) = weak.upgrade() else { return };
            if let Err(e) = collect_one(&state, &link, &pinned, w).await
                && code_of(&e) != Rejection::Asking
            {
                state.metrics.register_it("collection_failed", serde_json::json!({ "deposit": w.id, "error": format!("{e:#}") }));
                retries.failed(&w.id, Instant::now());
            }
        }
    }
}

async fn keep_announced(me: Identity, port: u16, settings: Arc<SettingsFile>, family: Arc<crate::family::Family>, listener: Listener) {
    let (mut choices, mut families) = (settings.changes(), family.changes());
    let mut now = None;
    let mut _announcement = None;
    loop {
        choices.borrow_and_update();
        families.borrow_and_update();
        let hidden = settings.now().hidden.then(|| family.list().map(|list| list.root()));
        let who = me.public();
        let wanted = Some((hidden, who.label.clone()));
        if now != wanted {
            now = wanted;
            _announcement = None;
            _announcement = match hidden {
                None => crate::discovery::announce(&who, port).ok(),
                Some(Some(root)) => crate::discovery::announce_hidden(&who, &root, port).ok(),
                Some(None) => None,
            };
            listener(Event::Listening { port, announced: hidden.is_none() && _announcement.is_some() });
        }
        tokio::select! {
            changed = choices.changed() => if changed.is_err() { return },
            changed = families.changed() => if changed.is_err() { return },
        }
    }
}

struct StopsWithIt(tokio::task::JoinHandle<()>);

impl Drop for StopsWithIt {
    fn drop(&mut self) {
        self.0.abort();
    }
}

pub async fn serve(
    me: Identity,
    destination: impl Into<Destination>,
    gatekeeper: Gatekeeper,
    port: u16,
    listener: Listener,
    cancellables: Cancellables,
    metrics: Metrics,
) -> Result<()> {
    serve_in_family(me, destination, gatekeeper, port, listener, cancellables, metrics, Arc::new(crate::family::Family::none()))
        .await
}

#[allow(clippy::too_many_arguments)]
pub async fn serve_in_family(
    me: Identity,
    destination: impl Into<Destination>,
    gatekeeper: Gatekeeper,
    port: u16,
    listener: Listener,
    cancellables: Cancellables,
    metrics: Metrics,
    family: Arc<crate::family::Family>,
) -> Result<()> {
    serve_with_deadlines(me, destination, gatekeeper, port, listener, cancellables, metrics, Deadlines::default(), family).await
}

#[allow(clippy::too_many_arguments)]
pub async fn serve_with_deadlines(
    me: Identity,
    destination: impl Into<Destination>,
    gatekeeper: Gatekeeper,
    port: u16,
    listener: Listener,
    cancellables: Cancellables,
    metrics: Metrics,
    deadlines: Deadlines,
    family: Arc<crate::family::Family>,
) -> Result<()> {
    let destination = destination.into();
    tokio::fs::create_dir_all(&destination.folder).await?;
    let seen_offers_path = destination.folder.parent().map(|p| p.join(SEEN_OFFERS_FILE));
    let keys = match destination.folder.parent() {
        Some(data) => crate::keys::Keys::load(data.join(crate::keys::KEYS_FILE)),
        None => crate::keys::Keys::in_memory(),
    };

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
        seen_offers: Mutex::new(SeenOffers::load(seen_offers_path)),
        keys,
    });

    let _collecting_until_it_stops = StopsWithIt(tokio::spawn(collect(Arc::downgrade(&state), state.family.changes())));
    let tell = listener.clone();
    let ends = tokio::spawn(state.destination.asks.clone().tell_what_ends(move |id| tell(Event::AskEnded { id })));
    let _until_it_stops = StopsWithIt(ends);
    let limited = || axum::middleware::from_fn_with_state(state.clone(), per_address);
    let app = Router::new()
        .route(ROUTE_VERSIONS, get(|| async { Json(SPOKEN) }))
        .route(ROUTE_IDENTITY, get(identity))
        .route(ROUTE_KEY, get(newest_key))
        .route(ROUTE_TRANSFER, post(propose).layer(DefaultBodyLimit::max(OFFER_LIMIT)).layer(limited()))
        .route(ROUTE_CHUNKS, put(chunks))
        .route(ROUTE_ANSWER, get(answer_endpoint))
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
        .with_context(|| format!("could not listen on port {port}: is it already in use?"))?;
    let real_port = tcp_listener.local_addr()?.port();

    let announcing = tokio::spawn(keep_announced(
        state.me.clone(),
        real_port,
        state.destination.settings.clone(),
        state.family.clone(),
        listener,
    ));
    let _until_it_stops = StopsWithIt(announcing);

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

    #[test]
    fn the_search_for_the_relay_grows_rarer_and_starts_afresh_once_it_answers() {
        let start = Instant::now();
        let mut search = Search { next: start, pause: FIRST_SEARCH_PAUSE };
        assert!(search.due(start), "the first search waits");
        let day = 24 * 60 * 60;
        let searches = (0..day).step_by(30).filter(|s| search.due(start + Duration::from_secs(*s))).count();
        assert!((48..=56).contains(&searches), "{searches} searches in a day away");
        assert!(!search.due(start + Duration::from_secs(day)));
        assert!(Search::ready().due(Instant::now()));
    }

    #[test]
    fn a_failed_collection_is_tried_again_soon_then_less_often_up_to_a_minute() {
        let pauses: Vec<u64> = (1..=9).map(|n| retry_a_deposit_after(n).as_secs()).collect();
        assert_eq!(pauses, [1, 2, 4, 8, 16, 32, 60, 60, 60]);
        assert_eq!(retry_a_deposit_after(u32::MAX), RETRY_A_DEPOSIT_AFTER);
    }

    #[test]
    fn each_code_has_its_status_and_the_body_only_carries_the_code() {
        let table = [
            (Rejection::DifferentVersion, 426),
            (Rejection::InvalidSignature, 403),
            (Rejection::NotForMe, 403),
            (Rejection::Revoked, 403),
            (Rejection::Suspended, 403),
            (Rejection::NotYetAccepted, 403),
            (Rejection::Busy, 423),
            (Rejection::Full, 503),
            (Rejection::NoSpace, 507),
            (Rejection::Asking, 403),
            (Rejection::Declined, 403),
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
        assert_eq!(table.len(), Rejection::ALL.len(), "a code without its status here");
        for (code, state) in table {
            let (s, Json(body)) = rejection(code);
            assert_eq!(s.as_u16(), state, "{code:?}");
            assert_eq!(serde_json::to_value(&body).unwrap(), serde_json::json!({ "code": code }));
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_broken_link_at_the_name_moves_to_the_next() {
        let d = std::env::temp_dir().join(format!("pombo-publicar-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let content = vec![7u8; 3000];
        let manifest = Manifest::from_reader("photo.jpg", content.len() as u64, std::io::Cursor::new(content.clone())).unwrap();
        std::os::unix::fs::symlink(d.join("missing"), d.join("photo.jpg")).unwrap();
        let source_path = d.join("x.partial");
        std::fs::write(&source_path, &content).unwrap();
        let published = save_without_replacing(&source_path, &d, &manifest).unwrap();
        assert_eq!(published, d.join("photo (1).jpg"));
        assert_eq!(std::fs::read(&published).unwrap(), content);
        assert!(!source_path.exists());
        assert!(std::fs::symlink_metadata(d.join("photo.jpg")).unwrap().file_type().is_symlink(), "what was there is not touched");
        std::fs::write(&source_path, &content).unwrap();
        assert_eq!(save_without_replacing(&source_path, &d, &manifest).unwrap(), published);
        assert!(!source_path.exists());
        std::fs::write(d.join("fora.jpg"), &content).unwrap();
        std::os::unix::fs::symlink(d.join("outside.jpg"), d.join("another.jpg")).unwrap();
        let manifest = Manifest::from_reader("another.jpg", content.len() as u64, std::io::Cursor::new(content.clone())).unwrap();
        std::fs::write(&source_path, &content).unwrap();
        let published = save_without_replacing(&source_path, &d, &manifest).unwrap();
        assert_eq!(published, d.join("another (1).jpg"));
        assert!(std::fs::symlink_metadata(&published).unwrap().is_file());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_code_survives_context_above_and_below() {
        let io = || Err::<(), _>(std::io::Error::other("disco cheio"));
        assert_eq!(code_of(&io().context(Rejection::NotSaved).unwrap_err()), Rejection::NotSaved);
        let outsider = anyhow::Error::new(Rejection::OutOfOrder).context("asked for chunk 3");
        assert_eq!(code_of(&outsider), Rejection::OutOfOrder);
        assert_eq!(code_of(&anyhow::anyhow!("something else")), Rejection::Internal);
    }

    #[test]
    fn name_is_reduced_to_the_last_component() {
        assert_eq!(safe_name("ferias.mp4"), "ferias.mp4");
        assert_eq!(safe_name("with spaces.mkv"), "with spaces.mkv");
    }

    #[test]
    fn path_traversal_is_neutralized() {
        assert_eq!(safe_name("/etc/passwd"), "passwd");
        assert_eq!(safe_name("../../../etc/passwd"), "passwd");
        for nothing in ["..", ".", "./", "a/..", "//"] {
            assert_eq!(safe_name(nothing), "received", "{nothing}");
        }
        assert_eq!(safe_name("/"), "received");
        assert_eq!(safe_name(""), "received");
    }

    #[test]
    fn a_linux_timestamp_becomes_writable_on_windows() {
        assert_eq!(
            acceptable_on_windows("2026-06-22 23:04:58.mkv"),
            "2026-06-22 23_04_58.mkv"
        );
    }

    #[test]
    fn characters_forbidden_on_windows_are_replaced() {
        assert_eq!(acceptable_on_windows(r#"a<b>c:d"e|f?g*h"#), "a_b_c_d_e_f_g_h");
        assert_eq!(acceptable_on_windows("with\u{1}control"), "with_control");
    }

    #[test]
    fn trailing_dot_or_space_is_removed() {
        assert_eq!(acceptable_on_windows("nota."), "nota");
        assert_eq!(acceptable_on_windows("nota "), "nota");
    }

    #[test]
    fn ms_dos_device_names_are_avoided() {
        assert_eq!(acceptable_on_windows("CON"), "_CON");
        assert_eq!(acceptable_on_windows("con.txt"), "_con.txt");
        assert_eq!(acceptable_on_windows("COM1.log"), "_COM1.log");
        assert_eq!(acceptable_on_windows("console.txt"), "console.txt");
    }

    #[cfg(unix)]
    #[test]
    fn finished_files_leave_out_partials_folders_and_links() {
        let dir = std::env::temp_dir().join(format!("pombo-finished-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let at = |name: &str| dir.join(name);
        for name in ["b.jpg", "a.cpp", "0f.partial", "x.partial_"] {
            std::fs::write(at(name), name).unwrap();
        }
        std::fs::create_dir(at("folder")).unwrap();
        std::os::unix::fs::symlink(at("a.cpp"), at("link")).unwrap();
        assert_eq!(finished_files(&dir), [at("a.cpp"), at("b.jpg"), at("x.partial_")]);
        assert!(finished_files(&at("missing")).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_folder_on_another_disk_gets_the_file_whole_and_one_that_is_gone_leaves_it_with_the_app() {
        let unique = format!("pombo-disks-{}", std::process::id());
        let (here, there) = (std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../target").join(&unique), std::path::Path::new("/dev/shm").join(&unique));
        for folder in [&here, &there] {
            let _ = std::fs::remove_dir_all(folder);
            std::fs::create_dir_all(folder).unwrap();
        }
        let when = std::time::UNIX_EPOCH + Duration::from_secs(1_577_934_245);
        let manifest = Manifest::from_bytes("a.txt", b"x").with_modified(Some(when));
        std::fs::write(there.join("a.txt"), b"another").unwrap();
        std::fs::write(here.join("p"), b"x").unwrap();
        let saved = save_without_replacing(&here.join("p"), &there, &manifest).unwrap();
        assert_eq!(saved, there.join("a (1).txt"));
        assert_eq!((std::fs::read(&saved).unwrap(), std::fs::metadata(&saved).unwrap().modified().unwrap()), (b"x".to_vec(), when));
        assert!(!here.join("p").exists() && std::fs::read_dir(&there).unwrap().count() == 2, "something was left behind");

        std::fs::write(here.join("p"), b"x").unwrap();
        assert!(save_without_replacing(&here.join("p"), &there.join("gone"), &manifest).is_err());
        assert!(here.join("p").exists(), "the only copy was lost");
        for folder in [&here, &there] {
            std::fs::remove_dir_all(folder).unwrap();
        }
    }

    #[test]
    fn what_arrives_goes_to_the_folder_chosen_or_else_to_the_usual_one() {
        let settings = Arc::new(SettingsFile::in_memory(Default::default()));
        let plain = Destination::from(std::path::PathBuf::from("/app")).obeying(settings.clone());
        let usual = plain.clone().delivering_to("/downloads".into());
        assert_eq!((plain.delivery(), usual.delivery()), ("/app".into(), "/downloads".into()));
        settings.change(|s| s.folder = Some(crate::settings::Folder { place: "/chosen".into(), name: "chosen".into() })).unwrap();
        assert_eq!((plain.delivery(), usual.delivery()), ("/app".into(), "/chosen".into()));
    }

    #[test]
    fn only_what_stopped_arriving_a_while_ago_counts_as_unfinished() {
        let dir = std::env::temp_dir().join(format!("pombo-unfinished-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("folder.partial")).unwrap();
        for name in ["old.partial", "whole.jpg"] {
            std::fs::write(dir.join(name), b"1234").unwrap();
        }
        let now = std::time::SystemTime::now();
        assert!(unfinished_files(&dir, now).is_empty(), "a file still arriving would be deleted");
        assert_eq!(unfinished_files(&dir, now + STILL_ARRIVING_WITHIN + Duration::from_secs(60)), [(dir.join("old.partial"), 4)]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_saved_file_keeps_the_date_the_sender_gave() {
        let d = std::env::temp_dir().join(format!("pombo-date-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let when = std::time::UNIX_EPOCH + Duration::from_secs(1_577_934_245);
        let manifest = Manifest::from_bytes("old.txt", b"x").with_modified(Some(when));
        std::fs::write(d.join("a.partial"), b"x").unwrap();
        let saved = save_without_replacing(&d.join("a.partial"), &d, &manifest).unwrap();
        assert_eq!(std::fs::metadata(&saved).unwrap().modified().unwrap(), when);
        let undated = Manifest::from_bytes("new.txt", b"y");
        std::fs::write(d.join("b.partial"), b"y").unwrap();
        let saved = save_without_replacing(&d.join("b.partial"), &d, &undated).unwrap();
        assert!(std::fs::metadata(&saved).unwrap().modified().unwrap() > when);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn alternative_names_keep_the_extension_and_fit_the_limit() {
        assert_eq!(alternative_name("photo.jpg", 0), "photo.jpg");
        assert_eq!(alternative_name("photo.jpg", 2), "photo (2).jpg");
        assert_eq!(alternative_name(".bashrc", 1), ".bashrc (1)");
        assert_eq!(alternative_name("LEIAME", 1), "LEIAME (1)");
        let long = format!("{}.mkv", "á".repeat(130));
        let short = alternative_name(&long, 7);
        assert!(short.len() <= 255 && short.ends_with(" (7).mkv"), "{short}");
    }

    proptest::proptest! {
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
    fn a_cancellation_is_announced_once_and_only_for_its_own_session() {
        let manifest = Manifest::from_reader("f", 10, std::io::Cursor::new(vec![1u8; 10])).unwrap();
        let mut p = Proposal {
            session: "5e55".into(),
            have: 0,
            stamp: None,
            manifest,
            key: TransferKey::generate(),
            reply_port: 0,
            sender_ip: std::net::Ipv4Addr::LOCALHOST.into(),
            announced: false,
            cancel: crate::Cancel::default(),
        };
        assert!(!p.first_announcement("another"));
        assert!(p.first_announcement("5e55"));
        assert!(!p.first_announcement("5e55"), "announced twice");
    }

    fn state_hearing(listener: Listener) -> Arc<ServerState> {
        Arc::new(ServerState {
            me: Identity::generate("me"),
            destination: std::env::temp_dir().into(),
            in_progress: Default::default(),
            publication: Default::default(),
            verified: Default::default(),
            gatekeeper: Arc::new(|_| Ok(Admission::Revoked)),
            cancellables: Default::default(),
            metrics: Metrics::off(),
            listener,
            deadlines: Deadlines::default(),
            family: Arc::new(crate::family::Family::none()),
            limit: Default::default(),
            seen_offers: Default::default(),
            keys: crate::keys::Keys::in_memory(),
        })
    }

    fn proposed(session: &str) -> Proposal {
        Proposal {
            session: session.into(),
            have: 0,
            stamp: None,
            manifest: Manifest::from_bytes("f", b"x"),
            key: TransferKey::generate(),
            reply_port: 0,
            sender_ip: std::net::Ipv4Addr::LOCALHOST.into(),
            announced: false,
            cancel: crate::Cancel::default(),
        }
    }

    #[test]
    fn a_file_on_its_way_is_busy_and_its_chunks_come_only_from_its_own_session() {
        let state = state_hearing(crate::silence());
        let code = |refused: Rejected| refused.1.0.code;
        let first = Standby::for_offer(&state, "id").ok().unwrap();
        assert_eq!(Standby::for_offer(&state, "id").err().map(code), Some(Rejection::Busy));
        state.in_progress.lock().unwrap().insert("id".into(), Phase::Pending(Box::new(proposed("one"))));
        assert_eq!(Standby::for_chunks(&state, "id", "two").err().map(code), Some(Rejection::Busy));
        assert_eq!(Standby::for_chunks(&state, "other", "one").err().map(code), Some(Rejection::Unknown));
        let (receiving, proposal) = Standby::for_chunks(&state, "id", "one").ok().unwrap();
        assert_eq!(proposal.session, "one");
        assert_eq!(Standby::for_offer(&state, "id").err().map(code), Some(Rejection::Busy));
        drop((receiving, first));
        assert!(Standby::for_offer(&state, "id").is_ok());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_cancelled_offer_is_said_at_once_and_only_once() {
        let heard: Arc<Mutex<Vec<String>>> = Arc::default();
        let hears = heard.clone();
        let state = state_hearing(Arc::new(move |e| if let Event::Cancelled { id } = e { hears.lock().unwrap().push(id) }));
        state.in_progress.lock().unwrap().insert("id".into(), Phase::Pending(Box::new(proposed("one"))));
        announce_cancellation(&state, "id", "another").await;
        assert!(heard.lock().unwrap().is_empty());
        announce_cancellation(&state, "id", "one").await;
        announce_cancellation(&state, "id", "one").await;
        assert_eq!(*heard.lock().unwrap(), ["id"]);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_device_with_no_relay_waits_for_one_until_nobody_can_choose_it() {
        let state = state_hearing(crate::silence());
        let (chooses, changes) = tokio::sync::watch::channel(());
        let waiting = tokio::spawn(collect(Arc::downgrade(&state), changes));
        chooses.send_replace(());
        let still = tokio::time::timeout(Duration::from_millis(100), chooses.closed()).await;
        assert!(still.is_err(), "it stopped waiting for a relay to be chosen");
        drop(chooses);
        waiting.await.unwrap();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_hidden_device_does_not_say_it_is_announced() {
        let dir = std::env::temp_dir().join(format!("pombo-hidden-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let me = Identity::generate("me");
        let family = crate::family::Family::load(dir.join("family.json"));
        family.create(crate::family::Founding::new(&me.public()).unwrap(), &dir.join("admin-key")).unwrap();
        let settings = SettingsFile::in_memory(crate::settings::Settings { hidden: true, ..Default::default() });
        let (says, mut said) = tokio::sync::mpsc::unbounded_channel();
        let listener: Listener = Arc::new(move |e| if let Event::Listening { port, announced } = e { let _ = says.send((port, announced)); });
        let _until_it_stops = StopsWithIt(tokio::spawn(keep_announced(me, 9, Arc::new(settings), Arc::new(family), listener)));
        assert_eq!(said.recv().await, Some((9, false)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_pause_lasts_what_it_says_unless_something_changes() {
        let (says, mut changes) = tokio::sync::watch::channel(());
        let start = Instant::now();
        pause_or_change(Duration::from_millis(80), &mut changes).await;
        assert!(start.elapsed() >= Duration::from_millis(80));
        says.send_replace(());
        let hour = Duration::from_secs(60 * 60);
        tokio::time::timeout(hour / 60, pause_or_change(hour, &mut changes)).await.expect("a change did not end the pause");
    }

    #[test]
    fn a_family_taken_for_good_is_not_handed_again_and_one_on_hold_is_after_an_hour() {
        let (now, hour) = (Instant::now(), Duration::from_secs(60 * 60));
        let taken = HandedOver::by(StatusCode::NO_CONTENT, (7, Default::default()), now).unwrap();
        assert!(taken.version.0 == 7 && taken.stands(now) && taken.stands(now + 2 * hour));
        let on_hold = HandedOver::by(StatusCode::ACCEPTED, (8, Default::default()), now).unwrap();
        assert!(on_hold.version.0 == 8 && on_hold.stands(now + Duration::from_secs(3599)) && !on_hold.stands(now + hour));
        assert!(HandedOver::by(StatusCode::SERVICE_UNAVAILABLE, (9, Default::default()), now).is_none());
    }

    #[test]
    fn a_relay_that_does_not_answer_is_asked_ever_less_often_up_to_a_minute() {
        let pauses: Vec<u64> = std::iter::successors(Some(Duration::from_secs(1)), |p| Some(longer(*p))).take(8).map(|p| p.as_secs()).collect();
        assert_eq!(pauses, [1, 2, 4, 8, 16, 32, 60, 60]);
        assert_eq!(LONGEST_WAITING_LIST, 4 * crate::protocol::OFFER_LIMIT);
        assert_eq!(KEPT_FREE, 64 * 1024 * 1024);
        assert_eq!(STILL_ARRIVING_WITHIN.as_secs(), 600);
    }

    #[test]
    fn a_deposit_that_failed_waits_its_turn_and_one_that_left_is_forgotten() {
        let (me, to, key) = (Identity::generate("me"), Identity::generate("to"), TransferKey::generate());
        let envelope = pombo_correio_core::crypto::Envelope::seal(&key, &to.public(), pombo_correio_core::crypto::Context::File);
        let offer = Offer::signed(&me, &key, to.encrypting(), envelope, b"{}", 0);
        let deposit = crate::relayed::Deposit { offer, withdraw: [0; 32], sealed_len: 1, chunk_len: 1, first: 0 };
        let waiting = |id: &str| crate::relayed::Waiting { id: id.into(), deposit: deposit.clone() };
        let (now, second) = (Instant::now(), Duration::from_secs(1));
        let mut retries = Retries::default();
        assert!(retries.may_try("a", now) && retries.next(now).is_none());
        retries.failed("a", now);
        assert!(!retries.may_try("a", now) && retries.may_try("b", now) && retries.may_try("a", now + second));
        assert_eq!(retries.next(now), Some(second));
        assert_eq!(retries.next(now + second), None);
        retries.failed("a", now);
        retries.failed("b", now);
        assert!(!retries.may_try("a", now + second) && retries.may_try("a", now + 2 * second));
        assert_eq!(retries.next(now), Some(second));
        retries.keep_only(&[waiting("a")]);
        assert_eq!(retries.next(now), Some(2 * second));
        retries.keep_only(&[]);
        retries.failed("a", now);
        assert!(retries.may_try("a", now + second), "a deposit that left still counts its old failures");
    }

    #[test]
    fn the_space_asked_for_is_what_is_left_and_twice_the_file_when_it_moves_on() {
        let folder = std::path::PathBuf::from("/app");
        let two_chunks = u64::from(pombo_correio_core::chunk::chunk_size_for(1)) * 2;
        let manifest = Manifest::from_reader("f", two_chunks, std::io::Read::take(std::io::repeat(1), two_chunks)).unwrap();
        let half = two_chunks / 2;
        let missing = |d: &Destination, already| d.space_missing(&manifest, already);
        let nothing_free = Destination::from(folder.clone()).measuring_free_space_with(|_| Some(0));
        assert_eq!(missing(&nothing_free, 0), Some(two_chunks + KEPT_FREE));
        assert_eq!(missing(&nothing_free, 1), Some(half + KEPT_FREE));
        let moves_on = Destination::whose_files_move_on(folder.clone(), Arc::new(|_| None)).measuring_free_space_with(|_| Some(0));
        assert_eq!(missing(&moves_on, 1), Some(half + two_chunks + KEPT_FREE));
        let just_enough = Destination::from(folder.clone()).measuring_free_space_with(|_| Some(u64::from(pombo_correio_core::chunk::chunk_size_for(1)) * 2 + KEPT_FREE));
        assert_eq!(missing(&just_enough, 0), None);
        let elsewhere = Destination::from(folder).delivering_to("/chosen".into()).measuring_free_space_with(|at| Some(if at.ends_with("chosen") { 5 } else { u64::MAX }));
        assert_eq!(missing(&elsewhere, 1), Some(two_chunks + KEPT_FREE - 5));
        assert!(texts::not_enough_space("photo.jpg", 1_000_001).contains("«photo.jpg»: free 2 MB"));
    }

    #[test]
    fn a_file_that_moved_on_counts_only_whole_and_unchanged() {
        let dir = std::env::temp_dir().join(format!("pombo-moved-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("received")).unwrap();
        let moved = dir.join("moved");
        let manifest = Manifest::from_bytes("f", b"hello");
        let there = moved.clone();
        let find: FindMoved = Arc::new(move |_| Some(Moved { path: there.clone(), file: std::fs::File::open(&there).ok()? }));
        let destination = Destination::whose_files_move_on(dir.join("received"), find);
        for (content, counts) in [(&b"hello"[..], true), (b"hello and more", false), (b"jello", false), (b"hel", false)] {
            std::fs::write(&moved, content).unwrap();
            assert_eq!(destination.already_has(&manifest).is_some(), counts, "{content:?}");
        }
        std::fs::write(dir.join("received/f"), b"hello").unwrap();
        assert_eq!(destination.already_has(&manifest), Some(dir.join("received/f")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_offer_forgotten_is_new_again_and_the_others_stay() {
        let mut seen = SeenOffers::default();
        assert!(seen.first_time([1; 16]) && seen.first_time([2; 16]));
        assert!(seen.has(&[1; 16]) && !seen.has(&[3; 16]));
        seen.forget([1; 16]);
        assert!(!seen.has(&[1; 16]) && seen.has(&[2; 16]));
        assert_eq!(Vec::from(seen.order), [[2; 16]]);
    }

    #[test]
    fn an_offer_is_remembered_until_4096_newer_ones_push_it_out() {
        let mut seen = SeenOffers::default();
        let nonce = |i: usize| {
            let mut n = [0u8; 16];
            n[..8].copy_from_slice(&(i as u64).to_le_bytes());
            n
        };
        for i in 0..OFFERS_REMEMBERED {
            assert!(seen.first_time(nonce(i)));
        }
        assert!(!seen.first_time(nonce(0)), "forgotten while still among the last 4096");
        assert!(seen.first_time(nonce(OFFERS_REMEMBERED)));
        assert!(seen.first_time(nonce(0)), "remembered past 4096");
    }

    #[cfg(unix)]
    #[test]
    fn a_partial_that_cannot_be_opened_is_an_error_not_a_fresh_start() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("pombo-partial-locked-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("f.partial");
        std::fs::write(&path, [1u8; 10]).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000)).unwrap();
        let manifest = Manifest::from_reader("f", 10, std::io::Cursor::new(vec![1u8; 10])).unwrap();
        if std::fs::File::open(&path).is_err() {
            assert_eq!(prepare_partial(&path, &manifest).unwrap_err().kind(), std::io::ErrorKind::PermissionDenied);
        }
        assert!(Stamp::read(&path.join("inside")).is_err(), "a path through a file read as a file that is not there");
        assert_eq!(Stamp::read(&dir.join("absent")).unwrap(), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_read_error_does_not_pass_for_end_of_partial() {
        struct Broken;
        impl std::io::Read for Broken {
            fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
                Err(std::io::Error::other("unreadable sector"))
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
    fn the_speed_in_the_metrics_is_megabytes_per_second() {
        assert!((mb_per_s(30_000_000, 2.0) - 15.0).abs() < 1e-9);
        assert!(mb_per_s(1, 0.0).is_finite());
    }

    #[test]
    fn only_a_partial_with_good_chunks_and_untouched_since_is_remembered() {
        let dir = std::env::temp_dir().join(format!("pombo-partial-remember-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let content = vec![7u8; 10];
        let manifest = Manifest::from_reader("f", content.len() as u64, std::io::Cursor::new(content.clone())).unwrap();
        let path = dir.join("f.partial");
        std::fs::write(&path, [0u8; 10]).unwrap();
        let none_good = verify_partial(&path, &manifest, None).unwrap();
        assert_eq!(none_good.good, 0);
        assert!(none_good.remember.is_none(), "a partial with nothing good in it was remembered");
        std::fs::write(&path, []).unwrap();
        let empty = verify_partial(&path, &manifest, None).unwrap();
        assert!(empty.remember.is_none(), "an empty partial was remembered");
        std::fs::write(&path, [&content[..], &[1]].concat()).unwrap();
        let cut = verify_partial(&path, &manifest, None).unwrap();
        assert_eq!(cut.good, 1);
        assert!(cut.remember.is_none(), "a partial changed while it was read was remembered");
        std::fs::write(&path, &content).unwrap();
        let whole = verify_partial(&path, &manifest, None).unwrap();
        assert_eq!(whole.good, 1);
        assert_eq!(whole.remember.is_some(), cfg!(unix));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_folder_that_cannot_take_the_file_is_an_error_at_once() {
        let dir = std::env::temp_dir().join(format!("pombo-publish-nowhere-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let partial = dir.join("f.partial");
        std::fs::write(&partial, [1u8; 10]).unwrap();
        let manifest = Manifest::from_reader("f", 10, std::io::Cursor::new(vec![1u8; 10])).unwrap();
        let error = save_without_replacing(&partial, &dir.join("missing"), &manifest).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::NotFound, "{error}");
        assert!(partial.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_name_that_vanishes_entirely_has_a_fallback() {
        assert_eq!(acceptable_on_windows("..."), "received");
    }

    #[test]
    fn the_offers_seen_survive_a_restart() {
        let d = std::env::temp_dir().join(format!("pombo-seen-offers-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let path = d.join(SEEN_OFFERS_FILE);
        let mut first = SeenOffers::load(Some(path.clone()));
        assert!(first.first_time([7; 16]));
        assert!(!first.first_time([7; 16]));
        let mut second = SeenOffers::load(Some(path.clone()));
        assert!(!second.first_time([7; 16]), "a replayed nonce survived the restart");
        assert!(second.first_time([8; 16]));
        assert!(SeenOffers::load(Some(path)).set.contains(&[8; 16]));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_same_content_is_found_past_a_gap_in_the_numbers() {
        let dir = std::env::temp_dir().join(format!("pombo-gap-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let content = vec![7u8; 3000];
        let manifest = Manifest::from_reader("photo.jpg", content.len() as u64, std::io::Cursor::new(content.clone())).unwrap();
        for (n, found) in [(MISSING_IN_A_ROW, true), (MISSING_IN_A_ROW + 1, false)] {
            let there = dir.join(alternative_name("photo.jpg", n));
            std::fs::write(&there, &content).unwrap();
            assert_eq!(already_here(&dir, &manifest), found.then(|| there.clone()), "a gap of {n}");
            std::fs::remove_file(there).unwrap();
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
