#![forbid(unsafe_code)]

use std::{
    collections::HashMap,
    net::{IpAddr, SocketAddr},
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use axum::{
    Json, Router,
    body::Body,
    extract::{ConnectInfo, DefaultBodyLimit, Path, Query, State},
    http::StatusCode,
    routing::{get, post, put},
};
use futures_util::StreamExt;

pub mod announce;
pub mod tls;
use pombo_correio_core::regular::write_whole;
use pombo_correio_net::{
    keys::now,
    protocol::{OFFER_LIMIT, Rejection},
    receive::{Rejected, rejection},
    relayed::{
        Asked, Delivered, Deposit, DepositState, Deposited, Handed, HeldFamily, AsksForAPass, PASS_HEADER, Pass, ROUTE_PASS, PublishedKey, ROUTE_DELIVERED, ROUTE_REFUSED, Refused, ROUTE_DEPOSIT, ROUTE_DEPOSIT_CHUNKS,
        ROUTE_DEPOSITS, ROUTE_IDENTITY, ROUTE_KEY, ROUTE_KEY_OF, ROUTE_WAITING, Signed, Status, Waiting,
    },
};
use serde::{Deserialize, Serialize};
use tokio::{
    io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt},
    sync::watch,
};

#[derive(Debug, Clone)]
pub struct Limits {
    pub largest_deposit: u64,
    pub per_family: u64,
    pub per_address: u64,
    pub least_charged: u64,
    pub keep_free: u64,
    pub deadline: Duration,
    pub hold: Duration,
    pub sweep: Duration,
    pub sync_every: u64,
    pub most_keys: usize,
    pub described: u64,
    pub requests_per_address: u32,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            largest_deposit: 10 << 30,
            per_family: 20 << 30,
            per_address: 10 << 30,
            least_charged: 1 << 20,
            keep_free: 20 << 30,
            deadline: Duration::from_secs(7 * 24 * 60 * 60),
            hold: Duration::from_secs(60),
            sweep: Duration::from_secs(60 * 60),
            sync_every: 4 << 20,
            most_keys: 4096,
            described: 128 << 20,
            requests_per_address: 128,
        }
    }
}

const META: &str = "meta.json";
const SEALED: &str = "sealed";
const KEYS: &str = "keys.json";
const FAMILIES: &str = "families.json";

type Families = std::collections::BTreeMap<String, Option<HeldFamily>>;

fn read_families(dir: &std::path::Path) -> anyhow::Result<Families> {
    let path = dir.join(FAMILIES);
    if std::fs::symlink_metadata(&path).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound) {
        return Ok(Families::new());
    }
    let file = pombo_correio_core::regular::open(&path)?;
    serde_json::from_reader(std::io::BufReader::new(file))
        .map_err(|_| anyhow::anyhow!("{} is damaged; move it aside and admit the families again with --family", path.display()))
}

pub fn admit_family(dir: &std::path::Path, root: [u8; 32]) -> anyhow::Result<bool> {
    std::fs::create_dir_all(dir)?;
    let mut families = read_families(dir)?;
    let root = hex::encode(root);
    if families.contains_key(&root) {
        return Ok(false);
    }
    families.insert(root, None);
    write_whole(&dir.join(FAMILIES), &serde_json::to_vec(&families)?)?;
    Ok(true)
}
const READ_AT_ONCE: u64 = 1 << 20;

#[derive(Clone, Serialize, Deserialize)]
struct Meta {
    collector: String,
    deposit: Deposit,
    created: u64,
    state: DepositState,
    changed: u64,
    #[serde(default)]
    has: u32,
}

struct Entry {
    from: Option<IpAddr>,
    meta: Mutex<Meta>,
    synced: watch::Sender<u64>,
    writing: tokio::sync::Mutex<()>,
    writers: watch::Sender<u64>,
    open: AtomicBool,
}

impl Entry {
    fn status(&self) -> Status {
        let meta = self.meta.lock().unwrap();
        let kept = meta.deposit.whole_chunks_in(*self.synced.borrow());
        Status { state: meta.state, kept, total: meta.deposit.total().unwrap_or(0), has: meta.has }
    }

    fn close(&self) {
        self.open.store(false, Ordering::SeqCst);
        self.synced.send_modify(|_| {});
    }
}

struct Relay {
    me: pombo_correio_core::identity::Identity,
    certificate: [u8; 32],
    beacon: pombo_correio_core::beacon::Beacon,
    dir: PathBuf,
    limits: Limits,
    entries: Mutex<HashMap<String, Arc<Entry>>>,
    keys: Mutex<HashMap<String, PublishedKey>>,
    families: Mutex<Families>,
    passes: Mutex<HashMap<String, Pass>>,
    saving: tokio::sync::Mutex<()>,
    arrivals: watch::Sender<u64>,
}

impl Relay {
    fn deposit_dir(&self, id: &str) -> PathBuf {
        self.dir.join("deposits").join(id)
    }

