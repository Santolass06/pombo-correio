use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result, bail};
use pombo_correio_core::{
    family::{Action, Asked, Key, FamilyKey, Matured, EntryId, Fingerprint, List, Membership, Rigor, Transport},
    root,
    identity::PublicIdentity,
};
use serde::{Deserialize, Serialize};

const DAY: u64 = 24 * 60 * 60;
pub(crate) const LIST_LIMIT: u64 = 16 << 20;
const SAVE_SEEN: u64 = 60 * 60;
pub const REMOVAL_WAIT: Duration = Duration::from_secs(pombo_correio_core::family::TWO_DAYS);

pub const PRESENCE_INTERVAL: Duration = Duration::from_secs(7 * 24 * 60 * 60);

pub const FAMILY_FILE: &str = "family.json";
pub const ADMIN_KEY_FILE: &str = "admin-key";
const PIN: &str = "family-root";
const SEAL: &str = "family-seal";

fn seal_key(path: &Path, create: bool) -> Option<[u8; 32]> {
    let file = path.with_file_name(SEAL);
    if let Some(bytes) = crate::disk::read(&file) {
        return bytes.try_into().ok();
    }
    if !create || std::fs::symlink_metadata(&file).is_ok() {
        return None;
    }
    let mut key = [0u8; 32];
    getrandom::fill(&mut key).ok()?;
    crate::disk::write_whole(&file, &key).ok()?;
    Some(key)
}

fn save_merging(path: &Path, state: &State) -> State {
    let _lock = lock_file(path);
    let mut f = merge_with_disk(state, read_from_disk(path), path);
    if f.problem.is_none() && write(path, &f).is_ok() {
        f.seen_saved = f.max_seen;
        f.stamp = stamp(path);
    }
    f
}

fn pin_root(path: &Path, state: &State) {
    let pin = path.with_file_name(PIN);
    if let (Some(list), None) = (&state.list, &state.problem) {
        let root = list.root();
        if read_pin(&pin) != Some(root) {
            let _ = crate::disk::write_whole(&pin, hex::encode(root).as_bytes());
        }
    }
}

fn read_pin(path: &Path) -> Option<Key> {
    let text = crate::disk::read(path)?;
    hex::decode(String::from_utf8(text).ok()?.trim()).ok()?.try_into().ok()
}

#[derive(Default, Clone, Serialize, Deserialize)]
struct Saved {
    list: Option<Transport>,
    renewed: u64,
    max_seen: u64,
    #[serde(default)]
    seen_requests: BTreeMap<String, u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    seal: Option<String>,
}

#[derive(Clone)]
struct State {
    list: Option<List>,
    renewed: u64,
    max_seen: u64,
    seen_saved: u64,
    seen_requests: BTreeMap<EntryId, u64>,
    problem: Option<String>,
    sealed_on_disk: bool,
    stamp: Option<Stamp>,
}

