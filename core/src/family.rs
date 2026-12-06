//! The family list: a set of signed entries.
//!
//! The list **is** the action log. Each entry says who made it (`author`, an
//! Ed25519 key), what it did and in which family, and comes signed. The state
//! (who is an admin, who is a member, who was revoked, how long the list is
//! valid) derives from the entries. Merging two lists is a union of sets: the
//! result does not depend on order and merging twice changes nothing, so two
//! admins can make changes at the same time without losing any.
//!
//! The signature covers the body bytes as they travel and are stored; no
//! canonical serialization is needed.
//!
//! There is no disk or clock here: validity is counted on the device, in
//! `net`.

use std::collections::{BTreeMap, BTreeSet};

use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use serde::{Deserialize, Serialize};

use crate::{Error, Result};

/// Ed25519 public key of the root or of an admin.
pub type Key = [u8; 32];
/// Full fingerprint of a device ([`crate::identity::PublicIdentity::fingerprint`]).
pub type Fingerprint = [u8; 32];
/// Identity of an entry: the BLAKE3 of the author and the body.
pub type EntryId = [u8; 32];
/// The removal requests this device has seen long enough ago (48 h). Counted
/// by `net`, with the device's clock; there is no clock here.
pub type Matured = BTreeSet<EntryId>;
/// Maximum number of admins at once.
pub const MAX_ADMINS: usize = 3;

/// Domain separation: an entry's signature is good for nothing else.
const DOMAIN: &[u8] = b"pombo-family-v1\0";

/// Validity periods admins can choose, in days.
pub const VALIDITIES: [u32; 3] = [30, 90, 365];
/// The validity when no admin chose one.
pub const DEFAULT_VALIDITY: u32 = 90;
/// Longest name in an entry, in characters. New entries are signed with the
/// name cut; when reading, a longer name is cut for display and the entry
/// still counts. The name never decides who may do what: if it did, a device
/// with a long label could not be revoked. The list's size is bounded by
/// whoever stores it.
pub const MAX_NAME: usize = 120;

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
            | Action::RequestRemoval { name, .. } => cut(name),
            Action::Validity { .. } | Action::CancelRemoval { .. } | Action::Presence | Action::Unknown => {}
        }
    }
}

/// Bytes in hexadecimal in the JSON, read and compared at a glance.
/// Lists of identities in hexadecimal.
mod hexas {
    use serde::{Deserialize, Deserializer, Serializer, de::Error, ser::SerializeSeq};

    pub fn serialize<S: Serializer>(v: &[[u8; 32]], s: S) -> Result<S::Ok, S::Error> {
        let mut seq = s.serialize_seq(Some(v.len()))?;
        for b in v {
            seq.serialize_element(&hex::encode(b))?;
        }
        seq.end()
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<[u8; 32]>, D::Error> {
        Vec::<String>::deserialize(d)?
            .iter()
            .map(|t| hex::decode(t).map_err(D::Error::custom)?.try_into().map_err(|_| D::Error::custom("tamanho errado")))
            .collect()
    }
}

pub(crate) mod hexa {
    use serde::{Deserialize, Deserializer, Serializer, de::Error};

    pub fn serialize<S: Serializer, const N: usize>(b: &[u8; N], s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&hex::encode(b))
    }

    pub fn deserialize<'de, D: Deserializer<'de>, const N: usize>(d: D) -> Result<[u8; N], D::Error> {
        let text = String::deserialize(d)?;
        hex::decode(&text)
            .map_err(D::Error::custom)?
            .try_into()
            .map_err(|_| D::Error::custom("tamanho errado"))
    }
}

/// Like `hexa`, for an optional field (absent in older entries).
mod hexa_optional {
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(b: &Option<[u8; 32]>, s: S) -> Result<S::Ok, S::Error> {
        match b {
            Some(b) => super::hexa::serialize(b, s),
            None => s.serialize_none(),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<[u8; 32]>, D::Error> {
        #[derive(Deserialize)]
        struct Hexa(#[serde(with = "super::hexa")] [u8; 32]);
        Ok(Option::<Hexa>::deserialize(d)?.map(|h| h.0))
    }
}

/// A family signing key: the root's or an admin's. Separate from the device
/// identity.
pub struct FamilyKey(SigningKey);

/// Only shows the public key: the secret one never ends up in a log.
impl std::fmt::Debug for FamilyKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "ChaveDeFamilia({})", hex::encode(self.public()))
    }
}

impl FamilyKey {
    pub fn generate() -> Self {
        Self(SigningKey::generate(&mut rand::rng()))
    }

    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(SigningKey::from_bytes(&bytes))
    }

    /// The secret, for storing. Treat it as such.
    pub fn bytes(&self) -> [u8; 32] {
        self.0.to_bytes()
    }

    pub fn public(&self) -> Key {
        self.0.verifying_key().to_bytes()
    }

    /// Signs a message that is not an entry (an invitation, for instance). The
    /// caller gives it its own domain, so it cannot serve as an entry.
    pub fn sign_message(&self, message: &[u8]) -> [u8; 64] {
        self.0.sign(message).to_bytes()
    }
}

/// Whether `key` signed `message` (strict verification, as for entries).
pub fn verify_message(key: &Key, message: &[u8], signature: &[u8; 64]) -> bool {
    VerifyingKey::from_bytes(key).is_ok_and(|k| {
        k.verify_strict(message, &Signature::from_bytes(signature))
            .is_ok()
    })
}