    fn entry(&self, id: &str) -> Option<Arc<Entry>> {
        self.entries.lock().unwrap().get(id).cloned()
    }

    fn save_meta(&self, id: &str, meta: &Meta) -> std::io::Result<()> {
        write_whole(&self.deposit_dir(id).join(META), &serde_json::to_vec(meta).map_err(std::io::Error::other)?)
    }

    fn forget(&self, id: &str) {
        let entry = self.entry(id);
        if let Some(entry) = &entry {
            entry.close();
        }
        let _ = std::fs::remove_dir_all(self.deposit_dir(id));
        self.entries.lock().unwrap().remove(id);
    }

    fn has_room(&self, entries: &HashMap<String, Arc<Entry>>, family: &str, from: IpAddr, deposit: &Deposit) -> bool {
        let sealed_len = deposit.sealed_len;
        let charged = |len: u64| len.max(self.limits.least_charged);
        let open = |counts: &dyn Fn(&Entry, &Meta) -> bool| -> u64 {
            entries
                .values()
                .filter_map(|e| {
                    let meta = e.meta.lock().unwrap();
                    (meta.state == DepositState::Open && counts(e, &meta)).then(|| charged(meta.deposit.sealed_len))
                })
                .fold(charged(sealed_len), u64::saturating_add)
        };
        if open(&|e, _| e.from == Some(from)) > self.limits.per_address {
            return false;
        }
        let families = self.families.lock().unwrap();
        let Some(Some(family)) = families.get(family) else { return false };
        let described: u64 = entries
            .values()
            .map(|e| e.meta.lock().unwrap())
            .filter(|meta| family.serves(&meta.collector))
            .map(|meta| described(&meta.deposit))
            .fold(described(deposit), u64::saturating_add);
        described <= self.limits.described && open(&|_, meta| family.serves(&meta.collector)) <= self.limits.per_family
    }

    fn family_of(&self, fingerprint: &str) -> Option<String> {
        self.families.lock().unwrap().iter().find(|(_, held)| held.as_ref().is_some_and(|f| f.serves(fingerprint))).map(|(root, _)| root.clone())
    }

    fn admitted(&self, shown: &str, collector: &str) -> Option<String> {
        let families = self.families.lock().unwrap();
        let passes = self.passes.lock().unwrap();
        let mut with_this_pass = passes.iter().filter(|(_, pass)| pass.opens(shown)).map(|(root, _)| root);
        with_this_pass.find(|root| matches!(families.get(*root), Some(Some(f)) if f.serves(collector))).cloned()
    }

    fn drop_the_revoked(&self) -> std::io::Result<()> {
        let shut_out = |who: &str| {
            let families = self.families.lock().unwrap();
            families.values().flatten().any(|f| f.shut_out(who)) && !families.values().flatten().any(|f| f.serves(who))
        };
        let waiting: Vec<(String, String)> = self.entries.lock().unwrap().iter().map(|(id, e)| (id.clone(), e.meta.lock().unwrap().collector.clone())).collect();
        for (id, collector) in waiting {
            if shut_out(&collector) {
                self.forget(&id);
            }
        }
        let left = {
            let mut keys = self.keys.lock().unwrap();
            let before = keys.len();
            keys.retain(|who, _| !shut_out(who));
            if keys.len() == before {
                return Ok(());
            }
            serde_json::to_vec(&*keys).map_err(std::io::Error::other)?
        };
        write_whole(&self.dir.join(KEYS), &left)
    }

    fn load(me: pombo_correio_core::identity::Identity, certificate: [u8; 32], dir: PathBuf, limits: Limits) -> anyhow::Result<Self> {
        let families = read_families(&dir)?;
        let beacon = announce::load_or_create(&dir)?.beacon();
        let keys = pombo_correio_core::regular::open(&dir.join(KEYS))
            .ok()
            .and_then(|f| serde_json::from_reader::<_, HashMap<String, PublishedKey>>(std::io::BufReader::new(f)).ok())
            .unwrap_or_default();
        let mut entries = HashMap::new();
        for found in std::fs::read_dir(dir.join("deposits")).into_iter().flatten().flatten() {
            let id = found.file_name().to_string_lossy().into_owned();
            let meta = pombo_correio_core::regular::open(&found.path().join(META))
                .ok()
                .and_then(|f| serde_json::from_reader::<_, Meta>(std::io::BufReader::new(f)).ok());
            let Some(meta) = meta else {
                let _ = std::fs::remove_dir_all(found.path());
                continue;
            };
            let on_disk = std::fs::metadata(found.path().join(SEALED)).map_or(0, |m| m.len()).min(meta.deposit.sealed_len);
            let open = meta.state == DepositState::Open;
            entries.insert(
                id,
                Arc::new(Entry { from: None, meta: Mutex::new(meta), synced: watch::Sender::new(on_disk), writing: Default::default(), writers: watch::Sender::new(0), open: AtomicBool::new(open) }),
            );
        }
        Ok(Self { me, certificate, beacon, dir, limits, entries: Mutex::new(entries), keys: Mutex::new(keys), families: Mutex::new(families), passes: Default::default(), saving: Default::default(), arrivals: watch::Sender::new(0) })
    }

