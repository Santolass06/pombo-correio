use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::{
    Error, Result,
    hybrid::{Domain, HybridPublic, HybridSecret, HybridSignature},
    identity::{Identity, PublicIdentity, fingerprint_of},
    xwing::XWingPublic,
};

pub type Key = [u8; 32];
pub type Fingerprint = [u8; 32];
pub type EntryId = [u8; 32];
pub type Matured = BTreeSet<EntryId>;
pub const MAX_ADMINS: usize = 3;
pub const MAX_ENTRIES: usize = 3000;
pub const KEPT_FOR_THE_ROOT: usize = 100;
pub const MAX_WITHOUT_THE_ROOT: usize = MAX_ENTRIES - KEPT_FOR_THE_ROOT;

pub const VALIDITIES: [u32; 3] = [30, 90, 365];
pub const DEFAULT_VALIDITY: u32 = 90;
pub const MAX_NAME: usize = 120;
const THIS_ONE_IS_SUSPENDED: &str = "this device is suspended: whoever suspended it, an admin or the root can lift that";
pub const MAX_SAID: usize = 64;
const LAST_ORDER_OF_A_DEVICE: u64 = 1 << 32;
pub const MAX_BROUGHT: usize = 8;
pub const DAYS_TO_WAIT: std::ops::RangeInclusive<u32> = 2..=30;
pub const DAYS_BY_DEFAULT: u32 = 7;
pub const TWO_DAYS: u64 = 48 * 60 * 60;
const MAX_STANDING: usize = 24 << 10;

fn cut(name: &mut String) {
    if let Some((end, _)) = name.char_indices().nth(MAX_NAME) {
        name.truncate(end);
    }
}

impl Action {
    fn cut_name(&mut self) {
        match self {
            Action::Appoint { name, .. }
            | Action::Enroll { name, .. }
            | Action::Revoke { name, .. }
            | Action::Remove { name, .. }
            | Action::RequestRemoval { name, .. }
            | Action::Promote { name, .. }
            | Action::Substitute { who: Some(Named { name, .. }), .. } => cut(name),
            Action::Relay { relay: Some(place) } => {
                cut(&mut place.address);
                place.domain = place.domain.take().filter(|d| is_domain(d));
            }
            Action::Validity { .. } | Action::CancelRemoval { .. } | Action::Relay { relay: None } | Action::Presence | Action::MembersSuspend { .. } | Action::Substitute { who: None, .. } | Action::TakeOver { .. } | Action::HandOver { .. } | Action::Unknown => {}
            Action::Standing(s) => s.brings.iter_mut().for_each(|n| cut(&mut n.name)),
        }
    }
}

mod b64s {
    use serde::{Deserialize, Deserializer, Serializer, de::Error, ser::SerializeSeq};

    pub fn serialize<S: Serializer>(v: &[[u8; 32]], s: S) -> Result<S::Ok, S::Error> {
        let mut seq = s.serialize_seq(Some(v.len()))?;
        for b in v {
            seq.serialize_element(&crate::b64::encode(b))?;
        }
        seq.end()
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<[u8; 32]>, D::Error> {
        Vec::<String>::deserialize(d)?
            .iter()
            .map(|t| crate::b64::decode(t).and_then(|b| b.try_into().ok()).ok_or_else(|| D::Error::custom("expected 32 bytes in base64url")))
            .collect()
    }
}

pub use crate::b64::array as b64;

mod b64_optional {
    use serde::{Deserialize, Deserializer, Serializer};

    #[expect(clippy::ref_option, reason = "serde's serialize_with hands the field by reference")]
    pub fn serialize<S: Serializer>(b: &Option<[u8; 32]>, s: S) -> Result<S::Ok, S::Error> {
        match b {
            Some(b) => super::b64::serialize(b, s),
            None => s.serialize_none(),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<[u8; 32]>, D::Error> {
        #[derive(Deserialize)]
        struct Bytes(#[serde(with = "super::b64")] [u8; 32]);
        Ok(Option::<Bytes>::deserialize(d)?.map(|h| h.0))
    }
}

#[derive(Clone)]
pub struct FamilyKey(HybridSecret);

impl std::fmt::Debug for FamilyKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "FamilyKey({})", hex::encode(&self.public()[..8]))
    }
}

impl FamilyKey {
    pub fn generate() -> Self {
        Self(HybridSecret::generate())
    }

    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(HybridSecret::from_seed(&bytes))
    }

    pub fn of_device(me: &Identity) -> Self {
        Self(me.signing().clone())
    }

    pub fn bytes(&self) -> [u8; 32] {
        *self.0.seed()
    }

    pub fn public(&self) -> Key {
        *self.0.public().hash()
    }

    pub fn public_key(&self) -> &HybridPublic {
        self.0.public()
    }

