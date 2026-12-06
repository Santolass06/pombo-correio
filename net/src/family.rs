//! The family list on this device: which one it follows, since when it is
//! valid, and what it says about each device.
//!
//! The list itself (signed entries, merging) is in `core`. Here the validity
//! is counted, **on the device and by duration**: it stores when the list was
//! received or renewed and the latest instant ever seen. "Now" is the larger
//! of the two, so a clock set back does not stretch the validity; set
//! forward, it shortens it, which is the safe side.
//!
//! Once expired, the list stops making members; revocations still hold. No
//! entry is ever deleted: the revocations seen stay forever.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result, bail};
use pombo_correio_core::{
    family::{Action, Key, FamilyKey, Matured, EntryId, Fingerprint, List, Membership, Rigor, Transport},
    root,
    identity::PublicIdentity,
};
use serde::{Deserialize, Serialize};

const DAY: u64 = 24 * 60 * 60;
/// Largest `family.json` read or saved. The list only grows (no entry is
/// deleted) and each entry has a capped name: this allows tens of thousands
/// of entries. It is not the limit of the trust records, which do not store
/// revocations.
const LIST_LIMIT: u64 = 16 << 20;
/// How often the latest instant seen is saved just for having looked at the
/// list. A clock set back after a restart gains at most this.
const SAVE_SEEN: u64 = 60 * 60;
/// How long a removal request against an admin must be in sight **on this
/// device** before it takes effect.
pub const REMOVAL_WAIT: Duration = Duration::from_secs(48 * 60 * 60);

/// How often an admin device signs a presence.
pub const PRESENCE_INTERVAL: Duration = Duration::from_secs(7 * 24 * 60 * 60);

/// The family list's file, in the data folder.
pub const FAMILY_FILE: &str = "family.json";
/// This device's admin key, next to it.
pub const ADMIN_KEY_FILE: &str = "admin-key";
/// The file, next to `family.json`, with the root of the family this device
/// joined: a `family.json` from another family is not followed.
const PIN: &str = "family-root";

/// Saves `state` under the lock, **reread and merged** with the disk: another
/// process may have saved an entry since it was read, and saving what was
/// read would erase it. Returns the merged state (what ended up on disk, if
/// it saved).
fn save_merging(path: &Path, state: &State) -> State {
    let _lock = lock_file(path);
    let mut f = merge_with_disk(state, read_from_disk(path), path);
    if f.problem.is_none() && write(path, &f).is_ok() {
        f.seen_saved = f.max_seen;
        f.stamp = stamp(path);
    }
    f
}

/// A device that already followed a list before there was a pin (or that got
/// it by copy) pins the root on the first start with a valid list. It trusts
/// that file, and only that one: from then on, one with another root is not
/// followed.
fn pin_root_if_missing(path: &Path, state: &State) {
    let pin = path.with_file_name(PIN);
    if let (Some(list), None) = (&state.list, &state.problem)
        && std::fs::symlink_metadata(&pin).is_err()
        && admin_key_root(&path.with_file_name(ADMIN_KEY_FILE)).is_none()
    {
        let _ = crate::disk::write_whole(&pin, hex::encode(list.root()).as_bytes());
    }
}

fn read_pin(path: &Path) -> Option<Key> {
    let text = crate::disk::read(path)?;
    hex::decode(String::from_utf8(text).ok()?.trim()).ok()?.try_into().ok()
}

/// How it is stored on disk.
#[derive(Default, Clone, Serialize, Deserialize)]
struct Saved {
    list: Option<Transport>,
    /// Seconds since 1970, by this device's clock, when the list was received or
    /// renewed.
    renewed: u64,
    /// The latest instant this device has seen.
    max_seen: u64,
    /// For each removal request (identity in hexadecimal), when this device first
    /// saw it. An earlier version did not have it: the requests count from now.
    #[serde(default)]
    seen_requests: BTreeMap<String, u64>,
}

#[derive(Clone)]
struct State {
    list: Option<List>,
    renewed: u64,
    max_seen: u64,
    /// The `max_seen` that is on disk.
    seen_saved: u64,
    seen_requests: BTreeMap<EntryId, u64>,
    /// The `family.json` exists but could not be read or followed. While that is
    /// so it is not written over (the revocations in it would be lost for good)
    /// and whoever has a screen should say so.
    problem: Option<String>,
    /// How the file was the last time it was read or saved: if it changes,
    /// another process (the terminal, with the app open) wrote to it.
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
            stamp: None,
        }
    }
}