    fn member(&self, fingerprint: &str) -> bool {
        self.families.lock().unwrap().values().flatten().any(|f| f.serves(fingerprint))
    }

    fn sweep(&self, at: u64) {
        self.passes.lock().unwrap().clear();
        let deadline = self.limits.deadline.as_secs();
        let past: Vec<String> = self
            .entries
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, e)| {
                let meta = e.meta.lock().unwrap();
                let since = if meta.state == DepositState::Open { meta.created } else { meta.changed };
                at >= since.saturating_add(deadline)
            })
            .map(|(id, _)| id.clone())
            .collect();
        for id in past {
            self.forget(&id);
        }
    }
}

const BESIDES_THE_SEALED_OFFER: u64 = 4 << 10;

fn described(deposit: &Deposit) -> u64 {
    deposit.offer.sealed.len() as u64 + BESIDES_THE_SEALED_OFFER
}

fn same_deposit(entries: &HashMap<String, Arc<Entry>>, collector: &str, deposit: &Deposit) -> Option<String> {
    entries.iter().find_map(|(id, e)| {
        let meta = e.meta.lock().unwrap();
        let same = meta.state == DepositState::Open
            && meta.collector == collector
            && meta.deposit.offer.nonce == deposit.offer.nonce
            && serde_json::to_vec(&meta.deposit.offer).ok() == serde_json::to_vec(&deposit.offer).ok()
            && meta.deposit.withdraw == deposit.withdraw
            && meta.deposit.sealed_len == deposit.sealed_len
            && meta.deposit.chunk_len == deposit.chunk_len
            && meta.deposit.first == deposit.first;
        same.then(|| id.clone())
    })
}

fn new_id() -> String {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).expect("the system CSPRNG failed");
    hex::encode(bytes)
}

async fn publish_key(State(relay): State<Arc<Relay>>, Json(published): Json<PublishedKey>) -> Result<StatusCode, Rejected> {
    let fingerprint = hex::encode(published.identity.fingerprint());
    if !relay.member(&fingerprint) {
        return Err(rejection(Rejection::NotMember));
    }
    if !published.checks() {
        return Err(rejection(Rejection::InvalidSignature));
    }
    let _one_at_a_time = relay.saving.lock().await;
    let snapshot = {
        let mut keys = relay.keys.lock().unwrap();
        if keys.len() >= relay.limits.most_keys && !keys.contains_key(&fingerprint) {
            return Err(rejection(Rejection::Full));
        }
        if keys.get(&fingerprint).is_some_and(|held| held.key.number >= published.key.number) {
            return Ok(StatusCode::NO_CONTENT);
        }
        keys.insert(fingerprint, published);
        serde_json::to_vec(&*keys).map_err(|_| rejection(Rejection::Internal))?
    };
    let path = relay.dir.join(KEYS);
    tokio::task::spawn_blocking(move || write_whole(&path, &snapshot))
        .await
        .map_err(|_| rejection(Rejection::Internal))?
        .map_err(|_| rejection(Rejection::NotSaved))?;
    Ok(StatusCode::NO_CONTENT)
}

async fn key_of(State(relay): State<Arc<Relay>>, Path(fingerprint): Path<String>) -> Result<Json<PublishedKey>, Rejected> {
    if !relay.member(&fingerprint) {
        return Err(rejection(Rejection::NotMember));
    }
    relay.keys.lock().unwrap().get(&fingerprint).cloned().map(Json).ok_or_else(|| rejection(Rejection::Unknown))
}

fn nonce_of(asked: &Asked) -> Result<[u8; 16], Rejected> {
    asked.bytes().ok_or_else(|| rejection(Rejection::InvalidManifest))
}

async fn limits_of(State(relay): State<Arc<Relay>>) -> Json<pombo_correio_net::relayed::RelayLimits> {
    Json(pombo_correio_net::relayed::RelayLimits { largest_deposit: relay.limits.largest_deposit })
}