    pub fn sign_message(&self, domain: Domain, message: &[u8]) -> HybridSignature {
        self.0.sign(domain, message)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Action {
    Appoint {
        #[serde(with = "b64")]
        admin: Key,
        name: String,
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            with = "b64_optional"
        )]
        device: Option<Fingerprint>,
    },
    Enroll {
        #[serde(with = "b64")]
        fingerprint: Fingerprint,
        name: String,
    },
    Revoke {
        #[serde(with = "b64")]
        fingerprint: Fingerprint,
        name: String,
    },
    Validity { days: Option<u32> },
    Remove {
        #[serde(with = "b64")]
        admin: Key,
        name: String,
        #[serde(with = "b64s")]
        keep: Vec<EntryId>,
    },
    RequestRemoval {
        #[serde(with = "b64")]
        admin: Key,
        name: String,
        #[serde(with = "b64s")]
        keep: Vec<EntryId>,
    },
    CancelRemoval {
        #[serde(with = "b64")]
        request: EntryId,
    },
    Relay { relay: Option<RelayPlace> },
    Presence,
    MembersSuspend { on: bool },
    Standing(Box<Standing>),
    Promote {
        #[serde(with = "b64")]
        admin: Key,
        name: String,
        #[serde(with = "b64")]
        device: Fingerprint,
    },
    Substitute { who: Option<Named>, days: u32 },
    TakeOver {
        #[serde(with = "b64")]
        naming: EntryId,
    },
    HandOver {
        #[serde(with = "b64")]
        naming: EntryId,
    },
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Standing {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub encrypting: Option<XWingPublic>,
    pub suspends: Vec<Suspension>,
    #[serde(with = "b64s")]
    pub lifts: Vec<Mark>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub brings: Vec<Newcomer>,
    #[serde(default, skip_serializing_if = "Option::is_none", with = "b64_optional")]
    pub asks: Option<Key>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Named {
    #[serde(with = "b64")]
    pub admin: Key,
    pub name: String,
    #[serde(with = "b64")]
    pub device: Fingerprint,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Substitute {
    pub naming: EntryId,
    pub who: Named,
    pub days: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Newcomer {
    #[serde(with = "b64")]
    pub device: Fingerprint,
    pub name: String,
    pub when: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Roll {
    enrolled: BTreeMap<Fingerprint, String>,
    pub brought: BTreeMap<Fingerprint, (String, Fingerprint)>,
    waiting: BTreeSet<Fingerprint>,
}

impl Roll {
    fn has(&self, device: &Fingerprint) -> bool {
        self.enrolled.contains_key(device) || self.brought.contains_key(device)
    }

    pub fn name(&self, device: &Fingerprint) -> Option<&str> {
        self.enrolled.get(device).or_else(|| self.brought.get(device).map(|(name, _)| name)).map(String::as_str)
    }

    pub fn full(&self, device: &Fingerprint) -> bool {
        self.has(device) && !self.waiting.contains(device)
    }
}

pub type Mark = [u8; 32];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Suspension {
    #[serde(with = "b64")]
    pub device: Fingerprint,
    #[serde(with = "b64")]
    pub mark: Mark,
    pub when: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Suspended {
    pub suspension: Suspension,
    pub by: Option<Fingerprint>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RelayPlace {
    #[serde(with = "b64")]
    pub fingerprint: Fingerprint,
    pub address: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub domain: Option<String>,
}

pub fn is_domain(text: &str) -> bool {
    let Some((name, port)) = text.rsplit_once(':') else { return false };
    let labels = |n: &str| n.split('.').all(|l| !l.is_empty() && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'));
    text.len() <= 260 && name.bytes().any(|b| b.is_ascii_alphabetic()) && labels(name) && port.parse::<u16>().is_ok_and(|p| p != 0)
}

impl RelayPlace {
    pub fn shown(&self) -> &str {
        self.domain.as_deref().unwrap_or(&self.address)
    }

    pub fn socket(&self) -> Option<std::net::SocketAddr> {
        self.address.parse().ok()
    }
}

#[derive(Serialize, Deserialize)]
struct Body {
    #[serde(with = "b64")]
    family: Key,
    order: u64,
    when: u64,
    action: Action,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub body: String,
    #[serde(with = "b64")]
    pub author: Key,
    pub signature: HybridSignature,
}

impl Entry {
    pub fn id(&self) -> EntryId {
        let mut h = blake3::Hasher::new();
        h.update(b"pombo-entry-v2");
        h.update(&self.author);
        h.update(self.body.as_bytes());
        *h.finalize().as_bytes()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Admission {
    pub order: u64,
    pub when: u64,
    pub author: Key,
    pub action: Action,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Transport {
    pub root: HybridPublic,
    pub keys: Vec<HybridPublic>,
    pub entries: Vec<Entry>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rigor {
    All,
    WhatCounts,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Membership {
    Member { name: String },
    Suspended,
    Revoked,
    Outsider,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct List {
    root: Key,
    root_key: HybridPublic,
    keys: BTreeMap<Key, HybridPublic>,
    entries: BTreeMap<[u8; 32], (Entry, Admission)>,
}

fn device_behind(author: &HybridPublic, standing: &Standing) -> Option<Fingerprint> {
    Some(fingerprint_of(author, standing.encrypting.as_ref()?))
}

fn those_who_may_sign<'a>(root: &Key, acts: impl Iterator<Item = (&'a Key, &'a Action)>) -> BTreeSet<Key> {
    let mut appointed = BTreeSet::new();
    let mut named: Vec<(&Key, Key)> = Vec::new();
    for (author, action) in acts {
        match action {
            Action::Appoint { admin, .. } if author == root => {
                appointed.insert(*admin);
            }
            Action::Promote { admin, .. } | Action::Substitute { who: Some(Named { admin, .. }), .. } => named.push((author, *admin)),
            _ => {}
        }
    }
    loop {
        let before = appointed.len();
        let by_those: Vec<Key> = named.iter().filter(|(by, _)| appointed.contains(*by)).map(|(_, k)| *k).collect();
        appointed.extend(by_those);
        if appointed.len() == before {
            return appointed;
        }
    }
}

fn with_those_they_brought(mut known: BTreeSet<Fingerprint>, said: &[(Fingerprint, &Standing)]) -> BTreeSet<Fingerprint> {
    loop {
        let before = known.len();
        let brought: Vec<Fingerprint> =
            said.iter().filter(|(by, _)| known.contains(by)).flat_map(|(_, s)| s.brings.iter().map(|n| n.device)).collect();
        known.extend(brought);
        if known.len() == before {
            return known;
        }
    }
}

fn may_stand(root: &Key, keys: &BTreeMap<Key, HybridPublic>, enrolled: &BTreeSet<Fingerprint>, e: &Admission) -> bool {
    let Action::Standing(standing) = &e.action else { return false };
    let known = match keys.get(&e.author) {
        _ if e.author == *root => standing.encrypting.is_none(),
        Some(author) => device_behind(author, standing).is_some_and(|d| enrolled.contains(&d)),
        None => false,
    };
    known && e.order <= LAST_ORDER_OF_A_DEVICE && standing.suspends.len() <= MAX_SAID && standing.lifts.len() <= MAX_SAID && standing.brings.len() <= MAX_BROUGHT
}

fn may(root: &Key, appointed: &BTreeSet<Key>, e: &Admission) -> bool {
    match &e.action {
        Action::Standing(_) => false,
        Action::Appoint { .. } | Action::Remove { .. } => e.author == *root,
        Action::Enroll { .. } | Action::Revoke { .. } | Action::RequestRemoval { .. } | Action::Relay { .. } | Action::Presence | Action::MembersSuspend { .. } | Action::Promote { .. } | Action::TakeOver { .. } => {
            appointed.contains(&e.author)
        }
        Action::Validity { days } => appointed.contains(&e.author) && days.is_none_or(|d| VALIDITIES.contains(&d)),
        Action::Substitute { who, days } => appointed.contains(&e.author) && (who.is_none() || DAYS_TO_WAIT.contains(days)),
        Action::CancelRemoval { .. } | Action::HandOver { .. } | Action::Unknown => e.author == *root || appointed.contains(&e.author),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub id: EntryId,
    pub asked: Asked,
    pub author: Key,
    pub admin: Key,
    pub name: String,
    pub cancelled: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Asked {
    Removal,
    Promotion,
    Naming { days: u32 },
    TakingOver,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Wait {
    pub id: EntryId,
    pub when: u64,
    pub seconds: u64,
}

struct AskedOut {
    by: Key,
    admin: Key,
    name: String,
}

fn coming_back(asked_out: &[AskedOut], removing: &Key, forever: &BTreeSet<Key>) -> Vec<(Key, String)> {
    let back: BTreeMap<Key, String> = asked_out
        .iter()
        .filter(|a| a.by == *removing || forever.contains(&a.by))
        .filter(|a| a.admin != *removing && !forever.contains(&a.admin))
        .map(|a| (a.admin, a.name.clone()))
        .collect();
    back.into_iter().collect()
}

struct View {
    the_root_may_remove_the_last: bool,
    substitute: Option<Substitute>,
    cancelled: BTreeSet<EntryId>,
    admins: Vec<(Key, String)>,
    removed: BTreeMap<Key, BTreeSet<EntryId>>,
    standby: Vec<(Key, String)>,
    revoke_them: BTreeSet<Key>,
}

fn error(reason: impl Into<String>) -> Error {
    Error::Family(reason.into())
}

fn read_body(root: &Key, entry: &Entry) -> Result<Admission> {
    let body: Body = serde_json::from_str(&entry.body).map_err(|e| error(format!("unreadable body: {e}")))?;
    if body.family != *root {
        return Err(error("an act of another family"));
    }
    if matches!(body.action, Action::Standing(_)) && entry.body.len() > MAX_STANDING {
        return Err(error("a device's act that is too long"));
    }
    let mut action = body.action;
    action.cut_name();
    Ok(Admission { order: body.order, when: body.when, author: entry.author, action })
}

fn verify(key: &HybridPublic, entry: &Entry) -> Result<()> {
    if key.verify(Domain::FamilyEntry, entry.body.as_bytes(), &entry.signature) { Ok(()) } else { Err(Error::BadSignature) }
}

fn keep_one(entries: &mut BTreeMap<EntryId, (Entry, Admission)>, id: EntryId, candidate: (Entry, Admission)) {
    match entries.get(&id) {
        Some((kept, _)) if kept.signature.bytes() <= candidate.0.signature.bytes() => {}
        _ => {
            entries.insert(id, candidate);
        }
    }
}

fn superseded(entries: &BTreeMap<EntryId, (Entry, Admission)>) -> BTreeSet<EntryId> {
    let mut newest: BTreeMap<(Key, Replaced), (u64, EntryId)> = BTreeMap::new();
    for (id, (_, e)) in entries {
        if let Some(kind) = replaced_by_the_next(&e.action) {
            let candidate = (e.order, *id);
            newest.entry((e.author, kind)).and_modify(|n| *n = (*n).max(candidate)).or_insert(candidate);
        }
    }
    entries
        .iter()
        .filter(|(id, (_, e))| replaced_by_the_next(&e.action).is_some_and(|kind| newest.get(&(e.author, kind)).is_some_and(|(_, n)| n != *id)))
        .map(|(id, _)| *id)
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Replaced {
    Presence,
    Standing,
}

fn replaced_by_the_next(action: &Action) -> Option<Replaced> {
    match action {
        Action::Presence => Some(Replaced::Presence),
        Action::Standing(_) => Some(Replaced::Standing),
        _ => None,
    }
}

pub struct AlreadyVerified(Transport);

fn seal_of(
    key: &[u8; 32],
    t: &Transport,
    renewed: u64,
    max_seen: u64,
    seen_requests: &BTreeMap<String, u64>,
) -> [u8; 32] {
    let mut h = blake3::Hasher::new_keyed(key);
    h.update(&serde_json::to_vec(t).expect("a transport always serializes"));
    h.update(&renewed.to_le_bytes());
    h.update(&max_seen.to_le_bytes());
    h.update(&serde_json::to_vec(seen_requests).expect("a map of seen requests always serializes"));
    *h.finalize().as_bytes()
}

pub fn seal(
    key: &[u8; 32],
    t: &Transport,
    renewed: u64,
    max_seen: u64,
    seen_requests: &BTreeMap<String, u64>,
) -> [u8; 32] {
    seal_of(key, t, renewed, max_seen, seen_requests)
}

pub fn unseal(
    key: &[u8; 32],
    t: Transport,
    renewed: u64,
    max_seen: u64,
    seen_requests: &BTreeMap<String, u64>,
    seal: &[u8; 32],
) -> std::result::Result<AlreadyVerified, Transport> {
    if blake3::Hash::from(seal_of(key, &t, renewed, max_seen, seen_requests)) == blake3::Hash::from(*seal) {
        Ok(AlreadyVerified(t))
    } else {
        Err(t)
    }
}

impl List {
    pub fn new(root: &HybridPublic) -> Self {
        Self { root: *root.hash(), root_key: root.clone(), keys: BTreeMap::new(), entries: BTreeMap::new() }
    }

    pub fn root(&self) -> Key {
        self.root
    }

    pub fn root_key(&self) -> &HybridPublic {
        &self.root_key
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn import(t: Transport, rigor: Rigor) -> Result<Self> {
        Ok(Self::import_counting(t, rigor)?.0)
    }

    pub fn import_counting(t: Transport, rigor: Rigor) -> Result<(Self, usize)> {
        Self::import_checking(t, rigor, true)
    }

    pub fn import_verified(sealed: AlreadyVerified) -> Result<(Self, usize)> {
        Self::import_checking(sealed.0, Rigor::WhatCounts, false)
    }

    fn import_checking(t: Transport, rigor: Rigor, signatures: bool) -> Result<(Self, usize)> {
        if t.entries.len() > MAX_ENTRIES || t.keys.len() > MAX_ENTRIES {
            return Err(error(format!("more than {MAX_ENTRIES} acts")));
        }
        let root = *t.root.hash();
        if t.entries.iter().filter(|e| e.author != root).count() > MAX_WITHOUT_THE_ROOT {
            return Err(error(format!("more than {MAX_WITHOUT_THE_ROOT} acts besides the root's")));
        }
        let mut keys: BTreeMap<Key, HybridPublic> = t.keys.into_iter().map(|k| (*k.hash(), k)).collect();
        keys.insert(root, t.root.clone());
        let mut read = Vec::with_capacity(t.entries.len());
        let mut discarded = 0;
        for entry in t.entries {
            match read_body(&root, &entry) {
                Ok(item) if keys.contains_key(&entry.author) => read.push((entry, item)),
                Ok(_) if rigor == Rigor::All => return Err(error("an act by an author whose key is not in the list")),
                Err(e) if rigor == Rigor::All => return Err(e),
                _ => discarded += 1,
            }
        }
        let appointed = those_who_may_sign(
            &root,
            read.iter()
                .filter(|(_, e)| matches!(e.action, Action::Appoint { .. } | Action::Promote { .. } | Action::Substitute { .. }))
                .filter(|(entry, _)| !signatures || verify(&keys[&entry.author], entry).is_ok())
                .map(|(_, e)| (&e.author, &e.action)),
        );
        let enrolled: BTreeSet<Fingerprint> = read
            .iter()
            .filter_map(|(entry, e)| match e.action {
                Action::Enroll { fingerprint, .. } | Action::Revoke { fingerprint, .. }
                    if appointed.contains(&e.author) && (!signatures || verify(&keys[&entry.author], entry).is_ok()) =>
                {
                    Some(fingerprint)
                }
                _ => None,
            })
            .collect();
        let said: Vec<(Fingerprint, &Standing)> = read
            .iter()
            .filter(|(_, e)| e.author != root)
            .filter_map(|(entry, e)| match &e.action {
                Action::Standing(s) if !s.brings.is_empty() && (!signatures || verify(&keys[&entry.author], entry).is_ok()) => {
                    Some((device_behind(&keys[&entry.author], s)?, &**s))
                }
                _ => None,
            })
            .collect();
        let enrolled = with_those_they_brought(enrolled, &said);
        let before = read.len();
        read.retain(|(_, e)| may(&root, &appointed, e) || may_stand(&root, &keys, &enrolled, e));
        if rigor == Rigor::All && read.len() != before {
            return Err(error("an act by someone who could not make it"));
        }
        discarded += before - read.len();
        let mut open_ones = BTreeMap::new();
        for (entry, item) in read {
            let checked = if signatures { verify(&keys[&entry.author], &entry) } else { Ok(()) };
            match checked {
                Ok(()) => keep_one(&mut open_ones, entry.id(), (entry, item)),
                Err(e) if rigor == Rigor::All => return Err(e),
                Err(_) => discarded += 1,
            }
        }
        let authors: BTreeSet<Key> = open_ones.values().map(|(_, e)| e.author).collect();
        keys.retain(|k, _| *k != root && authors.contains(k));
        let mut list = Self { root, root_key: t.root, keys, entries: open_ones };
        list.compact();
        Ok((list, discarded))
    }

    pub fn export(&self) -> Transport {
        Transport {
            root: self.root_key.clone(),
            keys: self.keys.values().cloned().collect(),
            entries: self.entries.values().map(|(a, _)| a.clone()).collect(),
        }
    }

    fn compact(&mut self) {
        for id in superseded(&self.entries) {
            self.entries.remove(&id);
        }
        for id in self.standings_without_a_base() {
            self.entries.remove(&id);
        }
        let authors: BTreeSet<Key> = self.entries.values().map(|(_, e)| e.author).collect();
        self.keys.retain(|k, _| authors.contains(k));
    }

    pub fn merge(&mut self, other: &List) -> Result<usize> {
        if other.root != self.root {
            return Err(error("a list of another family"));
        }
        let before = self.ids();
        let news = |l: &Self| l.entries.keys().filter(|id| !before.contains(*id)).count();
        let whole = self.joined(other, |_| true);
        if whole.fits() {
            let n = news(&whole);
            *self = whole;
            return Ok(n);
        }
        let with_the_roots = self.joined(other, |author| *author == self.root);
        match news(&with_the_roots) {
            n if n > 0 && with_the_roots.fits() => {
                *self = with_the_roots;
                Ok(n)
            }
            _ => Err(error("the two lists together have too many acts")),
        }
    }

    fn joined(&self, other: &List, of: impl Fn(&Key) -> bool) -> Self {
        let mut joined = self.clone();
        for (id, entry) in other.entries.iter().filter(|(_, (_, e))| of(&e.author)) {
            keep_one(&mut joined.entries, *id, entry.clone());
        }
        for (k, key) in &other.keys {
            joined.keys.entry(*k).or_insert_with(|| key.clone());
        }
        joined.compact();
        joined
    }

    fn fits(&self) -> bool {
        self.entries.len() <= MAX_ENTRIES
            && self.entries.values().filter(|(_, e)| e.author != self.root).count() <= MAX_WITHOUT_THE_ROOT
    }

    pub fn sign(&mut self, key: &FamilyKey, mut action: Action, when: u64) -> Result<Entry> {
        action.cut_name();
        let from_a_device = matches!(action, Action::Standing(_));
        let order = self
            .entries
            .values()
            .filter(|(_, e)| matches!(e.action, Action::Standing(_)) == from_a_device && (!from_a_device || e.author == key.public()))
            .map(|(_, e)| e.order)
            .max()
            .unwrap_or(0)
            .saturating_add(1);
        let body = serde_json::to_string(&Body { family: self.root, order, when, action })
            .map_err(|e| error(e.to_string()))?;
        let signature = key.sign_message(Domain::FamilyEntry, body.as_bytes());
        let entry = Entry { body, author: key.public(), signature };
        let item = read_body(&self.root, &entry)?;
        verify(key.public_key(), &entry)?;
        let mut keys = self.keys.clone();
        if key.public() != self.root {
            keys.insert(key.public(), key.public_key().clone());
        }
        if !may(&self.root, &self.appointed(), &item) && !may_stand(&self.root, &keys, &self.devices_known(), &item) {
            return Err(error("an act by someone who could not make it"));
        }
        let keys_before = std::mem::replace(&mut self.keys, keys);
        self.entries.insert(entry.id(), (entry.clone(), item));
        self.compact();
        if !self.fits() {
            self.entries.remove(&entry.id());
            self.keys = keys_before;
            return Err(error("the list has no room for another act"));
        }
        Ok(entry)
    }

    fn in_order(&self) -> Vec<(&EntryId, &Admission)> {
        let mut everyone: Vec<(&EntryId, &Admission)> = self.entries.iter().map(|(id, (_, e))| (id, e)).collect();
        everyone.sort_by_key(|(id, e)| (e.order, **id));
        everyone
    }

    pub fn log(&self) -> Vec<&Admission> {
        self.in_order().into_iter().map(|(_, e)| e).collect()
    }

    fn appointed(&self) -> BTreeSet<Key> {
        those_who_may_sign(&self.root, self.entries.values().map(|(_, e)| (&e.author, &e.action)))
    }

    fn devices_known(&self) -> BTreeSet<Fingerprint> {
        let said: Vec<(Fingerprint, &Standing)> = self.standings().filter_map(|(by, s)| Some((by?, s))).collect();
        with_those_they_brought(self.settled_by_an_admin(), &said)
    }

    fn settled_by_an_admin(&self) -> BTreeSet<Fingerprint> {
        let appointed = self.appointed();
        self.entries
            .values()
            .filter_map(|(_, e)| match e.action {
                Action::Enroll { fingerprint, .. } | Action::Revoke { fingerprint, .. } if appointed.contains(&e.author) => Some(fingerprint),
                _ => None,
            })
            .collect()
    }

    fn standings_without_a_base(&self) -> Vec<EntryId> {
        let mut standings = self.entries.iter().filter(|(_, (_, e))| matches!(e.action, Action::Standing(_)) && e.author != self.root).peekable();
        if standings.peek().is_none() {
            return Vec::new();
        }
        let known = self.devices_known();
        standings.filter(|(_, (_, e))| !may_stand(&self.root, &self.keys, &known, e)).map(|(id, _)| *id).collect()
    }

    fn cancellations(&self) -> BTreeSet<EntryId> {
        self.entries
            .values()
            .filter_map(|(_, e)| match e.action {
                Action::CancelRemoval { request } => {
                    let target_admin = match self.entries.get(&request) {
                        Some((_, Admission { action: Action::RequestRemoval { admin, .. }, .. })) => *admin,
                        _ => return None,
                    };
                    (e.author == self.root || e.author == target_admin).then_some(request)
                }
                _ => None,
            })
            .collect()
    }

    fn cancelling(&self) -> BTreeMap<EntryId, BTreeSet<Key>> {
        let mut by: BTreeMap<EntryId, BTreeSet<Key>> = BTreeMap::new();
        for (_, e) in self.entries.values() {
            if let Action::CancelRemoval { request } = e.action {
                by.entry(request).or_default().insert(e.author);
            }
        }
        by
    }

    fn view(&self, matured: &Matured) -> View {
        let mut cancellations = self.cancellations();
        let cancelling = self.cancelling();
        let mut substitute: Option<Substitute> = None;
        let mut active_ones: Vec<(Key, String)> = Vec::new();
        let mut removed: BTreeMap<Key, BTreeSet<EntryId>> = BTreeMap::new();
        let mut forever: BTreeSet<Key> = BTreeSet::new();
        let mut revoke_them: BTreeSet<Key> = BTreeSet::new();
        let mut asked_out: Vec<AskedOut> = Vec::new();
        let in_office =
            |active_ones: &[(Key, String)], k: &Key| active_ones.iter().take(MAX_ADMINS).any(|(a, _)| a == k);
        for (id, e) in self.in_order() {
            let active = |active_ones: &[(Key, String)], k: &Key| active_ones.iter().any(|(a, _)| a == k);
            if matches!(e.action, Action::Promote { .. } | Action::Substitute { .. } | Action::TakeOver { .. })
                && cancelling.get(id).is_some_and(|by| by.iter().any(|k| *k == self.root || in_office(&active_ones, k)))
            {
                cancellations.insert(*id);
                continue;
            }
            match &e.action {
                Action::Promote { admin, name, .. } if matured.contains(id) && in_office(&active_ones, &e.author) => {
                    if !forever.contains(admin) && !active(&active_ones, admin) {
                        active_ones.push((*admin, name.clone()));
                    }
                }
                Action::Substitute { who: None, .. } if in_office(&active_ones, &e.author) => substitute = None,
                Action::Substitute { who: Some(who), days } if matured.contains(id) && in_office(&active_ones, &e.author) => {
                    substitute = Some(Substitute { naming: *id, who: who.clone(), days: *days });
                }
                Action::TakeOver { naming } | Action::HandOver { naming } => {
                    let named = substitute.as_ref().filter(|s| s.naming == *naming).map(|s| &s.who);
                    let who = match e.action {
                        Action::TakeOver { .. } => named.filter(|who| who.admin == e.author && matured.contains(id)),
                        _ if e.author == self.root => self.named_in(naming).filter(|_| !cancellations.contains(naming)),
                        _ => named.filter(|_| in_office(&active_ones, &e.author)),
                    };
                    if let Some(who) = who
                        && !forever.contains(&who.admin)
                        && !in_office(&active_ones, &who.admin)
                    {
                        active_ones.retain(|(a, _)| *a != who.admin);
                        active_ones.insert(0, (who.admin, who.name.clone()));
                    }
                }
                Action::Appoint { admin, name, .. } if e.author == self.root => {
                    if !forever.contains(admin) && !active(&active_ones, admin) {
                        active_ones.push((*admin, name.clone()));
                    }
                }
                Action::Remove { admin, keep, .. } if e.author == self.root => {
                    if active(&active_ones, admin) && active_ones.len() == 1 {
                        let back = coming_back(&asked_out, admin, &forever);
                        if back.is_empty() {
                            continue;
                        }
                        active_ones.extend(back);
                    }
                    active_ones.retain(|(a, _)| a != admin);
                    forever.insert(*admin);
                    removed
                        .entry(*admin)
                        .or_default()
                        .extend(keep.iter().copied());
                }
                Action::RequestRemoval { admin, keep, .. }
                    if matured.contains(id)
                        && !cancellations.contains(id)
                        && in_office(&active_ones, &e.author)
                        && in_office(&active_ones, admin)
                        && active_ones.len() > 1 =>
                {
                    let name = active_ones.iter().find(|(a, _)| a == admin).map_or_else(String::new, |(_, name)| name.clone());
                    asked_out.push(AskedOut { by: e.author, admin: *admin, name });
                    active_ones.retain(|(a, _)| a != admin);
                    removed
                        .entry(*admin)
                        .or_default()
                        .extend(keep.iter().copied());
                }
                _ => {}
            }
            revoke_them.extend(active_ones.iter().take(MAX_ADMINS).map(|(a, _)| *a));
        }
        let standby = active_ones.split_off(active_ones.len().min(MAX_ADMINS));
        removed.retain(|k, _| !active_ones.iter().any(|(a, _)| a == k));
        let the_root_may_remove_the_last = match &active_ones[..] {
            [(last, _)] => !coming_back(&asked_out, last, &forever).is_empty(),
            _ => false,
        };
        View {
            the_root_may_remove_the_last,
            substitute,
            cancelled: cancellations,
            admins: active_ones,
            standby,
            removed,
            revoke_them,
        }
    }

    fn count<'a>(
        &'a self,
        view: &'a View,
    ) -> impl Iterator<Item = (&'a EntryId, &'a Admission)> + 'a {
        self.in_order().into_iter().filter(move |(id, e)| {
            e.author == self.root
                || view.admins.iter().any(|(a, _)| *a == e.author)
                || (matches!(e.action, Action::Revoke { .. }) && view.revoke_them.contains(&e.author))
                || view
                    .removed
                    .get(&e.author)
                    .is_some_and(|m| m.contains(*id))
        })
    }

    pub fn standby(&self, matured: &Matured) -> Vec<(Key, String)> {
        self.view(matured).standby
    }

    pub fn admins(&self, matured: &Matured) -> BTreeMap<Key, String> {
        self.view(matured).admins.into_iter().collect()
    }

    pub fn revoked(&self, matured: &Matured) -> BTreeSet<Fingerprint> {
        let view = self.view(matured);
        self.count(&view)
            .filter_map(|(_, e)| match e.action {
                Action::Revoke { fingerprint, .. } => Some(fingerprint),
                _ => None,
            })
            .collect()
    }

    pub fn members(&self, matured: &Matured) -> BTreeMap<Fingerprint, String> {
        let roll = self.roll(matured);
        roll.brought.into_iter().map(|(d, (name, _))| (d, name)).chain(roll.enrolled).collect()
    }

    pub fn roll(&self, matured: &Matured) -> Roll {
        let revoked = self.revoked(matured);
        let mut roll = Roll { enrolled: self.enrolled(matured, &revoked), ..Roll::default() };
        let said: Vec<(Fingerprint, &Standing)> =
            self.standings().filter_map(|(by, s)| Some((by?, s))).filter(|(_, s)| !s.brings.is_empty()).collect();
        loop {
            let news: Vec<(Fingerprint, &Newcomer)> = said
                .iter()
                .filter(|(by, _)| roll.full(by))
                .flat_map(|(by, s)| s.brings.iter().map(|n| (*by, n)))
                .filter(|(_, n)| !roll.has(&n.device) && !revoked.contains(&n.device))
                .collect();
            if news.is_empty() {
                return roll;
            }
            for (by, n) in news {
                if !matured.contains(&n.device) {
                    roll.waiting.insert(n.device);
                }
                roll.brought.entry(n.device).or_insert_with(|| (n.name.clone(), by));
            }
        }
    }

    fn enrolled(&self, matured: &Matured, revoked: &BTreeSet<Fingerprint>) -> BTreeMap<Fingerprint, String> {
        let view = self.view(matured);
        self.count(&view)
            .filter_map(|(_, e)| match &e.action {
                Action::Enroll { fingerprint, name } if !revoked.contains(fingerprint) => {
                    Some((*fingerprint, name.clone()))
                }
                _ => None,
            })
            .collect()
    }

    pub fn admins_devices(&self, matured: &Matured) -> BTreeSet<Fingerprint> {
        self.admins(matured).keys().filter_map(|a| self.device_of(a)).collect()
    }

    pub fn members_suspend(&self, matured: &Matured) -> bool {
        let view = self.view(matured);
        self.count(&view)
            .filter_map(|(_, e)| match e.action {
                Action::MembersSuspend { on } => Some(on),
                _ => None,
            })
            .last()
            .unwrap_or(true)
    }

    fn standings(&self) -> impl Iterator<Item = (Option<Fingerprint>, &Standing)> {
        self.entries.values().filter_map(|(_, e)| match &e.action {
            Action::Standing(s) if e.author == self.root => Some((None, &**s)),
            Action::Standing(s) => Some((Some(device_behind(self.keys.get(&e.author)?, s)?), &**s)),
            _ => None,
        })
    }

    pub fn latest_of_each(&self, matured: &Matured) -> BTreeMap<[u8; 32], u64> {
        let (admins, members) = (self.admins(matured), self.members(matured));
        let counting = admins.into_keys().chain(members.into_keys()).chain([self.root]);
        let mut latest: BTreeMap<[u8; 32], u64> = counting.map(|who| (who, 0)).collect();
        for (_, e) in self.entries.values().filter(|(_, e)| !matches!(e.action, Action::Presence)) {
            let device = match &e.action {
                Action::Standing(s) => self.keys.get(&e.author).and_then(|key| device_behind(key, s)),
                _ => None,
            };
            if let Some(order) = latest.get_mut(&device.unwrap_or(e.author)) {
                *order = e.order.max(*order);
            }
        }
        latest.extend(self.waits().into_iter().map(|w| (w.id, u64::from(matured.contains(&w.id)))));
        latest
    }

    pub fn standing_of(&self, author: &Key) -> Option<&Standing> {
        self.entries.values().find_map(|(_, e)| match &e.action {
            Action::Standing(s) if e.author == *author => Some(&**s),
            _ => None,
        })
    }

    pub fn may_suspend(&self, device: &Fingerprint, matured: &Matured) -> bool {
        self.roll(matured).full(device) && (self.members_suspend(matured) || self.admins_devices(matured).contains(device))
    }

    fn standing_to_change(&self, by: Option<&PublicIdentity>, matured: &Matured) -> std::result::Result<Standing, &'static str> {
        let author = by.map_or(self.root, |d| *d.verifying.hash());
        let everyone = self.suspended(matured);
        if by.is_some_and(|d| everyone.iter().any(|s| s.suspension.device == d.fingerprint())) {
            return Err(THIS_ONE_IS_SUSPENDED);
        }
        let members = self.members(matured);
        let still_said: BTreeSet<Mark> = self.standings().flat_map(|(_, s)| s.suspends.iter().map(|x| x.mark)).collect();
        let mut standing =
            self.standing_of(&author).cloned().unwrap_or(Standing { encrypting: None, suspends: Vec::new(), lifts: Vec::new(), brings: Vec::new(), asks: None });
        let settled = self.settled_by_an_admin();
        standing.brings.retain(|n| !settled.contains(&n.device));
        standing.encrypting = by.map(|d| d.encrypting.clone());
        standing.suspends.retain(|s| members.contains_key(&s.device));
        standing.lifts.retain(|m| still_said.contains(m));
        Ok(standing)
    }

    pub fn bringing(&self, by: &PublicIdentity, device: Fingerprint, name: &str, when: u64, matured: &Matured) -> std::result::Result<Action, &'static str> {
        let mut standing = self.standing_to_change(Some(by), matured)?;
        let roll = self.roll(matured);
        if !roll.full(&by.fingerprint()) {
            return Err("a device lets others in only after 48 hours in the family, or once an admin approves it");
        }
        if self.revoked(matured).contains(&device) {
            return Err("that device was revoked, and that is for good");
        }
        if roll.has(&device) {
            return Err("that device is already a member of this family");
        }
        standing.brings.retain(|n| n.device != device);
        if standing.brings.len() >= MAX_BROUGHT {
            return Err("this device already let in 8 others: an admin has to approve them first");
        }
        standing.brings.push(Newcomer { device, name: name.into(), when });
        Ok(Action::Standing(Box::new(standing)))
    }

    pub fn suspending(&self, by: Option<&PublicIdentity>, device: Fingerprint, when: u64, matured: &Matured) -> std::result::Result<Action, &'static str> {
        let mut standing = self.standing_to_change(by, matured)?;
        let me = by.map(PublicIdentity::fingerprint);
        if me == Some(device) {
            return Err("a device does not suspend itself");
        }
        if !self.members(matured).contains_key(&device) {
            return Err("that device is not a member of this family");
        }
        if let Some(me) = me
            && !self.may_suspend(&me, matured)
        {
            return Err(if self.members_suspend(matured) {
                "a device suspends others only after 48 hours in the family, or once an admin approves it"
            } else {
                "only admins suspend devices in this family"
            });
        }
        if self.suspended(matured).iter().any(|s| s.suspension.device == device && s.by == me) {
            return Err("this device already suspended that one");
        }
        standing.suspends.retain(|s| s.device != device);
        if standing.suspends.len() >= MAX_SAID {
            return Err("this device already suspended too many others");
        }
        standing.suspends.push(Suspension { device, mark: crate::crypto::random_bytes(), when });
        Ok(Action::Standing(Box::new(standing)))
    }

    pub fn lifting(&self, by: Option<&PublicIdentity>, device: Fingerprint, matured: &Matured) -> std::result::Result<Action, &'static str> {
        let mut standing = self.standing_to_change(by, matured)?;
        let me = by.map(PublicIdentity::fingerprint);
        let on_it: Vec<Suspended> = self.suspended(matured).into_iter().filter(|s| s.suspension.device == device).collect();
        if on_it.is_empty() {
            return Err("that device is not suspended");
        }
        let any = me.is_none_or(|d| self.admins_devices(matured).contains(&d));
        if !any && on_it.iter().any(|s| s.by != me) {
            return Err("another device suspended it too: that one, an admin or the root can lift it");
        }
        standing.suspends.retain(|s| s.device != device);
        standing.lifts.extend(on_it.iter().filter(|s| s.by != me).map(|s| s.suspension.mark));
        if standing.lifts.len() > MAX_SAID {
            return Err("this device already lifted too many suspensions");
        }
        Ok(Action::Standing(Box::new(standing)))
    }

    pub fn suspended(&self, matured: &Matured) -> Vec<Suspended> {
        if !self.entries.values().any(|(_, e)| matches!(e.action, Action::Standing(_))) {
            return Vec::new();
        }
        let (members, admins) = (self.roll(matured), self.admins_devices(matured));
        let members_suspend = self.members_suspend(matured);
        let speaks = |d: &Fingerprint| members.full(d) && (members_suspend || admins.contains(d));
        let lifted = |s: &Suspension| {
            self.standings().any(|(by, standing)| {
                standing.lifts.contains(&s.mark) && by.is_none_or(|d| members.has(&d) && (d == s.device || admins.contains(&d)))
            })
        };
        self.standings()
            .filter(|(by, _)| by.as_ref().is_none_or(speaks))
            .flat_map(|(by, standing)| standing.suspends.iter().map(move |s| Suspended { suspension: s.clone(), by }))
            .filter(|s| members.has(&s.suspension.device) && !lifted(&s.suspension))
            .collect()
    }

    pub fn membership(&self, fingerprint: &Fingerprint, matured: &Matured) -> Membership {
        if self.revoked(matured).contains(fingerprint) {
            return Membership::Revoked;
        }
        if self.suspended(matured).iter().any(|s| s.suspension.device == *fingerprint) {
            return Membership::Suspended;
        }
        match self.members(matured).remove(fingerprint) {
            Some(name) => Membership::Member { name },
            None => Membership::Outsider,
        }
    }

    pub fn validity_days(&self, matured: &Matured) -> Option<u32> {
        let view = self.view(matured);
        let validities: Vec<Option<u32>> = self
            .count(&view)
            .filter_map(|(_, e)| match e.action {
                Action::Validity { days } => Some(days),
                _ => None,
            })
            .collect();
        validities.last().copied().unwrap_or(Some(DEFAULT_VALIDITY))
    }

    pub fn relay(&self, matured: &Matured) -> Option<RelayPlace> {
        let view = self.view(matured);
        self.count(&view)
            .filter_map(|(_, e)| match &e.action {
                Action::Relay { relay } => Some(relay.clone()),
                _ => None,
            })
            .last()
            .flatten()
    }

    pub fn requests(&self, matured: &Matured) -> Vec<Request> {
        let cancelled = self.view(matured).cancelled;
        self.in_order()
            .into_iter()
            .filter_map(|(id, e)| {
                let (asked, admin, name) = match &e.action {
                    Action::RequestRemoval { admin, name, .. } => (Asked::Removal, *admin, name),
                    Action::Promote { admin, name, .. } => (Asked::Promotion, *admin, name),
                    Action::Substitute { who: Some(who), days } => (Asked::Naming { days: *days }, who.admin, &who.name),
                    Action::TakeOver { naming } => (Asked::TakingOver, e.author, &self.named_in(naming)?.name),
                    _ => return None,
                };
                Some(Request { id: *id, asked, author: e.author, admin, name: name.clone(), cancelled: cancelled.contains(id) })
            })
            .collect()
    }

    pub fn waits(&self) -> Vec<Wait> {
        let acts = self.entries.iter().filter_map(|(id, (_, e))| {
            let seconds = match &e.action {
                Action::RequestRemoval { .. } | Action::Promote { .. } | Action::Substitute { who: Some(_), .. } => TWO_DAYS,
                Action::TakeOver { naming } => u64::from(self.days_in(naming)?) * (TWO_DAYS / 2),
                _ => return None,
            };
            Some(Wait { id: *id, when: e.when, seconds })
        });
        let newcomers = self.standings().flat_map(|(_, s)| s.brings.iter().map(|n| Wait { id: n.device, when: n.when, seconds: TWO_DAYS }));
        acts.chain(newcomers).collect()
    }

    fn named_in(&self, naming: &EntryId) -> Option<&Named> {
        match &self.entries.get(naming)?.1.action {
            Action::Substitute { who, .. } => who.as_ref(),
            _ => None,
        }
    }

    fn days_in(&self, naming: &EntryId) -> Option<u32> {
        match self.entries.get(naming)?.1.action {
            Action::Substitute { days, .. } => Some(days),
            _ => None,
        }
    }

    pub fn leadership(&self) -> Transport {
        let entries: Vec<Entry> = self
            .entries
            .values()
            .filter(|(_, e)| {
                matches!(
                    e.action,
                    Action::Appoint { .. }
                        | Action::Remove { .. }
                        | Action::RequestRemoval { .. }
                        | Action::CancelRemoval { .. }
                        | Action::Promote { .. }
                        | Action::Substitute { .. }
                        | Action::TakeOver { .. }
                        | Action::HandOver { .. }
                )
            })
            .map(|(entry, _)| entry.clone())
            .collect();
        let authors: BTreeSet<Key> = entries.iter().map(|e| e.author).collect();
        let keys = self.keys.iter().filter(|(k, _)| authors.contains(*k)).map(|(_, key)| key.clone()).collect();
        Transport { root: self.root_key.clone(), keys, entries }
    }

    pub fn only_leadership(&self) -> bool {
        self.leadership().entries.len() == self.len()
    }

    pub fn may_come_to_lead(&self, key: &Key, matured: &Matured) -> bool {
        self.requests(matured).iter().any(|r| r.asked != Asked::Removal && r.admin == *key && !r.cancelled)
            && !self.removed_for_good(key)
    }

    pub fn removed_for_good(&self, key: &Key) -> bool {
        self.entries.values().any(|(_, e)| e.author == self.root && matches!(&e.action, Action::Remove { admin, .. } if admin == key))
    }

    pub fn substitute(&self, matured: &Matured) -> Option<Substitute> {
        self.view(matured).substitute
    }

    pub fn asking(&self, by: &PublicIdentity, key: Key, matured: &Matured) -> std::result::Result<Action, &'static str> {
        let mut standing = self.standing_to_change(Some(by), matured)?;
        if !self.roll(matured).full(&by.fingerprint()) {
            return Err("a device asks to be an admin only after 48 hours in the family, or once an admin approves it");
        }
        if standing.asks == Some(key) {
            return Err("this device already asked to be an admin");
        }
        standing.asks = Some(key);
        Ok(Action::Standing(Box::new(standing)))
    }

    pub fn asks(&self, matured: &Matured) -> Vec<Named> {
        let (roll, view) = (self.roll(matured), self.view(matured));
        let suspended = self.suspended(matured);
        let settled = |k: &Key| {
            view.admins.iter().chain(&view.standby).any(|(a, _)| a == k) || view.substitute.as_ref().is_some_and(|s| s.who.admin == *k)
        };
        self.standings()
            .filter_map(|(by, s)| Some((by?, s.asks?)))
            .filter(|(d, key)| roll.full(d) && !settled(key) && !suspended.iter().any(|s| s.suspension.device == *d))
            .filter_map(|(device, admin)| Some(Named { admin, name: roll.name(&device)?.into(), device }))
            .collect()
    }

    pub fn ids(&self) -> BTreeSet<EntryId> {
        self.entries.keys().copied().collect()
    }

    pub fn renews(&self, new_ones: &BTreeSet<EntryId>, matured: &Matured) -> bool {
        let view = self.view(matured);
        let stands = self.standing_authors(&view, matured);
        self.count(&view).any(|(id, e)| new_ones.contains(id) && stands(&e.author))
    }

    pub fn vouches_for(&self, fingerprint: &Fingerprint, matured: &Matured) -> bool {
        if !matches!(self.membership(fingerprint, matured), Membership::Member { .. }) {
            return false;
        }
        if self.roll(matured).brought.contains_key(fingerprint) {
            return true;
        }
        let view = self.view(matured);
        let stands = self.standing_authors(&view, matured);
        self.count(&view).any(|(_, e)| {
            matches!(&e.action, Action::Enroll { fingerprint: f, .. } if f == fingerprint) && stands(&e.author)
        })
    }

    fn standing_authors<'a>(&'a self, view: &'a View, matured: &Matured) -> impl Fn(&Key) -> bool + 'a {
        let revoked = self.revoked(matured);
        move |k: &Key| {
            *k == self.root
                || (view.admins.iter().any(|(a, _)| a == k) && self.device_of(k).is_none_or(|d| !revoked.contains(&d)))
        }
    }

    pub fn latest(&self, matured: &Matured) -> u64 {
        let view = self.view(matured);
        self.count(&view).map(|(_, e)| e.when).max().unwrap_or(0)
    }

    #[expect(clippy::suspicious_operation_groupings, reason = "the admin named in the act and the root as its author: two different fields on purpose")]
    pub fn device_of(&self, admin: &Key) -> Option<Fingerprint> {
        self.in_order()
            .into_iter()
            .rev()
            .find_map(|(_, e)| match &e.action {
                Action::Appoint {
                    admin: a,
                    device: Some(i),
                    ..
                } if a == admin && e.author == self.root => Some(*i),
                _ => None,
            })
            .or_else(|| {
                self.in_order().into_iter().find_map(|(_, e)| match &e.action {
                    Action::Promote { admin: a, device, .. } | Action::Substitute { who: Some(Named { admin: a, device, .. }), .. } if a == admin => {
                        Some(*device)
                    }
                    _ => None,
                })
            })
    }

    pub fn last_presence(&self, admin: &Key) -> Option<u64> {
        self.entries
            .values()
            .filter(|(_, e)| e.author == *admin && matches!(e.action, Action::Presence))
            .map(|(_, e)| e.when)
            .max()
    }

    pub fn entries_of(&self, author: &Key) -> Vec<EntryId> {
        self.entries.iter().filter(|(_, (_, e))| e.author == *author).map(|(id, _)| *id).collect()
    }

    fn why_not_name(&self, view: &View, admin: &Key, device: &Fingerprint, matured: &Matured) -> Option<&'static str> {
        if view.admins.iter().any(|(a, _)| a == admin) {
            Some("already an admin")
        } else if self.removed_for_good(admin) {
            Some("that key was removed for good; use another")
        } else if !matches!(self.membership(device, matured), Membership::Member { .. }) {
            Some("that device is not a member of this family")
        } else {
            None
        }
    }

    pub fn why_not(&self, author: &Key, action: &Action, matured: &Matured) -> Option<&'static str> {
        let view = self.view(matured);
        let active = |k: &Key| view.admins.iter().any(|(a, _)| a == k);
        let root = *author == self.root;
        if !root && !active(author) && !matches!(action, Action::CancelRemoval { .. } | Action::TakeOver { .. } | Action::Standing(_)) {
            return Some("the signer is not an admin of this family");
        }
        if !root && !matches!(action, Action::Standing(_)) && self.device_of(author).is_some_and(|d| self.membership(&d, matured) == Membership::Suspended) {
            return Some(THIS_ONE_IS_SUSPENDED);
        }
        let last = view.admins.len() == 1;
        match action {
            Action::Appoint { admin, .. } => {
                if active(admin) {
                    Some("already an admin")
                } else if self.removed_for_good(admin) {
                    Some("that key was removed for good; use another")
                } else if view.admins.len() >= MAX_ADMINS {
                    Some("there are already three admins")
                } else {
                    None
                }
            }
            Action::Remove { admin, .. } if root && view.standby.iter().any(|(a, _)| a == admin) => None,
            Action::Remove { admin, .. } | Action::RequestRemoval { admin, .. } => {
                if !active(admin) {
                    Some("not an admin")
                } else if last && !(root && view.the_root_may_remove_the_last) {
                    Some("this is the last admin: appoint another first")
                } else if matches!(action, Action::RequestRemoval { .. })
                    && self.requests(matured).iter().any(|p| p.asked == Asked::Removal && p.admin == *admin && !p.cancelled && !matured.contains(&p.id))
                {
                    Some("there is already a request to remove that admin")
                } else {
                    None
                }
            }
            Action::CancelRemoval { request } => match self.requests(matured).into_iter().find(|p| p.id == *request) {
                None => Some("there is no such request"),
                Some(p) if p.cancelled => Some("that request was already cancelled"),
                Some(p) if p.asked != Asked::Removal && !root && !active(author) => Some("only an admin or the root cancels that"),
                Some(p) if p.asked == Asked::Removal && !root && p.admin != *author => Some("only the admin named or the root cancels a request"),
                Some(_) => None,
            },
            Action::Enroll { .. } | Action::Revoke { .. } | Action::Validity { .. } | Action::Relay { .. } | Action::Presence | Action::MembersSuspend { .. } if root => {
                Some("the root only appoints and removes admins")
            }
            Action::Enroll { fingerprint, .. } | Action::Revoke { fingerprint, .. }
                if self.revoked(matured).contains(fingerprint) =>
            {
                Some("that device was revoked, and that is for good")
            }
            Action::Validity { days: Some(d) } if !VALIDITIES.contains(d) => Some("the validity is 30, 90 or 365 days, or never"),
            Action::Validity { days } if *days == self.validity_days(matured) => Some("the validity is already that"),
            Action::Promote { .. } | Action::Substitute { .. } | Action::TakeOver { .. } if root => Some("the root only appoints and removes admins"),
            Action::Promote { admin, device, .. } => self.why_not_name(&view, admin, device, matured).or_else(|| {
                let open = |p: &Request| p.asked == Asked::Promotion && p.admin == *admin && !p.cancelled && !matured.contains(&p.id);
                if view.admins.len() >= MAX_ADMINS {
                    Some("there are already three admins")
                } else {
                    self.requests(matured).iter().any(open).then_some("that device is already on its way to being an admin")
                }
            }),
            Action::Substitute { who: Some(_), days } if !DAYS_TO_WAIT.contains(days) => Some("a substitute waits from 2 to 30 days"),
            Action::Substitute { who: Some(who), days } => self.why_not_name(&view, &who.admin, &who.device, matured).or_else(|| {
                let same = |p: &Request| p.asked == (Asked::Naming { days: *days }) && p.admin == who.admin && !p.cancelled && !matured.contains(&p.id);
                let already = view.substitute.as_ref().is_some_and(|s| s.who.admin == who.admin && s.days == *days);
                (already || self.requests(matured).iter().any(same)).then_some("that device is already the substitute, or on its way to being it")
            }),
            Action::Substitute { who: None, .. } if view.substitute.is_none() => Some("the family has no substitute"),
            Action::TakeOver { naming } => match &view.substitute {
                _ if active(author) => Some("already an admin"),
                Some(s) if s.naming == *naming && s.who.admin == *author => {
                    let open = |p: &Request| p.asked == Asked::TakingOver && p.author == *author && !p.cancelled && !matured.contains(&p.id);
                    self.requests(matured).iter().any(open).then_some("this device already asked to take over")
                }
                _ => Some("this device is not the family's substitute"),
            },
            Action::HandOver { naming } => match self.named_in(naming) {
                Some(who) if active(&who.admin) => Some("already an admin"),
                Some(_) if root && !view.cancelled.contains(naming) => None,
                Some(_) if view.substitute.as_ref().is_some_and(|s| s.naming == *naming) => None,
                _ => Some("the family has no substitute"),
            },
            Action::MembersSuspend { on } if *on == self.members_suspend(matured) => Some("members suspending is already that way"),
            Action::Relay { relay: Some(place) } if place.socket().is_none() => Some("a relay's address is like 192.168.1.5:53912"),
            Action::Relay { relay: Some(RelayPlace { domain: Some(d), .. }) } if !is_domain(d) => Some("a relay's domain is like relay.example.org:53912"),
            Action::Relay { relay } if *relay == self.relay(matured) => Some(match relay {
                Some(_) => "the family already uses that relay",
                None => "the family has no relay",
            }),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    static NOTHING: Matured = BTreeSet::new();

    fn at(address: &str) -> Action {
        Action::Relay { relay: Some(RelayPlace { fingerprint: [7; 32], address: address.into(), domain: None }) }
    }

    #[test]
    fn the_newest_relay_of_an_admin_in_office_is_the_familys() {
        let f = family();
        let mut l = f.list;
        let address = |l: &List| l.relay(&NOTHING).map(|place| place.address);
        assert_eq!(address(&l), None);
        l.sign(&f.ana, at("192.168.1.5:53912"), 10).unwrap();
        l.sign(&f.rui, at("192.168.1.6:53912"), 11).unwrap();
        assert_eq!(address(&l).as_deref(), Some("192.168.1.6:53912"));
        let mut without_rui = l.clone();
        without_rui.sign(&f.root, Action::Remove { admin: f.rui.public(), name: "Rui".into(), keep: vec![] }, 12).unwrap();
        assert_eq!(address(&without_rui).as_deref(), Some("192.168.1.5:53912"), "what the removed admin chose no longer counts");
        l.sign(&f.ana, Action::Relay { relay: None }, 13).unwrap();
        assert_eq!(address(&l), None);
    }

    #[test]
    fn a_relay_nobody_can_reach_by_its_address_or_that_changes_nothing_is_refused() {
        let f = family();
        let mut l = f.list;
        assert!(l.why_not(&f.root.public(), &at("192.168.1.5:53912"), &NOTHING).is_some(), "the root chooses no relay");
        assert!(l.why_not(&f.ana.public(), &at("at home"), &NOTHING).is_some());
        assert!(l.why_not(&f.ana.public(), &Action::Relay { relay: None }, &NOTHING).is_some());
        l.sign(&f.ana, at("192.168.1.5:53912"), 10).unwrap();
        assert!(l.why_not(&f.ana.public(), &at("192.168.1.5:53912"), &NOTHING).is_some());
        assert!(l.why_not(&f.ana.public(), &at("[fd00::5]:53912"), &NOTHING).is_none());
    }

    #[test]
    fn a_relays_domain_is_a_name_and_a_port_and_changing_it_is_a_choice() {
        for good in ["relay.example.org:53912", "home-1:1", "1.example:65535"] {
            assert!(is_domain(good), "{good}");
        }
        for bad in ["relay.example.org", "relay.example.org:0", "relay.example.org:70000", "192.0.2.7:53912", "a..b:1", ":1", "a/b:1", "a b:1", "u@a:1", "é.org:1"] {
            assert!(!is_domain(bad), "{bad}");
        }
        assert!(!is_domain(&format!("{}:1", "a".repeat(300))));
        let mut place = RelayPlace { fingerprint: [1; 32], address: "192.0.2.1:1".into(), domain: None };
        assert_eq!(place.shown(), "192.0.2.1:1");
        place.domain = Some("relay.example.org:1".into());
        assert_eq!(place.shown(), "relay.example.org:1");
        let f = family();
        let mut l = f.list;
        let named = |domain: &str| Action::Relay {
            relay: Some(RelayPlace { fingerprint: [7; 32], address: "192.0.2.7:53912".into(), domain: Some(domain.into()) }),
        };
        l.sign(&f.ana, at("192.0.2.7:53912"), 10).unwrap();
        assert!(l.why_not(&f.ana.public(), &named("a/b:1"), &NOTHING).is_some());
        assert!(l.why_not(&f.ana.public(), &named("relay.example.org:53912"), &NOTHING).is_none());
        l.sign(&f.ana, named("relay.example.org:53912"), 11).unwrap();
        assert_eq!(l.relay(&NOTHING).unwrap().domain.as_deref(), Some("relay.example.org:53912"));
    }

    struct Family {
        root: FamilyKey,
        ana: FamilyKey,
        rui: FamilyKey,
        list: List,
    }

    fn family() -> Family {
        let root = FamilyKey::generate();
        let (ana, rui) = (FamilyKey::generate(), FamilyKey::generate());
        let mut list = List::new(root.public_key());
        list
            .sign(
                &root,
                Action::Appoint {
                    admin: ana.public(),
                    name: "A".into(),
                    device: None,
                },
                1,
            )
            .unwrap();
        list
            .sign(
                &root,
                Action::Appoint {
                    admin: rui.public(),
                    name: "R".into(),
                    device: None,
                },
                2,
            )
            .unwrap();
        Family {
            root,
            ana,
            rui,
            list,
        }
    }

    fn enroll(i: u8) -> Action {
        Action::Enroll { fingerprint: [i; 32], name: format!("device {i}") }
    }

    fn revoke(i: u8) -> Action {
        Action::Revoke { fingerprint: [i; 32], name: format!("device {i}") }
    }

    fn merged(a: &List, b: &List) -> List {
        let mut j = a.clone();
        j.merge(b).unwrap();
        j
    }

    #[test]
    fn merging_agrees_with_importing_the_union_and_does_not_verify_again() {
        let f = family();
        let (mut a, mut b) = (f.list.clone(), f.list.clone());
        a.sign(&f.ana, enroll(1), 10).unwrap();
        b.sign(&f.rui, enroll(2), 10).unwrap();
        let mut union = a.export();
        union.entries.extend(b.export().entries);
        union.keys.extend(b.export().keys);
        assert_eq!(merged(&a, &b), List::import(union, Rigor::All).unwrap());

        let new_one = b.entries.keys().find(|id| !a.entries.contains_key(*id)).copied().unwrap();
        b.entries.get_mut(&new_one).unwrap().0.signature = HybridSignature::from_bytes(&[0; crate::hybrid::SIGNATURE_LEN]).unwrap();
        let mut j = a.clone();
        assert_eq!(j.merge(&b).unwrap(), 1);
        assert!(j.entries.contains_key(&new_one));
    }

    #[test]
    fn merge_does_not_depend_on_order_or_repetition() {
        let f = family();
        let (mut a, mut b) = (f.list.clone(), f.list.clone());
        a.sign(&f.ana, enroll(1), 10).unwrap();
        a.sign(&f.ana, Action::Validity { days: Some(30) }, 11).unwrap();
        b.sign(&f.rui, enroll(2), 10).unwrap();
        b.sign(&f.rui, Action::Validity { days: Some(365) }, 12).unwrap();

        let (ab, ba) = (merged(&a, &b), merged(&b, &a));
        assert_eq!(ab, ba);
        assert_eq!(merged(&ab, &ab), ab);
        assert_eq!(merged(&ab, &a), ab);
        assert_eq!(ab.members(&NOTHING).len(), 2);
        assert_eq!(ab.validity_days(&NOTHING), ba.validity_days(&NOTHING));
        assert!(matches!(ab.validity_days(&NOTHING), Some(30 | 365)));
    }

    struct Seeded(u64);

    impl Seeded {
        fn below(&mut self, n: u64) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0 % n
        }
    }

    fn replica(f: &Family, dice: &mut Seeded) -> List {
        let mut list = f.list.clone();
        for when in 10..10 + dice.below(8) {
            let device = 1 + u8::try_from(dice.below(5)).unwrap();
            let (key, action) = match dice.below(6) {
                0 | 1 => (if dice.below(2) == 0 { &f.ana } else { &f.rui }, enroll(device)),
                2 => (if dice.below(2) == 0 { &f.ana } else { &f.rui }, revoke(device)),
                3 => (&f.rui, Action::Validity { days: [Some(30), Some(90), None][usize::try_from(dice.below(3)).unwrap()] }),
                4 => (&f.root, Action::Remove { admin: f.ana.public(), name: "A".into(), keep: vec![] }),
                _ => (&f.ana, Action::RequestRemoval { admin: f.rui.public(), name: "R".into(), keep: vec![] }),
            };
            let _ = list.sign(key, action, when);
        }
        list
    }

    type Seen = (BTreeMap<Fingerprint, String>, BTreeSet<Fingerprint>, BTreeMap<Key, String>, Option<u32>);

    fn seen(l: &List, m: &Matured) -> Seen {
        (l.members(m), l.revoked(m), l.admins(m), l.validity_days(m))
    }

    #[test]
    fn merge_is_a_union_whatever_the_replicas_did() {
        let f = family();
        for seed in 1..=300u64 {
            let mut dice = Seeded(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
            let (a, b, c) = (replica(&f, &mut dice), replica(&f, &mut dice), replica(&f, &mut dice));
            let ab = merged(&a, &b);
            let added = a.clone().merge(&b).unwrap();
            assert_eq!(added, b.ids().difference(&a.ids()).count(), "seed {seed}: merge miscounts what it added");
            assert_eq!(ab, merged(&b, &a), "seed {seed}: the order of the merge decides");
            assert_eq!(merged(&ab, &c), merged(&a, &merged(&b, &c)), "seed {seed}: the grouping decides");
            assert_eq!(merged(&ab, &ab), ab, "seed {seed}: merging again changes the list");
            let all: Matured = merged(&ab, &c).ids();
            for m in [&NOTHING, &all] {
                assert_eq!(seen(&ab, m), seen(&merged(&b, &a), m), "seed {seed}");
                for side in [&a, &b] {
                    assert!(side.revoked(m).is_subset(&ab.revoked(m)), "seed {seed}: a merge undid a revocation");
                }
                for fingerprint in ab.revoked(m) {
                    assert_eq!(ab.membership(&fingerprint, m), Membership::Revoked, "seed {seed}");
                }
            }
        }
    }

    #[test]
    fn revocation_beats_enrollment() {
        let f = family();
        let (mut a, mut b) = (f.list.clone(), f.list.clone());
        a.sign(&f.ana, revoke(1), 10).unwrap();
        b.sign(&f.rui, enroll(1), 20).unwrap();
        b.sign(&f.rui, enroll(1), 21).unwrap();
        let j = merged(&b, &a);
        assert_eq!(j.membership(&[1; 32], &NOTHING), Membership::Revoked);
        assert!(j.members(&NOTHING).is_empty());
        assert_eq!(j.membership(&[9; 32], &NOTHING), Membership::Outsider);
    }

    #[test]
    fn only_who_may_signs() {
        let f = family();
        let mut l = f.list.clone();
        assert!(l.sign(&FamilyKey::generate(), enroll(1), 1).is_err());
        assert!(l.sign(&f.root, enroll(1), 1).is_err());
        assert!(
            l.sign(
                &f.ana,
                Action::Appoint {
                    admin: [7; 32],
                    name: "x".into(),
                    device: None
                },
                1
            )
            .is_err()
        );
        assert!(
            l.sign(&f.ana, Action::Validity { days: Some(1000) }, 1)
                .is_err()
        );
        assert_eq!(l, f.list, "a rejection changed the list");
        l.sign(&f.ana, Action::Validity { days: None }, 1).unwrap();
        assert_eq!(l.validity_days(&NOTHING), None);
        assert_eq!(f.list.validity_days(&NOTHING), Some(DEFAULT_VALIDITY));
    }

    #[test]
    fn a_list_with_a_broken_entry_is_rejected_whole() {
        let f = family();
        let mut good = f.list.clone();
        good.sign(&f.ana, enroll(1), 1).unwrap();
        good.sign(&f.ana, enroll(2), 2).unwrap();

        let mut t = good.export();
        let target = t.entries.iter_mut().find(|a| a.body.contains(&crate::b64::encode(&[1u8; 32]))).unwrap();
        target.body = target.body.replace(&crate::b64::encode(&[1u8; 32]), &crate::b64::encode(&[6u8; 32]));
        assert!(List::import(t.clone(), Rigor::All).is_err());

        let read_back = List::import(t, Rigor::WhatCounts).unwrap();
        assert_eq!(read_back.members(&NOTHING).keys().collect::<Vec<_>>(), [&[2u8; 32]]);
        assert_eq!(read_back.admins(&NOTHING).len(), 2);
    }

    #[test]
    fn an_entry_does_not_work_in_another_family() {
        let f = family();
        let mut a = f.list.clone();
        a.sign(&f.ana, revoke(1), 1).unwrap();
        let other_root = FamilyKey::generate();
        let mut other = List::new(other_root.public_key());
        other
            .sign(
                &other_root,
                Action::Appoint {
                    admin: f.ana.public(),
                    name: "A".into(),
                    device: None,
                },
                1,
            )
            .unwrap();
        let mut t = other.export();
        t.entries.extend(a.export().entries);
        assert!(List::import(t, Rigor::All).is_err());
        assert!(other.clone().merge(&a).is_err());
    }

    fn push_hand_made(t: &mut Transport, key: &FamilyKey, root: Key, order: u64, action: Action) {
        if key.public() != *t.root.hash() && !t.keys.contains(key.public_key()) {
            t.keys.push(key.public_key().clone());
        }
        t.entries.push(hand_made_entry(key, root, order, action));
    }

    fn hand_made_entry(key: &FamilyKey, root: Key, order: u64, action: Action) -> Entry {
        let body = serde_json::to_string(&Body { family: root, order, when: 0, action }).unwrap();
        let signature = key.sign_message(Domain::FamilyEntry, body.as_bytes());
        Entry { body, author: key.public(), signature }
    }

    #[test]
    fn a_removal_with_the_old_scope_reads_and_revocations_count() {
        let f = family();
        let mut l = f.list.clone();
        l.sign(&f.rui, enroll(7), 1).unwrap();
        l.sign(&f.ana, revoke(7), 2).unwrap();
        let action = Action::Remove {
            admin: f.ana.public(),
            name: "A".into(),
            keep: vec![],
        };
        let mut body: serde_json::Value = serde_json::to_value(Body {
            family: f.root.public(),
            order: 3,
            when: 0,
            action,
        })
        .unwrap();
        body["action"]["scope"] = serde_json::json!([]);
        let body = body.to_string();
        let signature = f.root.sign_message(Domain::FamilyEntry, body.as_bytes());
        let mut t = l.export();
        t.entries.push(Entry { body, author: f.root.public(), signature });
        let l = List::import(t, Rigor::All).unwrap();
        assert_eq!(admins(&l, &NOTHING), [f.rui.public()], "the removal took effect");
        assert_eq!(l.membership(&[7; 32], &NOTHING), Membership::Revoked);
    }

    #[test]
    fn a_revoked_devices_key_does_not_renew() {
        let f = family();
        let mut l = f.list.clone();
        let carlos = FamilyKey::generate();
        l.sign(
            &f.root,
            Action::Appoint {
                admin: carlos.public(),
                name: "C".into(),
                device: Some([9; 32]),
            },
            1,
        )
        .unwrap();
        assert_eq!(l.device_of(&carlos.public()), Some([9; 32]));
        assert_eq!(l.device_of(&f.ana.public()), None);
        let presence =
            |l: &mut List, k: &FamilyKey, o| l.sign(k, Action::Presence, o).unwrap().id();
        let id = presence(&mut l, &carlos, 2);
        assert!(l.renews(&[id].into(), &NOTHING));
        l.sign(&f.ana, enroll(9), 3).unwrap();
        l.sign(&f.ana, revoke(9), 4).unwrap();
        let id = presence(&mut l, &carlos, 5);
        assert!(
            !l.renews(&[id].into(), &NOTHING),
            "their device was revoked"
        );
        let id = presence(&mut l, &f.ana, 6);
        assert!(
            l.renews(&[id].into(), &NOTHING),
            "without a known device, it renews"
        );
        let old = r#"{"kind":"appoint","admin":"AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE","name":"X"}"#;
        assert!(matches!(
            serde_json::from_str::<Action>(old).unwrap(),
            Action::Appoint { device: None, .. }
        ));
        let without = Action::Appoint {
            admin: [1; 32],
            name: "X".into(),
            device: None,
        };
        assert!(!serde_json::to_string(&without).unwrap().contains("device"));
    }

    #[test]
    fn the_name_is_cut_but_never_decides_who_may() {
        let f = family();
        let mut l = f.list.clone();
        let long = "é".repeat(MAX_NAME + 30);
        let entry = l.sign(&f.ana, Action::Enroll { fingerprint: [1; 32], name: long.clone() }, 1).unwrap();
        assert_eq!(l.members(&NOTHING)[&[1; 32]].chars().count(), MAX_NAME);
        let body: serde_json::Value = serde_json::from_str(&entry.body).unwrap();
        assert_eq!(body["action"]["name"].as_str().unwrap().chars().count(), MAX_NAME);
        l.sign(&f.ana, Action::Revoke { fingerprint: [1; 32], name: long.clone() }, 2).unwrap();
        assert_eq!(l.membership(&[1; 32], &NOTHING), Membership::Revoked);

        let mut t = f.list.export();
        push_hand_made(&mut t, &f.ana, f.root.public(), 5, enroll(2));
        push_hand_made(&mut t, &f.ana, f.root.public(), 6, Action::Revoke { fingerprint: [2; 32], name: long.clone() });
        assert_eq!(List::import(t, Rigor::All).unwrap().membership(&[2; 32], &NOTHING), Membership::Revoked);

        let beto = FamilyKey::generate();
        let mut t = f.list.export();
        push_hand_made(
            &mut t,
            &f.root,
            f.root.public(),
            7,
            Action::Appoint {
                admin: beto.public(),
                name: long,
                device: None,
            },
        );
        push_hand_made(&mut t, &beto, f.root.public(), 8, enroll(3));
        let read_back = List::import(t, Rigor::WhatCounts).unwrap();
        assert!(matches!(read_back.membership(&[3; 32], &NOTHING), Membership::Member { .. }));
        assert_eq!(List::import(read_back.export(), Rigor::All).unwrap(), read_back);
    }

    #[test]
    fn only_new_entries_from_admins_renew() {
        let mut f = family();
        let before = f.list.ids();
        f.list.sign(&f.ana, Action::Presence, 7).unwrap();
        let new_ones: BTreeSet<_> = f.list.ids().difference(&before).copied().collect();
        assert!(f.list.renews(&new_ones, &NOTHING));
        assert_eq!(f.list.last_presence(&f.ana.public()), Some(7));
        assert!(f.list.why_not(&f.root.public(), &Action::Presence, &NOTHING).is_some(), "the root does not need it");
        assert!(!f.list.renews(&BTreeSet::new(), &NOTHING));
        let keep = f.list.entries_of(&f.ana.public());
        f.list
            .sign(
                &f.root,
                Action::Remove {
                    admin: f.ana.public(),
                    name: "A".into(),
                    keep,
                },
                8,
            )
            .unwrap();
        let mut t = f.list.export();
        let late = hand_made_entry(&f.ana, f.root.public(), 1, Action::Presence);
        let id = late.id();
        t.entries.push(late);
        t.keys.push(f.ana.public_key().clone());
        let l = List::import(t, Rigor::All).unwrap();
        assert!(!l.renews(&[id].into(), &NOTHING), "a removed admin's presence renewed");
        assert_eq!(admins(&l, &NOTHING), [f.rui.public()]);
    }

    #[test]
    fn the_order_at_the_end_does_not_wrap_or_freeze_the_list() {
        let f = family();
        let mut t = f.list.export();
        push_hand_made(&mut t, &f.ana, f.root.public(), u64::MAX, enroll(1));
        let mut l = List::import(t, Rigor::All).unwrap();
        let entry = l.sign(&f.rui, enroll(2), 1).unwrap();
        assert_eq!(read_body(&f.root.public(), &entry).unwrap().order, u64::MAX);
        l.sign(
            &f.root,
            Action::Remove {
                admin: f.ana.public(),
                name: "A".into(),
                keep: vec![],
            },
            2,
        )
        .unwrap();
        assert!(matches!(
            l.membership(&[2; 32], &NOTHING),
            Membership::Member { .. }
        ));
        assert_eq!(admins(&l, &NOTHING), [f.rui.public()]);
    }

    fn with_standby() -> (Family, FamilyKey) {
        let mut f = family();
        let carlos = FamilyKey::generate();
        let d = FamilyKey::generate();
        f.list
            .sign(
                &f.root,
                Action::Appoint {
                    admin: carlos.public(),
                    name: "C".into(),
                    device: None,
                },
                3,
            )
            .unwrap();
        f.list
            .sign(
                &f.root,
                Action::Appoint {
                    admin: d.public(),
                    name: "D".into(),
                    device: None,
                },
                4,
            )
            .unwrap();
        (f, d)
    }

    fn request_against(k: Key) -> Action {
        Action::RequestRemoval {
            admin: k,
            name: "x".into(),
            keep: vec![],
        }
    }

    #[test]
    fn the_standby_is_visible_and_the_root_removes_it_before_it_enters() {
        let (mut f, d) = with_standby();
        assert_eq!(
            f.list
                .standby(&NOTHING)
                .iter()
                .map(|(k, _)| *k)
                .collect::<Vec<_>>(),
            [d.public()]
        );
        let remove = |k: Key| Action::Remove {
            admin: k,
            name: "x".into(),
            keep: vec![],
        };
        assert!(
            f.list
                .why_not(&f.root.public(), &remove(d.public()), &NOTHING)
                .is_none()
        );
        assert!(
            f.list
                .why_not(&f.ana.public(), &request_against(d.public()), &NOTHING)
                .is_some(),
            "only the root"
        );
        f.list.sign(&f.root, remove(d.public()), 5).unwrap();
        assert!(f.list.standby(&NOTHING).is_empty());
        f.list.sign(&f.root, remove(f.ana.public()), 6).unwrap();
        assert_eq!(admins(&f.list, &NOTHING).len(), 2);
    }

    #[test]
    fn the_fourth_appointee_removes_nobody() {
        let (mut f, d) = with_standby();
        let before = admins(&f.list, &NOTHING);
        assert_eq!(before.len(), 3);
        assert!(!before.contains(&d.public()));
        let request = f.list.sign(&d, request_against(f.ana.public()), 5).unwrap().id();
        let has_matured: Matured = [request].into();
        assert_eq!(admins(&f.list, &has_matured), before, "the fourth removed someone and came in");
    }

    #[test]
    fn a_request_against_the_fourth_does_not_take_it_out_of_standby() {
        let (mut f, d) = with_standby();
        let against_d = f.list.sign(&f.ana, request_against(d.public()), 5).unwrap().id();
        f.list
            .sign(
                &f.root,
                Action::Remove {
                    admin: f.ana.public(),
                    name: "A".into(),
                    keep: vec![],
                },
                6,
            )
            .unwrap();
        assert!(admins(&f.list, &[against_d].into()).contains(&d.public()));
    }

    #[test]
    fn who_returns_by_cancellation_moves_the_substitute_to_standby() {
        let mut f = family();
        let (carlos, d) = (FamilyKey::generate(), FamilyKey::generate());
        let against_a = f
            .list
            .sign(&f.rui, request_against(f.ana.public()), 3)
            .unwrap()
            .id();
        f.list
            .sign(
                &f.root,
                Action::Appoint {
                    admin: carlos.public(),
                    name: "C".into(),
                    device: None,
                },
                4,
            )
            .unwrap();
        f.list
            .sign(
                &f.root,
                Action::Appoint {
                    admin: d.public(),
                    name: "D".into(),
                    device: None,
                },
                5,
            )
            .unwrap();
        let from_d = f
            .list
            .sign(&d, request_against(f.rui.public()), 6)
            .unwrap()
            .id();
        let matured: Matured = [against_a, from_d].into();
        let with_outsider = admins(&f.list, &matured);
        assert!(!with_outsider.contains(&f.ana.public()));
        f.list.sign(&f.ana, Action::CancelRemoval { request: against_a }, 7).unwrap();
        let after = admins(&f.list, &matured);
        assert_eq!(after.len(), 3);
        for who in [f.ana.public(), f.rui.public(), carlos.public()] {
            assert!(after.contains(&who));
        }
    }

    #[test]
    fn an_empty_keep_does_not_undo_a_revocation() {
        let mut f = family();
        f.list.sign(&f.ana, enroll(7), 3).unwrap();
        f.list.sign(&f.ana, revoke(7), 4).unwrap();
        f.list.sign(&f.rui, enroll(7), 5).unwrap();
        let request = f
            .list
            .sign(
                &f.rui,
                Action::RequestRemoval {
                    admin: f.ana.public(),
                    name: "A".into(),
                    keep: vec![],
                },
                6,
            )
            .unwrap()
            .id();
        let has_matured: Matured = [request].into();
        assert_eq!(admins(&f.list, &has_matured), [f.rui.public()]);
        assert_eq!(f.list.membership(&[7; 32], &has_matured), Membership::Revoked);
        f.list
            .sign(
                &f.root,
                Action::Remove {
                    admin: f.ana.public(),
                    name: "A".into(),
                    keep: vec![],
                },
                7,
            )
            .unwrap();
        assert_eq!(f.list.membership(&[7; 32], &NOTHING), Membership::Revoked);
        let mut t = f.list.export();
        push_hand_made(&mut t, &f.ana, f.root.public(), 2, enroll(8));
        assert_eq!(List::import(t, Rigor::All).unwrap().membership(&[8; 32], &NOTHING), Membership::Outsider);
    }

    #[test]
    fn only_strict_verification_counts() {
        let f = family();
        let mut neutral = [0u8; 32];
        neutral[0] = 1;
        let mut l = f.list.clone();
        l.sign(
            &f.root,
            Action::Appoint {
                admin: neutral,
                name: "neutro".into(),
                device: None,
            },
            1,
        )
        .unwrap();
        let body = serde_json::to_string(&Body {
            family: f.root.public(),
            order: 9,
            when: 0,
            action: enroll(1),
        })
        .unwrap();
        let signature = HybridSignature::from_bytes(&[1; crate::hybrid::SIGNATURE_LEN]).unwrap();
        let mut t = l.export();
        t.entries.push(Entry { body, author: neutral, signature });
        assert!(List::import(t.clone(), Rigor::All).is_err());
        assert_eq!(List::import(t, Rigor::WhatCounts).unwrap().membership(&[1; 32], &NOTHING), Membership::Outsider);
    }

    fn matured(ids: &[EntryId]) -> Matured {
        ids.iter().copied().collect()
    }

    fn admins(l: &List, c: &Matured) -> Vec<Key> {
        l.admins(c).into_keys().collect()
    }

    #[test]
    fn the_root_removes_at_once_and_what_they_sign_after_does_not_count() {
        let f = family();
        let mut l = f.list.clone();
        l.sign(&f.rui, enroll(1), 1).unwrap();
        let keep = l.entries_of(&f.rui.public());
        l.sign(
            &f.root,
            Action::Remove {
                admin: f.rui.public(),
                name: "R".into(),
                keep,
            },
            2,
        )
        .unwrap();
        assert_eq!(admins(&l, &NOTHING), [f.ana.public()]);
        let mut t = l.export();
        push_hand_made(&mut t, &f.rui, f.root.public(), 1, enroll(2));
        let l = List::import(t, Rigor::All).unwrap();
        assert!(matches!(l.membership(&[1; 32], &NOTHING), Membership::Member { .. }));
        assert_eq!(l.membership(&[2; 32], &NOTHING), Membership::Outsider);
        let mut t = l.export();
        push_hand_made(&mut t, &f.rui, f.root.public(), 1, revoke(1));
        assert_eq!(
            List::import(t, Rigor::All)
                .unwrap()
                .membership(&[1; 32], &NOTHING),
            Membership::Revoked
        );
        let mut after = l.clone();
        after.sign(&f.ana, enroll(3), 4).unwrap();
        let mut t = after.export();
        push_hand_made(&mut t, &f.rui, f.root.public(), 9, revoke(3));
        assert_eq!(
            List::import(t, Rigor::All)
                .unwrap()
                .membership(&[3; 32], &NOTHING),
            Membership::Revoked
        );
        let mut round = l.clone();
        round
            .sign(
                &f.root,
                Action::Appoint {
                    admin: f.rui.public(),
                    name: "R".into(),
                    device: None,
                },
                3,
            )
            .unwrap();
        assert_eq!(admins(&round, &NOTHING), [f.ana.public()]);
        assert!(
            l.why_not(
                &f.root.public(),
                &Action::Appoint {
                    admin: f.rui.public(),
                    name: "R".into(),
                    device: None
                },
                &NOTHING
            )
            .is_some()
        );
    }

    #[test]
    fn the_request_only_counts_when_matured_and_the_targets_cancel_always_counts() {
        let f = family();
        let mut l = f.list.clone();
        let request = l
            .sign(
                &f.ana,
                Action::RequestRemoval {
                    admin: f.rui.public(),
                    name: "R".into(),
                    keep: vec![],
                },
                1,
            )
            .unwrap()
            .id();
        let done = matured(&[request]);
        assert_eq!(admins(&l, &NOTHING).len(), 2);
        assert_eq!(admins(&l, &done), [f.ana.public()]);
        l.sign(&f.rui, enroll(5), 2).unwrap();
        assert!(matches!(l.membership(&[5; 32], &NOTHING), Membership::Member { .. }));
        assert_eq!(l.membership(&[5; 32], &done), Membership::Outsider);
        let mut other = l.clone();
        let carlos = FamilyKey::generate();
        other
            .sign(
                &f.root,
                Action::Appoint {
                    admin: carlos.public(),
                    name: "C".into(),
                    device: None,
                },
                3,
            )
            .unwrap();
        other
            .sign(&carlos, Action::CancelRemoval { request }, 4)
            .unwrap();
        assert!(!admins(&other, &done).contains(&f.rui.public()));
        l.sign(&f.rui, Action::CancelRemoval { request }, 5).unwrap();
        assert_eq!(admins(&l, &done).len(), 2);
        assert!(matches!(l.membership(&[5; 32], &done), Membership::Member { .. }));
        assert!(l.requests(&NOTHING)[0].cancelled);
    }

    #[test]
    fn the_last_admin_never_leaves() {
        let f = family();
        let mut l = f.list.clone();
        let a = l
            .sign(
                &f.ana,
                Action::RequestRemoval {
                    admin: f.rui.public(),
                    name: "R".into(),
                    keep: vec![],
                },
                1,
            )
            .unwrap()
            .id();
        let b = l
            .sign(
                &f.rui,
                Action::RequestRemoval {
                    admin: f.ana.public(),
                    name: "A".into(),
                    keep: vec![],
                },
                1,
            )
            .unwrap()
            .id();
        assert_eq!(admins(&l, &matured(&[a, b])).len(), 1);
        assert_eq!(admins(&l, &matured(&[b])), [f.rui.public()]);
        assert_eq!(admins(&l, &matured(&[a])), [f.ana.public()]);

        let (l, _) = with_acts(&f, &[(&f.root, 5, remove(&f.rui)), (&f.root, 99, remove(&f.ana))]);
        assert_eq!(admins(&l, &NOTHING), [f.ana.public()]);
        assert!(l.why_not(&f.root.public(), &remove(&f.ana), &NOTHING).is_some());
    }

    #[test]
    fn at_most_three_and_signing_rejects_what_would_do_nothing() {
        let f = family();
        let mut l = f.list.clone();
        let carlos = FamilyKey::generate();
        l.sign(
            &f.root,
            Action::Appoint {
                admin: carlos.public(),
                name: "C".into(),
                device: None,
            },
            1,
        )
        .unwrap();
        let fourth = FamilyKey::generate();
        let appoint_fourth = Action::Appoint {
            admin: fourth.public(),
            name: "Q".into(),
            device: None,
        };
        assert!(
            l.why_not(&f.root.public(), &appoint_fourth, &NOTHING)
                .is_some()
        );
        let mut t = l.export();
        push_hand_made(&mut t, &f.root, f.root.public(), 50, appoint_fourth);
        push_hand_made(&mut t, &fourth, f.root.public(), 51, enroll(4));
        let l = List::import(t, Rigor::All).unwrap();
        assert_eq!(admins(&l, &NOTHING).len(), MAX_ADMINS);
        assert_eq!(l.membership(&[4; 32], &NOTHING), Membership::Outsider);

        let ana = f.ana.public();
        let ask = |k: Key| Action::RequestRemoval {
            admin: k,
            name: "x".into(),
            keep: vec![],
        };
        assert!(
            l.why_not(&ana, &ask(fourth.public()), &NOTHING)
                .is_some(),
            "someone who does not administer"
        );
        assert!(
            l.why_not(&fourth.public(), &enroll(9), &NOTHING)
                .is_some(),
            "author not in office"
        );
        assert!(
            l.why_not(&f.root.public(), &enroll(9), &NOTHING)
                .is_some(),
            "the root does not enroll"
        );
        assert!(
            l.why_not(&ana, &Action::CancelRemoval { request: [7; 32] }, &NOTHING)
                .is_some()
        );
        assert!(
            l.why_not(&ana, &ask(carlos.public()), &NOTHING)
                .is_none()
        );
        let mut l = l;
        let request = l.sign(&f.ana, ask(carlos.public()), 60).unwrap().id();
        assert!(l.why_not(&ana, &ask(carlos.public()), &NOTHING).is_some(), "repeated request");
        assert!(l.why_not(&ana, &Action::CancelRemoval { request }, &NOTHING).is_some(), "only the admin named");
        assert!(l.why_not(&carlos.public(), &Action::CancelRemoval { request }, &NOTHING).is_none());

        assert!(l.why_not(&ana, &Action::Validity { days: Some(7) }, &NOTHING).is_some());
        assert!(l.why_not(&ana, &Action::Validity { days: Some(DEFAULT_VALIDITY) }, &NOTHING).is_some());
        assert!(l.why_not(&ana, &Action::Validity { days: None }, &NOTHING).is_none());
        l.sign(&f.ana, enroll(5), 61).unwrap();
        let revoke = Action::Revoke { fingerprint: [5; 32], name: "x".into() };
        assert!(l.why_not(&ana, &revoke, &NOTHING).is_none());
        l.sign(&f.ana, revoke.clone(), 62).unwrap();
        assert!(l.why_not(&ana, &revoke, &NOTHING).is_some(), "revoking twice");
        assert!(l.why_not(&ana, &enroll(5), &NOTHING).is_some(), "enrolling a revoked device");
    }

    #[test]
    fn new_actions_merge_in_both_orders_and_travel() {
        let f = family();
        let (mut a, mut b) = (f.list.clone(), f.list.clone());
        a.sign(&f.ana, enroll(1), 1).unwrap();
        let keep = a.entries_of(&f.rui.public());
        b.sign(
            &f.ana,
            Action::RequestRemoval {
                admin: f.rui.public(),
                name: "R".into(),
                keep,
            },
            1,
        )
        .unwrap();
        let (mut ab, mut ba) = (a.clone(), b.clone());
        ab.merge(&b).unwrap();
        ba.merge(&a).unwrap();
        assert_eq!(ab, ba);
        let json = serde_json::to_string(&ab.export()).unwrap();
        assert_eq!(List::import(serde_json::from_str(&json).unwrap(), Rigor::All).unwrap(), ab);
    }

    #[test]
    fn a_repeated_entry_does_not_count_as_discarded() {
        let f = family();
        let mut t = f.list.export();
        t.entries.push(t.entries[0].clone());
        assert_eq!(List::import_counting(t.clone(), Rigor::WhatCounts).unwrap().1, 0);
        t.entries[1].signature = t.entries[1].signature.damaged();
        assert_eq!(List::import_counting(t, Rigor::WhatCounts).unwrap().1, 1);
    }

    #[test]
    fn travels_in_json_and_returns_identical() {
        let f = family();
        let mut l = f.list.clone();
        l.sign(&f.ana, enroll(1), 1).unwrap();
        let json = serde_json::to_string(&l.export()).unwrap();
        let t: Transport = serde_json::from_str(&json).unwrap();
        assert_eq!(List::import(t, Rigor::All).unwrap(), l);
    }

    #[test]
    fn an_action_from_a_newer_version_passes_along_without_changing_anything() {
        let f = family();
        let body = format!(
            r#"{{"family":"{}","order":9,"when":0,"action":{{"kind":"from_tomorrow","x":1}}}}"#,
            crate::b64::encode(&f.root.public())
        );
        let signature = f.ana.sign_message(Domain::FamilyEntry, body.as_bytes());
        let entry = Entry { body, author: f.ana.public(), signature };
        let mut t = f.list.export();
        t.keys.push(f.ana.public_key().clone());
        t.entries.push(entry.clone());
        let l = List::import(t, Rigor::All).unwrap();
        assert!(l.export().entries.contains(&entry));
        assert!(l.members(&NOTHING).is_empty());
    }

    #[test]
    fn only_the_newest_presence_of_each_admin_stays() {
        let mut f = family();
        for when in 1..=5 {
            f.list.sign(&f.ana, Action::Presence, when).unwrap();
            f.list.sign(&f.rui, Action::Presence, when * 10).unwrap();
        }
        assert_eq!(f.list.log().into_iter().filter(|e| matches!(e.action, Action::Presence)).count(), 2);
        assert_eq!(f.list.last_presence(&f.ana.public()), Some(5));
        assert_eq!(f.list.last_presence(&f.rui.public()), Some(50));
        let mut stale = List::import(f.list.export(), Rigor::All).unwrap();
        stale.entries.retain(|_, (_, e)| !matches!(e.action, Action::Presence));
        stale.sign(&f.ana, Action::Presence, 1).unwrap();
        assert_eq!(merged(&stale, &f.list), merged(&f.list, &stale));
        assert_eq!(merged(&stale, &f.list).last_presence(&f.ana.public()), Some(5));
    }

    #[test]
    fn an_act_whose_author_key_is_missing_is_refused_before_its_signature_is_checked() {
        let f = family();
        let mut t = f.list.export();
        let mut entry = hand_made_entry(&f.ana, f.root.public(), 9, enroll(1));
        entry.signature = entry.signature.damaged();
        t.entries.push(entry);
        let refused = List::import(t.clone(), Rigor::All).unwrap_err().to_string();
        assert!(refused.contains("whose key is not in the list"), "{refused}");
        assert_eq!(List::import_counting(t.clone(), Rigor::WhatCounts).unwrap().1, 1);
        t.keys.push(f.ana.public_key().clone());
        assert!(matches!(List::import(t, Rigor::All), Err(Error::BadSignature)));
    }

    #[test]
    fn an_appointment_not_signed_by_the_root_appoints_nobody() {
        let f = family();
        let intruder = FamilyKey::generate();
        let mut t = f.list.export();
        let appoint = Action::Appoint { admin: intruder.public(), name: "I".into(), device: None };
        t.entries.push(hand_made_entry(&f.ana, f.root.public(), 9, appoint));
        t.entries.push(hand_made_entry(&intruder, f.root.public(), 10, enroll(9)));
        t.keys.extend([f.ana.public_key().clone(), intruder.public_key().clone()]);
        assert!(List::import(t.clone(), Rigor::All).is_err(), "an admin appointed another admin");
        let (list, discarded) = List::import_counting(t, Rigor::WhatCounts).unwrap();
        assert_eq!(discarded, 2, "the appointment and what it allowed both count");
        assert!(!list.members(&NOTHING).contains_key(&[9; 32]), "a device enrolled by an admin the root never appointed");
    }

    #[test]
    fn a_request_never_removes_the_only_admin() {
        let root = FamilyKey::generate();
        let ana = FamilyKey::generate();
        let mut list = List::new(root.public_key());
        list.sign(&root, Action::Appoint { admin: ana.public(), name: "A".into(), device: None }, 1).unwrap();
        let mut t = list.export();
        let request = hand_made_entry(&ana, root.public(), 2, Action::RequestRemoval { admin: ana.public(), name: "A".into(), keep: vec![] });
        let id = request.id();
        t.entries.push(request);
        t.keys.push(ana.public_key().clone());
        let list = List::import(t, Rigor::All).unwrap();
        assert_eq!(admins(&list, &matured(&[id])), [ana.public()], "the family was left without an admin");
    }

    #[test]
    fn a_member_is_vouched_for_by_the_admin_who_enrolled_it() {
        let mut f = family();
        f.list.sign(&f.ana, enroll(7), 3).unwrap();
        assert!(f.list.vouches_for(&[7; 32], &NOTHING));
        assert!(!f.list.vouches_for(&[8; 32], &NOTHING), "an outsider was vouched for");
    }

    #[test]
    fn an_appointment_with_a_forged_signature_lets_nothing_its_admin_signed_through() {
        let f = family();
        let intruder = FamilyKey::generate();
        let mut t = f.list.export();
        let mut forged = hand_made_entry(&f.root, f.root.public(), 9, Action::Appoint { admin: intruder.public(), name: "I".into(), device: None });
        forged.signature = forged.signature.damaged();
        t.entries.push(forged);
        t.entries.push(hand_made_entry(&intruder, f.root.public(), 10, enroll(9)));
        t.keys.push(intruder.public_key().clone());
        let (list, discarded) = List::import_counting(t, Rigor::WhatCounts).unwrap();
        assert_eq!(discarded, 2, "the enrollment by an admin whose appointment was forged was kept");
        assert_eq!(list.membership(&[9; 32], &NOTHING), Membership::Outsider);
        assert!(List::import(list.export(), Rigor::All).is_ok(), "what was kept does not stand on its own");
    }

    #[test]
    fn what_a_device_says_is_refused_when_what_let_it_in_was_forged() {
        let Suspending { f, phone, .. } = suspending();
        let newcomer = Identity::generate("Newcomer");
        let says = |who: &Identity, brings: Vec<Newcomer>| {
            let action = Action::Standing(Box::new(Standing { encrypting: Some(who.public().encrypting), suspends: Vec::new(), lifts: Vec::new(), brings, asks: None }));
            hand_made_entry(&FamilyKey::of_device(who), f.root.public(), 1, action)
        };
        let refused = |base: Entry, by: &FamilyKey| {
            let mut t = f.list.export();
            t.keys.extend([by.public_key().clone(), FamilyKey::of_device(&newcomer).public_key().clone()]);
            t.entries.extend([base, says(&newcomer, Vec::new())]);
            List::import_counting(t, Rigor::WhatCounts).unwrap().1
        };
        let damaged = |mut e: Entry| {
            e.signature = e.signature.damaged();
            e
        };
        let intruder = FamilyKey::generate();
        let enrolled = |by: &FamilyKey| hand_made_entry(by, f.root.public(), 9, enroll_of(&newcomer));
        let brought = || says(&phone, vec![Newcomer { device: newcomer.public().fingerprint(), name: "N".into(), when: 9 }]);
        assert_eq!(refused(enrolled(&f.ana), &f.ana), 0);
        assert_eq!(refused(damaged(enrolled(&f.ana)), &f.ana), 2, "enrolled with a damaged signature");
        assert_eq!(refused(enrolled(&intruder), &intruder), 2, "enrolled by somebody who is no admin");
        assert_eq!(refused(brought(), &FamilyKey::of_device(&phone)), 0);
        assert_eq!(refused(damaged(brought()), &FamilyKey::of_device(&phone)), 2, "let in with a damaged signature");
    }

    #[test]
    fn a_key_nobody_used_is_dropped_and_keys_travel_once() {
        let mut f = family();
        f.list.sign(&f.ana, enroll(1), 1).unwrap();
        f.list.sign(&f.ana, enroll(2), 2).unwrap();
        let mut t = f.list.export();
        assert_eq!(t.keys, [f.ana.public_key().clone()]);
        t.keys.push(FamilyKey::generate().public_key().clone());
        assert_eq!(List::import(t, Rigor::All).unwrap().export().keys.len(), 1);
    }

    #[test]
    fn the_same_act_signed_twice_keeps_the_smaller_signature_whichever_side_merges() {
        let f = family();
        let (mut a, mut b) = (f.list.clone(), f.list.clone());
        let first = a.sign(&f.ana, enroll(1), 1).unwrap();
        let second = b.sign(&f.ana, enroll(1), 1).unwrap();
        assert_eq!(first.id(), second.id());
        assert_ne!(first.signature, second.signature);
        let kept = if first.signature.bytes() < second.signature.bytes() { &first } else { &second };
        for joined in [merged(&a, &b), merged(&b, &a)] {
            assert_eq!(&joined.entries[&first.id()].0, kept);
        }
        let mut t = a.export();
        t.entries.extend(b.export().entries);
        assert_eq!(&List::import(t, Rigor::All).unwrap().entries[&first.id()].0, kept);
    }

    #[test]
    fn more_acts_than_the_limit_are_refused_before_anything_is_read() {
        let mut f = family();
        f.list.sign(&f.ana, enroll(1), 1).unwrap();
        let mut t = f.list.export();
        let by_ana = t.entries.iter().find(|e| e.author == f.ana.public()).unwrap().clone();
        let by_the_root = t.entries.iter().find(|e| e.author == f.root.public()).unwrap().clone();
        t.entries = vec![by_ana; MAX_WITHOUT_THE_ROOT];
        t.entries.resize(MAX_ENTRIES + 1, by_the_root);
        let refused = List::import(t.clone(), Rigor::WhatCounts).unwrap_err().to_string();
        assert!(refused.contains("more than 3000"), "{refused}");
        t.entries.pop();
        let mut crowded = t.clone();
        crowded.entries[MAX_WITHOUT_THE_ROOT] = crowded.entries[0].clone();
        assert!(List::import(crowded, Rigor::WhatCounts).is_err(), "the others took the room kept for the root");
        t.keys = vec![f.ana.public_key().clone(); MAX_ENTRIES];
        assert!(List::import(t.clone(), Rigor::WhatCounts).is_ok(), "exactly the limit is refused");
        t.keys.push(f.ana.public_key().clone());
        assert!(List::import(t, Rigor::WhatCounts).is_err(), "more keys than the limit are read");
    }

    fn filled(f: &Family, side: u8, until: usize) -> List {
        let mut l = f.list.clone();
        let signed = l.sign(&f.ana, enroll(side), 1).unwrap();
        let sample = l.entries[&signed.id()].1.clone();
        for i in 0..until.saturating_sub(l.entries.len()) {
            let mut id = [side; 32];
            id[..8].copy_from_slice(&(i as u64).to_le_bytes());
            l.entries.insert(id, (signed.clone(), sample.clone()));
        }
        l
    }

    #[test]
    fn a_merge_past_the_limit_is_refused_and_one_that_compacts_to_it_is_not() {
        let mut f = family();
        f.list.sign(&f.ana, Action::Presence, 1).unwrap();
        let shared = f.list.entries.len();
        let of_the_root = f.list.entries.values().filter(|(_, e)| e.author == f.root.public()).count();
        let full = MAX_WITHOUT_THE_ROOT + of_the_root;
        let mut mine = filled(&f, 1, 2000);
        let before = mine.clone();
        assert!(mine.merge(&filled(&f, 2, full - 2000 + shared + 1)).unwrap_err().to_string().contains("too many acts"));
        assert_eq!(mine, before, "a refused merge changed the list");
        mine.merge(&filled(&f, 2, full - 2000 + shared)).unwrap();
        assert_eq!(mine.entries.len(), full);

        let before = mine.clone();
        assert!(mine.sign(&f.rui, enroll(9), 2).unwrap_err().to_string().contains("no room"));
        assert_eq!(mine, before, "a refused act changed the list");
        mine.sign(&f.ana, Action::Presence, 2).unwrap();
        assert_eq!(mine.entries.len(), full, "a newer presence takes the older one's place in a full list");
    }

    fn remove(admin: &FamilyKey) -> Action {
        Action::Remove { admin: admin.public(), name: "x".into(), keep: vec![] }
    }

    fn ask_out(admin: &FamilyKey) -> Action {
        Action::RequestRemoval { admin: admin.public(), name: "x".into(), keep: vec![] }
    }

    #[test]
    fn a_full_list_still_takes_the_roots_removal_and_passes_it_on_to_another_full_one() {
        let f = family();
        let full = MAX_WITHOUT_THE_ROOT + f.list.entries.len();
        let (mut one, mut other) = (filled(&f, 1, full), filled(&f, 2, full));
        assert!(one.merge(&other).is_err());
        one.sign(&f.root, remove(&f.ana), 2).unwrap();
        assert_eq!(other.merge(&one).unwrap(), 1, "only the root's act crosses");
        for l in [&one, &other] {
            assert_eq!(admins(l, &NOTHING), [f.rui.public()]);
        }
        let mut crowded = one.clone();
        let (signed, sample) = one.entries.values().find(|(_, e)| e.author == f.root.public()).unwrap().clone();
        for i in one.entries.len()..MAX_ENTRIES {
            let mut id = [3; 32];
            id[..8].copy_from_slice(&(i as u64).to_le_bytes());
            crowded.entries.insert(id, (signed.clone(), sample.clone()));
        }
        assert!(crowded.fits());
        assert!(crowded.sign(&f.root, remove(&f.rui), 3).is_err(), "the root went past the limit too");
    }

    fn with_acts(f: &Family, acts: &[(&FamilyKey, u64, Action)]) -> (List, Matured) {
        let mut t = f.list.export();
        let mut matured = Matured::new();
        for (by, order, action) in acts {
            let entry = hand_made_entry(by, f.root.public(), *order, action.clone());
            matured.insert(entry.id());
            if by.public() != f.root.public() {
                t.keys.push(by.public_key().clone());
            }
            t.entries.push(entry);
        }
        (List::import(t, Rigor::All).unwrap(), matured)
    }

    #[test]
    fn an_admin_who_asked_the_others_out_with_an_old_order_does_not_survive_the_root() {
        let f = family();
        let (l, matured) = with_acts(&f, &[(&f.ana, 5, ask_out(&f.rui)), (&f.root, 10, remove(&f.ana))]);
        assert_eq!(admins(&l, &NOTHING), [f.rui.public()]);
        assert_eq!(admins(&l, &matured), [f.rui.public()], "the request matured and undid the root's removal");
        assert!(l.why_not(&f.root.public(), &remove(&f.rui), &matured).is_some(), "the last admin, who asked nobody out, may be removed");
    }

    #[test]
    fn the_root_is_offered_the_removal_of_a_last_admin_who_asked_the_others_out() {
        let f = family();
        let (l, matured) = with_acts(&f, &[(&f.ana, 5, ask_out(&f.rui))]);
        assert_eq!(admins(&l, &matured), [f.ana.public()]);
        assert!(l.why_not(&f.root.public(), &remove(&f.ana), &matured).is_none());
        assert!(l.why_not(&f.ana.public(), &ask_out(&f.ana), &matured).is_some());
    }

    #[test]
    fn a_second_key_of_the_dishonest_admin_does_not_survive_the_root_either() {
        let second = FamilyKey::generate();
        let f = family();
        let appoint = Action::Appoint { admin: second.public(), name: "S".into(), device: None };
        for by in [&f.ana, &second] {
            let (l, matured) = with_acts(
                &f,
                &[(&f.root, 4, appoint.clone()), (by, 5, ask_out(&f.rui)), (&f.root, 10, remove(&f.ana)), (&f.root, 11, remove(&second))],
            );
            assert_eq!(admins(&l, &matured), [f.rui.public()]);
        }
    }

    #[test]
    fn an_admin_who_comes_back_keeps_the_name_they_had() {
        let f = family();
        let (l, matured) = with_acts(&f, &[(&f.ana, 5, ask_out(&f.rui)), (&f.root, 10, remove(&f.ana))]);
        assert_eq!(l.admins(&matured), [(f.rui.public(), "R".to_string())].into());
    }

    #[test]
    fn an_exit_agreed_long_ago_stays_while_somebody_else_is_left_and_the_roots_own_removals_always() {
        let third = FamilyKey::generate();
        let f = family();
        let appoint = Action::Appoint { admin: third.public(), name: "T".into(), device: None };
        let (l, matured) =
            with_acts(&f, &[(&f.root, 4, appoint.clone()), (&f.ana, 5, ask_out(&f.rui)), (&f.root, 10, remove(&f.ana))]);
        assert_eq!(admins(&l, &matured), [third.public()], "an agreed exit was undone with an admin left");
        let (l, matured) = with_acts(&f, &[(&f.root, 4, appoint), (&f.ana, 5, ask_out(&f.rui)), (&f.root, 6, remove(&third)), (&f.root, 7, remove(&f.rui)), (&f.root, 10, remove(&f.ana))]);
        assert_eq!(admins(&l, &matured), [f.ana.public()], "one the root removed came back");
    }

    #[test]
    fn only_the_root_or_an_admin_cancels_a_removal() {
        let f = family();
        let device = FamilyKey::generate();
        let cancel = || Action::CancelRemoval { request: [7; 32] };
        let mut t = f.list.export();
        t.entries.push(hand_made_entry(&device, f.root.public(), 9, cancel()));
        t.keys.push(device.public_key().clone());
        assert!(List::import(t.clone(), Rigor::All).is_err(), "a device that is not an admin cancelled a removal");
        assert_eq!(List::import_counting(t, Rigor::WhatCounts).unwrap().1, 1);
        let mut t = f.list.export();
        t.entries.push(hand_made_entry(&f.root, f.root.public(), 9, cancel()));
        t.entries.push(hand_made_entry(&f.ana, f.root.public(), 10, cancel()));
        t.keys.push(f.ana.public_key().clone());
        assert_eq!(List::import_counting(t, Rigor::All).unwrap().0.len(), f.list.len() + 2);
    }

    #[test]
    fn a_request_is_cancelled_only_once() {
        let mut f = family();
        let request = f.list.sign(&f.ana, request_against(f.rui.public()), 3).unwrap().id();
        let cancel = Action::CancelRemoval { request };
        assert_eq!(f.list.why_not(&f.rui.public(), &cancel, &NOTHING), None);
        f.list.sign(&f.rui, cancel.clone(), 4).unwrap();
        assert_eq!(f.list.why_not(&f.rui.public(), &cancel, &NOTHING), Some("that request was already cancelled"));
        assert_eq!(f.list.why_not(&f.root.public(), &cancel, &NOTHING), Some("that request was already cancelled"));
    }

    #[test]
    fn the_latest_date_is_that_of_the_newest_act_that_counts() {
        let root = FamilyKey::generate();
        assert_eq!(List::new(root.public_key()).latest(&NOTHING), 0);
        let mut f = family();
        f.list.sign(&f.ana, enroll(7), 9).unwrap();
        f.list.sign(&f.ana, enroll(8), 5).unwrap();
        assert_eq!(f.list.latest(&NOTHING), 9);
    }

    #[test]
    fn an_act_of_another_family_is_dropped_when_reading_what_counts_and_refused_when_reading_all() {
        let f = family();
        let mut t = f.list.export();
        t.entries.push(hand_made_entry(&f.ana, FamilyKey::generate().public(), 9, enroll(1)));
        t.keys.push(f.ana.public_key().clone());
        assert!(List::import(t.clone(), Rigor::All).unwrap_err().to_string().contains("another family"));
        assert_eq!(List::import_counting(t, Rigor::WhatCounts).unwrap().1, 1);
    }

    #[test]
    fn a_list_knows_its_root_and_whether_it_has_acts() {
        let root = FamilyKey::generate();
        let mut list = List::new(root.public_key());
        assert_eq!(list.root(), root.public());
        assert!(list.is_empty());
        list.sign(&root, Action::Appoint { admin: FamilyKey::generate().public(), name: "A".into(), device: None }, 1).unwrap();
        assert!(!list.is_empty());
    }

    #[test]
    fn a_family_key_prints_only_the_start_of_its_public_half() {
        let key = FamilyKey::generate();
        assert_eq!(format!("{key:?}"), format!("FamilyKey({})", hex::encode(&key.public()[..8])));
    }

    #[test]
    fn a_good_seal_skips_the_signatures_and_anything_else_checks_them() {
        let mut f = family();
        f.list.sign(&f.ana, enroll(1), 1).unwrap();
        let mut t = f.list.export();
        let i = t.entries.iter().position(|e| e.author == f.ana.public()).unwrap();
        t.entries[i].signature = t.entries[i].signature.damaged();
        let key = [7; 32];
        let seen: BTreeMap<String, u64> = BTreeMap::new();
        let good = seal(&key, &t, 4, 9, &seen);
        let sealed = unseal(&key, t.clone(), 4, 9, &seen, &good).ok().unwrap();
        let (skipped, discarded) = List::import_verified(sealed).unwrap();
        assert_eq!((skipped.len(), discarded), (t.entries.len(), 0), "a good seal does not verify again");
        let foreign = unseal(&[8; 32], t.clone(), 4, 9, &seen, &good).err().unwrap();
        assert_eq!(List::import_counting(foreign, Rigor::WhatCounts).unwrap().1, 1);
        assert!(unseal(&key, t.clone(), 5, 9, &seen, &good).is_err(), "the renewed time is not sealed");
        assert!(unseal(&key, t.clone(), 4, 10, &seen, &good).is_err(), "the clock is not sealed");
        let mut other_seen = seen.clone();
        other_seen.insert("a".into(), 1);
        assert!(unseal(&key, t.clone(), 4, 9, &other_seen, &good).is_err(), "the requests are not sealed");
        let mut flipped = t.clone();
        flipped.entries[0].body.push(' ');
        assert!(unseal(&key, flipped, 4, 9, &seen, &good).is_err(), "a changed byte breaks the seal");
    }

    struct Suspending {
        f: Family,
        anas: Identity,
        phone: Identity,
        tablet: Identity,
        old_enough: Matured,
    }

    fn bring(l: &mut List, by: &Identity, whom: &Identity, m: &Matured) -> std::result::Result<Entry, &'static str> {
        let act = l.bringing(&by.public(), whom.public().fingerprint(), &whom.label(), 8, m)?;
        Ok(l.sign(&FamilyKey::of_device(by), act, 8).unwrap())
    }

    fn is_member(l: &List, who: &Identity, m: &Matured) -> bool {
        matches!(l.membership(&who.public().fingerprint(), m), Membership::Member { .. })
    }

    #[test]
    fn a_newcomer_is_a_member_at_once_with_limits_for_48_hours_and_an_admin_lifts_them() {
        let Suspending { mut f, phone, tablet, old_enough: m, .. } = suspending();
        let new = Identity::generate("New");
        bring(&mut f.list, &phone, &new, &m).unwrap();
        assert!(is_member(&f.list, &new, &m) && f.list.vouches_for(&new.public().fingerprint(), &m));
        assert_eq!(f.list.waits(), [Wait { id: new.public().fingerprint(), when: 8, seconds: TWO_DAYS }]);
        assert!(suspend(&mut f.list, &new, &tablet, &m).unwrap_err().contains("48 hours"));
        assert!(bring(&mut f.list, &new, &Identity::generate("Another"), &m).unwrap_err().contains("48 hours"));
        assert!(bring(&mut f.list, &phone, &new, &m).unwrap_err().contains("already a member"));
        let approved = {
            let mut l = f.list.clone();
            l.sign(&f.rui, enroll_of(&new), 9).unwrap();
            l
        };
        assert!(approved.roll(&m).full(&new.public().fingerprint()), "an admin's approval did not lift the limits");
        let later: Matured = m.iter().copied().chain([new.public().fingerprint()]).collect();
        suspend(&mut f.list, &new, &tablet, &later).unwrap();
        assert!(is_suspended(&f.list, &tablet, &later));
        assert!(!is_suspended(&f.list, &tablet, &m), "where it is still a newcomer, its suspension does not count");
        assert_eq!(List::import(f.list.export(), Rigor::All).unwrap(), f.list);
    }

    #[test]
    fn revoking_whoever_let_others_in_takes_them_out_unless_an_admin_approved_them() {
        let Suspending { mut f, phone, old_enough: m, .. } = suspending();
        let (approved, not, deeper) = (Identity::generate("Approved"), Identity::generate("Not"), Identity::generate("Deeper"));
        bring(&mut f.list, &phone, &approved, &m).unwrap();
        bring(&mut f.list, &phone, &not, &m).unwrap();
        let later: Matured = m.iter().copied().chain([not.public().fingerprint()]).collect();
        bring(&mut f.list, &not, &deeper, &later).unwrap();
        assert!(is_member(&f.list, &deeper, &later) && !is_member(&f.list, &deeper, &m));
        f.list.sign(&f.rui, enroll_of(&approved), 9).unwrap();
        f.list.sign(&f.rui, Action::Revoke { fingerprint: phone.public().fingerprint(), name: "Phone".into() }, 10).unwrap();
        assert!(is_member(&f.list, &approved, &later));
        assert!(!is_member(&f.list, &not, &later) && !is_member(&f.list, &deeper, &later));
    }

    #[test]
    fn nobody_comes_back_after_being_revoked_nor_does_a_device_let_in_more_than_eight() {
        let Suspending { mut f, phone, old_enough: m, .. } = suspending();
        let new: Vec<Identity> = (0..=MAX_BROUGHT).map(|i| Identity::generate(format!("New {i}"))).collect();
        for n in &new[..MAX_BROUGHT] {
            bring(&mut f.list, &phone, n, &m).unwrap();
        }
        assert!(bring(&mut f.list, &phone, &new[MAX_BROUGHT], &m).unwrap_err().contains("already let in 8"));
        f.list.sign(&f.rui, enroll_of(&new[0]), 9).unwrap();
        bring(&mut f.list, &phone, &new[MAX_BROUGHT], &m).unwrap();
        assert!(new.iter().all(|n| is_member(&f.list, n, &m)));
        f.list.sign(&f.rui, Action::Revoke { fingerprint: new[1].public().fingerprint(), name: "New 1".into() }, 10).unwrap();
        assert_eq!(f.list.membership(&new[1].public().fingerprint(), &m), Membership::Revoked);
        assert!(bring(&mut f.list, &phone, &new[1], &m).unwrap_err().contains("revoked"));
    }

    #[test]
    fn an_act_left_without_a_base_is_dropped_and_the_list_still_opens_whole() {
        let Suspending { mut f, phone, tablet, old_enough: m, .. } = suspending();
        let new = Identity::generate("New");
        let before = f.list.clone();
        bring(&mut f.list, &phone, &new, &m).unwrap();
        let later: Matured = m.iter().copied().chain([new.public().fingerprint()]).collect();
        suspend(&mut f.list, &new, &tablet, &later).unwrap();
        let unsaid = Standing { encrypting: Some(phone.public().encrypting), suspends: Vec::new(), lifts: Vec::new(), brings: Vec::new(), asks: None };
        f.list.sign(&FamilyKey::of_device(&phone), Action::Standing(Box::new(unsaid)), 9).unwrap();
        assert_eq!(f.list.len(), before.len() + 1);
        assert_eq!(List::import(f.list.export(), Rigor::All).unwrap(), f.list);
    }

    fn suspending() -> Suspending {
        let (mut f, anas) = (family(), Identity::generate("Ana's"));
        let (phone, tablet) = (Identity::generate("Phone"), Identity::generate("Tablet"));
        let ana = f.ana.public();
        f.list.sign(&f.root, Action::Remove { admin: ana, name: "A".into(), keep: Vec::new() }, 3).unwrap();
        f.ana = FamilyKey::generate();
        let device = Some(anas.public().fingerprint());
        f.list.sign(&f.root, Action::Appoint { admin: f.ana.public(), name: "A".into(), device }, 4).unwrap();
        for d in [&anas, &phone, &tablet] {
            f.list.sign(&f.rui, enroll_of(d), 5).unwrap();
        }
        let old_enough = Matured::new();
        Suspending { f, anas, phone, tablet, old_enough }
    }

    fn suspend(l: &mut List, by: &Identity, whom: &Identity, m: &Matured) -> std::result::Result<Entry, &'static str> {
        let act = l.suspending(Some(&by.public()), whom.public().fingerprint(), 9, m)?;
        Ok(l.sign(&FamilyKey::of_device(by), act, 9).unwrap())
    }

    fn lift(l: &mut List, by: &Identity, whom: &Identity, m: &Matured) -> std::result::Result<Entry, &'static str> {
        let act = l.lifting(Some(&by.public()), whom.public().fingerprint(), m)?;
        Ok(l.sign(&FamilyKey::of_device(by), act, 9).unwrap())
    }

    fn is_suspended(l: &List, who: &Identity, m: &Matured) -> bool {
        l.membership(&who.public().fingerprint(), m) == Membership::Suspended
    }

    #[test]
    fn an_admins_device_can_be_suspended_and_a_suspended_one_suspends_nobody() {
        let Suspending { mut f, anas, phone, tablet, old_enough: m } = suspending();
        suspend(&mut f.list, &anas, &tablet, &m).unwrap();
        suspend(&mut f.list, &phone, &anas, &m).unwrap();
        assert!(is_suspended(&f.list, &tablet, &m) && is_suspended(&f.list, &anas, &m));
        assert!(suspend(&mut f.list, &tablet, &phone, &m).is_err(), "a suspended device suspended another");
        assert!(suspend(&mut f.list, &phone, &phone, &m).is_err(), "a device suspended itself");
        assert!(suspend(&mut f.list, &phone, &Identity::generate("Stranger"), &m).is_err());
    }

    #[test]
    fn whoever_suspended_lifts_it_and_so_do_an_admin_and_the_root() {
        let Suspending { mut f, anas, phone, tablet, old_enough: m } = suspending();
        suspend(&mut f.list, &phone, &tablet, &m).unwrap();
        assert!(suspend(&mut f.list, &phone, &tablet, &m).unwrap_err().contains("already"));
        lift(&mut f.list, &phone, &tablet, &m).unwrap();
        assert!(!is_suspended(&f.list, &tablet, &m));
        suspend(&mut f.list, &phone, &tablet, &m).unwrap();
        lift(&mut f.list, &anas, &tablet, &m).unwrap();
        assert!(!is_suspended(&f.list, &tablet, &m), "an admin's device could not lift it");
        suspend(&mut f.list, &phone, &tablet, &m).unwrap();
        assert!(is_suspended(&f.list, &tablet, &m), "an old lift undid a new suspension");
        let act = f.list.lifting(None, tablet.public().fingerprint(), &m).unwrap();
        f.list.sign(&f.root, act, 9).unwrap();
        assert!(!is_suspended(&f.list, &tablet, &m), "the root could not lift it");
        assert!(lift(&mut f.list, &phone, &tablet, &m).is_err(), "there was nothing left to lift");
    }

    #[test]
    fn a_member_does_not_lift_what_another_suspended_and_its_forged_lift_does_not_count() {
        let Suspending { mut f, anas, phone, tablet, old_enough: m } = suspending();
        suspend(&mut f.list, &anas, &tablet, &m).unwrap();
        assert!(lift(&mut f.list, &phone, &tablet, &m).is_err());
        assert!(lift(&mut f.list, &tablet, &tablet, &m).is_err(), "it lifted its own without the PIN");
        let mark = f.list.suspended(&m)[0].suspension.mark;
        let lifts = |who: &Identity| {
            Action::Standing(Box::new(Standing { encrypting: Some(who.public().encrypting), suspends: Vec::new(), lifts: vec![mark], brings: Vec::new(), asks: None }))
        };
        f.list.sign(&FamilyKey::of_device(&phone), lifts(&phone), 9).unwrap();
        assert!(is_suspended(&f.list, &tablet, &m), "a member lifted what an admin suspended");
        f.list.sign(&FamilyKey::of_device(&tablet), lifts(&tablet), 9).unwrap();
        assert!(!is_suspended(&f.list, &tablet, &m), "the device itself, after its PIN, lifts it");
    }

    #[test]
    fn a_lift_that_arrives_first_works_in_any_order_of_merging() {
        let Suspending { f, anas, phone, tablet, old_enough: m } = suspending();
        let (mut with_it, mut lifted) = (f.list.clone(), f.list.clone());
        suspend(&mut with_it, &phone, &tablet, &m).unwrap();
        lifted.merge(&with_it).unwrap();
        lift(&mut lifted, &anas, &tablet, &m).unwrap();
        let only_the_lift = {
            let mut t = lifted.export();
            t.entries.retain(|e| e.author != *phone.public().verifying.hash());
            List::import(t, Rigor::All).unwrap()
        };
        let mut late = f.list;
        late.merge(&only_the_lift).unwrap();
        assert!(!is_suspended(&late, &tablet, &m));
        late.merge(&with_it).unwrap();
        assert!(!is_suspended(&late, &tablet, &m), "the suspension came after its lift and won");
        assert_eq!(late, merged(&with_it, &only_the_lift));
    }

    #[test]
    fn what_a_revoked_device_said_no_longer_counts_and_a_revoked_one_is_not_suspended() {
        let Suspending { mut f, phone, tablet, old_enough: m, .. } = suspending();
        suspend(&mut f.list, &phone, &tablet, &m).unwrap();
        let revoke = |who: &Identity| Action::Revoke { fingerprint: who.public().fingerprint(), name: who.label() };
        f.list.sign(&f.rui, revoke(&phone), 10).unwrap();
        assert!(!is_suspended(&f.list, &tablet, &m), "a revoked device kept another suspended");
        assert_eq!(f.list.membership(&phone.public().fingerprint(), &m), Membership::Revoked);
    }

    #[test]
    fn an_admin_turns_members_suspending_off_and_on() {
        let Suspending { mut f, anas, phone, tablet, old_enough: m } = suspending();
        suspend(&mut f.list, &phone, &tablet, &m).unwrap();
        assert!(f.list.why_not(&f.ana.public(), &Action::MembersSuspend { on: true }, &m).is_some(), "it is on already");
        f.list.sign(&f.ana, Action::MembersSuspend { on: false }, 10).unwrap();
        assert!(!is_suspended(&f.list, &tablet, &m), "members' suspensions stop counting");
        assert!(suspend(&mut f.list, &phone, &tablet, &m).unwrap_err().contains("only admins"));
        suspend(&mut f.list, &anas, &tablet, &m).unwrap();
        assert!(is_suspended(&f.list, &tablet, &m));
        f.list.sign(&f.ana, Action::MembersSuspend { on: true }, 11).unwrap();
        assert!(f.list.members_suspend(&m));
        assert!(f.list.sign(&FamilyKey::of_device(&phone), Action::MembersSuspend { on: false }, 12).is_err(), "a member turned it off");
    }

    #[test]
    fn a_member_keeps_one_act_and_cannot_touch_the_order_the_admins_sign_with() {
        let Suspending { mut f, phone, tablet, old_enough: m, .. } = suspending();
        let (before, order) = (f.list.len(), f.list.log().last().unwrap().order);
        for _ in 0..5 {
            suspend(&mut f.list, &phone, &tablet, &m).unwrap();
            lift(&mut f.list, &phone, &tablet, &m).unwrap();
        }
        assert_eq!(f.list.len(), before + 1);
        f.list.sign(&f.rui, enroll(9), 12).unwrap();
        let mine = f.list.log().into_iter().filter(|e| e.author == f.rui.public()).map(|e| e.order).max();
        assert_eq!(mine, Some(order + 1), "a member's act moved the family's order");
        assert_eq!(List::import(f.list.export(), Rigor::All).unwrap(), f.list);
    }

    fn forged(f: &Family, by: &Identity, order: u64, said: usize, padding: usize) -> Transport {
        let suspends = (0..said).map(|_| Suspension { device: [1; 32], mark: crate::crypto::random_bytes(), when: 1 }).collect();
        let action = Action::Standing(Box::new(Standing { encrypting: Some(by.public().encrypting), suspends, lifts: Vec::new(), brings: Vec::new(), asks: None }));
        let body = serde_json::to_string(&Body { family: f.list.root(), order, when: 9, action }).unwrap() + &" ".repeat(padding);
        let key = FamilyKey::of_device(by);
        let mut t = f.list.export();
        t.keys.push(key.public_key().clone());
        t.entries.push(Entry { signature: key.sign_message(Domain::FamilyEntry, body.as_bytes()), author: key.public(), body });
        t
    }

    #[test]
    fn only_a_member_says_something_and_never_more_than_fits() {
        let Suspending { f, phone, .. } = suspending();
        let taken = |t: Transport| List::import(t, Rigor::All).is_ok();
        assert!(taken(forged(&f, &phone, 1, MAX_SAID, 0)), "the largest act a device may sign was refused");
        assert!(taken(forged(&f, &phone, LAST_ORDER_OF_A_DEVICE, 1, 0)));
        assert!(!taken(forged(&f, &phone, LAST_ORDER_OF_A_DEVICE + 1, 1, 0)), "an order past the last");
        assert!(!taken(forged(&f, &phone, 1, MAX_SAID + 1, 0)), "more than fits");
        let room = MAX_STANDING - forged(&f, &phone, 1, 1, 0).entries.last().unwrap().body.len();
        assert!(taken(forged(&f, &phone, 1, 1, room)), "an act at the limit was refused");
        assert!(!taken(forged(&f, &phone, 1, 1, room + 1)), "a padded act");
        assert!(!taken(forged(&f, &Identity::generate("Stranger"), 1, 1, 0)), "a stranger");
        let t = forged(&f, &Identity::generate("Stranger"), 1, 1, 0);
        assert_eq!(List::import_counting(t, Rigor::WhatCounts).unwrap(), (f.list, 1), "and the rest of the list stays");
    }

    struct Succession {
        s: Suspending,
        phones: FamilyKey,
        naming: EntryId,
    }

    fn named(key: &FamilyKey, who: &Identity) -> Named {
        Named { admin: key.public(), name: who.label(), device: who.public().fingerprint() }
    }

    fn promote(key: &FamilyKey, who: &Identity) -> Action {
        Action::Promote { admin: key.public(), name: who.label(), device: who.public().fingerprint() }
    }

    fn succession() -> Succession {
        let mut s = suspending();
        let phones = FamilyKey::generate();
        let naming = Action::Substitute { who: Some(named(&phones, &s.phone)), days: 7 };
        let naming = s.f.list.sign(&s.f.ana, naming, 20).unwrap().id();
        Succession { s, phones, naming }
    }

    fn after(ids: &[EntryId]) -> Matured {
        ids.iter().copied().collect()
    }

    #[test]
    fn a_device_asks_with_its_own_key_and_an_admin_makes_it_one_after_the_wait() {
        let Suspending { mut f, phone, tablet, .. } = suspending();
        let key = FamilyKey::generate();
        let act = f.list.asking(&phone.public(), key.public(), &NOTHING).unwrap();
        f.list.sign(&FamilyKey::of_device(&phone), act, 10).unwrap();
        assert_eq!(f.list.asks(&NOTHING), [named(&key, &phone)]);
        assert!(f.list.asking(&phone.public(), key.public(), &NOTHING).unwrap_err().contains("already asked"));
        assert_eq!(f.list.why_not(&f.ana.public(), &promote(&key, &phone), &NOTHING), None);
        let promotion = f.list.sign(&f.ana, promote(&key, &phone), 11).unwrap().id();
        assert!(!f.list.admins(&NOTHING).contains_key(&key.public()), "it took effect at once");
        assert_eq!(f.list.waits(), [Wait { id: promotion, when: 11, seconds: 172_800 }]);
        let m = after(&[promotion]);
        assert!(f.list.admins(&m).contains_key(&key.public()));
        assert_eq!(f.list.device_of(&key.public()), Some(phone.public().fingerprint()));
        assert!(f.list.asks(&m).is_empty());
        f.list.sign(&key, enroll(8), 12).unwrap();
        assert!(f.list.members(&m).contains_key(&[8; 32]));
        assert!(!f.list.members(&NOTHING).contains_key(&[8; 32]), "where it is not an admin yet, what it signs does not count");
        assert!(f.list.why_not(&f.ana.public(), &promote(&FamilyKey::generate(), &tablet), &m).unwrap().contains("three admins"));
        assert_eq!(List::import(f.list.export(), Rigor::All).unwrap(), f.list);
    }

    #[test]
    fn only_a_member_that_is_not_suspended_is_promoted_and_only_by_an_admin() {
        let Suspending { mut f, anas, phone, .. } = suspending();
        let key = FamilyKey::generate();
        let why = |l: &List, by: &FamilyKey, who: &Identity| l.why_not(&by.public(), &promote(&key, who), &NOTHING);
        assert!(why(&f.list, &f.root, &phone).is_some() && why(&f.list, &key, &phone).is_some());
        assert!(why(&f.list, &f.ana, &Identity::generate("Stranger")).unwrap().contains("not a member"));
        suspend(&mut f.list, &anas, &phone, &NOTHING).unwrap();
        assert!(why(&f.list, &f.ana, &phone).unwrap().contains("not a member"));
        assert!(f.list.asking(&phone.public(), key.public(), &NOTHING).unwrap_err().contains("suspended"));
        assert!(f.list.sign(&key, promote(&key, &phone), 12).is_err(), "it promoted itself");
    }

    #[test]
    fn any_admin_cancels_a_promotion_and_whoever_is_still_waiting_does_not() {
        let Suspending { mut f, phone, tablet, .. } = suspending();
        let (one, other) = (FamilyKey::generate(), FamilyKey::generate());
        let first = f.list.sign(&f.ana, promote(&one, &phone), 11).unwrap().id();
        f.list.sign(&f.ana, Action::Remove { admin: one.public(), name: "x".into(), keep: Vec::new() }, 12).unwrap_err();
        let second = f.list.sign(&f.ana, promote(&other, &tablet), 12).unwrap().id();
        assert!(f.list.why_not(&f.rui.public(), &promote(&other, &tablet), &NOTHING).unwrap().contains("on its way"));
        let cancel = |request| Action::CancelRemoval { request };
        assert!(f.list.why_not(&one.public(), &cancel(second), &NOTHING).unwrap().contains("only an admin"));
        f.list.sign(&one, cancel(second), 13).unwrap();
        let m = after(&[first, second]);
        let without_the_first = after(&[second]);
        assert!(f.list.admins(&without_the_first).contains_key(&other.public()), "one still waiting cancelled another");
        f.list.sign(&f.rui, cancel(first), 14).unwrap();
        assert!(!f.list.admins(&m).contains_key(&one.public()), "another admin could not stop it");
        assert!(f.list.requests(&m).iter().any(|r| r.id == first && r.cancelled));
        assert!(f.list.admins(&m).contains_key(&other.public()), "one cancelled from the start had cancelled another");
    }

    #[test]
    fn the_substitute_takes_over_after_the_chosen_days_and_an_admin_stops_it() {
        let Succession { s: Suspending { mut f, .. }, phones, naming } = succession();
        let take_over = || Action::TakeOver { naming };
        assert!(f.list.why_not(&phones.public(), &take_over(), &NOTHING).is_some(), "the naming itself has not counted yet");
        let named = after(&[naming]);
        assert_eq!(f.list.substitute(&named).unwrap().days, 7);
        assert_eq!(f.list.why_not(&phones.public(), &take_over(), &named), None);
        assert!(f.list.why_not(&f.rui.public(), &take_over(), &named).is_some(), "an admin took the substitute's place");
        let request = f.list.sign(&phones, take_over(), 30).unwrap().id();
        assert!(f.list.waits().contains(&Wait { id: request, when: 30, seconds: 7 * TWO_DAYS / 2 }));
        assert!(f.list.why_not(&phones.public(), &take_over(), &named).unwrap().contains("already asked"));
        assert!(!f.list.admins(&named).contains_key(&phones.public()));
        let waited = after(&[naming, request]);
        assert!(f.list.admins(&waited).contains_key(&phones.public()));
        assert!(!f.list.admins(&after(&[request])).contains_key(&phones.public()), "it took over where its naming still waits");
        f.list.sign(&f.rui, Action::CancelRemoval { request }, 31).unwrap();
        assert!(!f.list.admins(&waited).contains_key(&phones.public()), "an admin showed up and did not stop it");
        assert_eq!(f.list.why_not(&phones.public(), &take_over(), &waited), None, "it may ask again another day");
    }

    #[test]
    fn a_naming_that_still_waits_or_was_cancelled_hands_nothing_over() {
        let Succession { s: Suspending { mut f, .. }, phones, naming } = succession();
        let hand_over = Action::HandOver { naming };
        assert!(f.list.why_not(&f.ana.public(), &hand_over, &NOTHING).is_some());
        let mut thief = f.list.clone();
        thief.sign(&f.ana, hand_over.clone(), 21).unwrap();
        assert!(!thief.admins(&NOTHING).contains_key(&phones.public()), "a stolen admin device went round the 48 hours");
        let named = after(&[naming]);
        assert!(thief.admins(&named).contains_key(&phones.public()));
        f.list.sign(&f.rui, Action::CancelRemoval { request: naming }, 21).unwrap();
        assert_eq!(f.list.substitute(&named), None);
        f.list.sign(&f.ana, hand_over.clone(), 22).unwrap();
        f.list.sign(&f.root, hand_over, 23).unwrap();
        assert!(!f.list.admins(&named).contains_key(&phones.public()), "a cancelled naming handed over");
    }

    #[test]
    fn the_root_hands_over_at_once_and_another_admin_once_the_naming_counts() {
        let Succession { s: Suspending { mut f, .. }, phones, naming } = succession();
        let hand_over = Action::HandOver { naming };
        assert_eq!(f.list.why_not(&f.root.public(), &hand_over, &NOTHING), None);
        let mut by_rui = f.list.clone();
        f.list.sign(&f.root, hand_over.clone(), 21).unwrap();
        assert!(f.list.admins(&NOTHING).contains_key(&phones.public()));
        assert_eq!(f.list.why_not(&f.root.public(), &hand_over, &NOTHING), Some("already an admin"));
        by_rui.sign(&f.rui, hand_over, 21).unwrap();
        assert!(by_rui.admins(&after(&[naming])).contains_key(&phones.public()));
    }

    #[test]
    fn a_later_naming_replaces_the_substitute_and_the_family_may_have_none() {
        let Succession { s: Suspending { mut f, tablet, .. }, phones, naming } = succession();
        let tablets = FamilyKey::generate();
        let next = Action::Substitute { who: Some(named(&tablets, &tablet)), days: 30 };
        assert_eq!(f.list.why_not(&f.rui.public(), &next, &after(&[naming])), None);
        let next = f.list.sign(&f.rui, next, 22).unwrap().id();
        assert_eq!(f.list.substitute(&after(&[naming])).unwrap().who.admin, phones.public(), "the new one has not counted yet");
        let both = after(&[naming, next]);
        assert_eq!(f.list.substitute(&both).unwrap().who.admin, tablets.public());
        assert!(f.list.why_not(&phones.public(), &Action::TakeOver { naming }, &both).is_some(), "the replaced one took over");
        f.list.sign(&f.ana, Action::Substitute { who: None, days: 7 }, 23).unwrap();
        assert_eq!(f.list.substitute(&both), None);
        let wait = |days| Action::Substitute { who: Some(named(&tablets, &tablet)), days };
        for days in [1, 31] {
            assert!(f.list.why_not(&f.ana.public(), &wait(days), &both).unwrap().contains("from 2 to 30"));
            assert!(f.list.sign(&f.ana, wait(days), 24).is_err(), "{days} days were accepted");
        }
    }

    #[test]
    fn a_substitute_that_takes_over_from_three_admins_is_in_office_and_not_waiting_behind_them() {
        let Succession { s: Suspending { mut f, .. }, phones, naming } = succession();
        let third = Action::Appoint { admin: FamilyKey::generate().public(), name: "Third".into(), device: None };
        f.list.sign(&f.root, third, 21).unwrap();
        assert_eq!(f.list.admins(&NOTHING).len(), MAX_ADMINS);
        f.list.sign(&f.root, Action::HandOver { naming }, 22).unwrap();
        assert!(f.list.admins(&NOTHING).contains_key(&phones.public()));
        assert_eq!((f.list.admins(&NOTHING).len(), f.list.standby(&NOTHING).len()), (MAX_ADMINS, 1));
    }

    #[test]
    fn a_key_the_root_removed_for_good_comes_back_neither_promoted_nor_as_substitute() {
        let Succession { s: Suspending { mut f, phone, .. }, phones, naming } = succession();
        f.list.sign(&f.root, Action::HandOver { naming }, 21).unwrap();
        f.list.sign(&f.root, Action::Remove { admin: phones.public(), name: "Phone".into(), keep: Vec::new() }, 22).unwrap();
        assert!(f.list.why_not(&f.ana.public(), &promote(&phones, &phone), &NOTHING).unwrap().contains("for good"));
        let promotion = f.list.sign(&f.ana, promote(&phones, &phone), 23).unwrap().id();
        let request = f.list.sign(&phones, Action::TakeOver { naming }, 24).unwrap().id();
        f.list.sign(&f.ana, Action::HandOver { naming }, 25).unwrap();
        assert!(!f.list.admins(&after(&[naming, promotion, request])).contains_key(&phones.public()));
    }

    #[test]
    fn two_devices_suspend_the_same_one_and_each_keeps_what_it_said() {
        let Suspending { mut f, anas, phone, tablet, old_enough: m } = suspending();
        suspend(&mut f.list, &phone, &tablet, &m).unwrap();
        assert!(f.list.standing_of(anas.public().verifying.hash()).is_none(), "one device got what another said");
        suspend(&mut f.list, &anas, &tablet, &m).unwrap();
        assert_eq!(f.list.suspended(&m).len(), 2);
        suspend(&mut f.list, &phone, &anas, &m).unwrap();
        let by_phone = f.list.standing_of(phone.public().verifying.hash()).unwrap();
        assert_eq!(by_phone.suspends.len(), 2, "a second suspension dropped the first");
    }

    #[test]
    fn a_device_lifts_as_many_suspensions_as_fit_in_its_act() {
        let Suspending { mut f, anas, tablet, old_enough: m, .. } = suspending();
        for _ in 0..MAX_SAID {
            let one_more = Identity::generate("One more");
            f.list.sign(&f.rui, enroll_of(&one_more), 6).unwrap();
            suspend(&mut f.list, &one_more, &tablet, &m).unwrap();
        }
        let mut lifted = f.list.clone();
        lift(&mut lifted, &anas, &tablet, &m).unwrap();
        assert!(!is_suspended(&lifted, &tablet, &m));
        let last = Identity::generate("Last");
        f.list.sign(&f.rui, enroll_of(&last), 6).unwrap();
        suspend(&mut f.list, &last, &tablet, &m).unwrap();
        assert!(lift(&mut f.list, &anas, &tablet, &m).unwrap_err().contains("too many"));
    }

    #[test]
    fn a_suspended_admin_device_signs_nothing_and_the_root_still_does() {
        let Suspending { mut f, phone, anas, old_enough: m, .. } = suspending();
        suspend(&mut f.list, &phone, &anas, &m).unwrap();
        assert_eq!(f.list.why_not(&f.ana.public(), &enroll(8), &m), Some(THIS_ONE_IS_SUSPENDED));
        assert_eq!(f.list.why_not(&f.rui.public(), &enroll(8), &m), None);
        assert_eq!(f.list.why_not(&f.root.public(), &Action::Remove { admin: f.ana.public(), name: "A".into(), keep: Vec::new() }, &m), None);
    }

    #[test]
    fn a_request_against_one_admin_does_not_stand_in_the_way_of_another() {
        let Suspending { mut f, .. } = suspending();
        let remove = |admin: &FamilyKey| Action::RequestRemoval { admin: admin.public(), name: "x".into(), keep: Vec::new() };
        f.list.sign(&f.ana, remove(&f.rui), 11).unwrap();
        assert!(f.list.why_not(&f.ana.public(), &remove(&f.rui), &NOTHING).unwrap().contains("already a request"));
        assert_eq!(f.list.why_not(&f.rui.public(), &remove(&f.ana), &NOTHING), None);
    }

    #[test]
    fn admins_and_the_root_cancel_a_promotion_and_it_no_longer_leads_to_the_family() {
        let Suspending { mut f, phone, tablet, .. } = suspending();
        let (one, other) = (FamilyKey::generate(), FamilyKey::generate());
        let promotion = f.list.sign(&f.ana, promote(&one, &phone), 11).unwrap().id();
        assert_eq!(f.list.why_not(&f.rui.public(), &promote(&other, &tablet), &NOTHING), None, "one on its way blocked another");
        assert!(f.list.may_come_to_lead(&one.public(), &NOTHING) && !f.list.may_come_to_lead(&other.public(), &NOTHING));
        f.list.sign(&f.ana, promote(&other, &tablet), 12).unwrap();
        assert_eq!(f.list.device_of(&other.public()), Some(tablet.public().fingerprint()), "the device of the first one promoted");
        let cancel = Action::CancelRemoval { request: promotion };
        assert_eq!(f.list.why_not(&f.rui.public(), &cancel, &NOTHING), None);
        assert_eq!(f.list.why_not(&f.root.public(), &cancel, &NOTHING), None);
        f.list.sign(&f.rui, cancel, 13).unwrap();
        assert!(!f.list.may_come_to_lead(&one.public(), &NOTHING));
        assert_eq!(f.list.why_not(&f.ana.public(), &promote(&one, &phone), &NOTHING), None, "a cancelled one could not be tried again");
        let removal = Action::RequestRemoval { admin: f.rui.public(), name: "R".into(), keep: Vec::new() };
        f.list.sign(&f.ana, removal, 14).unwrap();
        assert!(!f.list.may_come_to_lead(&f.rui.public(), &NOTHING), "who is being removed is on its way to leading");
        f.list.sign(&f.root, Action::Appoint { admin: one.public(), name: "x".into(), device: None }, 15).unwrap();
        f.list.sign(&f.root, Action::Remove { admin: other.public(), name: "x".into(), keep: Vec::new() }, 16).unwrap();
        assert!(!f.list.may_come_to_lead(&other.public(), &NOTHING), "removed for good and still on its way");
    }

    #[test]
    fn a_naming_shows_as_a_request_and_is_not_repeated() {
        let Succession { s: Suspending { mut f, phone, tablet, .. }, phones, naming } = succession();
        let (names, counts) = (|l: &List, days, m: &Matured| l.why_not(&f.rui.public(), &Action::Substitute { who: Some(named(&phones, &phone)), days }, m), after(&[naming]));
        let shown = &f.list.requests(&NOTHING)[0];
        assert_eq!((shown.asked, shown.admin, shown.cancelled), (Asked::Naming { days: 7 }, phones.public(), false));
        assert!(names(&f.list, 7, &NOTHING).unwrap().contains("on its way"));
        assert!(names(&f.list, 7, &counts).unwrap().contains("already the substitute"));
        assert_eq!((names(&f.list, 9, &NOTHING), names(&f.list, 9, &counts)), (None, None), "the days could not be changed");
        let tablets = Action::Substitute { who: Some(named(&FamilyKey::generate(), &tablet)), days: 7 };
        assert_eq!((f.list.why_not(&f.rui.public(), &tablets, &NOTHING), f.list.why_not(&f.rui.public(), &tablets, &counts)), (None, None));
        let none = Action::Substitute { who: None, days: 7 };
        assert_eq!(f.list.why_not(&f.rui.public(), &none, &NOTHING), Some("the family has no substitute"));
        assert_eq!(f.list.why_not(&f.rui.public(), &none, &counts), None);
        let mut cancelled = f.list.clone();
        cancelled.sign(&f.rui, Action::CancelRemoval { request: naming }, 21).unwrap();
        assert_eq!(names(&cancelled, 7, &NOTHING), None, "a cancelled naming could not be made again");
        let promoted = FamilyKey::generate();
        f.list.sign(&f.ana, promote(&promoted, &tablet), 22).unwrap();
        f.list.sign(&promoted, none, 23).unwrap();
        assert!(f.list.substitute(&counts).is_some(), "one who is not an admin yet took the substitute away");
    }

    #[test]
    fn taking_over_and_handing_over_are_refused_with_the_reason_that_applies() {
        let Succession { s: Suspending { mut f, phone, .. }, phones, naming } = succession();
        let counts = after(&[naming]);
        let (take_over, hand_over) = (Action::TakeOver { naming }, Action::HandOver { naming });
        let why = |l: &List, by: &FamilyKey, action: &Action, m: &Matured| l.why_not(&by.public(), action, m);
        assert_eq!(why(&f.list, &f.rui, &take_over, &counts), Some("already an admin"));
        assert_eq!(why(&f.list, &FamilyKey::generate(), &take_over, &counts), Some("this device is not the family's substitute"));
        assert_eq!(why(&f.list, &f.rui, &hand_over, &counts), None);
        let first = f.list.sign(&phones, take_over.clone(), 30).unwrap().id();
        f.list.sign(&f.rui, Action::CancelRemoval { request: first }, 31).unwrap();
        assert_eq!(why(&f.list, &phones, &take_over, &counts), None, "a stopped request stood in the way of the next one");
        let again = Action::Substitute { who: Some(named(&phones, &phone)), days: 9 };
        let again = f.list.sign(&f.rui, again, 32).unwrap().id();
        let both = after(&[naming, again]);
        assert_eq!(why(&f.list, &phones, &take_over, &both), Some("this device is not the family's substitute"), "by a naming already replaced");
        assert_eq!(why(&f.list, &f.rui, &hand_over, &both), Some("the family has no substitute"));
        assert_eq!(why(&f.list, &f.rui, &Action::HandOver { naming: again }, &both), None);
    }

    #[test]
    fn only_those_who_ask_and_are_not_suspended_nor_chosen_already_show_as_asking() {
        let Succession { s: Suspending { mut f, anas, phone, tablet, .. }, phones, naming } = succession();
        let tablets = FamilyKey::generate();
        for (who, key) in [(&phone, &phones), (&tablet, &tablets)] {
            let act = f.list.asking(&who.public(), key.public(), &NOTHING).unwrap();
            f.list.sign(&FamilyKey::of_device(who), act, 21).unwrap();
        }
        assert_eq!(f.list.asks(&NOTHING).len(), 2);
        assert_eq!(f.list.asks(&after(&[naming])), [named(&tablets, &tablet)], "the substitute still asks");
        suspend(&mut f.list, &anas, &tablet, &NOTHING).unwrap();
        assert_eq!(f.list.asks(&NOTHING), [named(&phones, &phone)], "a suspended one still asks");
    }

    #[test]
    fn what_leads_the_family_travels_alone_and_says_so() {
        let Succession { s: Suspending { f, .. }, phones, .. } = succession();
        assert!(!f.list.only_leadership());
        let alone = List::import(f.list.leadership(), Rigor::All).unwrap();
        assert!(alone.only_leadership() && alone.may_come_to_lead(&phones.public(), &NOTHING));
        assert_eq!(alone.admins(&NOTHING), f.list.admins(&NOTHING));
    }

    #[test]
    fn members_suspending_is_only_changed_to_something_else() {
        let Suspending { f, old_enough: m, .. } = suspending();
        let change = |on| f.list.why_not(&f.ana.public(), &Action::MembersSuspend { on }, &m);
        assert_eq!(change(false), None);
        assert!(change(true).is_some());
    }

    fn sorted<T: Ord>(mut v: Vec<T>) -> Vec<T> {
        v.sort();
        v.dedup();
        v
    }

    fn rank<T: Ord>(sorted: &[T], x: &T) -> usize {
        sorted.binary_search(x).expect("ranked from the same entries")
    }

    fn action_of(e: &Entry) -> Action {
        serde_json::from_str::<Body>(&e.body).unwrap().action
    }

    fn enroll_of(who: &Identity) -> Action {
        Action::Enroll { fingerprint: who.public().fingerprint(), name: who.label() }
    }

    fn a_standing(who: &Identity, lifts: u64) -> Action {
        let lifts = (0..lifts).map(|_| crate::crypto::random_bytes()).collect();
        Action::Standing(Box::new(Standing { encrypting: Some(who.public().encrypting), suspends: Vec::new(), lifts, brings: Vec::new(), asks: None }))
    }

    #[test]
    fn the_merge_agrees_with_the_lean_model() {
        let Some(model) = std::env::var_os("POMBO_LEAN_FAMILY_MODEL") else {
            eprintln!("skipped: POMBO_LEAN_FAMILY_MODEL is not set; scripts/lean.sh builds the model and sets it");
            return;
        };
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        let mut next = move |n: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed % n
        };
        let mut presences = 0;
        for case in 0..300 {
            let f = family();
            let (mut a, mut b) = (f.list.clone(), f.list.clone());
            let (mut signed_a, mut signed_b) = (f.list.export().entries, f.list.export().entries);
            let admins = [&f.ana, &f.rui];
            let phone = Identity::generate("Phone");
            let known = enroll_of(&phone);
            signed_a.extend(a.sign(&f.ana, known, 9).ok());
            b.merge(&a).unwrap();
            for when in 10..14 + next(12) {
                let key = admins[usize::try_from(next(2)).unwrap()];
                let (key, action) = match next(5) {
                    0 | 1 => (key.clone(), enroll(u8::try_from(next(4)).unwrap())),
                    2 => (FamilyKey::of_device(&phone), a_standing(&phone, next(3))),
                    _ => (key.clone(), Action::Presence),
                };
                let (key, side) = (&key, next(3));
                if side != 1 {
                    signed_a.extend(a.sign(key, action.clone(), when).ok());
                }
                if side != 0 {
                    signed_b.extend(b.sign(key, action, when).ok());
                }
            }
            let entries: Vec<(char, Entry)> =
                signed_a.into_iter().map(|e| ('a', e)).chain(signed_b.into_iter().map(|e| ('b', e))).collect();
            presences += entries.iter().filter(|(_, e)| replaced_by_the_next(&action_of(e)).is_some()).count();
            let ids = sorted(entries.iter().map(|(_, e)| e.id()).collect());
            let signatures = sorted(entries.iter().map(|(_, e)| e.signature.bytes().to_vec()).collect());
            let author = |e: &Entry| (e.author, replaced_by_the_next(&action_of(e)));
            let authors = sorted(entries.iter().map(|(_, e)| author(e)).collect());
            let mut input = String::new();
            for (side, e) in &entries {
                let body: Body = serde_json::from_str(&e.body).unwrap();
                input += &format!(
                    "{side} {} {} {} {} {}\n",
                    rank(&ids, &e.id()),
                    rank(&signatures, &e.signature.bytes().to_vec()),
                    rank(&authors, &author(e)),
                    u8::from(replaced_by_the_next(&body.action).is_some()),
                    body.order
                );
            }
            let mut child = std::process::Command::new(&model)
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::piped())
                .spawn()
                .expect("the Lean model runs");
            std::io::Write::write_all(&mut child.stdin.take().unwrap(), input.as_bytes()).unwrap();
            let out = String::from_utf8(child.wait_with_output().unwrap().stdout).unwrap();
            let from_lean: Vec<(usize, usize)> = out
                .lines()
                .map(|l| {
                    let (i, s) = l.split_once(' ').unwrap();
                    (i.parse().unwrap(), s.parse().unwrap())
                })
                .collect();
            let joined = merged(&a, &b).export();
            let mut from_rust: Vec<(usize, usize)> = joined
                .entries
                .iter()
                .map(|e| (rank(&ids, &e.id()), rank(&signatures, &e.signature.bytes().to_vec())))
                .collect();
            from_rust.sort_unstable();
            assert_eq!(from_rust, from_lean, "case {case}: the Rust merge left the model\n{input}");
        }
        assert!(presences > 100, "only {presences} presences: too few to test the compaction");
    }
}