/// What is compared to know whether the file changed since it was read.
#[derive(Clone, PartialEq, Eq)]
struct Stamp {
    size: u64,
    changed: Option<SystemTime>,
    /// Saving is by rename: a new file has another inode.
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

/// Locks `family.json` across processes (the app and the terminal) while
/// reading and saving. If no lock is possible, it carries on: merging on
/// reread covers the rest.
fn lock_file(path: &Path) -> Option<std::fs::File> {
    let lock_path = path.with_extension("lock");
    // Only a regular file: a FIFO would hang the `open` (and the app with it),
    // and a symbolic link would take it somewhere else. Without a lock, merging
    // on reread covers the rest.
    if std::fs::symlink_metadata(&lock_path).is_ok_and(|m| !m.is_file()) {
        return None;
    }
    let f = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(lock_path)
        .ok()?;
    f.lock().ok()?;
    Some(f)
}

/// What is on disk, merged with what is in memory: the entries of both (they
/// are signed, the union is safe), the most recent renewal, the latest
/// instant, and each request seen since its first sighting. A disk with a
/// problem rules: nothing is written until it is resolved.
fn merge_with_disk(memory: &State, disk: State, path: &Path) -> State {
    let mut f = disk;
    if f.problem.is_some() {
        return f;
    }
    // The file vanished while the list was in memory (and the pin is there):
    // the in-memory one stays, and the caller saves it again. Leaving the family
    // removes the pin first.
    if f.list.is_none() && memory.list.is_some() && std::fs::symlink_metadata(path.with_file_name(PIN)).is_ok() {
        f.list = memory.list.clone();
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

/// Reads the `family.json` at `path`. Missing: no family. Of the entries,
/// the valid ones stay, with a problem if any is invalid.
fn read_from_disk(path: &Path) -> State {
    let stamp = stamp(path);
    let bytes = crate::disk::read_with_limit(path, LIST_LIMIT);
    State { stamp, ..interpret(path, std::fs::symlink_metadata(path).is_ok(), bytes) }
}

fn interpret(path: &Path, exists: bool, bytes: Option<Vec<u8>>) -> State {
    let parsed: Option<Saved> = bytes.and_then(|b| serde_json::from_slice(&b).ok());
    let mut problem = (exists && parsed.is_none()).then(|| {
        format!("não consegui ler {}: a lista da família e as revogações não valem", path.display())
    });
    let g = parsed.unwrap_or_default();
    let mut list = None;
    if let Some(t) = g.list {
        // The root pinned on joining; on an admin device, also that of its key.
        let key_root = admin_key_root(&path.with_file_name(ADMIN_KEY_FILE))
            .or_else(|| read_pin(&path.with_file_name(PIN)));
        let not_followed = |why: &str| {
            format!("{} {why}: não se segue; para recomeçar, tira-o de lá", path.display())
        };
        match List::import_counting(t, Rigor::WhatCounts) {
            Err(_) => problem = Some(not_followed("não é uma lista que se leia")),
            // An empty list for the root can be forged by anyone who knows the public
            // key: it is not a family (the same thing `follow` rejects).
            Ok((l, _)) if l.admins(&Matured::new()).is_empty() => {
                problem = Some(not_followed("tem uma lista sem administradores"));
            }
            // The pinned root says which family it is: a file from another one does not
            // switch family silently.
            Ok((l, _)) if key_root.is_some_and(|r| r != l.root()) => {
                problem = Some(not_followed("é de outra família, não da que este aparelho fixou ao entrar"));
            }
            Ok((l, discarded)) => {
                // An invalid entry may be a revocation: saving over would erase it.
                if discarded > 0 {
                    problem = Some(format!(
                        "{} tem atos que não valem ({discarded}): segue-se o resto, sem escrever por cima \
                         (repara-se na aba Família, ou com pombo family repair)",
                        path.display()
                    ));
                }
                list = Some(l);
            }
        }
    }
    let seen_requests = g
        .seen_requests
        .iter()
        .filter_map(|(id, t)| Some((hex::decode(id).ok()?.try_into().ok()?, *t)))
        .collect();
    State {
        list,
        renewed: g.renewed,
        max_seen: g.max_seen,
        seen_saved: g.max_seen,
        seen_requests,
        problem,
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
        }
    }

    /// Starts counting the wait of requests not seen before.
    fn see_requests(&mut self, now: u64) {
        let Some(list) = &self.list else { return };
        for p in list.requests() {
            self.seen_requests.entry(p.id).or_insert(now);
        }
    }

    /// The validity restarts if, of the entries that were not in `before`, any
    /// renews it ([`List::renews`]). An already expired list too: a new entry
    /// from an admin is proof the family is alive.
    fn renew_if(&mut self, before: &std::collections::BTreeSet<EntryId>, now: u64) {
        let Some(list) = &self.list else { return };
        let new_ones = list.ids().difference(before).copied().collect();
        if list.renews(&new_ones, &self.matured(now)) {
            self.renewed = now;
        }
    }

    /// The requests this device has seen at least [`REMOVAL_WAIT`] ago.
    fn matured(&self, now: u64) -> Matured {
        let wait = REMOVAL_WAIT.as_secs();
        self.seen_requests.iter().filter(|(_, seen)| now >= seen.saturating_add(wait)).map(|(id, _)| *id).collect()
    }

    /// The instant that counts: it never goes backwards.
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

/// Saves the state to `path`, all at once.
fn write(path: &Path, state: &State) -> Result<()> {
    let bytes = serde_json::to_vec_pretty(&state.saved())?;
    // Saving something that then cannot be read would lose the list on the next
    // start.
    if bytes.len() as u64 > LIST_LIMIT {
        bail!("a lista da família ficaria grande demais para ler");
    }
    crate::disk::write_whole(path, &bytes).with_context(|| format!("não consegui gravar {}", path.display()))
}

pub(crate) fn clock() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// The family this device follows. Reads `family.json` when opening and
/// reads it again whenever another process changes it (the terminal with the
/// app open), merging whatever is there with what is in memory.
pub struct Family {
    /// `None`: in memory only.
    path: Option<PathBuf>,
    state: Mutex<State>,
    /// What the exchanges said about this device since it started (memory only):
    /// used to warn of a family no member knows.
    recognition: Mutex<Recognition>,
}

#[derive(Default)]
struct Recognition {
    /// A member already exchanged with this device (200).
    accepted: bool,
    /// Members that replied they do not know it (204).
    rejections: BTreeSet<Fingerprint>,
}

impl Family {
    /// Reads the list. Missing: no family. Of the entries, the valid ones stay (a
    /// touched file does not take every revocation with it). If it exists but
    /// cannot be read, there is no family **and** a [`Family::problem`]; if some
    /// entry is invalid, the rest is followed, also with a problem (and without
    /// writing over, which would erase the entry for good).
    pub fn load(path: PathBuf) -> Self {
        let mut state = read_from_disk(&path);
        // Without touching the latest instant seen: loading is not looking at the
        // list.
        let before = state.seen_requests.len();
        state.see_requests(state.max_seen.max(clock()));
        // A request's wait counts from its first sighting, not from each start: it
        // is saved right away. If that fails, it is counted again next time, which
        // is the safe side.
        if state.seen_requests.len() > before && state.problem.is_none() {
            state = save_merging(&path, &state);
        }
        pin_root_if_missing(&path, &state);
        Self {
            path: Some(path),
            state: Mutex::new(state),
            recognition: Default::default(),
        }
    }

    /// The state, reread and merged if the file changed since last time.
    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        let mut g = self.state.lock().unwrap();
        if let Some(c) = &self.path
            && stamp(c) != g.stamp
        {
            let _lock = lock_file(c);
            let disk = read_from_disk(c);
            let no_disk = disk.list.as_ref().map(List::ids);
            let mut f = merge_with_disk(&g, disk, c);
            // Whoever saved lacked entries this memory has (it saved an old snapshot):
            // they go back to disk right away, or they would be lost on closing.
            if f.problem.is_none() && f.list.as_ref().map(List::ids) != no_disk && write(c, &f).is_ok() {
                f.seen_saved = f.max_seen;
                f.stamp = stamp(c);
            }
            *g = f;
        }
        g
    }

    /// Repairs a `family.json` with invalid entries: keeps it as is alongside
    /// (`family.json.broken-<instant>`) and saves only what is valid, in this
    /// instance too. Returns the copy's path. The broken entries already did not
    /// count; the other devices send the genuine ones again in the list exchange.
    pub fn repair(&self) -> Result<PathBuf> {
        let path = self.path.as_ref().context("esta família não tem ficheiro")?;
        let mut g = self.state.lock().unwrap();
        let _lock = lock_file(path);
        // Read only once: the copy and the repair are of the same bytes.
        let read_back = stamp(path);
        let bytes = crate::disk::read_with_limit(path, LIST_LIMIT);
        let exists = read_back.is_some();
        let parsed = State { stamp: read_back, ..interpret(path, exists, bytes.clone()) };
        // With discarded entries, and only then, there is a list **and** a problem;
        // a file that cannot be read, or cannot be followed, has nothing to salvage.
        if parsed.problem.is_none() || parsed.list.is_none() {
            let why = parsed.problem.clone().unwrap_or_else(|| "não há nada a reparar".into());
            *g = parsed;
            bail!("{why}");
        }
        let original = bytes.context("o ficheiro desapareceu entretanto")?;
        let instant = clock();
        let copy = (0..100)
            .map(|i| match i {
                0 => path.with_file_name(format!("{FAMILY_FILE}.broken-{instant}")),
                _ => path.with_file_name(format!("{FAMILY_FILE}.broken-{instant}-{i}")),
            })
            .find(|c| std::fs::symlink_metadata(c).is_err())
            .context("já há cópias estragadas demais ao lado")?;
        crate::disk::save_new(&copy, &original).with_context(|| format!("não consegui gravar {}", copy.display()))?;
        let mut clean = State { problem: None, ..parsed };
        write(path, &clean)?;
        clean.seen_saved = clean.max_seen;
        clean.stamp = stamp(path);
        *g = clean;
        Ok(copy)
    }

    /// No family and no disk: what tests and devices that have not joined yet
    /// use.
    pub fn none() -> Self {
        Self { path: None, state: Mutex::new(State::empty()), recognition: Default::default() }
    }

    /// The `family.json` exists but was not read: to show the user.
    pub fn problem(&self) -> Option<String> {
        self.state().problem.clone()
    }

    /// Saves `new` and only then puts it in memory: if saving fails, everything
    /// stays as it was. With the file locked, and merged with whatever another
    /// process saved meanwhile: nobody's entry is erased.
    fn exchange(&self, state: &mut State, new: State) -> Result<()> {
        if let Some(problem) = &state.problem {
            bail!("{problem}; não se escreve por cima");
        }
        let mut new = new;
        if let Some(path) = &self.path {
            let _lock = lock_file(path);
            if stamp(path) != state.stamp {
                new = merge_with_disk(&new, read_from_disk(path), path);
                if let Some(problem) = new.problem.clone() {
                    *state = new;
                    bail!("{problem}; não se escreve por cima");
                }
                // The family was left in another process (no file and no pin).
                if new.list.is_none() {
                    *state = new;
                    bail!("este aparelho saiu da família");
                }
                let now = new.max_seen;
                new.see_requests(now);
            }
            write(path, &new)?;
            new.stamp = stamp(path);
        }
        *state = State { seen_saved: new.max_seen, ..new };
        Ok(())
    }

    /// A member exchanged with this device.
    pub fn recognized(&self) {
        self.recognition.lock().unwrap().accepted = true;
    }

    /// A member (`who`) replied that it does not know this device.
    pub fn does_not_recognize_me(&self, who: &PublicIdentity) {
        self.recognition.lock().unwrap().rejections.insert(who.fingerprint());
    }

    /// No member recognizes this device: two already said so (one, if there is
    /// only one other), and none exchanged. It may be a removed admin's stale
    /// copy (see plan/sprints/s07/tidying-review.md).
    pub fn unknown(&self, me: &PublicIdentity) -> bool {
        let Some(list) = self.list() else { return false };
        let others = list.members(&self.matured()).keys().filter(|i| **i != me.fingerprint()).count();
        let r = self.recognition.lock().unwrap();
        !r.accepted && others > 0 && r.rejections.len() >= others.min(2)
    }

    /// Leaves the family: keeps `family.json` and the pin alongside
    /// (`.left-<instant>`), without deleting, and ends up with no family. Only
    /// on a device without an admin key of this family (that one is removed
    /// through the root).
    pub fn leave(&self, admin_path: &Path) -> Result<()> {
        // Only a key in office holds the device in: a removed one leaves like
        // any member (its file stays, harmless).
        if let (Some(key), Some(list)) = (self.my_key(admin_path), self.list())
            && list.admins(&self.matured()).contains_key(&key.public())
        {
            bail!("este aparelho administra a família: retira-se com a raiz, não sai");
        }
        let mut state = self.state();
        if state.list.is_none() && state.problem.is_none() {
            bail!("este aparelho não está em nenhuma família");
        }
        if let Some(path) = &self.path {
            let _lock = lock_file(path);
            let suffix = format!(".left-{}", clock());
            // The pin first: without it, another open process no longer saves the list
            // it has in memory (see `merge_with_disk`).
            for c in [path.with_file_name(PIN), path.clone()] {
                if std::fs::symlink_metadata(&c).is_ok() {
                    let mut destination = c.clone().into_os_string();
                    destination.push(&suffix);
                    std::fs::rename(&c, &destination).with_context(|| format!("não consegui pôr de lado {}", c.display()))?;
                }
            }
        }
        *state = State { stamp: self.path.as_deref().and_then(stamp), ..State::empty() };
        *self.recognition.lock().unwrap() = Recognition::default();
        Ok(())
    }

    /// What the list says about `who`, now.
    pub fn membership(&self, who: &PublicIdentity) -> Membership {
        self.membership_at(who, clock())
    }

    fn membership_at(&self, who: &PublicIdentity, system: u64) -> Membership {
        let mut state = self.state();
        let now = state.now(system);
        if now >= state.seen_saved.saturating_add(SAVE_SEEN) && state.list.is_some() {
            // Only protects against a clock set back after reopening; if saving fails,
            // memory already has the value and it carries on.
            let new = state.clone();
            let _ = self.exchange(&mut state, new);
        }
        let Some(list) = &state.list else { return Membership::Outsider };
        match list.membership(&who.fingerprint(), &state.matured(now)) {
            Membership::Member { .. } if !state.up_to_date(now) => Membership::Outsider,
            p => p,
        }
    }

    /// Joins the family of this `list`: pins the root and the count starts now.
    /// Only without a family yet, and with at least one admin appointed by the
    /// root (an empty list can be forged by anyone who knows the root's public
    /// key). Already in a family, [`Family::merge`] is used, which does not
    /// renew.
    pub fn follow(&self, list: List) -> Result<()> {
        self.follow_at(list, clock())
    }

    fn follow_at(&self, list: List, system: u64) -> Result<()> {
        *self.recognition.lock().unwrap() = Recognition::default();
        let mut state = self.state();
        if state.list.is_some() {
            bail!("este aparelho já está numa família");
        }
        if list.admins(&Matured::new()).is_empty() {
            bail!("a lista não tem nenhum administrador nomeado pela raiz");
        }
        // The root is pinned before the list: if the list does not save, the pin is
        // useless and the next join replaces it.
        if let (Some(path), None) = (&self.path, &state.problem) {
            crate::disk::write_whole(&path.with_file_name(PIN), hex::encode(list.root()).as_bytes())
                .context("não consegui fixar a raiz da família")?;
        }
        let now = state.now(system);
        let mut new = State { list: Some(list), renewed: now, ..state.clone() };
        new.see_requests(now);
        self.exchange(&mut state, new)
    }

    /// Merges `list` into the one being followed. Returns how many entries were
    /// new. The validity restarts if a new entry that counts arrives, from the
    /// root or from an admin in office ([`List::renews`]); contact alone does not
    /// renew (closes L1).
    pub fn merge(&self, list: &List) -> Result<usize> {
        self.merge_at(list, clock())
    }

    fn merge_at(&self, list: &List, system: u64) -> Result<usize> {
        let mut state = self.state();
        let Some(current) = &state.list else { bail!("este aparelho não está em nenhuma família") };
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

    /// If this device administers and its last presence is older than
    /// [`PRESENCE_INTERVAL`], it signs another. Returns whether it signed.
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
        // By the signer's clock, on both sides of the sum: a wrong clock only
        // changes when the next one goes out.
        if list.last_presence(&me).is_some_and(|t| system < t.saturating_add(PRESENCE_INTERVAL.as_secs())) {
            return Ok(false);
        }
        self.sign_at(&key, Action::Presence, system)?;
        Ok(true)
    }

    /// The list being followed.
    pub fn list(&self) -> Option<List> {
        self.state().list.clone()
    }

    /// The list expired on this device (there is a list, and it is no longer
    /// current).
    pub fn expired(&self) -> bool {
        self.expired_at(clock())
    }

    fn expired_at(&self, system: u64) -> bool {
        let mut state = self.state();
        let now = state.now(system);
        state.list.is_some() && !state.up_to_date(now)
    }

    /// How long until the list expires: `None` without a family or if it never
    /// expires; zero if it already expired.
    pub fn remaining(&self) -> Option<Duration> {
        let mut state = self.state();
        let now = state.now(clock());
        let days = state.list.as_ref()?.validity_days(&state.matured(now))?;
        let end = state.renewed.saturating_add(u64::from(days) * DAY);
        Some(Duration::from_secs(end.saturating_sub(now)))
    }
}

/// A freshly founded family, still only in memory: the root, this device's
/// admin key and the list in which the root appoints it and it enrolls this
/// device. Nothing is saved until [`Family::create`]; if it is abandoned
/// before that, the root is lost and no family is left.
pub struct Founding {
    root: FamilyKey,
    admin: FamilyKey,
    list: List,
}

impl Founding {
    /// Founds a family with `me` as first device and admin.
    pub fn new(me: &PublicIdentity) -> Result<Self> {
        let root = FamilyKey::generate();
        let admin = FamilyKey::generate();
        let name = crate::displayable(&me.label);
        let mut list = List::new(root.public());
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

    /// The root, to put on paper or in a file before [`Family::create`].
    pub fn root(&self) -> &FamilyKey {
        &self.root
    }
}

const ADMIN_FORMAT: &str = "pombo-admin-key-v1";

/// The admin key on disk, with the root of the family it belongs to.
#[derive(Serialize, Deserialize)]
struct AdminKeyFile {
    format: String,
    root: String,
    key: String,
}

/// Which family the admin key at `path` belongs to, without opening it.
fn admin_key_root(path: &Path) -> Option<Key> {
    let a: AdminKeyFile = serde_json::from_slice(&crate::disk::read(path)?).ok()?;
    hex::decode(&a.root).ok()?.try_into().ok()
}

/// Reads the admin key from `path`, if it belongs to this `root`.
pub fn load_admin_key(path: &Path, root: &Key) -> Option<FamilyKey> {
    let a: AdminKeyFile = serde_json::from_slice(&crate::disk::read(path)?).ok()?;
    if a.format != ADMIN_FORMAT || a.root != hex::encode(root) {
        return None;
    }
    let bytes: [u8; 32] = hex::decode(&a.key).ok()?.try_into().ok()?;
    Some(FamilyKey::from_bytes(bytes))
}

/// Saves this device's admin key, with the root it belongs to.
pub fn save_admin_key(path: &Path, root: &Key, key: &FamilyKey) -> Result<()> {
    let kept =
        AdminKeyFile { format: ADMIN_FORMAT.into(), root: hex::encode(root), key: hex::encode(key.bytes()) };
    crate::disk::write_whole(path, &serde_json::to_vec_pretty(&kept)?)
        .with_context(|| format!("não consegui gravar {}", path.display()))
}

/// Saves the root encrypted with `password` to a new file: never over
/// another, which could be the only copy of a key.
pub fn save_encrypted_root(path: &Path, key: &FamilyKey, password: &str) -> Result<()> {
    crate::disk::save_new(path, &root::encrypt(key, password)).map_err(|e| {
        if e.kind() == std::io::ErrorKind::AlreadyExists {
            anyhow::anyhow!("{} já existe; escolhe outro nome", path.display())
        } else {
            anyhow::Error::new(e).context(format!("não consegui gravar {}", path.display()))
        }
    })
}

impl Family {
    /// Saves the founded family: first the admin key at `admin_path`, then the
    /// list. Only without a family yet. The root is not saved and is wiped from
    /// memory on leaving here. If the program dies between the two saves, an
    /// admin key without a family is left, harmless, which the next creation
    /// replaces.
    pub fn create(&self, founding: Founding, admin_path: &Path) -> Result<()> {
        if let Some(problem) = self.problem() {
            bail!("{problem}; não se escreve por cima");
        }
        if self.state().list.is_some() {
            bail!("este aparelho já está numa família");
        }
        let Founding { root, admin, list } = founding;
        drop(root);
        save_admin_key(admin_path, &list.root(), &admin)?;
        self.follow(list)
    }

    /// Signs `action` with `key` (the root or this device's admin key) and saves.
    /// Rejects what would do nothing (see `List::why_not`).
    pub fn sign(&self, key: &FamilyKey, action: Action) -> Result<()> {
        self.sign_at(key, action, clock())
    }

    fn sign_at(&self, key: &FamilyKey, action: Action, system: u64) -> Result<()> {
        let mut state = self.state();
        let now = state.now(system);
        let Some(current) = &state.list else { bail!("este aparelho não está em nenhuma família") };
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

    /// The removal requests that already take effect on this device.
    pub fn matured(&self) -> Matured {
        let mut state = self.state();
        let now = state.now(clock());
        state.matured(now)
    }

    /// How long until request `id` takes effect on this device (zero if it
    /// already does).
    pub fn missing(&self, id: &EntryId) -> Option<Duration> {
        let mut state = self.state();
        let now = state.now(clock());
        let seen = *state.seen_requests.get(id)?;
        let end = seen.saturating_add(REMOVAL_WAIT.as_secs());
        Some(Duration::from_secs(end.saturating_sub(now)))
    }

    /// Whether `key` is the root of the family this device follows.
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

    /// A family with one admin and the tablet enrolled.
    fn setup() -> Setup {
        let root = FamilyKey::generate();
        let admin = FamilyKey::generate();
        let tablet = Identity::generate("Tablet").public();
        let mut list = List::new(root.public());
        list.sign(&root, Action::Appoint { admin: admin.public(), name: "A".into(), device: None }, 0).unwrap();
        list.sign(&admin, Action::Enroll { fingerprint: tablet.fingerprint(), name: "Tablet".into() }, 0).unwrap();
        Setup { root, admin, list, tablet }
    }

    /// Far in the future: the real clock never catches up, and the tests with an
    /// injected time do not depend on the day they run.
    const T0: u64 = 4_000_000_000;

    /// `f`'s list with a new presence from `admin`.
    fn with_presence(f: &Family, admin: &FamilyKey, when: u64) -> List {
        let mut l = f.list().unwrap();
        l.sign(admin, Action::Presence, when).unwrap();
        l
    }

    #[test]
    fn create_saves_the_admin_key_and_the_list_and_only_once() {
        let d = std::env::temp_dir().join(format!("pombo-criar-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let me = Identity::generate("Portátil").public();
        let f = Family::load(d.join(FAMILY_FILE));
        let founding = Founding::new(&me).unwrap();
        let root = founding.root().public();
        let secret_value = hex::encode(founding.root().bytes());
        f.create(founding, &d.join(ADMIN_KEY_FILE)).unwrap();

        // The list survives reopening; this device is a member; the root checks
        // out.
        let reopened = Family::load(d.join(FAMILY_FILE));
        assert!(matches!(reopened.membership(&me), Membership::Member { .. }));
        assert!(reopened.is_root(&root));
        assert!(!reopened.is_root(&FamilyKey::generate().public()));
        // The admin key is the one the root appointed, and it only opens for it.
        let admin = load_admin_key(&d.join(ADMIN_KEY_FILE), &root).unwrap();
        assert!(reopened.list().unwrap().admins(&Matured::new()).contains_key(&admin.public()));
        assert!(load_admin_key(&d.join(ADMIN_KEY_FILE), &[0; 32]).is_none());
        // The root was not left in the clear anywhere.
        for file in std::fs::read_dir(&d).unwrap() {
            let bytes = std::fs::read(file.unwrap().path()).unwrap();
            assert!(!String::from_utf8_lossy(&bytes).contains(&secret_value));
        }
        // Creating again, already with a family, does not touch the admin key.
        let before = std::fs::read(d.join(ADMIN_KEY_FILE)).unwrap();
        assert!(reopened.create(Founding::new(&me).unwrap(), &d.join(ADMIN_KEY_FILE)).is_err());
        assert_eq!(std::fs::read(d.join(ADMIN_KEY_FILE)).unwrap(), before);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_broken_entry_in_the_file_warns_and_is_not_overwritten() {
        let d = std::env::temp_dir().join(format!("pombo-estragado-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let mut m = setup();
        m.list
            .sign(&m.admin, Action::Revoke { fingerprint: m.tablet.fingerprint(), name: "Tablet".into() }, 0)
            .unwrap();
        let f = Family::load(d.join(FAMILY_FILE));
        f.follow_at(m.list, T0).unwrap();
        // Breaks the signature of an entry on disk.
        let path = d.join(FAMILY_FILE);
        let mut g: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        // The revocation: that is what must not be lost.
        let i = g["list"]["entries"]
            .as_array()
            .unwrap()
            .iter()
            .position(|a| a["body"].as_str().unwrap().contains("\"revoke\""))
            .unwrap();
        let signature = g["list"]["entries"][i]["signature"].as_str().unwrap().to_string();
        let swapped = format!("{}{}", if signature.starts_with('0') { '1' } else { '0' }, &signature[1..]);
        g["list"]["entries"][i]["signature"] = swapped.into();
        std::fs::write(&path, serde_json::to_vec(&g).unwrap()).unwrap();
        let before = std::fs::read(&path).unwrap();

        let reopened = Family::load(path.clone());
        assert!(reopened.problem().is_some_and(|p| p.contains("não valem")));
        // Saving (the instant seen, a renewal) does not erase the entry from disk.
        let _ = reopened.membership_at(&m.tablet, T0 + 10 * DAY);
        assert!(reopened.merge_at(&with_presence(&reopened, &m.admin, 1), T0 + 10 * DAY).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), before);

        // Repairing on the open instance (the app's): the file is copied as it was,
        // the new one only has what is valid, and the instance itself no longer has
        // the problem and saves again.
        let copy = reopened.repair().unwrap();
        assert_eq!(std::fs::read(&copy).unwrap(), before);
        assert!(reopened.problem().is_none());
        reopened.merge_at(&with_presence(&reopened, &m.admin, 1), T0 + 11 * DAY).unwrap();
        assert!(Family::load(path.clone()).problem().is_none());
        assert!(reopened.repair().is_err(), "there is nothing to repair");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// The app open and the terminal on the same folder: what one saves, the
    /// other sees and does not erase.
    #[test]
    fn two_processes_on_the_same_file_do_not_lose_each_others_entries() {
        let d = dir("dois-processos");
        let m = setup();
        let path = d.join(FAMILY_FILE);
        let app = Family::load(path.clone());
        app.follow_at(m.list.clone(), T0).unwrap();
        assert!(matches!(app.membership_at(&m.tablet, T0), Membership::Member { .. }));
        // The terminal revokes the tablet.
        let terminal = Family::load(path.clone());
        terminal
            .sign_at(&m.admin, Action::Revoke { fingerprint: m.tablet.fingerprint(), name: "Tablet".into() }, T0 + 1)
            .unwrap();
        // The app sees it at once, without reopening...
        assert_eq!(app.membership_at(&m.tablet, T0 + 2), Membership::Revoked);
        // ...and its next action does not erase it.
        app.sign_at(&m.admin, Action::Validity { days: Some(30) }, T0 + 3).unwrap();
        assert_eq!(Family::load(path.clone()).membership_at(&m.tablet, T0 + 4), Membership::Revoked);
        // The other way round too: the terminal with an old snapshot saves, and
        // what the app had saved afterwards is merged back in.
        let old = Family::load(path.clone());
        app.sign_at(&m.admin, Action::Validity { days: Some(365) }, T0 + 5).unwrap();
        old.sign_at(&m.admin, Action::Presence, T0 + 6).unwrap();
        let read_back = Family::load(path.clone()).list().unwrap();
        assert_eq!(read_back.validity_days(&Matured::new()), Some(365), "the app's validity was lost");
        assert_eq!(read_back.last_presence(&m.admin.public()), Some(T0 + 6));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Unknown: two members say they do not know this device and none exchanged.
    /// One that exchanges clears the warning; joining another family starts
    /// over.
    #[test]
    fn unknown_only_without_any_member_that_exchanges() {
        let m = setup();
        let me = Identity::generate("Eu").public();
        let other = Identity::generate("Outro").public();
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
    }

    /// The `family.json` vanishes with the app open (the pin stays): the list in
    /// memory is not lost, and the next action saves it again. Leaving removes
    /// the pin first, and then another process does not save it again.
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
        // Leaving in another process: the app, when acting, does not resurrect the
        // family.
        let other = Family::load(path.clone());
        other.leave(&d.join(ADMIN_KEY_FILE)).unwrap();
        assert!(app.sign_at(&m.admin, Action::Validity { days: Some(90) }, T0 + 2).is_err());
        assert!(!path.exists(), "the family came back after leaving");
        assert!(app.list().is_none());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Someone saves an old snapshot over it, without merging (an earlier
    /// version, a copy by hand): whoever has the entries in memory puts them back
    /// on disk on noticing the change, without waiting for the next action.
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
        assert_eq!(app.membership_at(&m.tablet, T0 + 2), Membership::Revoked);
        assert_eq!(Family::load(path.clone()).membership_at(&m.tablet, T0 + 3), Membership::Revoked);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_wait_for_a_request_that_arrives_in_the_file_is_saved_on_open() {
        let d = dir("pedido-no-ficheiro");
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
        // Like a file copied from another device, or from an earlier version: the
        // request is there, the time it was seen is not.
        let mut g: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        g.as_object_mut().unwrap().remove("pedidos_vistos");
        std::fs::write(&path, serde_json::to_vec(&g).unwrap()).unwrap();

        let seen = |path: &Path| -> Option<u64> {
            let g: serde_json::Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
            g["seen_requests"].as_object()?.values().next()?.as_u64()
        };
        drop(Family::load(path.clone()));
        let first = seen(&path).expect("opening did not save when the request was seen");
        // Opening again does not restart the count.
        drop(Family::load(path.clone()));
        assert_eq!(seen(&path), Some(first));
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
        // Repeating the request does nothing, and is rejected.
        assert!(f.sign_at(&other, ask, T0).is_err());
        let admin_of = |f: &Family, t: u64| {
            let mut e = f.state.lock().unwrap();
            let now = e.now(t);
            e.list.as_ref().unwrap().admins(&e.matured(now)).contains_key(&m.admin.public())
        };
        let wait = REMOVAL_WAIT.as_secs();
        assert!(admin_of(&f, T0 + wait - 1));
        // Reopened, the count carries on from the same point.
        let f = Family::load(d.join(FAMILY_FILE));
        assert!(admin_of(&f, T0 + wait - 1));
        assert!(!admin_of(&f, T0 + wait));
        // They left, and the request had an empty `keep`: the tablet they enrolled
        // stops being a member.
        assert_eq!(f.membership_at(&m.tablet, T0 + wait), Membership::Outsider);
        // The target cancels after it took effect: they come back, and the tablet
        // with them.
        let request = f.list().unwrap().requests()[0].id;
        f.sign_at(&m.admin, Action::CancelRemoval { request }, T0 + wait).unwrap();
        assert!(admin_of(&f, T0 + wait + 1));
        assert!(matches!(f.membership_at(&m.tablet, T0 + wait + 1), Membership::Member { .. }));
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
        // The request was signed "a long time ago", but only arrives now.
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
        let id = list.requests()[0].id;
        assert!(f.missing(&id).unwrap() > REMOVAL_WAIT - Duration::from_secs(60));
    }

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("pombo-familia-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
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
        let root = FamilyKey::generate().public();
        let saved = serde_json::json!({ "list": { "root": hex::encode(root), "entries": [] }, "renewed": 0, "max_seen": 0 });
        std::fs::write(d.join(FAMILY_FILE), serde_json::to_vec(&saved).unwrap()).unwrap();
        let f = Family::load(d.join(FAMILY_FILE));
        assert!(f.list().is_none());
        assert!(f.problem().is_some_and(|p| p.contains("sem administradores")));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_family_json_from_another_family_does_not_switch_family_silently() {
        let (a, b) = (dir("troca-a"), dir("troca-b"));
        let me = Identity::generate("Portátil").public();
        let fa = Founding::new(&me).unwrap();
        let root_a = fa.root().public();
        Family::load(a.join(FAMILY_FILE)).create(fa, &a.join(ADMIN_KEY_FILE)).unwrap();
        Family::load(b.join(FAMILY_FILE)).create(Founding::new(&me).unwrap(), &b.join(ADMIN_KEY_FILE)).unwrap();
        std::fs::copy(b.join(FAMILY_FILE), a.join(FAMILY_FILE)).unwrap();
        let f = Family::load(a.join(FAMILY_FILE));
        assert!(f.list().is_none() && !f.is_root(&root_a));
        assert!(f.problem().is_some_and(|p| p.contains("outra família")));
        // And it is not written over: A's family comes back if the file does.
        assert!(f.create(Founding::new(&me).unwrap(), &a.join(ADMIN_KEY_FILE)).is_err());
        let _ = std::fs::remove_dir_all(&a);
        let _ = std::fs::remove_dir_all(&b);
    }

    #[test]
    fn expires_by_duration_and_a_clock_set_back_does_not_extend_it() {
        let m = setup();
        let f = Family::none();
        f.follow_at(m.list, T0).unwrap();
        let member = |t| matches!(f.membership_at(&m.tablet, t), Membership::Member { .. });

        // A new presence from the admin restarts the count.
        f.merge_at(&with_presence(&f, &m.admin, 1), T0 + 89 * DAY).unwrap();
        assert!(member(T0 + 179 * DAY));
        assert!(!member(T0 + 179 * DAY + 1));
        // An instant after the end was already seen: setting the clock back does
        // not resurrect it.
        assert!(!member(T0));
        // The same list again brings nothing new, and does not renew.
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
        // An empty list of the same root can be forged by anyone: it does not serve
        // to join.
        assert!(f.follow_at(List::new(m.list.root()), T0).is_err());
        f.follow_at(m.list.clone(), T0).unwrap();
        // Already inside, joining again (even with the same list) does not renew.
        assert!(f.follow_at(m.list.clone(), T0 + 80 * DAY).is_err());
        // A new entry from a removed admin does not renew: that is the case of
        // someone no longer in charge, and of a revoked device bringing lists from
        // elsewhere.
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
        // Signed through the library after being removed: it goes in, does not
        // count, does not renew.
        let mut late = l;
        late.sign(&other, Action::Presence, 9).unwrap();
        assert_eq!(g.merge_at(&late, T0 + 85 * DAY).unwrap(), 1);
        assert!(!matches!(g.membership_at(&m.tablet, T0 + 91 * DAY), Membership::Member { .. }), "renewed without an entry from an admin");
    }

    #[test]
    fn presence_is_signed_once_a_week_and_renews_whoever_receives_it() {
        let d = dir("presenca");
        let me = Identity::generate("Portátil").public();
        let f = Family::load(d.join(FAMILY_FILE));
        f.create(Founding::new(&me).unwrap(), &d.join(ADMIN_KEY_FILE)).unwrap();
        let admin = d.join(ADMIN_KEY_FILE);
        assert!(f.presence_at(&admin, T0).unwrap(), "the first presence");
        assert!(!f.presence_at(&admin, T0 + DAY).unwrap(), "another on the same day");
        let week = PRESENCE_INTERVAL.as_secs();
        assert!(f.presence_at(&admin, T0 + week).unwrap());
        // Someone who does not administer does not sign.
        assert!(!Family::none().presence_at(&admin, T0).unwrap());
        assert!(!f.presence_at(&d.join("sem-chave"), T0 + 3 * week).unwrap());
        // A member that receives it renews: it follows the old list and expires
        // without it.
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
        // A family.json from another family put in its place: not followed, and it
        // says so.
        let other = setup();
        Family::load(b.join(FAMILY_FILE)).follow_at(other.list, T0).unwrap();
        std::fs::copy(b.join(FAMILY_FILE), a.join(FAMILY_FILE)).unwrap();
        let f = Family::load(a.join(FAMILY_FILE));
        assert!(f.list().is_none());
        assert!(f.problem().is_some_and(|p| p.contains("outra família")));
        let _ = std::fs::remove_dir_all(&a);
        let _ = std::fs::remove_dir_all(&b);
    }

    /// A member that already followed the list before the pin pins the root on
    /// the first start; from then on, a file with another root is not followed.
    #[test]
    fn a_member_without_a_pin_pins_the_root_on_open() {
        let (a, b) = (dir("sem-pino-a"), dir("sem-pino-b"));
        let m = setup();
        Family::load(a.join(FAMILY_FILE))
            .follow_at(m.list.clone(), T0)
            .unwrap();
        std::fs::remove_file(a.join(PIN)).unwrap();
        assert!(Family::load(a.join(FAMILY_FILE)).list().is_some());
        assert_eq!(
            read_pin(&a.join(PIN)),
            Some(m.list.root()),
            "fixou ao abrir"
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

    /// `load` saves the seen requests merging the disk: an entry another process
    /// saved meanwhile is not erased.
    #[test]
    fn saving_seen_requests_does_not_erase_another_processs_entry() {
        let d = dir("pedidos-juntando");
        let m = setup();
        let path = d.join(FAMILY_FILE);
        Family::load(path.clone())
            .follow_at(m.list.clone(), T0)
            .unwrap();
        let parsed = read_from_disk(&path);
        // Another process revokes the tablet after this read.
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
            Family::load(path).membership_at(&m.tablet, T0 + 2),
            Membership::Revoked
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    /// A FIFO in place of the lock does not hang the writer (it was the D6
    /// class).
    #[cfg(unix)]
    #[test]
    fn a_fifo_at_the_lock_does_not_hang() {
        let d = dir("trava-fifo");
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
        let c = path.clone();
        std::thread::spawn(move || {
            let r = Family::load(c).follow_at(m.list, T0);
            let _ = tx.send(r.is_ok());
        });
        assert_eq!(
            rx.recv_timeout(std::time::Duration::from_secs(5)),
            Ok(true),
            "prendeu ou falhou"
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
        assert_eq!(f.membership_at(&m.tablet, T0 + 1000 * DAY), Membership::Revoked);
    }

    #[test]
    fn never_does_not_expire_and_without_family_nobody_is_a_member() {
        let mut m = setup();
        m.list.sign(&m.admin, Action::Validity { days: None }, 0).unwrap();
        let f = Family::none();
        assert_eq!(f.membership_at(&m.tablet, T0), Membership::Outsider);
        f.follow_at(m.list, T0).unwrap();
        assert!(matches!(f.membership_at(&m.tablet, T0 + 5000 * DAY), Membership::Member { .. }));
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
        // The count is still T0's.
        assert!(!matches!(f.membership_at(&m.tablet, T0 + 91 * DAY), Membership::Member { .. }));
    }

    #[test]
    fn a_large_list_is_read_and_an_unreadable_file_is_not_erased() {
        let dir = std::env::temp_dir().join(format!("pombo-familia-grande-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join(FAMILY_FILE);
        // More than 1 MiB, the limit of the other records.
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

        // Unreadable: no family, with the problem in sight, and nothing written
        // over.
        std::fs::write(&path, b"lixo").unwrap();
        let f = Family::load(path.clone());
        assert!(f.problem().is_some());
        assert!(f.follow_at(setup().list, T0).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"lixo");
        // Missing is not a problem: it just means not being in a family.
        assert!(Family::load(dir.join("nenhum.json")).problem().is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn survives_reopening_with_the_count_and_the_latest_instant() {
        let dir = std::env::temp_dir().join(format!("pombo-familia-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join(FAMILY_FILE);
        let m = setup();
        let f = Family::load(path.clone());
        f.follow_at(m.list, T0).unwrap();
        // An instant far ahead was seen (saved, once past the margin).
        assert_eq!(f.membership_at(&m.tablet, T0 + 100 * DAY), Membership::Outsider);
        drop(f);

        let f = Family::load(path.clone());
        // The clock went back with the device switched off: it stays expired.
        assert_eq!(f.membership_at(&m.tablet, T0 + DAY), Membership::Outsider);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