async fn hand_family(State(relay): State<Arc<Relay>>, Json(handed): Json<pombo_correio_net::relayed::FamilyAtRelay>) -> Result<StatusCode, Rejected> {
    let root = hex::encode(handed.root.hash());
    if !relay.families.lock().unwrap().contains_key(&root) {
        return Err(rejection(Rejection::Unknown));
    }
    let _one_at_a_time = relay.saving.lock().await;
    let held = relay.families.lock().unwrap().get(&root).cloned().flatten();
    let before = held.clone();
    let now = pombo_correio_net::keys::now();
    let (after, how) = tokio::task::spawn_blocking(move || HeldFamily::after(held.as_ref(), &handed, now))
        .await
        .map_err(|_| rejection(Rejection::Internal))?
        .ok_or_else(|| rejection(Rejection::InvalidSignature))?;
    let answer = match how {
        Handed::Taken => StatusCode::NO_CONTENT,
        Handed::NotYetAnAdmin => StatusCode::ACCEPTED,
    };
    if before.as_ref() == Some(&after) {
        return Ok(answer);
    }
    let mut families = relay.families.lock().unwrap().clone();
    families.insert(root, Some(after));
    let saving = relay.clone();
    tokio::task::spawn_blocking(move || {
        write_whole(&saving.dir.join(FAMILIES), &serde_json::to_vec(&families).map_err(std::io::Error::other)?)?;
        *saving.families.lock().unwrap() = families;
        saving.passes.lock().unwrap().clear();
        saving.drop_the_revoked()
    })
    .await
    .map_err(|_| rejection(Rejection::Internal))?
    .map_err(|_| rejection(Rejection::NotSaved))?;
    Ok(answer)
}

async fn certificate(
    State(relay): State<Arc<Relay>>,
    Query(asked): Query<pombo_correio_net::relayed::Asked>,
) -> Result<Json<pombo_correio_net::relayed::Signed<pombo_correio_net::relayed::Certificate>>, Rejected> {
    let nonce = asked.bytes().ok_or_else(|| rejection(Rejection::InvalidSignature))?;
    Ok(Json(pombo_correio_net::relayed::Signed::sign(&relay.me, &nonce, pombo_correio_net::relayed::Certificate { hash: relay.certificate })))
}

async fn identity(State(relay): State<Arc<Relay>>) -> Json<pombo_correio_core::identity::PublicIdentity> {
    Json(relay.me.public())
}

async fn give_a_pass(
    State(relay): State<Arc<Relay>>,
    Path(member): Path<String>,
    uri: axum::http::Uri,
    Json(asks): Json<AsksForAPass>,
) -> Result<Json<Pass>, Rejected> {
    if hex::encode(asks.identity.fingerprint()) != member
        || !pombo_correio_net::relayed::Proof::checks(&asks.proof, &asks.identity, &relay.me.public().fingerprint(), uri.path(), now())
    {
        return Err(rejection(Rejection::InvalidSignature));
    }
    let family = relay.family_of(&member).ok_or_else(|| rejection(Rejection::NotMember))?;
    let made = || Pass { pass: pombo_correio_net::relayed::new_token() };
    Ok(Json(relay.passes.lock().unwrap().entry(family).or_insert_with(made).clone()))
}

struct Admitted {
    pass: String,
    family: String,
}

impl axum::extract::FromRequestParts<Arc<Relay>> for Admitted {
    type Rejection = Rejected;

    async fn from_request_parts(parts: &mut axum::http::request::Parts, relay: &Arc<Relay>) -> Result<Self, Rejected> {
        let Path(collector) = Path::<String>::from_request_parts(parts, relay).await.map_err(|_| rejection(Rejection::InvalidManifest))?;
        if !relay.member(&collector) {
            return Err(rejection(Rejection::NotMember));
        }
        let shown = parts.headers.get(PASS_HEADER).and_then(|h| h.to_str().ok());
        let admitted = shown.and_then(|pass| Some(Self { pass: pass.into(), family: relay.admitted(pass, &collector)? }));
        admitted.ok_or_else(|| rejection(Rejection::InvalidSignature))
    }
}