/// What an entry does.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Action {
    /// The root appoints an admin. `device`: the fingerprint of the device that
    /// holds the key (older entries lack it): revoking it takes from the key the
    /// power to renew the list, and the panel warns that it still has to be
    /// removed.
    Appoint {
        #[serde(with = "hexa")]
        admin: Key,
        name: String,
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            with = "hexa_optional"
        )]
        device: Option<Fingerprint>,
    },
    /// An admin enrolls a device.
    Enroll {
        #[serde(with = "hexa")]
        fingerprint: Fingerprint,
        name: String,
    },
    /// An admin revokes a device. Forever.
    Revoke {
        #[serde(with = "hexa")]
        fingerprint: Fingerprint,
        name: String,
    },
    /// An admin chooses the validity: one of [`VALIDITIES`] or, with `None`,
    /// never expires.
    Validity { days: Option<u32> },
    /// The root removes an admin: immediately and forever. Of their entries only
    /// those in `keep` still count; revocations all count (D3).
    Remove {
        #[serde(with = "hexa")]
        admin: Key,
        name: String,
        #[serde(with = "hexas")]
        keep: Vec<EntryId>,
    },
    /// An admin requests another's removal: it takes effect when the device has
    /// seen it for 48 h and nobody cancelled it. `keep` as in `Remove`.
    RequestRemoval {
        #[serde(with = "hexa")]
        admin: Key,
        name: String,
        #[serde(with = "hexas")]
        keep: Vec<EntryId>,
    },
    /// The target (or the root) cancels a removal request, at any time.
    CancelRemoval {
        #[serde(with = "hexa")]
        request: EntryId,
    },
    /// An admin says they are here. Changes nothing in the state; it makes the
    /// validity restart on the devices it reaches (see [`List::renews`]). Admin
    /// devices sign one a week.
    Presence,
    /// An action from a newer version. Stored and passed along, but changes
    /// nothing here.
    #[serde(other)]
    Unknown,
}

#[derive(Serialize, Deserialize)]
struct Body {
    #[serde(with = "hexa")]
    family: Key,
    order: u64,
    when: u64,
    action: Action,
}

/// An entry as it travels and is stored.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    /// The body JSON; the signature covers these bytes.
    pub body: String,
    #[serde(with = "hexa")]
    pub author: Key,
    #[serde(with = "hexa")]
    pub signature: [u8; 64],
}

impl Entry {
    pub fn id(&self) -> EntryId {
        let mut h = blake3::Hasher::new();
        h.update(b"pombo-entry-v1");
        h.update(&self.author);
        h.update(self.body.as_bytes());
        *h.finalize().as_bytes()
    }
}

/// An already verified entry, for reading.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Admission {
    /// Lamport clock: 1 + the highest order the author had seen.
    pub order: u64,
    /// Seconds since 1970 on the signer's clock. Display only.
    pub when: u64,
    pub author: Key,
    pub action: Action,
}

/// The list as it travels and is stored: the root and the entries.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Transport {
    #[serde(with = "hexa")]
    pub root: Key,
    pub entries: Vec<Entry>,
}

/// What to do with entries that are invalid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rigor {
    /// A single invalid one rejects everything: for lists coming from outside.
    All,
    /// Keep whatever is valid: for reading from disk, where a touched file should
    /// not take every revocation with it.
    WhatCounts,
}

/// What the list says about a device. No validity: that is counted on the
/// device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Membership {
    Member { name: String },
    Revoked,
    Outsider,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct List {
    root: Key,
    /// By entry identity.
    entries: BTreeMap<[u8; 32], (Entry, Admission)>,
}

/// Whether the author of `e` may sign that action, in this family with these
/// appointees. Ignores removals: those change the state, not the entry's
/// validity, so the list merges without depending on anyone's clock.
fn may(root: &Key, appointed: &BTreeSet<Key>, e: &Admission) -> bool {
    match &e.action {
        Action::Appoint { .. } | Action::Remove { .. } => e.author == *root,
        Action::Enroll { .. } | Action::Revoke { .. } | Action::RequestRemoval { .. } | Action::Presence => {
            appointed.contains(&e.author)
        }
        Action::Validity { days } => appointed.contains(&e.author) && days.is_none_or(|d| VALIDITIES.contains(&d)),
        Action::CancelRemoval { .. } | Action::Unknown => e.author == *root || appointed.contains(&e.author),
    }
}

/// A removal request, for display.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub id: EntryId,
    /// Who requested it.
    pub author: Key,
    /// Who leaves, and the name it was requested with.
    pub admin: Key,
    pub name: String,
    pub cancelled: bool,
}

/// Who administers now, and what remains of the removed.
struct View {
    /// The admins in office, in order of appointment (at most three).
    admins: Vec<(Key, String)>,
    /// The removed, with their entries that still count.
    removed: BTreeMap<Key, BTreeSet<EntryId>>,
    /// Appointees beyond the three: they wait, without acting, for one of the
    /// three to leave.
    standby: Vec<(Key, String)>,
    /// Whoever was in office at some point: their revocations always count,
    /// however they left (revoking is forever, and an empty `keep` does not undo
    /// it).
    revoke_them: BTreeSet<Key>,
}