impl State {
    fn empty() -> Self {
        Self {
            list: None,
            renewed: 0,
            max_seen: 0,
            seen_saved: 0,
            seen_requests: BTreeMap::new(),
            problem: None,
            sealed_on_disk: false,
            stamp: None,
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
struct Stamp {
    size: u64,
    changed: Option<SystemTime>,
    #[cfg(unix)]
    no: u64,
}

fn stamp(path: &Path) -> Option<Stamp> {
    let m = std::fs::symlink_metadata(path).ok()?;
    Some(Stamp {
        size: m.len(),
        changed: m.modified().ok(),
        #[cfg(unix)]
        no: std::os::unix::fs::MetadataExt::ino(&m),
    })
}

fn lock_file(path: &Path) -> Option<std::fs::File> {
    let lock_path = path.with_extension("lock");
    let f = pombo_correio_core::regular::open_with(&lock_path, std::fs::OpenOptions::new().create(true).truncate(false).write(true)).ok()?;
    f.lock().ok()?;
    Some(f)
}

fn merge_with_disk(memory: &State, disk: State, path: &Path) -> State {
    let mut f = disk;
    if f.problem.is_some() {
        return f;
    }
    if f.list.is_none() && memory.list.is_some() && std::fs::symlink_metadata(path.with_file_name(PIN)).is_ok() {
        f.list.clone_from(&memory.list);
        f.renewed = memory.renewed;
        f.seen_requests = memory.seen_requests.clone();
    }
    if let (Some(m), Some(d)) = (&memory.list, &mut f.list)
        && m.root() == d.root()
        && d.merge(m).is_ok()
    {
        f.renewed = f.renewed.max(memory.renewed);
        for (id, t) in &memory.seen_requests {
            f.seen_requests.entry(*id).and_modify(|v| *v = (*v).min(*t)).or_insert(*t);
        }
    }
    f.max_seen = f.max_seen.max(memory.max_seen);
    f
}

fn read_from_disk(path: &Path) -> State {
    let stamp = stamp(path);
    let bytes = crate::disk::read_with_limit(path, LIST_LIMIT);
    State { stamp, ..interpret(path, std::fs::symlink_metadata(path).is_ok(), bytes) }
}

fn interpret(path: &Path, exists: bool, bytes: Option<Vec<u8>>) -> State {
    let parsed: Option<Saved> = bytes.and_then(|b| serde_json::from_slice(&b).ok());
    let mut problem = (exists && parsed.is_none()).then(|| {
        format!("could not read {}: nothing is sent or received until it can be read or this device leaves the family", path.display())
    });
    let not_followed = |why: &str| {
        format!("{} {why}: not followed; to start over, move it away", path.display())
    };
    let pin_path = path.with_file_name(PIN);
    let pin_exists = std::fs::symlink_metadata(&pin_path).is_ok();
    let pin = read_pin(&pin_path);
    let admin_root = admin_key_root(&path.with_file_name(ADMIN_KEY_FILE));
    if pin_exists && pin.is_none() && admin_root.is_none() && problem.is_none() {
        problem = Some(not_followed("has a damaged family pin"));
    }
    let key_root = admin_root.or(pin);
    let g = parsed.unwrap_or_default();
    let mut list = None;
    let mut sealed = false;
    let mut renewed = g.renewed;
    let mut max_seen = g.max_seen;
    if let Some(t) = g.list {
        let seal = g.seal.as_deref().and_then(pombo_correio_core::b64::decode).and_then(|b| <[u8; 32]>::try_from(b).ok());
        let (imported, verified) = match (seal_key(path, false), seal) {
            (Some(key), Some(seal)) => match pombo_correio_core::family::unseal(&key, t, renewed, max_seen, &g.seen_requests, &seal) {
                Ok(verified) => (List::import_verified(verified), true),
                Err(t) => (List::import_counting(t, Rigor::WhatCounts), false),
            },
            _ => (List::import_counting(t, Rigor::WhatCounts), false),
        };
        sealed = verified;
        if !sealed {
            renewed = 0;
            max_seen = 0;
        }
        match imported {
            Err(_) => problem = Some(not_followed("is not a readable list")),
            Ok((l, _)) if l.admins(&Matured::new()).is_empty() => {
                problem = Some(not_followed("has a list without admins"));
            }
            Ok((l, _)) if key_root.is_some_and(|r| r != l.root()) => {
                problem = Some(not_followed("belongs to another family, not the one this device pinned when joining"));
            }
            Ok((l, discarded)) => {
                if discarded > 0 {
                    problem = Some(format!(
                        "{} has acts that do not apply ({discarded}): the rest is followed, without writing over it \
                         (repair it in the Family tab, or with pombo family repair)",
                        path.display()
                    ));
                }
                list = Some(l);
            }
        }
    }
    let seen_requests = if sealed {
        g.seen_requests
            .iter()
            .filter_map(|(id, t)| Some((hex::decode(id).ok()?.try_into().ok()?, *t)))
            .collect()
    } else {
        BTreeMap::new()
    };
    State {
        list,
        renewed,
        max_seen,
        seen_saved: max_seen,
        seen_requests,
        problem,
        sealed_on_disk: sealed,
        stamp: None,
    }
}

impl State {
    fn saved(&self) -> Saved {
        Saved {
            list: self.list.as_ref().map(List::export),
            renewed: self.renewed,
            max_seen: self.max_seen,
            seen_requests: self.seen_requests.iter().map(|(id, t)| (hex::encode(id), *t)).collect(),
            seal: None,
        }
    }

    fn see_requests(&mut self, now: u64) {
        let Some(list) = &self.list else { return };
        let waiting: BTreeSet<EntryId> = list.waits().into_iter().map(|w| w.id).collect();
        self.seen_requests.retain(|id, _| waiting.contains(id));
        for id in waiting {
            self.seen_requests.entry(id).or_insert(now);
        }
    }

    fn renew_if(&mut self, before: &std::collections::BTreeSet<EntryId>, now: u64) {
        let Some(list) = &self.list else { return };
        let new_ones = list.ids().difference(before).copied().collect();
        if list.renews(&new_ones, &self.matured(now)) {
            self.renewed = now;
        }
    }

    fn matured(&self, now: u64) -> Matured {
        let waits = self.list.iter().flat_map(List::waits);
        waits.filter(|w| self.seen_requests.get(&w.id).is_some_and(|seen| now >= seen.saturating_add(w.seconds))).map(|w| w.id).collect()
    }

    fn now(&mut self, system: u64) -> u64 {
        self.max_seen = self.max_seen.max(system);
        self.max_seen
    }

    fn up_to_date(&self, now: u64) -> bool {
        let Some(list) = &self.list else { return false };
        match list.validity_days(&self.matured(now)) {
            None => true,
            Some(days) => now.saturating_sub(self.renewed) <= u64::from(days) * DAY,
        }
    }
}

fn readable_again(bytes: &[u8]) -> Result<()> {
    if bytes.len() as u64 > LIST_LIMIT {
        bail!("the family list would grow too large to read");
    }
    Ok(())
}

fn write(path: &Path, state: &State) -> Result<()> {
    let mut saved = state.saved();
    if let (Some(t), Some(key)) = (&saved.list, seal_key(path, true)) {
        saved.seal = Some(pombo_correio_core::b64::encode(&pombo_correio_core::family::seal(
            &key,
            t,
            saved.renewed,
            saved.max_seen,
            &saved.seen_requests,
        )));
    }
    let bytes = serde_json::to_vec_pretty(&saved)?;
    readable_again(&bytes)?;
    crate::disk::write_whole(path, &bytes).with_context(|| format!("could not save {}", path.display()))
}

pub(crate) fn clock() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

pub struct Family {
    path: Option<PathBuf>,
    state: Mutex<State>,
    recognition: Mutex<Recognition>,
    changes: tokio::sync::watch::Sender<()>,
    pub(crate) beacons: crate::beacon::Beacons,
}

#[derive(Default)]
struct Recognition {
    accepted: bool,
    rejections: BTreeSet<Fingerprint>,
}

impl Family {
    pub fn load(path: PathBuf) -> Self {
        let mut state = read_from_disk(&path);
        let before = state.seen_requests.clone();
        state.see_requests(state.max_seen.max(clock()));
        if state.problem.is_none()
            && (state.seen_requests != before || (!state.sealed_on_disk && state.list.is_some()))
        {
            state = save_merging(&path, &state);
        }
        pin_root(&path, &state);
        Self {
            beacons: crate::beacon::Beacons::load(path.with_file_name("relay-beacons.json")),
            path: Some(path),
            state: Mutex::new(state),
            recognition: Default::default(),
            changes: Default::default(),
        }
    }

    pub fn changes(&self) -> tokio::sync::watch::Receiver<()> {
        self.changes.subscribe()
    }

    fn replace(&self, state: &mut State, new: State) {
        let changed = state.list.as_ref().map(List::ids) != new.list.as_ref().map(List::ids);
        *state = new;
        if changed {
            self.changes.send_replace(());
        }
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        let mut g = self.state.lock().unwrap();
        if let Some(c) = &self.path
            && stamp(c) != g.stamp
        {
            let _lock = lock_file(c);
            let disk = read_from_disk(c);
            let no_disk = disk.list.as_ref().map(List::ids);
            let mut f = merge_with_disk(&g, disk, c);
            let changed = f.list.as_ref().map(List::ids) != no_disk;
            if f.problem.is_none() && (changed || (!f.sealed_on_disk && f.list.is_some())) && write(c, &f).is_ok() {
                f.seen_saved = f.max_seen;
                f.stamp = stamp(c);
            }
            self.replace(&mut g, f);
        }
        g
    }

    pub fn repair(&self) -> Result<PathBuf> {
        let path = self.path.as_ref().context("this family has no file")?;
        let mut g = self.state.lock().unwrap();
        let _lock = lock_file(path);
        let read_back = stamp(path);
        let bytes = crate::disk::read_with_limit(path, LIST_LIMIT);
        let exists = read_back.is_some();
        let parsed = State { stamp: read_back, ..interpret(path, exists, bytes.clone()) };
        if parsed.problem.is_none() || parsed.list.is_none() {
            let why = parsed.problem.clone().unwrap_or_else(|| "there is nothing to repair".into());
            *g = parsed;
            bail!("{why}");
        }
        let original = bytes.context("the file disappeared in the meantime")?;
        let instant = clock();
        let copy = (0..100)
            .map(|i| match i {
                0 => path.with_file_name(format!("{FAMILY_FILE}.broken-{instant}")),
                _ => path.with_file_name(format!("{FAMILY_FILE}.broken-{instant}-{i}")),
            })
            .find(|c| std::fs::symlink_metadata(c).is_err())
            .context("there are already too many damaged copies beside it")?;
        crate::disk::save_new(&copy, &original).with_context(|| format!("could not save {}", copy.display()))?;
        let mut clean = State { problem: None, ..parsed };
        write(path, &clean)?;
        if let Some(list) = &clean.list {
            let pin = path.with_file_name(PIN);
            if read_pin(&pin) != Some(list.root()) {
                crate::disk::write_whole(&pin, hex::encode(list.root()).as_bytes())
                    .with_context(|| format!("could not save {}", pin.display()))?;
            }
        }
        clean.seen_saved = clean.max_seen;
        clean.stamp = stamp(path);
        self.replace(&mut g, clean);
        Ok(copy)
    }

    pub fn none() -> Self {
        Self { path: None, state: Mutex::new(State::empty()), recognition: Default::default(), changes: Default::default(), beacons: crate::beacon::Beacons::none() }
    }

    pub fn problem(&self) -> Option<String> {
        self.state().problem.clone()
    }

    fn exchange(&self, state: &mut State, new: State) -> Result<()> {
        if let Some(problem) = &state.problem {
            bail!("{problem}; it is not written over");
        }
        let mut new = new;
        if let Some(path) = &self.path {
            let _lock = lock_file(path);
            if stamp(path) != state.stamp {
                new = merge_with_disk(&new, read_from_disk(path), path);
                if let Some(problem) = new.problem.clone() {
                    self.replace(state, new);
                    bail!("{problem}; it is not written over");
                }
                if new.list.is_none() {
                    self.replace(state, new);
                    bail!("this device left the family");
                }
                let now = new.max_seen;
                new.see_requests(now);
            }
            write(path, &new)?;
            new.stamp = stamp(path);
        }
        let new = State { seen_saved: new.max_seen, ..new };
        self.replace(state, new);
        Ok(())
    }

    pub fn recognized(&self) {
        self.recognition.lock().unwrap().accepted = true;
    }

    pub fn does_not_recognize_me(&self, who: &PublicIdentity) {
        self.recognition.lock().unwrap().rejections.insert(who.fingerprint());
    }

    pub fn unknown(&self, me: &PublicIdentity) -> bool {
        let Some(list) = self.list() else { return false };
        let others = list.members(&self.matured()).keys().filter(|i| **i != me.fingerprint()).count();
        let r = self.recognition.lock().unwrap();
        !r.accepted && others > 0 && r.rejections.len() >= others.min(2)
    }

    pub fn leave(&self, admin_path: &Path) -> Result<()> {
        if let (Some(key), Some(list)) = (self.my_key(admin_path), self.list())
            && list.admins(&self.matured()).contains_key(&key.public())
        {
            bail!("this device administers the family: it is removed with the root, it does not leave");
        }
        let mut state = self.state();
        if state.list.is_none() && state.problem.is_none() {
            bail!("this device is not in any family");
        }
        if let Some(path) = &self.path {
            let _lock = lock_file(path);
            let suffix = format!(".left-{}", clock());
            for c in [path.with_file_name(PIN), admin_path.to_path_buf(), previous(admin_path), path.clone()] {
                if std::fs::symlink_metadata(&c).is_ok() {
                    pombo_correio_core::regular::set_aside(&c, &suffix)
                        .with_context(|| format!("could not set aside {}", c.display()))?;
                }
            }
        }
        self.replace(&mut state, State::empty());
        *self.recognition.lock().unwrap() = Recognition::default();
        Ok(())
    }

    pub fn membership(&self, who: &PublicIdentity) -> Result<Membership> {
        self.membership_at(who, clock())
    }

    fn membership_at(&self, who: &PublicIdentity, system: u64) -> Result<Membership> {
        let mut state = self.state();
        let now = state.now(system);
        if now >= state.seen_saved.saturating_add(SAVE_SEEN) && state.list.is_some() {
            let new = state.clone();
            let _ = self.exchange(&mut state, new);
        }
        let Some(list) = &state.list else {
            return match &state.problem {
                Some(problem) => Err(anyhow::anyhow!("{problem}")),
                None => Ok(Membership::Outsider),
            };
        };
        Ok(match list.membership(&who.fingerprint(), &state.matured(now)) {
            Membership::Member { .. } if !state.up_to_date(now) => Membership::Outsider,
            p => p,
        })
    }

    pub fn follow(&self, list: List) -> Result<()> {
        self.follow_at(list, clock())
    }

    fn follow_at(&self, list: List, system: u64) -> Result<()> {
        *self.recognition.lock().unwrap() = Recognition::default();
        let mut state = self.state();
        if state.list.is_some() {
            bail!("this device is already in a family");
        }
        if list.admins(&Matured::new()).is_empty() {
            bail!("the list has no admin appointed by the root");
        }
        if let (Some(path), None) = (&self.path, &state.problem) {
            set_aside_another_family(&path.with_file_name(ADMIN_KEY_FILE), &list.root())?;
            crate::disk::write_whole(&path.with_file_name(PIN), hex::encode(list.root()).as_bytes())
                .context("could not pin the family root")?;
        }
        let now = state.now(system);
        let already_there = list.waits().into_iter().map(|w| (w.id, w.when.min(now))).collect();
        let mut new = State { list: Some(list), renewed: now, seen_requests: already_there, ..state.clone() };
        new.see_requests(now);
        self.exchange(&mut state, new)
    }

    pub fn merge(&self, list: &List) -> Result<usize> {
        self.merge_at(list, clock())
    }

    fn merge_at(&self, list: &List, system: u64) -> Result<usize> {
        let mut state = self.state();
        let Some(current) = &state.list else { bail!("this device is not in any family") };
        let before = current.ids();
        let mut merged = current.clone();
        let new_ones = merged.merge(list)?;
        if new_ones > 0 {
            let mut new = State { list: Some(merged), ..state.clone() };
            let now = new.now(system);
            new.see_requests(now);
            new.renew_if(&before, now);
            self.exchange(&mut state, new)?;
        }
        Ok(new_ones)
    }

    pub fn presence(&self, admin_path: &Path) -> Result<bool> {
        self.presence_at(admin_path, clock())
    }

    fn presence_at(&self, admin_path: &Path, system: u64) -> Result<bool> {
        let Some(list) = self.list() else { return Ok(false) };
        let Some(key) = load_admin_key(admin_path, &list.root()) else { return Ok(false) };
        let me = key.public();
        let matured = {
            let mut e = self.state();
            let now = e.now(system);
            e.matured(now)
        };
        if !list.admins(&matured).contains_key(&me) {
            return Ok(false);
        }
        if list.last_presence(&me).is_some_and(|t| system < t.saturating_add(PRESENCE_INTERVAL.as_secs())) {
            return Ok(false);
        }
        self.sign_at(&key, Action::Presence, system)?;
        Ok(true)
    }

    pub fn list(&self) -> Option<List> {
        self.state().list.clone()
    }

    pub fn expired(&self) -> bool {
        self.expired_at(clock())
    }

    fn expired_at(&self, system: u64) -> bool {
        let mut state = self.state();
        let now = state.now(system);
        state.list.is_some() && !state.up_to_date(now)
    }

    pub fn remaining(&self) -> Option<Duration> {
        let mut state = self.state();
        let now = state.now(clock());
        let days = state.list.as_ref()?.validity_days(&state.matured(now))?;
        let end = state.renewed.saturating_add(u64::from(days) * DAY);
        Some(Duration::from_secs(end.saturating_sub(now)))
    }
}

pub struct Founding {
    root: FamilyKey,
    admin: FamilyKey,
    list: List,
}

impl Founding {
    pub fn new(me: &PublicIdentity) -> Result<Self> {
        let root = FamilyKey::generate();
        let admin = FamilyKey::generate();
        let name = crate::displayable(&me.label);
        let mut list = List::new(root.public_key());
        let now = clock();
        list.sign(
            &root,
            Action::Appoint {
                admin: admin.public(),
                name: name.clone(),
                device: Some(me.fingerprint()),
            },
            now,
        )?;
        list.sign(
            &admin,
            Action::Enroll {
                fingerprint: me.fingerprint(),
                name,
            },
            now,
        )?;
        Ok(Self { root, admin, list })
    }

    pub fn root(&self) -> &FamilyKey {
        &self.root
    }
}

const ADMIN_FORMAT: &str = "pombo-admin-key-v2";
const PREVIOUS: &str = ".prev";

#[derive(Serialize, Deserialize)]
struct AdminKeyFile {
    format: String,
    #[serde(with = "pombo_correio_core::b64::array")]
    root: Key,
    #[serde(with = "pombo_correio_core::b64::array")]
    public: Key,
    #[serde(with = "pombo_correio_core::b64::array")]
    key: [u8; 32],
}

fn previous(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(PREVIOUS);
    name.into()
}

fn read_admin_key(path: &Path) -> Option<(Key, FamilyKey)> {
    let a: AdminKeyFile = serde_json::from_slice(&crate::disk::read(path)?).ok()?;
    let key = FamilyKey::from_bytes(a.key);
    (a.format == ADMIN_FORMAT && key.public() == a.public).then_some((a.root, key))
}

fn read_admin_key_or_previous(path: &Path) -> Option<(Key, FamilyKey)> {
    read_admin_key(path).or_else(|| read_admin_key(&previous(path)))
}

fn set_aside_another_family(admin_path: &Path, root: &Key) -> Result<()> {
    let pin = admin_path.with_file_name(PIN);
    let suffix = format!(".other-{}", clock());
    let older = previous(admin_path);
    let older_root = read_admin_key(&older).map(|(root, _)| root);
    let current_root = read_admin_key(admin_path).map(|(root, _)| root);
    for (c, kept) in [(pin.clone(), read_pin(&pin)), (admin_path.to_path_buf(), current_root), (older, older_root)] {
        if std::fs::symlink_metadata(&c).is_err() || kept == Some(*root) {
            continue;
        }
        pombo_correio_core::regular::set_aside(&c, &suffix)
            .with_context(|| format!("could not set aside {}", c.display()))?;
    }
    Ok(())
}

fn admin_key_root(path: &Path) -> Option<Key> {
    read_admin_key_or_previous(path).map(|(root, _)| root)
}

pub fn load_admin_key(path: &Path, root: &Key) -> Option<FamilyKey> {
    read_admin_key_or_previous(path).and_then(|(r, key)| (r == *root).then_some(key))
}

pub fn save_admin_key(path: &Path, root: &Key, key: &FamilyKey) -> Result<()> {
    let kept = AdminKeyFile { format: ADMIN_FORMAT.into(), root: *root, public: key.public(), key: key.bytes() };
    if read_admin_key(path).is_some() {
        let bytes = crate::disk::read(path).context("the admin key disappeared while saving")?;
        crate::disk::write_whole(&previous(path), &bytes)
            .with_context(|| format!("could not keep {}", previous(path).display()))?;
    }
    crate::disk::write_whole(path, &serde_json::to_vec_pretty(&kept)?)
        .with_context(|| format!("could not save {}", path.display()))
}

pub fn save_encrypted_root(path: &Path, key: &FamilyKey, password: &str) -> Result<()> {
    crate::disk::save_new(path, &root::encrypt(key, password)).map_err(|e| {
        if e.kind() == std::io::ErrorKind::AlreadyExists {
            anyhow::anyhow!("{} already exists; choose another name", path.display())
        } else {
            anyhow::Error::new(e).context(format!("could not save {}", path.display()))
        }
    })
}

impl Family {
    pub fn create(&self, founding: Founding, admin_path: &Path) -> Result<()> {
        if let Some(problem) = self.problem() {
            bail!("{problem}; it is not written over");
        }
        if self.state().list.is_some() {
            bail!("this device is already in a family");
        }
        let Founding { root, admin, list } = founding;
        drop(root);
        set_aside_another_family(admin_path, &list.root())?;
        save_admin_key(admin_path, &list.root(), &admin)?;
        self.follow(list).inspect_err(|_| {
            let _ = std::fs::remove_file(admin_path);
        })
    }

    pub fn sign(&self, key: &FamilyKey, action: Action) -> Result<()> {
        self.sign_at(key, action, clock())
    }

    fn sign_at(&self, key: &FamilyKey, action: Action, system: u64) -> Result<()> {
        let mut state = self.state();
        let now = state.now(system);
        let Some(current) = &state.list else { bail!("this device is not in any family") };
        if let Some(why) = current.why_not(&key.public(), &action, &state.matured(now)) {
            bail!("{why}");
        }
        let before = current.ids();
        let mut list = current.clone();
        list.sign(key, action, system)?;
        let mut new = State { list: Some(list), ..state.clone() };
        new.see_requests(now);
        new.renew_if(&before, now);
        self.exchange(&mut state, new)
    }

    pub fn matured(&self) -> Matured {
        let mut state = self.state();
        let now = state.now(clock());
        state.matured(now)
    }

    pub fn missing(&self, id: &EntryId) -> Option<Duration> {
        let mut state = self.state();
        let now = state.now(clock());
        let seen = *state.seen_requests.get(id)?;
        let wait = state.list.as_ref()?.waits().into_iter().find(|w| w.id == *id)?;
        let end = seen.saturating_add(wait.seconds);
        Some(Duration::from_secs(end.saturating_sub(now)))
    }

    pub fn at_relay(&self, admin_path: &Path, unless: Option<&crate::relayed::Version>) -> Option<(crate::relayed::Version, crate::relayed::FamilyAtRelay)> {
        let list = self.list()?;
        let key = load_admin_key(admin_path, &list.root())?;
        let matured = self.matured();
        let leads = list.admins(&matured).contains_key(&key.public());
        if !leads && !list.requests(&matured).iter().any(|r| r.asked == Asked::TakingOver && r.author == key.public() && !r.cancelled) {
            return None;
        }
        let version = crate::relayed::roster_version(&list, &matured);
        if unless == Some(&version) {
            return None;
        }
        Some((version, crate::relayed::FamilyAtRelay::new(&list, &matured, &key, clock())))
    }

    pub fn relay(&self) -> Option<crate::relayed::RelayAt> {
        let place = self.list()?.relay(&self.matured())?;
        crate::relay_link::named(place.fingerprint, place.domain.clone());
        Some(crate::relayed::RelayAt { address: place.socket()?, fingerprint: place.fingerprint })
    }

    pub fn is_root(&self, key: &Key) -> bool {
        self.state().list.as_ref().is_some_and(|l| &l.root() == key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pombo_correio_core::{
        family::{Action, FamilyKey},
        identity::Identity,
    };

    struct Setup {
        root: FamilyKey,
        admin: FamilyKey,
        list: List,
        tablet: PublicIdentity,
    }

    fn setup() -> Setup {
        let root = FamilyKey::generate();
        let admin = FamilyKey::generate();
        let tablet = Identity::generate("Tablet").public();
        let mut list = List::new(root.public_key());
        list.sign(&root, Action::Appoint { admin: admin.public(), name: "A".into(), device: None }, 0).unwrap();
        list.sign(&admin, Action::Enroll { fingerprint: tablet.fingerprint(), name: "Tablet".into() }, 0).unwrap();
        Setup { root, admin, list, tablet }
    }

    const T0: u64 = 4_000_000_000;

    fn with_presence(f: &Family, admin: &FamilyKey, when: u64) -> List {
        let mut l = f.list().unwrap();
        l.sign(admin, Action::Presence, when).unwrap();
        l
    }

    #[test]
    fn create_saves_the_admin_key_and_the_list_and_only_once() {
        let d = std::env::temp_dir().join(format!("pombo-criar-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let me = Identity::generate("Laptop").public();
        let f = Family::load(d.join(FAMILY_FILE));
        let founding = Founding::new(&me).unwrap();
        let root = founding.root().public();
        let secret_value = hex::encode(founding.root().bytes());
        f.create(founding, &d.join(ADMIN_KEY_FILE)).unwrap();

        let reopened = Family::load(d.join(FAMILY_FILE));
        assert!(matches!(reopened.membership(&me).unwrap(), Membership::Member { .. }));
        assert!(reopened.is_root(&root));
        assert!(!reopened.is_root(&FamilyKey::generate().public()));
        let admin = load_admin_key(&d.join(ADMIN_KEY_FILE), &root).unwrap();
        assert!(reopened.list().unwrap().admins(&Matured::new()).contains_key(&admin.public()));
        assert!(load_admin_key(&d.join(ADMIN_KEY_FILE), &[0; 32]).is_none());
        for file in std::fs::read_dir(&d).unwrap() {
            let bytes = std::fs::read(file.unwrap().path()).unwrap();
            assert!(!String::from_utf8_lossy(&bytes).contains(&secret_value));
        }
        let before = std::fs::read(d.join(ADMIN_KEY_FILE)).unwrap();
        assert!(reopened.create(Founding::new(&me).unwrap(), &d.join(ADMIN_KEY_FILE)).is_err());
        assert_eq!(std::fs::read(d.join(ADMIN_KEY_FILE)).unwrap(), before);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_broken_entry_in_the_file_warns_and_is_not_overwritten() {
        let d = std::env::temp_dir().join(format!("pombo-damaged-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let mut m = setup();
        m.list
            .sign(&m.admin, Action::Revoke { fingerprint: m.tablet.fingerprint(), name: "Tablet".into() }, 0)
            .unwrap();
        let f = Family::load(d.join(FAMILY_FILE));
        f.follow_at(m.list, T0).unwrap();
        let path = d.join(FAMILY_FILE);
        let mut g: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        let i = g["list"]["entries"]
            .as_array()
            .unwrap()
            .iter()
            .position(|a| a["body"].as_str().unwrap().contains("\"revoke\""))
            .unwrap();
        let written = g["list"]["entries"][i]["signature"].as_str().unwrap().to_string();
        let swapped = format!("{}{}", if written.starts_with('0') { '1' } else { '0' }, &written[1..]);
        g["list"]["entries"][i]["signature"] = swapped.into();
        std::fs::write(&path, serde_json::to_vec(&g).unwrap()).unwrap();
        let before = std::fs::read(&path).unwrap();

        let reopened = Family::load(path.clone());
        assert!(reopened.problem().is_some_and(|p| p.contains("do not apply")));
        let _ = reopened.membership_at(&m.tablet, T0 + 10 * DAY);
        assert!(reopened.merge_at(&with_presence(&reopened, &m.admin, 1), T0 + 10 * DAY).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), before);

        let copy = reopened.repair().unwrap();
        assert_eq!(std::fs::read(&copy).unwrap(), before);
        let copy_name = copy.file_name().unwrap().to_string_lossy().into_owned();
        assert!(copy_name.strip_prefix("family.json.broken-").is_some_and(|n| n.chars().all(|c| c.is_ascii_digit())), "{copy_name}");
        assert!(reopened.problem().is_none());
        reopened.merge_at(&with_presence(&reopened, &m.admin, 1), T0 + 11 * DAY).unwrap();
        assert!(Family::load(path).problem().is_none());
        assert!(reopened.repair().is_err(), "there is nothing to repair");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn two_processes_on_the_same_file_do_not_lose_each_others_entries() {
        let d = dir("two-processes");
        let m = setup();
        let path = d.join(FAMILY_FILE);
        let app = Family::load(path.clone());
        app.follow_at(m.list.clone(), T0).unwrap();
        assert!(matches!(app.membership_at(&m.tablet, T0).unwrap(), Membership::Member { .. }));
        let terminal = Family::load(path.clone());
        terminal
            .sign_at(&m.admin, Action::Revoke { fingerprint: m.tablet.fingerprint(), name: "Tablet".into() }, T0 + 1)
            .unwrap();
        assert_eq!(app.membership_at(&m.tablet, T0 + 2).unwrap(), Membership::Revoked);
        app.sign_at(&m.admin, Action::Validity { days: Some(30) }, T0 + 3).unwrap();
        assert_eq!(Family::load(path.clone()).membership_at(&m.tablet, T0 + 4).unwrap(), Membership::Revoked);
        let old = Family::load(path.clone());
        app.sign_at(&m.admin, Action::Validity { days: Some(365) }, T0 + 5).unwrap();
        old.sign_at(&m.admin, Action::Presence, T0 + 6).unwrap();
        let read_back = Family::load(path).list().unwrap();
        assert_eq!(read_back.validity_days(&Matured::new()), Some(365), "the app's validity was lost");
        assert_eq!(read_back.last_presence(&m.admin.public()), Some(T0 + 6));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn unknown_only_without_any_member_that_exchanges() {
        let m = setup();
        let me = Identity::generate("Eu").public();
        let other = Identity::generate("Other").public();
        let mut list = m.list.clone();
        for who in [&me, &other] {
            list.sign(&m.admin, Action::Enroll { fingerprint: who.fingerprint(), name: "x".into() }, 0).unwrap();
        }
        let f = Family::none();
        f.follow_at(list, T0).unwrap();
        f.does_not_recognize_me(&m.tablet);
        assert!(!f.unknown(&me), "only one, with two other members");
        f.does_not_recognize_me(&other);
        assert!(f.unknown(&me));
        f.recognized();
        assert!(!f.unknown(&me), "a member exchanged");
        let alone = Family::none();
        alone.follow_at(m.list, T0).unwrap();
        assert!(!alone.unknown(&m.tablet), "unknown with no other member to recognise it");
    }

    #[test]
    fn a_device_outside_any_family_or_in_one_that_never_expires_has_not_expired() {
        assert!(!Family::none().expired());
        let f = Family::none();
        f.follow_at(setup().list, T0).unwrap();
        assert!(!f.expired());
        let m = setup();
        let mut monthly = m.list;
        monthly.sign(&m.admin, Action::Validity { days: Some(30) }, 0).unwrap();
        let long_ago = Family::none();
        long_ago.follow_at(monthly, 1_000_000_000).unwrap();
        assert!(long_ago.expired(), "renewed in 2001 for 30 days and still valid");
    }

    #[test]
    fn a_request_seen_more_than_48_hours_ago_has_matured_by_the_system_clock() {
        let m = setup();
        let other = FamilyKey::generate();
        let mut list = m.list;
        list.sign(&m.root, Action::Appoint { admin: other.public(), name: "O".into(), device: None }, 0).unwrap();
        let id = list.sign(&other, Action::RequestRemoval { admin: m.admin.public(), name: "A".into(), keep: vec![] }, 0).unwrap().id();
        let f = Family::none();
        f.follow_at(list, 1_000_000_000).unwrap();
        assert!(f.matured().contains(&id));
    }

    #[test]
    fn this_devices_admin_key_names_its_family_without_a_pinned_root() {
        let d = dir("admin-key-root");
        let path = d.join(FAMILY_FILE);
        Family::load(path.clone()).create(Founding::new(&Identity::generate("Laptop").public()).unwrap(), &d.join(ADMIN_KEY_FILE)).unwrap();
        assert!(std::fs::remove_file(d.join(PIN)).is_ok());
        let mut g: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        g["list"] = serde_json::to_value(setup().list.export()).unwrap();
        assert!(g.as_object_mut().unwrap().remove("seal").is_some());
        std::fs::write(&path, serde_json::to_vec(&g).unwrap()).unwrap();
        let problem = Family::load(path).problem().unwrap_or_default();
        assert!(problem.contains("another family"), "{problem}");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn merging_a_list_with_nothing_new_leaves_the_file_alone() {
        let d = dir("merge-nothing");
        let m = setup();
        let path = d.join(FAMILY_FILE);
        let f = Family::load(path.clone());
        f.follow_at(m.list.clone(), T0).unwrap();
        let before = std::fs::read(&path).unwrap();
        assert_eq!(f.merge_at(&m.list, T0 + 1).unwrap(), 0);
        assert_eq!(std::fs::read(&path).unwrap(), before);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn what_was_read_is_kept_with_the_stamp_of_its_file_so_it_is_not_read_again() {
        let d = dir("read-stamp");
        let m = setup();
        let path = d.join(FAMILY_FILE);
        let f = Family::load(path.clone());
        f.follow_at(m.list, T0).unwrap();
        let of_the_file = stamp(&path);
        assert!(of_the_file.is_some());
        assert!(read_from_disk(&path).stamp == of_the_file);
        f.state.lock().unwrap().stamp = None;
        f.repair().unwrap_err();
        assert!(f.state.lock().unwrap().stamp == of_the_file);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_save_from_a_stale_state_keeps_what_another_process_wrote_since() {
        let d = dir("stale-save");
        let m = setup();
        let path = d.join(FAMILY_FILE);
        let app = Family::load(path.clone());
        app.follow_at(m.list.clone(), T0).unwrap();
        let terminal = Family::load(path.clone());
        app.sign_at(&m.admin, Action::Enroll { fingerprint: [1; 32], name: "Phone".into() }, T0 + 1).unwrap();
        let mut stale = terminal.state.lock().unwrap();
        let mut list = stale.list.clone().unwrap();
        list.sign(&m.admin, Action::Enroll { fingerprint: [2; 32], name: "Watch".into() }, T0 + 2).unwrap();
        let new = State { list: Some(list), ..stale.clone() };
        terminal.exchange(&mut stale, new).unwrap();
        drop(stale);
        let members = Family::load(path).list().unwrap().members(&Matured::new());
        assert!(members.contains_key(&[1; 32]), "the other process's act was written over");
        assert!(members.contains_key(&[2; 32]));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_vanishing_file_does_not_take_the_list_but_leaving_does() {
        let d = dir("desaparece");
        let m = setup();
        let path = d.join(FAMILY_FILE);
        let app = Family::load(path.clone());
        app.follow_at(m.list.clone(), T0).unwrap();
        std::fs::remove_file(&path).unwrap();
        app.sign_at(&m.admin, Action::Validity { days: Some(30) }, T0 + 1).unwrap();
        let read_back = Family::load(path.clone()).list().expect("the list was lost");
        assert!(matches!(read_back.membership(&m.tablet.fingerprint(), &Matured::new()), Membership::Member { .. }));
        let other = Family::load(path.clone());
        other.leave(&d.join(ADMIN_KEY_FILE)).unwrap();
        assert!(app.sign_at(&m.admin, Action::Validity { days: Some(90) }, T0 + 2).is_err());
        assert!(!path.exists(), "the family came back after leaving");
        assert!(app.list().is_none());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn an_old_snapshot_written_over_is_healed_on_read() {
        let d = dir("curar");
        let m = setup();
        let path = d.join(FAMILY_FILE);
        let app = Family::load(path.clone());
        app.follow_at(m.list.clone(), T0).unwrap();
        let before = std::fs::read(&path).unwrap();
        app.sign_at(&m.admin, Action::Revoke { fingerprint: m.tablet.fingerprint(), name: "Tablet".into() }, T0 + 1)
            .unwrap();
        std::fs::write(&path, before).unwrap();
        let an_hour_ago = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
        std::fs::OpenOptions::new().write(true).open(&path).unwrap().set_modified(an_hour_ago).unwrap();
        assert_eq!(app.membership_at(&m.tablet, T0 + 2).unwrap(), Membership::Revoked);
        assert_eq!(Family::load(path).membership_at(&m.tablet, T0 + 3).unwrap(), Membership::Revoked);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_wait_for_a_request_that_arrives_in_the_file_is_saved_on_open() {
        let d = dir("request-in-the-file");
        let m = setup();
        let other = FamilyKey::generate();
        let path = d.join(FAMILY_FILE);
        let f = Family::load(path.clone());
        f.follow_at(m.list, T0).unwrap();
        f.sign_at(
            &m.root,
            Action::Appoint {
                admin: other.public(),
                name: "O".into(),
                device: None,
            },
            T0,
        )
        .unwrap();
        f.sign_at(
            &other,
            Action::RequestRemoval {
                admin: m.admin.public(),
                name: "A".into(),
                keep: vec![],
            },
            T0,
        )
        .unwrap();
        let mut g: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert!(g.as_object_mut().unwrap().remove("seen_requests").is_some());
        std::fs::write(&path, serde_json::to_vec(&g).unwrap()).unwrap();

        let seen = |path: &Path| -> Option<u64> {
            let g: serde_json::Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
            g["seen_requests"].as_object()?.values().next()?.as_u64()
        };
        drop(Family::load(path.clone()));
        let first = seen(&path).expect("opening did not save when the request was seen");
        let file = |path: &Path| {
            #[cfg(unix)]
            return std::os::unix::fs::MetadataExt::ino(&std::fs::metadata(path).unwrap());
            #[cfg(not(unix))]
            return std::fs::read(path).unwrap().len() as u64;
        };
        let before = file(&path);
        drop(Family::load(path.clone()));
        assert_eq!(seen(&path), Some(first));
        assert_eq!(file(&path), before, "opening rewrote the file with nothing new to save");
        assert!(clock() > T0 - 2_500_000_000, "the clock is not the system's");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_removal_wait_counts_on_this_device_and_survives_reopening() {
        let d = std::env::temp_dir().join(format!("pombo-retirada-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let m = setup();
        let root = m.root;
        let other = FamilyKey::generate();
        let f = Family::load(d.join(FAMILY_FILE));
        f.follow_at(m.list, T0).unwrap();
        f.sign_at(
            &root,
            Action::Appoint {
                admin: other.public(),
                name: "O".into(),
                device: None,
            },
            T0,
        )
        .unwrap();
        let ask = Action::RequestRemoval {
            admin: m.admin.public(),
            name: "A".into(),
            keep: vec![],
        };
        f.sign_at(&other, ask.clone(), T0).unwrap();
        assert!(f.sign_at(&other, ask, T0).is_err());
        let admin_of = |f: &Family, t: u64| {
            let mut e = f.state.lock().unwrap();
            let now = e.now(t);
            e.list.as_ref().unwrap().admins(&e.matured(now)).contains_key(&m.admin.public())
        };
        let wait = REMOVAL_WAIT.as_secs();
        assert!(admin_of(&f, T0 + wait - 1));
        let f = Family::load(d.join(FAMILY_FILE));
        assert!(admin_of(&f, T0 + wait - 1));
        assert!(!admin_of(&f, T0 + wait));
        assert_eq!(f.membership_at(&m.tablet, T0 + wait).unwrap(), Membership::Outsider);
        let request = f.list().unwrap().requests(&Matured::new())[0].id;
        f.sign_at(&m.admin, Action::CancelRemoval { request }, T0 + wait).unwrap();
        assert!(admin_of(&f, T0 + wait + 1));
        assert!(matches!(f.membership_at(&m.tablet, T0 + wait + 1).unwrap(), Membership::Member { .. }));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_request_that_arrives_by_merge_counts_from_arrival() {
        let m = setup();
        let other = FamilyKey::generate();
        let mut list = m.list.clone();
        list
            .sign(
                &m.root,
                Action::Appoint {
                    admin: other.public(),
                    name: "O".into(),
                    device: None,
                },
                0,
            )
            .unwrap();
        let f = Family::none();
        f.follow_at(list.clone(), T0).unwrap();
        list
            .sign(
                &other,
                Action::RequestRemoval {
                    admin: m.admin.public(),
                    name: "A".into(),
                    keep: vec![],
                },
                0,
            )
            .unwrap();
        f.state.lock().unwrap().now(T0 + 100 * DAY);
        f.merge(&list).unwrap();
        let id = list.requests(&Matured::new())[0].id;
        assert!(f.missing(&id).unwrap() > REMOVAL_WAIT.checked_sub(Duration::from_secs(60)).unwrap());
    }

    #[test]
    fn a_removed_admin_who_leaves_can_join_another_family() {
        let d = dir("removed-admin");
        let me = Identity::generate("A").public();
        let (root_a, admin_a, admin_other) = (FamilyKey::generate(), FamilyKey::generate(), FamilyKey::generate());
        let mut a = List::new(root_a.public_key());
        a.sign(&root_a, Action::Appoint { admin: admin_a.public(), name: "A".into(), device: Some(me.fingerprint()) }, 1).unwrap();
        a.sign(&admin_a, Action::Enroll { fingerprint: me.fingerprint(), name: "A".into() }, 2).unwrap();
        a.sign(&root_a, Action::Appoint { admin: admin_other.public(), name: "B".into(), device: None }, 3).unwrap();
        let (path, key_path) = (d.join(FAMILY_FILE), d.join(ADMIN_KEY_FILE));
        let f = Family::load(path.clone());
        f.follow(a).unwrap();
        save_admin_key(&key_path, &root_a.public(), &admin_a).unwrap();
        let mut removed = f.list().unwrap();
        removed.sign(&root_a, Action::Remove { admin: admin_a.public(), name: "A".into(), keep: vec![] }, 4).unwrap();
        f.merge(&removed).unwrap();
        f.leave(&key_path).unwrap();
        assert!(!key_path.exists(), "the old admin key stayed in place");

        let (root_b, admin_b) = (FamilyKey::generate(), FamilyKey::generate());
        let mut b = List::new(root_b.public_key());
        b.sign(&root_b, Action::Appoint { admin: admin_b.public(), name: "B".into(), device: None }, 4).unwrap();
        b.sign(&admin_b, Action::Enroll { fingerprint: me.fingerprint(), name: "B".into() }, 5).unwrap();
        f.follow(b).unwrap();
        let reopened = Family::load(path);
        assert!(reopened.problem().is_none(), "{:?}", reopened.problem());
        assert_eq!(reopened.list().unwrap().root(), root_b.public());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn joining_sets_aside_the_pin_and_key_of_another_family() {
        let d = dir("other-pin");
        let (path, key_path) = (d.join(FAMILY_FILE), d.join(ADMIN_KEY_FILE));
        let stale = FamilyKey::generate();
        save_admin_key(&key_path, &FamilyKey::generate().public(), &stale).unwrap();
        std::fs::write(d.join(PIN), hex::encode([9u8; 32])).unwrap();
        let me = Identity::generate("A");
        let f = Family::load(path.clone());
        f.create(Founding::new(&me.public()).unwrap(), &key_path).unwrap();
        let reopened = Family::load(path);
        assert!(reopened.problem().is_none(), "{:?}", reopened.problem());
        assert!(reopened.my_key(&key_path).is_some(), "the new admin key is not the one in place");
        let aside: Vec<String> = std::fs::read_dir(&d).unwrap().flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.contains(".other-"))
            .collect();
        assert_eq!(aside.len(), 2, "{aside:?}");
        let _ = std::fs::remove_dir_all(&d);
    }

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("pombo-family-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn a_list_written_must_fit_under_the_limit_it_is_read_with() {
        assert!(readable_again(&vec![b' '; usize::try_from(LIST_LIMIT).unwrap()]).is_ok());
        assert!(readable_again(&vec![b' '; usize::try_from(LIST_LIMIT).unwrap() + 1]).is_err());
    }

    #[test]
    fn the_seal_key_is_made_only_when_asked_and_never_over_a_file_already_there() {
        let d = dir("seal-key");
        let path = d.join(FAMILY_FILE);
        assert_eq!(seal_key(&path, false), None);
        assert!(!d.join(SEAL).exists(), "reading made a seal key");
        std::fs::write(d.join(SEAL), [9u8; 31]).unwrap();
        assert_eq!(seal_key(&path, true), None);
        assert_eq!(std::fs::read(d.join(SEAL)).unwrap(), [9u8; 31], "a seal key was written over a file already there");
        std::fs::remove_file(d.join(SEAL)).unwrap();
        let made = seal_key(&path, true).unwrap();
        assert_eq!(seal_key(&path, false), Some(made));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn what_was_seen_is_saved_once_an_hour() {
        let d = dir("seen-hourly");
        let m = setup();
        let path = d.join(FAMILY_FILE);
        let f = Family::load(path.clone());
        f.follow_at(m.list, T0).unwrap();
        let saved_seen = || serde_json::from_slice::<serde_json::Value>(&std::fs::read(&path).unwrap()).unwrap()["max_seen"].as_u64().unwrap();
        assert_eq!(saved_seen(), T0);
        let _ = f.membership_at(&m.tablet, T0 + 60 * 60 - 1);
        assert_eq!(saved_seen(), T0, "saved before the hour");
        let _ = f.membership_at(&m.tablet, T0 + 60 * 60);
        assert_eq!(saved_seen(), T0 + 60 * 60);
        let _ = f.membership_at(&m.tablet, T0 + 60 * 60 + 1);
        assert_eq!(saved_seen(), T0 + 60 * 60, "saved again a second after the hourly save");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_list_this_device_sealed_is_read_without_checking_each_signature_again() {
        let d = dir("sealed-read");
        let me = Identity::generate("Laptop").public();
        let path = d.join(FAMILY_FILE);
        let f = Family::load(path.clone());
        f.create(Founding::new(&me).unwrap(), &d.join(ADMIN_KEY_FILE)).unwrap();
        let mut g: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        let last = g["list"]["entries"].as_array().unwrap().len() - 1;
        let written = g["list"]["entries"][last]["signature"].as_str().unwrap().to_string();
        let swapped = format!("{}{}", if written.starts_with('0') { '1' } else { '0' }, &written[1..]);
        g["list"]["entries"][last]["signature"] = swapped.into();
        let t: Transport = serde_json::from_value(g["list"].clone()).unwrap();
        let key: [u8; 32] = std::fs::read(d.join(SEAL)).unwrap().try_into().unwrap();
        g["seal"] = pombo_correio_core::b64::encode(&pombo_correio_core::family::seal(
            &key,
            &t,
            g["renewed"].as_u64().unwrap(),
            g["max_seen"].as_u64().unwrap(),
            &BTreeMap::new(),
        ))
        .into();
        std::fs::write(&path, serde_json::to_vec(&g).unwrap()).unwrap();
        let reopened = Family::load(path);
        assert_eq!(reopened.problem(), None);
        assert_eq!(reopened.list().unwrap().len(), f.list().unwrap().len(), "the sealed list was checked again and lost an act");
        let _ = std::fs::remove_dir_all(&d);
    }

    fn rewrite_sealed(path: &Path, change: impl Fn(&mut serde_json::Value)) {
        let mut g: serde_json::Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        change(&mut g);
        let key: [u8; 32] = std::fs::read(path.with_file_name(SEAL)).unwrap().try_into().unwrap();
        let saved: Saved = serde_json::from_value(g.clone()).unwrap();
        let seal = pombo_correio_core::family::seal(&key, &saved.list.unwrap(), saved.renewed, saved.max_seen, &saved.seen_requests);
        g["seal"] = pombo_correio_core::b64::encode(&seal).into();
        std::fs::write(path, serde_json::to_vec(&g).unwrap()).unwrap();
    }

    fn on_disk(path: &Path) -> serde_json::Value {
        serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
    }

    #[test]
    fn a_list_without_a_seal_is_sealed_once_and_a_sealed_one_is_left_alone() {
        let d = dir("reseal");
        let path = d.join(FAMILY_FILE);
        let open = Family::load(path.clone());
        open.follow_at(setup().list, T0).unwrap();
        let strip = || {
            let mut g = on_disk(&path);
            g["seal"] = serde_json::Value::Null;
            std::fs::write(&path, serde_json::to_vec(&g).unwrap()).unwrap();
        };
        strip();
        Family::load(path.clone());
        assert!(on_disk(&path)["seal"].is_string(), "opening did not seal the list");
        strip();
        assert!(open.list().is_some());
        assert!(on_disk(&path)["seal"].is_string(), "reading again did not seal the list");

        rewrite_sealed(&path, |_| {});
        let before = std::fs::read(&path).unwrap();
        assert!(open.list().is_some());
        assert_eq!(std::fs::read(&path).unwrap(), before, "a sealed list was written again");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn opening_a_sealed_list_saves_when_it_first_saw_a_request() {
        let d = dir("sealed-request");
        let path = d.join(FAMILY_FILE);
        let mut m = setup();
        let other = FamilyKey::generate();
        m.list.sign(&m.root, Action::Appoint { admin: other.public(), name: "B".into(), device: None }, 0).unwrap();
        m.list.sign(&other, Action::RequestRemoval { admin: m.admin.public(), name: "A".into(), keep: vec![] }, 0).unwrap();
        Family::load(path.clone()).follow_at(m.list, T0).unwrap();
        rewrite_sealed(&path, |g| g["seen_requests"] = serde_json::json!({}));
        Family::load(path.clone());
        assert_eq!(on_disk(&path)["seen_requests"].as_object().unwrap().len(), 1, "the wait starts again at each opening");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_tampered_wait_is_caught_and_starts_again() {
        let d = dir("tampered-wait");
        let path = d.join(FAMILY_FILE);
        let mut m = setup();
        let other = FamilyKey::generate();
        m.list
            .sign(
                &m.root,
                Action::Appoint {
                    admin: other.public(),
                    name: "B".into(),
                    device: None,
                },
                0,
            )
            .unwrap();
        m.list
            .sign(
                &other,
                Action::RequestRemoval {
                    admin: m.admin.public(),
                    name: "A".into(),
                    keep: vec![],
                },
                0,
            )
            .unwrap();
        let f = Family::load(path.clone());
        f.follow_at(m.list, T0).unwrap();
        let request = f.list().unwrap().requests(&Matured::new())[0].id;

        let mut g: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        g["seen_requests"] = serde_json::json!({ hex::encode(request): 0 });
        g["max_seen"] = serde_json::json!(u64::MAX / 2);
        std::fs::write(&path, serde_json::to_vec(&g).unwrap()).unwrap();

        let f = Family::load(path);
        assert!(f.problem().is_none(), "{:?}", f.problem());
        assert!(!f.matured().contains(&request), "a tampered wait skipped the 48 hours");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_damaged_pin_is_reported_and_repaired() {
        let d = dir("damaged-pin");
        let path = d.join(FAMILY_FILE);
        let m = setup();
        let f = Family::load(path.clone());
        f.follow_at(m.list, T0).unwrap();
        let pin = d.join(PIN);
        assert!(read_pin(&pin).is_some());
        std::fs::write(&pin, b"not a root\n").unwrap();

        let f = Family::load(path.clone());
        assert!(f.problem().is_some_and(|p| p.contains("damaged family pin")), "{:?}", f.problem());
        let copy = f.repair().unwrap();
        assert!(copy.exists());
        assert!(read_pin(&pin).is_some());
        let f = Family::load(path);
        assert!(f.problem().is_none(), "{:?}", f.problem());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_repeated_entry_in_the_file_is_not_a_problem() {
        let d = dir("repetido");
        let m = setup();
        Family::load(d.join(FAMILY_FILE)).follow_at(m.list, T0).unwrap();
        let path = d.join(FAMILY_FILE);
        let mut g: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        let first = g["list"]["entries"][0].clone();
        g["list"]["entries"].as_array_mut().unwrap().push(first);
        std::fs::write(&path, serde_json::to_vec(&g).unwrap()).unwrap();
        let f = Family::load(path);
        assert!(f.problem().is_none(), "{:?}", f.problem());
        f.merge_at(&with_presence(&f, &m.admin, 1), T0 + DAY).unwrap();
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_forged_empty_list_is_not_a_family() {
        let d = dir("vazia");
        let root = FamilyKey::generate();
        let saved = serde_json::json!({ "list": { "root": root.public_key(), "keys": [], "entries": [] }, "renewed": 0, "max_seen": 0 });
        std::fs::write(d.join(FAMILY_FILE), serde_json::to_vec(&saved).unwrap()).unwrap();
        let f = Family::load(d.join(FAMILY_FILE));
        assert!(f.list().is_none());
        assert!(f.problem().is_some_and(|p| p.contains("without admins")));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_family_json_from_another_family_does_not_switch_family_silently() {
        let (a, b) = (dir("exchange-a"), dir("exchange-b"));
        let me = Identity::generate("Laptop").public();
        let fa = Founding::new(&me).unwrap();
        let root_a = fa.root().public();
        Family::load(a.join(FAMILY_FILE)).create(fa, &a.join(ADMIN_KEY_FILE)).unwrap();
        Family::load(b.join(FAMILY_FILE)).create(Founding::new(&me).unwrap(), &b.join(ADMIN_KEY_FILE)).unwrap();
        std::fs::copy(b.join(FAMILY_FILE), a.join(FAMILY_FILE)).unwrap();
        let f = Family::load(a.join(FAMILY_FILE));
        assert!(f.list().is_none() && !f.is_root(&root_a));
        assert!(f.problem().is_some_and(|p| p.contains("another family")));
        assert!(f.create(Founding::new(&me).unwrap(), &a.join(ADMIN_KEY_FILE)).is_err());
        let _ = std::fs::remove_dir_all(&a);
        let _ = std::fs::remove_dir_all(&b);
    }

    #[test]
    fn expires_by_duration_and_a_clock_set_back_does_not_extend_it() {
        let m = setup();
        let f = Family::none();
        f.follow_at(m.list, T0).unwrap();
        let member = |t| matches!(f.membership_at(&m.tablet, t).unwrap(), Membership::Member { .. });

        f.merge_at(&with_presence(&f, &m.admin, 1), T0 + 89 * DAY).unwrap();
        assert!(member(T0 + 179 * DAY));
        assert!(!member(T0 + 179 * DAY + 1));
        assert!(!member(T0));
        let same = f.list().unwrap();
        assert_eq!(f.merge_at(&same, T0 + 180 * DAY).unwrap(), 0);
        assert!(!member(T0 + 180 * DAY));
    }

    #[test]
    fn expiry_is_shown_and_an_admins_entry_revives() {
        let m = setup();
        let f = Family::none();
        f.follow_at(m.list, T0).unwrap();
        assert!(!f.expired_at(T0 + 90 * DAY));
        assert!(f.expired_at(T0 + 90 * DAY + 1));
        f.merge_at(&with_presence(&f, &m.admin, 1), T0 + 100 * DAY).unwrap();
        assert!(!f.expired_at(T0 + 100 * DAY));
    }

    #[test]
    fn only_a_member_renews_and_joining_only_once() {
        let m = setup();
        let f = Family::none();
        assert!(f.follow_at(List::new(m.list.root_key()), T0).is_err());
        f.follow_at(m.list.clone(), T0).unwrap();
        assert!(f.follow_at(m.list.clone(), T0 + 80 * DAY).is_err());
        let other = FamilyKey::generate();
        let mut l = m.list.clone();
        l.sign(
            &m.root,
            Action::Appoint {
                admin: other.public(),
                name: "O".into(),
                device: None,
            },
            0,
        )
        .unwrap();
        l.sign(&other, Action::Presence, 0).unwrap();
        let keep = l.entries_of(&other.public());
        l.sign(
            &m.root,
            Action::Remove {
                admin: other.public(),
                name: "O".into(),
                keep,
            },
            0,
        )
        .unwrap();
        let g = Family::none();
        g.follow_at(l.clone(), T0).unwrap();
        let mut late = l;
        late.sign(&other, Action::Presence, 9).unwrap();
        assert_eq!(g.merge_at(&late, T0 + 85 * DAY).unwrap(), 1);
        assert!(!matches!(g.membership_at(&m.tablet, T0 + 91 * DAY).unwrap(), Membership::Member { .. }), "renewed without an entry from an admin");
    }

    #[test]
    fn presence_is_signed_by_the_system_clock() {
        let d = dir("presence-now");
        let f = Family::load(d.join(FAMILY_FILE));
        let admin = d.join(ADMIN_KEY_FILE);
        f.create(Founding::new(&Identity::generate("Laptop").public()).unwrap(), &admin).unwrap();
        assert!(f.presence(&admin).unwrap());
        assert!(!f.presence(&admin).unwrap());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_root_file_is_never_written_over_and_says_why_it_was_not_saved() {
        let d = dir("root-file");
        std::fs::create_dir_all(&d).unwrap();
        let path = d.join("root");
        let root = FamilyKey::generate();
        save_encrypted_root(&path, &root, "any-test-phrase-at-all").unwrap();
        let saved = std::fs::read(&path).unwrap();
        let again = save_encrypted_root(&path, &root, "any-test-phrase-at-all").unwrap_err().to_string();
        assert!(again.contains("already exists; choose another name"), "{again}");
        assert_eq!(std::fs::read(&path).unwrap(), saved);
        let no_folder = save_encrypted_root(&path.join("x"), &root, "any-test-phrase-at-all").unwrap_err().to_string();
        assert!(no_folder.contains("could not save"), "{no_folder}");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn presence_is_signed_once_a_week_and_renews_whoever_receives_it() {
        let d = dir("presence");
        let me = Identity::generate("Laptop").public();
        let f = Family::load(d.join(FAMILY_FILE));
        f.create(Founding::new(&me).unwrap(), &d.join(ADMIN_KEY_FILE)).unwrap();
        let admin = d.join(ADMIN_KEY_FILE);
        assert!(f.presence_at(&admin, T0).unwrap(), "the first presence");
        assert!(!f.presence_at(&admin, T0 + DAY).unwrap(), "another on the same day");
        assert!(!f.presence_at(&admin, T0 + 6 * DAY).unwrap(), "another before the week is over");
        let week = PRESENCE_INTERVAL.as_secs();
        assert!(f.presence_at(&admin, T0 + week).unwrap());
        assert!(!Family::none().presence_at(&admin, T0).unwrap());
        assert!(!f.presence_at(&d.join("no-key"), T0 + 3 * week).unwrap());
        let member = Family::none();
        let mut old = f.list().unwrap();
        old = {
            let mut t = old.export();
            t.entries.retain(|a| !a.body.contains("\"presence\""));
            List::import(t, pombo_correio_core::family::Rigor::All).unwrap()
        };
        member.follow_at(old, T0).unwrap();
        member.merge_at(&f.list().unwrap(), T0 + 89 * DAY).unwrap();
        assert_eq!(member.state.lock().unwrap().renewed, T0 + 89 * DAY);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn joining_pins_the_root_and_another_family_in_the_file_is_not_followed() {
        let (a, b) = (dir("pino-a"), dir("pino-b"));
        let m = setup();
        let n = Family::load(a.join(FAMILY_FILE));
        n.follow_at(m.list.clone(), T0).unwrap();
        assert_eq!(read_pin(&a.join(PIN)), Some(m.list.root()));
        let other = setup();
        Family::load(b.join(FAMILY_FILE)).follow_at(other.list, T0).unwrap();
        std::fs::copy(b.join(FAMILY_FILE), a.join(FAMILY_FILE)).unwrap();
        let f = Family::load(a.join(FAMILY_FILE));
        assert!(f.list().is_none());
        assert!(f.problem().is_some_and(|p| p.contains("another family")));
        let _ = std::fs::remove_dir_all(&a);
        let _ = std::fs::remove_dir_all(&b);
    }

    #[test]
    fn a_member_without_a_pin_pins_the_root_on_open() {
        let (a, b) = (dir("no-pin-a"), dir("no-pin-b"));
        let m = setup();
        Family::load(a.join(FAMILY_FILE))
            .follow_at(m.list.clone(), T0)
            .unwrap();
        std::fs::remove_file(a.join(PIN)).unwrap();
        assert!(Family::load(a.join(FAMILY_FILE)).list().is_some());
        assert_eq!(
            read_pin(&a.join(PIN)),
            Some(m.list.root()),
            "pinned on opening"
        );
        let other = setup();
        Family::load(b.join(FAMILY_FILE))
            .follow_at(other.list, T0)
            .unwrap();
        std::fs::copy(b.join(FAMILY_FILE), a.join(FAMILY_FILE)).unwrap();
        assert!(Family::load(a.join(FAMILY_FILE)).list().is_none());
        let _ = std::fs::remove_dir_all(&a);
        let _ = std::fs::remove_dir_all(&b);
    }

    #[test]
    fn saving_seen_requests_does_not_erase_another_processs_entry() {
        let d = dir("requests-merging");
        let m = setup();
        let path = d.join(FAMILY_FILE);
        Family::load(path.clone())
            .follow_at(m.list.clone(), T0)
            .unwrap();
        let parsed = read_from_disk(&path);
        Family::load(path.clone())
            .sign_at(
                &m.admin,
                Action::Revoke {
                    fingerprint: m.tablet.fingerprint(),
                    name: "Tablet".into(),
                },
                T0 + 1,
            )
            .unwrap();
        save_merging(&path, &parsed);
        assert_eq!(
            Family::load(path).membership_at(&m.tablet, T0 + 2).unwrap(),
            Membership::Revoked
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    #[cfg(unix)]
    #[test]
    fn a_fifo_at_the_lock_does_not_hang() {
        let d = dir("lock-fifo");
        let path = d.join(FAMILY_FILE);
        assert!(
            std::process::Command::new("mkfifo")
                .arg(path.with_extension("lock"))
                .status()
                .unwrap()
                .success()
        );
        let m = setup();
        let (tx, rx) = std::sync::mpsc::channel();
        let c = path;
        std::thread::spawn(move || {
            let r = Family::load(c).follow_at(m.list, T0);
            let _ = tx.send(r.is_ok());
        });
        assert_eq!(
            rx.recv_timeout(std::time::Duration::from_secs(5)),
            Ok(true),
            "hung or failed"
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn extreme_values_in_the_file_do_not_crash() {
        let m = setup();
        let f = Family::none();
        f.follow_at(m.list, T0).unwrap();
        {
            let mut e = f.state.lock().unwrap();
            e.seen_saved = u64::MAX;
            e.renewed = u64::MAX;
        }
        drop(f.membership_at(&m.tablet, u64::MAX));
        let _ = f.remaining();
    }

    #[test]
    fn expired_the_revoked_stay_revoked() {
        let mut m = setup();
        m.list
            .sign(&m.admin, Action::Revoke { fingerprint: m.tablet.fingerprint(), name: "Tablet".into() }, 0)
            .unwrap();
        let f = Family::none();
        f.follow_at(m.list, T0).unwrap();
        assert_eq!(f.membership_at(&m.tablet, T0 + 1000 * DAY).unwrap(), Membership::Revoked);
    }

    #[test]
    fn never_does_not_expire_and_without_family_nobody_is_a_member() {
        let mut m = setup();
        m.list.sign(&m.admin, Action::Validity { days: None }, 0).unwrap();
        let f = Family::none();
        assert_eq!(f.membership_at(&m.tablet, T0).unwrap(), Membership::Outsider);
        f.follow_at(m.list, T0).unwrap();
        assert!(matches!(f.membership_at(&m.tablet, T0 + 5000 * DAY).unwrap(), Membership::Member { .. }));
    }

    #[test]
    fn another_family_is_rejected_and_merge_does_not_renew() {
        let m = setup();
        let f = Family::none();
        f.follow_at(m.list.clone(), T0).unwrap();
        assert!(f.follow_at(setup().list, T0).is_err());
        assert!(f.merge(&setup().list).is_err(), "merged a list from another family");

        let mut more = m.list.clone();
        more.sign(&m.admin, Action::Enroll { fingerprint: [5; 32], name: "x".into() }, 0).unwrap();
        assert_eq!(f.merge(&more).unwrap(), 1);
        assert_eq!(f.merge(&more).unwrap(), 0);
        assert!(!matches!(f.membership_at(&m.tablet, T0 + 91 * DAY).unwrap(), Membership::Member { .. }));
    }

    #[test]
    fn a_large_list_is_read_and_an_unreadable_file_is_not_erased() {
        let dir = std::env::temp_dir().join(format!("pombo-family-large-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join(FAMILY_FILE);
        let mut m = setup();
        for i in 0..2500u32 {
            let mut fingerprint = [0u8; 32];
            fingerprint[..4].copy_from_slice(&i.to_be_bytes());
            let name = format!("{i:>120}");
            m.list.sign(&m.admin, Action::Revoke { fingerprint, name }, 0).unwrap();
        }
        Family::load(path.clone()).follow_at(m.list, T0).unwrap();
        assert!(std::fs::metadata(&path).unwrap().len() > 1 << 20);
        let f = Family::load(path.clone());
        assert!(f.problem().is_none());
        assert_eq!(f.list().unwrap().revoked(&Matured::new()).len(), 2500);

        std::fs::write(&path, b"junk").unwrap();
        let f = Family::load(path.clone());
        assert!(f.problem().is_some());
        assert!(f.follow_at(setup().list, T0).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"junk");
        assert!(Family::load(dir.join("nenhum.json")).problem().is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn survives_reopening_with_the_count_and_the_latest_instant() {
        let dir = std::env::temp_dir().join(format!("pombo-family-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join(FAMILY_FILE);
        let m = setup();
        let f = Family::load(path.clone());
        f.follow_at(m.list, T0).unwrap();
        assert_eq!(f.membership_at(&m.tablet, T0 + 100 * DAY).unwrap(), Membership::Outsider);
        drop(f);

        let f = Family::load(path);
        assert_eq!(f.membership_at(&m.tablet, T0 + DAY).unwrap(), Membership::Outsider);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(dir.join(FAMILY_FILE)).unwrap().permissions().mode() & 0o777, 0o600);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_damaged_admin_key_opens_from_the_previous_save_and_never_as_another_key() {
        let d = dir("admin-previous");
        let path = d.join(ADMIN_KEY_FILE);
        let (root, first, second) = ([3; 32], FamilyKey::generate(), FamilyKey::generate());
        save_admin_key(&path, &root, &first).unwrap();
        assert!(!previous(&path).exists());
        save_admin_key(&path, &root, &second).unwrap();
        assert_eq!(load_admin_key(&path, &root).unwrap().public(), second.public());
        let mut written: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        let key = written["key"].as_str().unwrap().to_string();
        written["key"] = format!("{}{}", if key.starts_with('A') { 'B' } else { 'A' }, &key[1..]).into();
        std::fs::write(&path, serde_json::to_vec(&written).unwrap()).unwrap();
        assert_eq!(load_admin_key(&path, &root).unwrap().public(), first.public(), "the previous save, not a changed key");
        std::fs::remove_file(previous(&path)).unwrap();
        assert!(load_admin_key(&path, &root).is_none());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_newcomer_waits_48_hours_from_when_each_device_saw_it_and_itself_from_the_list() {
        let mut m = setup();
        let (phone, new) = (Identity::generate("Phone"), Identity::generate("New"));
        m.list.sign(&m.admin, Action::Enroll { fingerprint: phone.public().fingerprint(), name: "Phone".into() }, T0).unwrap();
        let elsewhere = Family::none();
        elsewhere.follow_at(m.list.clone(), T0).unwrap();
        let act = m.list.bringing(&phone.public(), new.public().fingerprint(), "New", T0, &Matured::new()).unwrap();
        m.list.sign(&FamilyKey::of_device(&phone), act, T0).unwrap();
        let (wait, late) = (REMOVAL_WAIT.as_secs(), T0 + 1000);
        elsewhere.merge_at(&m.list, late).unwrap();
        let its_own = Family::none();
        its_own.follow_at(m.list.clone(), late).unwrap();
        let full = |f: &Family, now: u64| f.list().unwrap().roll(&f.state().matured(now)).full(&new.public().fingerprint());
        assert!(!full(&elsewhere, T0 + wait), "a date signed by a member shortened the wait");
        assert!(full(&elsewhere, late + wait));
        assert!(!full(&its_own, T0 + wait - 1) && full(&its_own, T0 + wait));
    }

    #[test]
    fn what_is_no_longer_waited_for_is_forgotten() {
        let m = setup();
        let mut state = State { list: Some(m.list), ..State::empty() };
        state.seen_requests.insert([7; 32], 1);
        state.see_requests(2);
        assert!(state.seen_requests.is_empty(), "a member could fill the file with newcomers that come and go");
    }

    struct WithPhone {
        dir: PathBuf,
        laptop: Identity,
        phone: Identity,
        root: FamilyKey,
        family: Family,
        phones: Family,
    }

    impl WithPhone {
        fn new(name: &str) -> Self {
            let dir = dir(name);
            std::fs::create_dir_all(dir.join("phone")).unwrap();
            let (laptop, phone) = (Identity::generate("Laptop"), Identity::generate("Phone"));
            let (family, phones) = (Family::load(dir.join(FAMILY_FILE)), Family::load(dir.join("phone").join(FAMILY_FILE)));
            let founding = Founding::new(&laptop.public()).unwrap();
            let root = FamilyKey::from_bytes(founding.root.bytes());
            family.create(founding, &dir.join(ADMIN_KEY_FILE)).unwrap();
            let me = family.my_key(&dir.join(ADMIN_KEY_FILE)).unwrap();
            family.sign(&me, Action::Enroll { fingerprint: phone.public().fingerprint(), name: "Phone".into() }).unwrap();
            phones.follow(family.list().unwrap()).unwrap();
            Self { dir, laptop, phone, root, family, phones }
        }

        fn at_laptop(&self) -> PathBuf {
            self.dir.join(ADMIN_KEY_FILE)
        }

        fn at_phone(&self) -> PathBuf {
            self.dir.join("phone").join(ADMIN_KEY_FILE)
        }

        fn meet(&self) {
            self.family.merge(&self.phones.list().unwrap()).unwrap();
            self.phones.merge(&self.family.list().unwrap()).unwrap();
        }

        fn days_pass(&self, days: u64) {
            for f in [&self.family, &self.phones] {
                let mut state = f.state();
                let now = state.now(clock());
                state.now(now + days * DAY);
            }
        }

        fn laptops(&self) -> crate::panel::Panel {
            self.family.panel(&self.at_laptop(), &self.laptop.public()).unwrap()
        }

        fn phones(&self) -> crate::panel::Panel {
            self.phones.panel(&self.at_phone(), &self.phone.public()).unwrap()
        }
    }

    impl Drop for WithPhone {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    #[test]
    fn a_phone_asks_an_admin_says_yes_and_after_two_days_it_is_one() {
        let h = WithPhone::new("promote");
        let device = h.phone.public().fingerprint();
        assert!(h.family.promote(&device, &h.at_laptop()).is_err(), "it had not asked");
        assert!(h.phones().i_may_ask && !h.laptops().i_may_ask);
        h.phones.ask_to_be_admin(&h.phone, &h.at_phone()).unwrap();
        assert!(!h.phones().i_may_ask);
        h.meet();
        assert_eq!(h.laptops().asks[0].name, "Phone");
        h.family.promote(&device, &h.at_laptop()).unwrap();
        h.meet();
        for panel in [h.laptops(), h.phones()] {
            let r = &panel.requests[0];
            assert_eq!((r.asked, r.name.as_str(), r.hours_left), (crate::panel::AskedView::Promotion, "Phone", Some(48)));
        }
        assert!(h.laptops().requests[0].can_stop && !h.phones().requests[0].can_stop);
        h.days_pass(1);
        assert!(!h.phones().i_administer);
        h.days_pass(1);
        assert!(h.phones().i_administer && h.phones().requests.is_empty());
        assert_eq!(h.laptops().admins.len(), 2);
        assert!(h.phones.suspend(&h.phone, h.laptop.public().fingerprint()).is_ok());
    }

    #[test]
    fn the_substitute_takes_over_when_no_admin_shows_up_and_does_not_when_one_does() {
        let h = WithPhone::new("substitute");
        let device = h.phone.public().fingerprint();
        h.phones.ask_to_be_admin(&h.phone, &h.at_phone()).unwrap();
        h.meet();
        assert!(h.family.name_substitute(Some((device, 1)), &h.at_laptop()).unwrap_err().to_string().contains("from 2 to 30"));
        h.family.name_substitute(Some((device, 7)), &h.at_laptop()).unwrap();
        h.meet();
        assert!(h.phones.take_over(&h.at_phone()).is_err() && h.family.hand_over(None, &h.at_laptop()).is_err());
        h.days_pass(2);
        assert_eq!(h.laptops().substitute, Some(crate::panel::SubstituteView { name: "Phone".into(), days: 7, this_one: false }));
        assert!(h.phones().i_may_take_over);
        assert!(h.phones.at_relay(&h.at_phone(), None).is_none(), "a substitute that asked for nothing hands a roster");
        let (version, _) = h.family.at_relay(&h.at_laptop(), None).unwrap();
        assert!(h.family.at_relay(&h.at_laptop(), Some(&version)).is_none(), "the same roster was handed twice");
        assert!(h.family.at_relay(&h.at_laptop(), Some(&(version.0 + 1, version.1))).is_some());
        h.phones.take_over(&h.at_phone()).unwrap();
        assert!(h.phones.at_relay(&h.at_phone(), None).is_some());
        assert!(!h.phones().i_may_take_over);
        assert_eq!(h.phones().requests[0].hours_left, Some(7 * 24));
        h.meet();
        h.family.stop_by_name("Phone", &h.at_laptop()).unwrap();
        h.meet();
        h.days_pass(8);
        assert!(!h.phones().i_administer, "the admin showed up and it took over");
        assert!(h.phones().i_may_take_over, "stopped once, it could never ask again");
        assert!(h.phones.at_relay(&h.at_phone(), None).is_none(), "it hands the relay a roster after being stopped");
        h.phones.take_over(&h.at_phone()).unwrap();
        h.meet();
        h.days_pass(6);
        assert!(!h.phones().i_administer);
        h.days_pass(1);
        assert!(h.phones().i_administer && h.laptops().admins.iter().any(|a| a.name == "Phone"));
    }

    #[test]
    fn a_suspended_admin_device_stops_nothing_and_an_admin_hands_over_at_once() {
        let h = WithPhone::new("hand-over");
        let device = h.phone.public().fingerprint();
        h.phones.ask_to_be_admin(&h.phone, &h.at_phone()).unwrap();
        h.meet();
        h.family.name_substitute(Some((device, 30)), &h.at_laptop()).unwrap();
        h.meet();
        h.days_pass(2);
        h.phones.take_over(&h.at_phone()).unwrap();
        h.phones.suspend(&h.phone, h.laptop.public().fingerprint()).unwrap();
        h.meet();
        assert!(h.family.stop_by_name("Phone", &h.at_laptop()).unwrap_err().to_string().contains("suspended"));
        h.phones.lift(&h.phone, h.laptop.public().fingerprint()).unwrap();
        h.meet();
        h.family.hand_over(None, &h.at_laptop()).unwrap();
        assert!(h.laptops().admins.iter().any(|a| a.name == "Phone"));
    }

    #[test]
    fn a_device_that_spoke_of_something_else_may_still_ask_to_be_an_admin() {
        let h = WithPhone::new("spoke-before");
        let mut changes = h.phones.changes();
        h.phones.suspend(&h.phone, h.laptop.public().fingerprint()).unwrap();
        assert!(matches!(h.phones.membership(&h.laptop.public()).unwrap(), Membership::Suspended));
        assert!(changes.has_changed().unwrap(), "nobody was told that the list changed");
        changes.borrow_and_update();
        let _ = h.phones.follow(h.phones.list().unwrap());
        assert!(!changes.has_changed().unwrap(), "the same list was told as a change");
        assert!(h.phones().i_may_ask);
    }

    #[test]
    fn a_device_whose_key_the_root_removed_asks_with_another() {
        let h = WithPhone::new("removed-key");
        h.phones.ask_to_be_admin(&h.phone, &h.at_phone()).unwrap();
        let first = h.phones.my_key(&h.at_phone()).unwrap().public();
        h.meet();
        h.family.sign(&h.root, Action::Appoint { admin: first, name: "Phone".into(), device: None }).unwrap();
        h.family.sign(&h.root, Action::Remove { admin: first, name: "Phone".into(), keep: Vec::new() }).unwrap();
        h.meet();
        h.phones.ask_to_be_admin(&h.phone, &h.at_phone()).unwrap();
        assert_ne!(h.phones.my_key(&h.at_phone()).unwrap().public(), first);
    }

    #[test]
    fn the_root_hands_over_to_the_naming_that_stands_and_not_to_one_stopped() {
        let h = WithPhone::new("root-hands-over");
        let device = h.phone.public().fingerprint();
        h.phones.ask_to_be_admin(&h.phone, &h.at_phone()).unwrap();
        h.meet();
        h.family.name_substitute(Some((device, 7)), &h.at_laptop()).unwrap();
        h.family.stop_by_name("Phone", &h.at_laptop()).unwrap();
        let refused = h.family.hand_over(Some(&h.root), &h.at_laptop()).unwrap_err();
        assert_eq!(refused.to_string(), "the family has no substitute", "a stopped naming was taken for one that stands");
        h.family.name_substitute(Some((device, 9)), &h.at_laptop()).unwrap();
        h.family.sign(&h.root, Action::Appoint { admin: FamilyKey::generate().public(), name: "Other".into(), device: None }).unwrap();
        h.family.promote(&device, &h.at_laptop()).unwrap();
        h.family.hand_over(Some(&h.root), &h.at_laptop()).unwrap();
        assert!(h.laptops().admins.iter().any(|a| a.name == "Phone"));
    }

    #[test]
    fn the_family_says_it_will_expire_three_weeks_before() {
        let h = WithPhone::new("expires-soon");
        h.days_pass(68);
        assert!(!h.phones().expires_soon);
        h.days_pass(1);
        assert!(h.phones().expires_soon && !h.phones().expired);
        h.days_pass(22);
        assert!(h.phones().expired && !h.phones().expires_soon);
    }
}