async fn deposit(
    State(relay): State<Arc<Relay>>,
    Admitted { pass, family }: Admitted,
    ConnectInfo(tls::Caller { network: from, .. }): ConnectInfo<tls::Caller>,
    Path(collector): Path<String>,
    Query(asked): Query<Asked>,
    Json(deposit): Json<Deposit>,
) -> Result<Json<Signed<Deposited>>, Rejected> {
    let nonce = nonce_of(&asked)?;
    if deposit.total().is_none() {
        return Err(rejection(Rejection::InvalidManifest));
    }
    let first = same_deposit(&relay.entries.lock().unwrap(), &collector, &deposit);
    if let Some(id) = first {
        return Ok(Json(Signed::sign(&relay.me, &nonce, Deposited { id })));
    }
    let limits = &relay.limits;
    let fits_free = pombo_correio_net::free_space(&relay.dir).is_none_or(|free| free >= deposit.sealed_len.saturating_add(limits.keep_free));
    if deposit.sealed_len > limits.largest_deposit
        || !relay.has_room(&relay.entries.lock().unwrap(), &family, from, &deposit)
        || !fits_free
    {
        return Err(rejection(Rejection::NoSpace));
    }
    let id = new_id();
    let at = now();
    let meta = Meta { collector: collector.clone(), deposit: deposit.clone(), created: at, state: DepositState::Open, changed: at, has: 0 };
    let dir = relay.deposit_dir(&id);
    let saving = (relay.clone(), id.clone(), meta.clone());
    tokio::task::spawn_blocking(move || {
        let (relay, id, meta) = saving;
        std::fs::create_dir_all(&dir)?;
        pombo_correio_core::regular::write_whole(&dir.join(SEALED), &[])?;
        relay.save_meta(&id, &meta)
    })
    .await
    .map_err(|_| rejection(Rejection::Internal))?
    .map_err(|_| rejection(Rejection::NotSaved))?;
    let (first, refused) = {
        let mut entries = relay.entries.lock().unwrap();
        let first = same_deposit(&entries, &collector, &deposit);
        let refused = if first.is_some() {
            None
        } else if relay.admitted(&pass, &collector).is_none() {
            Some(Rejection::InvalidSignature)
        } else if !relay.has_room(&entries, &family, from, &deposit) {
            Some(Rejection::NoSpace)
        } else {
            let entry = Entry {
                from: Some(from),
                meta: Mutex::new(meta),
                synced: watch::Sender::new(0),
                writing: Default::default(),
                writers: watch::Sender::new(0),
                open: AtomicBool::new(true),
            };
            entries.insert(id.clone(), Arc::new(entry));
            None
        };
        (first, refused)
    };
    if first.is_some() || refused.is_some() {
        let (gone, id) = (relay.clone(), id);
        let _ = tokio::task::spawn_blocking(move || gone.forget(&id)).await;
        return match (first, refused) {
            (Some(first), _) => Ok(Json(Signed::sign(&relay.me, &nonce, Deposited { id: first }))),
            (None, code) => Err(rejection(code.unwrap_or(Rejection::Internal))),
        };
    }
    relay.arrivals.send_modify(|n| *n = n.wrapping_add(1));
    Ok(Json(Signed::sign(&relay.me, &nonce, Deposited { id })))
}

async fn status(State(relay): State<Arc<Relay>>, Path(id): Path<String>, Query(asked): Query<Asked>) -> Result<Json<Signed<Status>>, Rejected> {
    let nonce = nonce_of(&asked)?;
    let status = relay.entry(&id).map_or(Status { state: DepositState::Gone, kept: 0, total: 0, has: 0 }, |e| e.status());
    Ok(Json(Signed::sign(&relay.me, &nonce, status)))
}