fn error(reason: impl Into<String>) -> Error {
    Error::Family(reason.into())
}

/// Verifies the signature and reads the body, ignoring whom the author may
/// sign for.
fn open(root: &Key, entry: &Entry) -> Result<Admission> {
    let key = VerifyingKey::from_bytes(&entry.author).map_err(|_| error("autor não é uma chave"))?;
    let mut message = DOMAIN.to_vec();
    message.extend_from_slice(entry.body.as_bytes());
    key
        .verify_strict(&message, &Signature::from_bytes(&entry.signature))
        .map_err(|_| Error::BadSignature)?;
    let body: Body = serde_json::from_str(&entry.body).map_err(|e| error(format!("corpo ilegível: {e}")))?;
    if body.family != *root {
        return Err(error("ato de outra família"));
    }
    let mut action = body.action;
    action.cut_name();
    Ok(Admission { order: body.order, when: body.when, author: entry.author, action })
}

impl List {
    /// An empty family list for this root.
    pub fn new(root: Key) -> Self {
        Self { root, entries: BTreeMap::new() }
    }

    /// The root key, which identifies the family.
    pub fn root(&self) -> Key {
        self.root
    }

    /// Builds the list from the entries, verifying each one.
    pub fn import(t: Transport, rigor: Rigor) -> Result<Self> {
        Ok(Self::import_counting(t, rigor)?.0)
    }

    /// Like [`List::import`], and says how many entries were invalid (signature,
    /// family or author). A repeated entry does not count: it is the same entry.
    pub fn import_counting(t: Transport, rigor: Rigor) -> Result<(Self, usize)> {
        let mut open_ones = BTreeMap::new();
        let mut discarded = 0;
        for entry in t.entries {
            match open(&t.root, &entry) {
                Ok(item) => {
                    open_ones.insert(entry.id(), (entry, item));
                }
                Err(e) if rigor == Rigor::All => return Err(e),
                Err(_) => discarded += 1,
            }
        }
        // Who may do what depends on all the entries (the appointment may come after
        // the appointee's entries), so it is only checked at the end.
        let admins: BTreeSet<Key> = open_ones
            .values()
            .filter_map(|(_, e)| match e.action {
                Action::Appoint { admin, .. } if e.author == t.root => Some(admin),
                _ => None,
            })
            .collect();
        let before = open_ones.len();
        open_ones.retain(|_, (_, e)| may(&t.root, &admins, e));
        if rigor == Rigor::All && open_ones.len() != before {
            return Err(error("ato de quem não o podia fazer"));
        }
        discarded += before - open_ones.len();
        Ok((Self { root: t.root, entries: open_ones }, discarded))
    }

    pub fn export(&self) -> Transport {
        Transport { root: self.root, entries: self.entries.values().map(|(a, _)| a.clone()).collect() }
    }

    /// Merges `other` into this list, all at once: either everything goes in, or
    /// nothing changes. Returns how many entries were new.
    pub fn merge(&mut self, other: &List) -> Result<usize> {
        if other.root != self.root {
            return Err(error("lista de outra família"));
        }
        // Both lists were verified when built (`import`, `sign`), and an entry
        // valid in one stays valid in the union: who may sign depends only on
        // the root's appointments, which a union only adds to (`may`). So
        // nothing is verified again; a large list costs one pass, on arrival.
        let before = self.entries.len();
        for (id, entry) in &other.entries {
            self.entries.entry(*id).or_insert_with(|| entry.clone());
        }
        Ok(self.entries.len() - before)
    }

    /// Signs and appends an entry. `when`: seconds since 1970, display only.
    /// Rejects it if `key` cannot do this action.
    pub fn sign(&mut self, key: &FamilyKey, mut action: Action, when: u64) -> Result<Entry> {
        action.cut_name();
        let order = self
            .entries
            .values()
            .map(|(_, e)| e.order)
            .max()
            .unwrap_or(0)
            // An entry with the order at the end (which an admin can sign by hand) does
            // not freeze the list: the next ones also go at the end, and ties are broken
            // by entry identity, as between any equals.
            .saturating_add(1);
        let body = serde_json::to_string(&Body { family: self.root, order, when, action })
            .map_err(|e| error(e.to_string()))?;
        let mut message = DOMAIN.to_vec();
        message.extend_from_slice(body.as_bytes());
        let entry = Entry { body, author: key.public(), signature: key.0.sign(&message).to_bytes() };
        // Only the new entry is verified: the others were verified on the way in,
        // and verifying them all again on every signature would grow quadratically.
        let item = open(&self.root, &entry)?;
        if !may(&self.root, &self.appointed(), &item) {
            return Err(error("ato de quem não o podia fazer"));
        }
        self.entries.insert(entry.id(), (entry.clone(), item));
        Ok(entry)
    }

    /// The entries in order, with their identity.
    fn in_order(&self) -> Vec<(&EntryId, &Admission)> {
        let mut everyone: Vec<(&EntryId, &Admission)> = self.entries.iter().map(|(id, (_, e))| (id, e)).collect();
        everyone.sort_by_key(|(id, e)| (e.order, **id));
        everyone
    }

    /// The entries in order: the action log.
    pub fn log(&self) -> Vec<&Admission> {
        self.in_order().into_iter().map(|(_, e)| e).collect()
    }