async fn cancel(
    State(relay): State<Arc<Relay>>,
    Path(id): Path<String>,
    Json(withdrawal): Json<pombo_correio_net::relayed::Withdrawal>,
) -> Result<StatusCode, Rejected> {
    let entry = relay.entry(&id).ok_or_else(|| rejection(Rejection::Unknown))?;
    let opens = withdrawal.opens(&entry.meta.lock().unwrap().deposit);
    if !opens {
        return Err(rejection(Rejection::InvalidSignature));
    }
    let gone = relay.clone();
    let _ = tokio::task::spawn_blocking(move || gone.forget(&id)).await;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct From {
    from: u32,
}

#[derive(Deserialize)]
struct FromAsked {
    from: u32,
    nonce: String,
}

fn shows_the_token(headers: &axum::http::HeaderMap, entry: &Entry) -> bool {
    headers
        .get(pombo_correio_net::relayed::WRITING_HEADER)
        .and_then(|shown| <[u8; 32]>::try_from(hex::decode(shown.as_bytes()).ok()?).ok())
        .is_some_and(|token| pombo_correio_net::relayed::Withdrawal { token }.opens(&entry.meta.lock().unwrap().deposit))
}

async fn put_chunks(
    State(relay): State<Arc<Relay>>,
    Path(id): Path<String>,
    Query(FromAsked { from, nonce }): Query<FromAsked>,
    headers: axum::http::HeaderMap,
    body: Body,
) -> Result<Json<Signed<Status>>, Rejected> {
    let nonce = nonce_of(&Asked { nonce })?;
    let entry = relay.entry(&id).ok_or_else(|| rejection(Rejection::Unknown))?;
    if !shows_the_token(&headers, &entry) {
        return Err(rejection(Rejection::InvalidSignature));
    }
    entry.writers.send_modify(|n| *n = n.wrapping_add(1));
    let mine = *entry.writers.borrow();
    let mut newer = entry.writers.subscribe();
    let _turn = entry.writing.lock().await;
    if *entry.writers.borrow() != mine {
        return Err(rejection(Rejection::Busy));
    }
    let deposit = {
        let meta = entry.meta.lock().unwrap();
        if meta.state != DepositState::Open {
            return Err(rejection(Rejection::Unknown));
        }
        meta.deposit.clone()
    };
    if from != deposit.whole_chunks_in(*entry.synced.borrow()) {
        return Err(rejection(Rejection::OutOfOrder));
    }
    let start = deposit.offset_of(from);
    let path = relay.deposit_dir(&id).join(SEALED);
    let saved = |_: std::io::Error| rejection(Rejection::NotSaved);
    let mut file = tokio::fs::OpenOptions::new().write(true).open(&path).await.map_err(saved)?;
    file.set_len(start).await.map_err(saved)?;
    file.seek(std::io::SeekFrom::Start(start)).await.map_err(saved)?;
    entry.synced.send_replace(start);

    let mut at = start;
    let mut since_sync = 0u64;
    let mut last_sync = std::time::Instant::now();
    let mut body = body.into_data_stream();
    let mut ended = None;
    newer.borrow_and_update();
    loop {
        let piece = tokio::select! {
            piece = body.next() => piece,
            _ = newer.changed() => {
                ended = Some(Rejection::Dropped);
                break;
            }
        };
        let Some(piece) = piece else { break };
        let Ok(piece) = piece else {
            ended = Some(Rejection::Dropped);
            break;
        };
        let len = piece.len() as u64;
        if at.saturating_add(len) > deposit.sealed_len {
            ended = Some(Rejection::Mismatch);
            break;
        }
        file.write_all(&piece).await.map_err(saved)?;
        at += len;
        since_sync += len;
        if since_sync >= relay.limits.sync_every || last_sync.elapsed() >= relay.limits.hold / 4 {
            file.sync_data().await.map_err(saved)?;
            entry.synced.send_replace(at);
            since_sync = 0;
            last_sync = std::time::Instant::now();
        }
        if !entry.open.load(Ordering::SeqCst) {
            ended = Some(Rejection::Cancelled);
            break;
        }
    }
    file.sync_data().await.map_err(saved)?;
    entry.synced.send_replace(at);
    match ended {
        Some(code) => Err(rejection(code)),
        None => Ok(Json(Signed::sign(&relay.me, &nonce, entry.status()))),
    }
}

fn proven(relay: &Relay, headers: &axum::http::HeaderMap, uri: &axum::http::Uri, collector: &str) -> Result<(), Rejected> {
    let owner = relay.keys.lock().unwrap().get(collector).map(|k| k.identity.clone());
    let header = headers.get(pombo_correio_net::relayed::PROOF_HEADER).and_then(|h| h.to_str().ok());
    match (owner, header) {
        (Some(owner), Some(header))
            if pombo_correio_net::relayed::Proof::checks(header, &owner, &relay.me.public().fingerprint(), uri.path(), now()) =>
        {
            Ok(())
        }
        _ => Err(rejection(Rejection::InvalidSignature)),
    }
}

async fn get_chunks(
    State(relay): State<Arc<Relay>>,
    Path(id): Path<String>,
    Query(From { from }): Query<From>,
    headers: axum::http::HeaderMap,
    uri: axum::http::Uri,
) -> Result<Body, Rejected> {
    let entry = relay.entry(&id).ok_or_else(|| rejection(Rejection::Unknown))?;
    let (deposit, collector) = {
        let meta = entry.meta.lock().unwrap();
        if meta.state != DepositState::Open {
            return Err(rejection(Rejection::Unknown));
        }
        (meta.deposit.clone(), meta.collector.clone())
    };
    proven(&relay, &headers, &uri, &collector)?;
    if deposit.total().is_none_or(|total| from > total) {
        return Err(rejection(Rejection::OutOfOrder));
    }
    let path = relay.deposit_dir(&id).join(SEALED);
    let mut file = tokio::fs::File::open(&path).await.map_err(|_| rejection(Rejection::Unknown))?;
    let mut at = deposit.offset_of(from);
    file.seek(std::io::SeekFrom::Start(at)).await.map_err(|_| rejection(Rejection::Internal))?;
    let hold = relay.limits.hold;
    let mut synced = entry.synced.subscribe();
    let stream = async_stream::try_stream! {
        loop {
            let ready = deposit.offset_of(deposit.whole_chunks_in(*synced.borrow_and_update()));
            if at < ready {
                let want = (ready - at).min(READ_AT_ONCE);
                let mut buf = vec![0u8; usize::try_from(want).expect("at most a mebibyte")];
                file.read_exact(&mut buf).await?;
                at += want;
                yield bytes::Bytes::from(buf);
                continue;
            }
            if at >= deposit.sealed_len || !entry.open.load(Ordering::SeqCst) {
                break;
            }
            match tokio::time::timeout(hold, synced.changed()).await {
                Ok(Ok(())) => {}
                _ => break,
            }
        }
    };
    Ok(Body::from_stream(stream.map(|r: std::io::Result<bytes::Bytes>| r)))
}

async fn delivered(State(relay): State<Arc<Relay>>, Path(id): Path<String>, Json(done): Json<Delivered>) -> Result<StatusCode, Rejected> {
    let entry = relay.entry(&id).ok_or_else(|| rejection(Rejection::Unknown))?;
    let meta = {
        let mut meta = entry.meta.lock().unwrap();
        if ended_by_the_collector(meta.state) {
            return Ok(StatusCode::NO_CONTENT);
        }
        let (first, end) = (meta.deposit.first, meta.deposit.first + meta.deposit.total().unwrap_or(0));
        let have = done.acceptance.have;
        let signed = hex::encode(done.identity.fingerprint()) == meta.collector
            && (have == end || have < first)
            && done.acceptance.verify(&done.identity, &meta.deposit.offer);
        if !signed {
            return Err(rejection(Rejection::InvalidSignature));
        }
        meta.state = if have == end { DepositState::Delivered } else { DepositState::Declined };
        meta.has = have;
        meta.changed = now();
        meta.deposit.offer.sealed = Vec::new();
        meta.clone()
    };
    ended(&relay, &entry, id, meta).await
}

fn ended_by_the_collector(state: DepositState) -> bool {
    matches!(state, DepositState::Delivered | DepositState::Declined | DepositState::Refused)
}

async fn refused(State(relay): State<Arc<Relay>>, Path(id): Path<String>, Json(no): Json<Refused>) -> Result<StatusCode, Rejected> {
    let entry = relay.entry(&id).ok_or_else(|| rejection(Rejection::Unknown))?;
    let meta = {
        let mut meta = entry.meta.lock().unwrap();
        if ended_by_the_collector(meta.state) {
            return Ok(StatusCode::NO_CONTENT);
        }
        if hex::encode(no.identity.fingerprint()) != meta.collector || !no.checks(&meta.deposit.offer) {
            return Err(rejection(Rejection::InvalidSignature));
        }
        (meta.state, meta.changed) = (DepositState::Refused, now());
        meta.deposit.offer.sealed = Vec::new();
        meta.clone()
    };
    ended(&relay, &entry, id, meta).await
}

async fn ended(relay: &Arc<Relay>, entry: &Entry, id: String, meta: Meta) -> Result<StatusCode, Rejected> {
    entry.close();
    let (saving, dir) = (relay.clone(), relay.deposit_dir(&id));
    tokio::task::spawn_blocking(move || {
        let _ = std::fs::remove_file(dir.join(SEALED));
        saving.save_meta(&id, &meta)
    })
    .await
    .map_err(|_| rejection(Rejection::Internal))?
    .map_err(|_| rejection(Rejection::NotSaved))?;
    Ok(StatusCode::NO_CONTENT)
}

async fn beacon(
    State(relay): State<Arc<Relay>>,
    Path(member): Path<String>,
    headers: axum::http::HeaderMap,
    uri: axum::http::Uri,
) -> Result<Json<pombo_correio_core::beacon::Beacon>, Rejected> {
    proven(&relay, &headers, &uri, &member)?;
    Ok(Json(relay.beacon.clone()))
}

async fn waiting(
    State(relay): State<Arc<Relay>>,
    Path(collector): Path<String>,
    headers: axum::http::HeaderMap,
    uri: axum::http::Uri,
) -> Result<Json<Vec<Waiting>>, Rejected> {
    proven(&relay, &headers, &uri, &collector)?;
    let mut arrivals = relay.arrivals.subscribe();
    let list = || -> Vec<Waiting> {
        relay
            .entries
            .lock()
            .unwrap()
            .iter()
            .filter_map(|(id, e)| {
                let meta = e.meta.lock().unwrap();
                (meta.collector == collector && meta.state == DepositState::Open)
                    .then(|| Waiting { id: id.clone(), deposit: meta.deposit.clone() })
            })
            .collect()
    };
    loop {
        arrivals.borrow_and_update();
        let found = list();
        if !found.is_empty() {
            return Ok(Json(found));
        }
        if !matches!(tokio::time::timeout(relay.limits.hold, arrivals.changed()).await, Ok(Ok(()))) {
            return Ok(Json(Vec::new()));
        }
    }
}

const ANYONES_BODY: usize = 64 << 10;
const FAMILIES_PER_ADDRESS: u32 = 8;

macro_rules! at_most {
    ($most:expr) => {{
        let open = tls::Open::default();
        axum::middleware::from_fn(move |ConnectInfo(caller): ConnectInfo<tls::Caller>, request: axum::extract::Request, next: axum::middleware::Next| {
            let place = tls::Place::take(&open, caller.network, $most);
            async move {
                let Some(_place) = place else { return Err(rejection(Rejection::Busy)) };
                Ok(next.run(request).await)
            }
        })
    }};
}

pub async fn bind(
    dir: PathBuf,
    address: SocketAddr,
    limits: Limits,
) -> anyhow::Result<(SocketAddr, impl std::future::Future<Output = std::io::Result<()>>)> {
    tokio::fs::create_dir_all(dir.join("deposits")).await?;
    let (sweep, requests_per_address) = (limits.sweep, limits.requests_per_address);
    let (relay, tls) = tokio::task::spawn_blocking(move || -> anyhow::Result<(Relay, tls::Identity)> {
        let (me, _) = pombo_correio_core::identity::Identity::load_or_create_reporting(&dir.join("identity"), "relay")?;
        let tls = tls::load_or_create(&dir.join(tls::FILE))?;
        let relay = Relay::load(me, tls::hash(&tls), dir, limits)?;
        relay.drop_the_revoked()?;
        Ok((relay, tls))
    })
    .await??;
    let relay = Arc::new(relay);
    relay.sweep(now());
    let sweeping = Arc::downgrade(&relay);
    tokio::spawn(async move {
        let mut every = tokio::time::interval(sweep);
        loop {
            every.tick().await;
            let Some(relay) = sweeping.upgrade() else { break };
            let _ = tokio::task::spawn_blocking(move || relay.sweep(now())).await;
        }
    });
    let app = Router::new()
        .route(ROUTE_IDENTITY, get(identity))
        .route(pombo_correio_net::relayed::ROUTE_CERTIFICATE, get(certificate))
        .route(pombo_correio_net::relayed::ROUTE_FAMILY, put(hand_family).layer(DefaultBodyLimit::max(pombo_correio_net::relayed::FAMILY_LIMIT)).layer(at_most!(FAMILIES_PER_ADDRESS)))
        .route(pombo_correio_net::relayed::ROUTE_LIMITS, get(limits_of))
        .route(pombo_correio_net::relayed::ROUTE_BEACON, get(beacon))
        .route(ROUTE_KEY, put(publish_key))
        .route(ROUTE_KEY_OF, get(key_of))
        .route(ROUTE_PASS, post(give_a_pass))
        .route(ROUTE_DEPOSITS, post(deposit).layer(DefaultBodyLimit::max(OFFER_LIMIT)))
        .route(ROUTE_DEPOSIT, get(status).delete(cancel))
        .route(ROUTE_DEPOSIT_CHUNKS, put(put_chunks).get(get_chunks).layer(DefaultBodyLimit::disable()))
        .route(ROUTE_DELIVERED, post(delivered))
        .route(ROUTE_REFUSED, post(refused))
        .route(ROUTE_WAITING, get(waiting))
        .layer(DefaultBodyLimit::max(ANYONES_BODY))
        .layer(at_most!(requests_per_address))
        .with_state(relay);
    let listener = tls::Listener::bind(address, tls).await?;
    let bound = listener.address;
    Ok((bound, async move { axum::serve(listener, app.into_make_service_with_connect_info::<tls::Caller>()).await }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use pombo_correio_core::{crypto::{Context, Envelope, TransferKey}, identity::Identity};

    fn meta(state: DepositState, created: u64, changed: u64) -> Meta {
        let (sender, receiver, key) = (Identity::generate("s"), Identity::generate("r"), TransferKey::generate());
        let offer = pombo_correio_net::protocol::Offer::signed(&sender, &key, receiver.encrypting(), Envelope::seal(&key, &receiver.public(), Context::File), b"{}", 0);
        let deposit = Deposit { offer, withdraw: [0; 32], sealed_len: 10, chunk_len: 10, first: 0 };
        Meta { collector: hex::encode(receiver.public().fingerprint()), deposit, created, state, changed, has: 0 }
    }

    #[test]
    fn what_a_relay_keeps_of_a_deposit_has_the_form_the_relays_out_there_wrote() {
        let kept = serde_json::to_value(meta(DepositState::Open, 1, 2)).unwrap();
        let fields = |of: &serde_json::Value| of.as_object().unwrap().keys().cloned().collect::<Vec<_>>().join(" ");
        let written = ["changed collector created deposit has state", "chunk_len first offer sealed_len withdraw"];
        assert_eq!([fields(&kept), fields(&kept["deposit"])], written, "a relay that is updated would lose what it keeps: read the old form too, with a test, and only then change this");
    }

    #[test]
    fn the_deadline_counts_from_the_deposit_while_it_waits_and_from_its_end_after() {
        let dir = std::env::temp_dir().join(format!("pombo-sweep-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let kept = [("waits", DepositState::Open, 100, 500), ("fresh", DepositState::Open, 500, 100), ("ended", DepositState::Delivered, 100, 500), ("long-ended", DepositState::Delivered, 500, 100)];
        for (id, state, created, changed) in kept {
            let place = dir.join("deposits").join(id);
            std::fs::create_dir_all(&place).unwrap();
            std::fs::write(place.join(META), serde_json::to_vec(&meta(state, created, changed)).unwrap()).unwrap();
        }
        let limits = Limits { deadline: std::time::Duration::from_secs(300), ..Limits::default() };
        let relay = Relay::load(Identity::generate("relay"), [0; 32], dir.clone(), limits).unwrap();
        let left = |relay: &Relay| {
            let mut left: Vec<String> = relay.entries.lock().unwrap().keys().cloned().collect();
            left.sort();
            left
        };
        relay.sweep(399);
        assert_eq!(left(&relay).len(), 4);
        relay.sweep(400);
        assert_eq!(left(&relay), ["ended", "fresh"]);
        assert!(!dir.join("deposits/waits").exists() && dir.join("deposits/fresh").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