    /// Everyone the root ever appointed: who may sign entries.
    fn appointed(&self) -> BTreeSet<Key> {
        self.entries
            .values()
            .filter_map(|(_, e)| match e.action {
                Action::Appoint { admin, .. } if e.author == self.root => Some(admin),
                _ => None,
            })
            .collect()
    }

    /// The cancelled requests: by the target or by the root.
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

    /// Who administers, with these requests matured. One pass over the entries
    /// in order: the root appoints and removes (forever); a matured, uncancelled
    /// request removes, if its author still administers. Admins never run out:
    /// whatever would leave the list empty is skipped.
    fn view(&self, matured: &Matured) -> View {
        let cancellations = self.cancellations();
        let mut active_ones: Vec<(Key, String)> = Vec::new();
        let mut removed: BTreeMap<Key, BTreeSet<EntryId>> = BTreeMap::new();
        let mut forever: BTreeSet<Key> = BTreeSet::new();
        let mut revoke_them: BTreeSet<Key> = BTreeSet::new();
        // In office are the first three **at that moment**: a fourth appointee
        // waits on standby and neither requests nor suffers removals.
        let in_office =
            |active_ones: &[(Key, String)], k: &Key| active_ones.iter().take(MAX_ADMINS).any(|(a, _)| a == k);
        for (id, e) in self.in_order() {
            let active = |active_ones: &[(Key, String)], k: &Key| active_ones.iter().any(|(a, _)| a == k);
            match &e.action {
                Action::Appoint { admin, name, .. } if e.author == self.root => {
                    if !forever.contains(admin) && !active(&active_ones, admin) {
                        active_ones.push((*admin, name.clone()));
                    }
                }
                Action::Remove { admin, keep, .. } if e.author == self.root => {
                    if active(&active_ones, admin) && active_ones.len() == 1 {
                        continue;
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
        // A removed admin who came back (request cancelled later) counts fully again.
        removed.retain(|k, _| !active_ones.iter().any(|(a, _)| a == k));
        View {
            admins: active_ones,
            standby,
            removed,
            revoke_them,
        }
    }

    /// The entries that count for the state: the root's, those of admins in
    /// office, the revocations of whoever was in office (all of them: D3) and, of
    /// the removed admins' other entries, only those in `keep`.
    ///
    /// The price of D3 (revised on 2026-12-03, enrollment review): a removed and
    /// stolen key also revokes devices enrolled later. Limiting it to a "scope"
    /// chosen by whoever removes let a stale copy undo revocations; it revokes
    /// too much, never too little, and whoever is revoked that way comes back
    /// with another identity.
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

    /// The appointees on standby (rare: root appointments that crossed), in
    /// order. They come in when one of the three leaves; the root may remove them
    /// before that.
    pub fn standby(&self, matured: &Matured) -> Vec<(Key, String)> {
        self.view(matured).standby
    }

    /// The admins in office, with the name they were appointed with.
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

    /// Enrolled and not revoked: revocation beats enrollment of the same device,
    /// whether it comes before or after.
    pub fn members(&self, matured: &Matured) -> BTreeMap<Fingerprint, String> {
        let revoked = self.revoked(matured);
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

    pub fn membership(&self, fingerprint: &Fingerprint, matured: &Matured) -> Membership {
        if self.revoked(matured).contains(fingerprint) {
            return Membership::Revoked;
        }
        match self.members(matured).remove(fingerprint) {
            Some(name) => Membership::Member { name },
            None => Membership::Outsider,
        }
    }

    /// The chosen validity, in days; `None` is never. The most recent validity
    /// entry by order wins; both sides of a merge pick the same one.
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

    /// The removal requests, in order.
    pub fn requests(&self) -> Vec<Request> {
        let cancellations = self.cancellations();
        self.in_order()
            .into_iter()
            .filter_map(|(id, e)| match &e.action {
                Action::RequestRemoval { admin, name, .. } => Some(Request {
                    id: *id,
                    author: e.author,
                    admin: *admin,
                    name: name.clone(),
                    cancelled: cancellations.contains(id),
                }),
                _ => None,
            })
            .collect()
    }

    /// The identities of all entries.
    pub fn ids(&self) -> BTreeSet<EntryId> {
        self.entries.keys().copied().collect()
    }

    /// Whether any of the `new_ones` entries renews the validity: it counts, and
    /// it was signed by the root or by an admin in office. A member alone does
    /// not renew (a device revoked elsewhere, still a member in this copy,
    /// stretches nothing).
    ///
    /// A key whose device was revoked does not renew: a stolen and revoked admin
    /// device does not keep the list alive (the key stays until it is removed;
    /// the panel warns).
    pub fn renews(&self, new_ones: &BTreeSet<EntryId>, matured: &Matured) -> bool {
        let view = self.view(matured);
        let stands = self.standing_authors(&view, matured);
        self.count(&view).any(|(id, e)| new_ones.contains(id) && stands(&e.author))
    }

    /// Whether `fingerprint` is a member by an enrollment whose author stands
    /// (see [`List::renews`]): what lets the exchange admit someone this device
    /// did not enroll.
    pub fn vouches_for(&self, fingerprint: &Fingerprint, matured: &Matured) -> bool {
        if !matches!(self.membership(fingerprint, matured), Membership::Member { .. }) {
            return false;
        }
        let view = self.view(matured);
        let stands = self.standing_authors(&view, matured);
        self.count(&view).any(|(_, e)| {
            matches!(&e.action, Action::Enroll { fingerprint: f, .. } if f == fingerprint) && stands(&e.author)
        })
    }

    /// The root, or an admin key in office whose device (if the appointment
    /// names one) was not revoked.
    fn standing_authors<'a>(&'a self, view: &'a View, matured: &Matured) -> impl Fn(&Key) -> bool + 'a {
        let revoked = self.revoked(matured);
        move |k: &Key| {
            *k == self.root
                || (view.admins.iter().any(|(a, _)| a == k) && self.device_of(k).is_none_or(|d| !revoked.contains(&d)))
        }
    }

    /// The `when` of the most recent entry that counts (by its signer's clock):
    /// a list with an old date may be an earlier copy. Only what counts: a
    /// removed key can still sign a `Presence`, and it must not freshen the
    /// date. A hint, not a proof.
    pub fn latest(&self, matured: &Matured) -> u64 {
        let view = self.view(matured);
        self.count(&view).map(|(_, e)| e.when).max().unwrap_or(0)
    }

    /// The device that holds the `admin` key, if the appointment said so (the
    /// root's most recent one that does).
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
    }

    /// The `when` of the last presence signed by `admin`.
    pub fn last_presence(&self, admin: &Key) -> Option<u64> {
        self.entries
            .values()
            .filter(|(_, e)| e.author == *admin && matches!(e.action, Action::Presence))
            .map(|(_, e)| e.when)
            .max()
    }

    /// The entries by `author` that exist now: the `keep` of a removal.
    pub fn entries_of(&self, author: &Key) -> Vec<EntryId> {
        self.entries.iter().filter(|(_, (_, e))| e.author == *author).map(|(id, _)| *id).collect()
    }

    /// Why `author` signing `action` now would do nothing, if that is the case.
    /// Signers ask first: a useless entry would stay in the list forever.
    pub fn why_not(&self, author: &Key, action: &Action, matured: &Matured) -> Option<&'static str> {
        let view = self.view(matured);
        let active = |k: &Key| view.admins.iter().any(|(a, _)| a == k);
        let root = *author == self.root;
        // The target cancels even when already removed: that is what brings them
        // back.
        if !root && !active(author) && !matches!(action, Action::CancelRemoval { .. }) {
            return Some("quem assina não é administrador desta família");
        }
        let last = view.admins.len() == 1;
        match action {
            Action::Appoint { admin, .. } => {
                if active(admin) {
                    Some("já é administrador")
                } else if self.entries.values().any(|(_, e)| e.author == self.root && matches!(&e.action, Action::Remove { admin: a, .. } if a == admin)) {
                    Some("essa chave foi retirada para sempre; usa outra")
                } else if view.admins.len() >= MAX_ADMINS {
                    Some("já há três administradores")
                } else {
                    None
                }
            }
            // The root also removes whoever is on standby, before they come in.
            Action::Remove { admin, .. } if root && view.standby.iter().any(|(a, _)| a == admin) => None,
            Action::Remove { admin, .. } | Action::RequestRemoval { admin, .. } => {
                if !active(admin) {
                    Some("não é administrador")
                } else if last {
                    Some("é o último administrador: nomeia outro primeiro")
                } else if matches!(action, Action::RequestRemoval { .. })
                    && self.requests().iter().any(|p| p.admin == *admin && !p.cancelled && !matured.contains(&p.id))
                {
                    Some("já há um pedido para retirar esse administrador")
                } else {
                    None
                }
            }
            Action::CancelRemoval { request } => match self.requests().into_iter().find(|p| p.id == *request) {
                None => Some("não há esse pedido"),
                Some(p) if p.cancelled => Some("esse pedido já foi cancelado"),
                Some(p) if !root && p.admin != *author => Some("só o visado ou a raiz cancelam um pedido"),
                Some(_) => None,
            },
            Action::Enroll { .. } | Action::Revoke { .. } | Action::Validity { .. } | Action::Presence if root => {
                Some("a raiz só nomeia e retira administradores")
            }
            Action::Enroll { fingerprint, .. } | Action::Revoke { fingerprint, .. }
                if self.revoked(matured).contains(fingerprint) =>
            {
                Some("esse aparelho foi revogado, e é para sempre")
            }
            Action::Validity { days: Some(d) } if !VALIDITIES.contains(d) => Some("a validade é 30, 90 ou 365 dias, ou nunca"),
            Action::Validity { days } if *days == self.validity_days(matured) => Some("a validade já é essa"),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// No matured removal requests.
    static NOTHING: Matured = BTreeSet::new();

    struct Family {
        root: FamilyKey,
        ana: FamilyKey,
        rui: FamilyKey,
        list: List,
    }

    /// A family with two admins.
    fn family() -> Family {
        let root = FamilyKey::generate();
        let (ana, rui) = (FamilyKey::generate(), FamilyKey::generate());
        let mut list = List::new(root.public());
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
        Action::Enroll { fingerprint: [i; 32], name: format!("aparelho {i}") }
    }

    fn revoke(i: u8) -> Action {
        Action::Revoke { fingerprint: [i; 32], name: format!("aparelho {i}") }
    }

    fn merged(a: &List, b: &List) -> List {
        let mut j = a.clone();
        j.merge(b).unwrap();
        j
    }

    /// Merging gives what importing the union would, without verifying again:
    /// both lists were verified when built (review P6). The second half
    /// proves the "without": an entry whose stored signature no longer checks
    /// still goes in, because it was checked when its list was built.
    #[test]
    fn merging_agrees_with_importing_the_union_and_does_not_verify_again() {
        let f = family();
        let (mut a, mut b) = (f.list.clone(), f.list.clone());
        a.sign(&f.ana, enroll(1), 10).unwrap();
        b.sign(&f.rui, enroll(2), 10).unwrap();
        let mut union = a.export();
        union.entries.extend(b.export().entries);
        assert_eq!(merged(&a, &b), List::import(union, Rigor::All).unwrap());

        let new_one = b.entries.keys().find(|id| !a.entries.contains_key(*id)).copied().unwrap();
        b.entries.get_mut(&new_one).unwrap().0.signature = [0; 64];
        let mut j = a.clone();
        assert_eq!(j.merge(&b).unwrap(), 1);
        assert!(j.entries.contains_key(&new_one));
    }

    #[test]
    fn merge_does_not_depend_on_order_or_repetition() {
        let f = family();
        // Two admins make changes at the same time, each on their own copy.
        let (mut a, mut b) = (f.list.clone(), f.list.clone());
        a.sign(&f.ana, enroll(1), 10).unwrap();
        a.sign(&f.ana, Action::Validity { days: Some(30) }, 11).unwrap();
        b.sign(&f.rui, enroll(2), 10).unwrap();
        b.sign(&f.rui, Action::Validity { days: Some(365) }, 12).unwrap();

        let (ab, ba) = (merged(&a, &b), merged(&b, &a));
        assert_eq!(ab, ba);
        assert_eq!(merged(&ab, &ab), ab);
        assert_eq!(merged(&ab, &a), ab);
        // No change was lost.
        assert_eq!(ab.members(&NOTHING).len(), 2);
        // Both validities have the same order: both sides pick the same one.
        assert_eq!(ab.validity_days(&NOTHING), ba.validity_days(&NOTHING));
        assert!(matches!(ab.validity_days(&NOTHING), Some(30 | 365)));
    }

    #[test]
    fn revocation_beats_enrollment() {
        let f = family();
        let (mut a, mut b) = (f.list.clone(), f.list.clone());
        a.sign(&f.ana, revoke(1), 10).unwrap();
        // The other admin, unaware, enrolls it afterwards.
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
        // Someone not appointed does not enroll; the root does not enroll; an admin
        // does not appoint; a validity outside the list is invalid.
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

        // Someone swaps the enrolled device without signing again.
        let mut t = good.export();
        let target = t.entries.iter_mut().find(|a| a.body.contains(&hex::encode([1u8; 32]))).unwrap();
        target.body = target.body.replace(&hex::encode([1u8; 32]), &hex::encode([6u8; 32]));
        assert!(List::import(t.clone(), Rigor::All).is_err());

        // Reading from disk keeps what is valid: the other enrolled device and the
        // appointees.
        let read_back = List::import(t, Rigor::WhatCounts).unwrap();
        assert_eq!(read_back.members(&NOTHING).keys().collect::<Vec<_>>(), [&[2u8; 32]]);
        assert_eq!(read_back.admins(&NOTHING).len(), 2);
    }

    #[test]
    fn an_entry_does_not_work_in_another_family() {
        let f = family();
        let mut a = f.list.clone();
        a.sign(&f.ana, revoke(1), 1).unwrap();
        // The same person is an admin of another family.
        let other_root = FamilyKey::generate();
        let mut other = List::new(other_root.public());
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

    /// Signs a body by hand, to forge entries `sign` would not make.
    fn hand_made_entry(key: &FamilyKey, root: Key, order: u64, action: Action) -> Entry {
        let body = serde_json::to_string(&Body { family: root, order, when: 0, action }).unwrap();
        let mut message = DOMAIN.to_vec();
        message.extend_from_slice(body.as_bytes());
        Entry { body, author: key.public(), signature: key.0.sign(&message).to_bytes() }
    }

    /// A removal signed on the enrollment branch carried `scope` (since removed,
    /// enrollment review): it still reads, and the removed admin's revocations
    /// all count, also against devices outside the `scope` (D3).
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
        let mut message = DOMAIN.to_vec();
        message.extend_from_slice(body.as_bytes());
        let mut t = l.export();
        t.entries.push(Entry {
            body,
            author: f.root.public(),
            signature: f.root.0.sign(&message).to_bytes(),
        });
        let l = List::import(t, Rigor::All).unwrap();
        assert_eq!(admins(&l, &NOTHING), [f.rui.public()], "the removal took effect");
        assert_eq!(l.membership(&[7; 32], &NOTHING), Membership::Revoked);
    }

    /// A key whose device was revoked does not renew (P14 of the enrollment);
    /// without a device in the appointment (an older entry), it renews as always.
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
        // An older entry, without the field, reads; and the field is not written
        // empty.
        let old = r#"{"kind":"appoint","admin":"0101010101010101010101010101010101010101010101010101010101010101","name":"X"}"#;
        assert!(matches!(
            serde_json::from_str::<Action>(old).unwrap(),
            Action::Appoint { device: None, .. }
        ));
        let without = Action::Appoint {
            admin: [1; 32],
            name: "X".into(),
            device: None,
        };
        assert!(!serde_json::to_string(&without).unwrap().contains("aparelho"));
    }

    #[test]
    fn the_name_is_cut_but_never_decides_who_may() {
        let f = family();
        let mut l = f.list.clone();
        // When signing: the name goes in cut, and revoking a long label works.
        let long = "é".repeat(MAX_NAME + 30);
        let entry = l.sign(&f.ana, Action::Enroll { fingerprint: [1; 32], name: long.clone() }, 1).unwrap();
        assert_eq!(l.members(&NOTHING)[&[1; 32]].chars().count(), MAX_NAME);
        // Cut in what is signed, not only in what is read.
        let body: serde_json::Value = serde_json::from_str(&entry.body).unwrap();
        assert_eq!(body["action"]["name"].as_str().unwrap().chars().count(), MAX_NAME);
        l.sign(&f.ana, Action::Revoke { fingerprint: [1; 32], name: long.clone() }, 2).unwrap();
        assert_eq!(l.membership(&[1; 32], &NOTHING), Membership::Revoked);

        // When reading: an old revocation with a long name still revokes.
        let mut t = f.list.export();
        t.entries.push(hand_made_entry(&f.ana, f.root.public(), 5, enroll(2)));
        t.entries.push(hand_made_entry(&f.ana, f.root.public(), 6, Action::Revoke { fingerprint: [2; 32], name: long.clone() }));
        assert_eq!(List::import(t, Rigor::All).unwrap().membership(&[2; 32], &NOTHING), Membership::Revoked);

        // An admin appointed with a long name counts, and the list imports whole
        // again: no orphan entries.
        let beto = FamilyKey::generate();
        let mut t = f.list.export();
        t.entries.push(hand_made_entry(
            &f.root,
            f.root.public(),
            7,
            Action::Appoint {
                admin: beto.public(),
                name: long,
                device: None,
            },
        ));
        t.entries
            .push(hand_made_entry(&beto, f.root.public(), 8, enroll(3)));
        let read_back = List::import(t, Rigor::WhatCounts).unwrap();
        assert!(matches!(read_back.membership(&[3; 32], &NOTHING), Membership::Member { .. }));
        assert_eq!(List::import(read_back.export(), Rigor::All).unwrap(), read_back);
    }

    #[test]
    fn only_new_entries_from_admins_renew() {
        let mut f = family();
        let before = f.list.ids();
        // A presence from an admin renews.
        f.list.sign(&f.ana, Action::Presence, 7).unwrap();
        let new_ones: BTreeSet<_> = f.list.ids().difference(&before).copied().collect();
        assert!(f.list.renews(&new_ones, &NOTHING));
        assert_eq!(f.list.last_presence(&f.ana.public()), Some(7));
        assert!(f.list.why_not(&f.root.public(), &Action::Presence, &NOTHING).is_some(), "the root does not need it");
        // Nothing new, or only from a removed admin, does not renew.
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
        let l = List::import(t, Rigor::All).unwrap();
        assert!(!l.renews(&[id].into(), &NOTHING), "a removed admin's presence renewed");
        // A presence does not change who is a member or an admin.
        assert_eq!(admins(&l, &NOTHING), [f.rui.public()]);
    }

    #[test]
    fn the_order_at_the_end_does_not_wrap_or_freeze_the_list() {
        let f = family();
        let mut t = f.list.export();
        t.entries.push(hand_made_entry(&f.ana, f.root.public(), u64::MAX, enroll(1)));
        let mut l = List::import(t, Rigor::All).unwrap();
        // Signing still works, for the root too, and the new entry goes at the end.
        let entry = l.sign(&f.rui, enroll(2), 1).unwrap();
        assert_eq!(open(&f.root.public(), &entry).unwrap().order, u64::MAX);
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

    /// Four appointees, the fourth on standby: `d`.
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
            "só a raiz"
        );
        f.list.sign(&f.root, remove(d.public()), 5).unwrap();
        assert!(f.list.standby(&NOTHING).is_empty());
        // When one of the three leaves, nobody comes in any more.
        f.list.sign(&f.root, remove(f.ana.public()), 6).unwrap();
        assert_eq!(admins(&f.list, &NOTHING).len(), 2);
    }

    #[test]
    fn the_fourth_appointee_removes_nobody() {
        let (mut f, d) = with_standby();
        let before = admins(&f.list, &NOTHING);
        assert_eq!(before.len(), 3);
        assert!(!before.contains(&d.public()));
        // Signed through the library (only `may`), like a hand-made client.
        let request = f.list.sign(&d, request_against(f.ana.public()), 5).unwrap().id();
        let has_matured: Matured = [request].into();
        assert_eq!(admins(&f.list, &has_matured), before, "the fourth removed someone and came in");
    }

    #[test]
    fn a_request_against_the_fourth_does_not_take_it_out_of_standby() {
        let (mut f, d) = with_standby();
        let against_d = f.list.sign(&f.ana, request_against(d.public()), 5).unwrap().id();
        // A leaves through the root: the fourth comes in, because the request
        // against it did not count.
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
        // A leaves through a request by R; the root appoints C and D; D requests R's
        // removal. A cancels the request against them and comes back: A, R and C are
        // in office, D is the fourth, and D's request does not count.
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
        // R enrolls it again (through the library) and requests A's removal with
        // nothing to keep.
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
        // The same with the root.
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
        // An enrollment by A without `keep` stops counting; the revocation does not.
        let mut t = f.list.export();
        t.entries.push(hand_made_entry(&f.ana, f.root.public(), 2, enroll(8)));
        assert_eq!(List::import(t, Rigor::All).unwrap().membership(&[8; 32], &NOTHING), Membership::Outsider);
    }

    /// A signature only the lenient check accepts: the author's key is the
    /// identity point (low order), and with identity R and s = 0 it "verifies"
    /// against any message. Even if the root appointed it by mistake, its entries
    /// cannot count.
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
        let mut signature = [0u8; 64];
        signature[0] = 1;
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
        // What they enrolled before stays; what they enroll afterwards, even with an
        // old order, goes into the list but does not count.
        let mut t = l.export();
        t.entries.push(hand_made_entry(&f.rui, f.root.public(), 1, enroll(2)));
        let l = List::import(t, Rigor::All).unwrap();
        assert!(matches!(l.membership(&[1; 32], &NOTHING), Membership::Member { .. }));
        assert_eq!(l.membership(&[2; 32], &NOTHING), Membership::Outsider);
        // A revocation of theirs counts against what already existed at the removal,
        // even if signed afterwards: the order belongs to the signer and does not
        // separate before from after. Undoing a revocation would let a stolen device
        // in (decided on 2026-12-03).
        let mut t = l.export();
        t.entries
            .push(hand_made_entry(&f.rui, f.root.public(), 1, revoke(1)));
        assert_eq!(
            List::import(t, Rigor::All)
                .unwrap()
                .membership(&[1; 32], &NOTHING),
            Membership::Revoked
        );
        // Also a device enrolled after the removal: that is the price of D3 (a
        // removed and stolen key revokes too much, never too little).
        let mut after = l.clone();
        after.sign(&f.ana, enroll(3), 4).unwrap();
        let mut t = after.export();
        t.entries
            .push(hand_made_entry(&f.rui, f.root.public(), 9, revoke(3)));
        assert_eq!(
            List::import(t, Rigor::All)
                .unwrap()
                .membership(&[3; 32], &NOTHING),
            Membership::Revoked
        );
        // The same key does not come back.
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
        // Before maturing, the target stays; afterwards, it leaves.
        assert_eq!(admins(&l, &NOTHING).len(), 2);
        assert_eq!(admins(&l, &done), [f.ana.public()]);
        // What they enrolled after the request does not count when they leave.
        l.sign(&f.rui, enroll(5), 2).unwrap();
        assert!(matches!(l.membership(&[5; 32], &NOTHING), Membership::Member { .. }));
        assert_eq!(l.membership(&[5; 32], &done), Membership::Outsider);
        // A third party does not cancel; the target cancels, even after maturing,
        // and comes back with their entries.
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
        assert!(l.requests()[0].cancelled);
    }

    #[test]
    fn the_last_admin_never_leaves() {
        let f = family();
        let mut l = f.list.clone();
        // Two crossed requests, both matured: the second is skipped.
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
        // Not even the root removes the last one (through a hand-made entry;
        // signing rejects it).
        let only_ana = matured(&[a]);
        let remove_ana = Action::Remove {
            admin: f.ana.public(),
            name: "A".into(),
            keep: vec![],
        };
        assert!(
            l.why_not(&f.root.public(), &remove_ana, &only_ana)
                .is_some()
        );
        let mut t = l.export();
        t.entries.push(hand_made_entry(&f.root, f.root.public(), 99, remove_ana));
        let l = List::import(t, Rigor::All).unwrap();
        assert_eq!(admins(&l, &only_ana), [f.ana.public()]);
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
        // Forced through a hand-made entry, the fourth does not administer.
        let mut t = l.export();
        t.entries.push(hand_made_entry(&f.root, f.root.public(), 50, appoint_fourth));
        t.entries.push(hand_made_entry(&fourth, f.root.public(), 51, enroll(4)));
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
        assert!(l.why_not(&ana, &Action::CancelRemoval { request }, &NOTHING).is_some(), "só o visado");
        assert!(l.why_not(&carlos.public(), &Action::CancelRemoval { request }, &NOTHING).is_none());

        // Validity: outside the options, or the current one.
        assert!(l.why_not(&ana, &Action::Validity { days: Some(7) }, &NOTHING).is_some());
        assert!(l.why_not(&ana, &Action::Validity { days: Some(DEFAULT_VALIDITY) }, &NOTHING).is_some());
        assert!(l.why_not(&ana, &Action::Validity { days: None }, &NOTHING).is_none());
        // A revoked device is neither revoked nor enrolled again.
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
        t.entries[1].signature[0] ^= 1;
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
            hex::encode(f.root.public())
        );
        let mut message = DOMAIN.to_vec();
        message.extend_from_slice(body.as_bytes());
        let entry = Entry { body, author: f.ana.public(), signature: f.ana.0.sign(&message).to_bytes() };
        let mut t = f.list.export();
        t.entries.push(entry.clone());
        let l = List::import(t, Rigor::All).unwrap();
        assert!(l.export().entries.contains(&entry));
        assert!(l.members(&NOTHING).is_empty());
    }
}
