use pombo_correio_core::{
    hybrid::{Domain, HybridSignature},
    identity::{Identity, PublicIdentity},
    keyring::SignedKey,
    xwing::XWingPublic,
};
use serde::{Deserialize, Serialize};

use crate::protocol::{Acceptance, Offer};

pub const RELAY_VERSION: u32 = 1;
pub const DEFAULT_PORT: u16 = 53912;
pub const ROUTE_IDENTITY: &str = "/r1/identity";
pub const ROUTE_KEY: &str = "/r1/key";
pub const ROUTE_KEY_OF: &str = "/r1/key/{id}";
pub const ROUTE_DEPOSITS: &str = "/r1/deposits/{id}";
pub const ROUTE_DEPOSIT: &str = "/r1/deposit/{id}";
pub const ROUTE_DEPOSIT_CHUNKS: &str = "/r1/deposit/{id}/chunks";
pub const ROUTE_DELIVERED: &str = "/r1/deposit/{id}/delivered";
pub const ROUTE_REFUSED: &str = "/r1/deposit/{id}/refused";
pub const ROUTE_WAITING: &str = "/r1/waiting/{id}";
pub const ROUTE_DOOR: &str = "/r1/door/{id}";
pub const ROUTE_GUESTS: &str = "/r1/guests/{id}";
pub const ROUTE_GUEST: &str = "/r1/guest/{id}";
pub const ROUTE_GUEST_CHUNKS: &str = "/r1/guest/{id}/chunks";
pub const ROUTE_BEACON: &str = "/r1/beacon/{id}";
pub const ROUTE_LIMITS: &str = "/r1/limits";
pub const ROUTE_CERTIFICATE: &str = "/r1/certificate";

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct Certificate {
    #[serde(with = "pombo_correio_core::b64::array")]
    pub hash: [u8; 32],
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct RelayLimits {
    pub largest_deposit: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Parts {
    pub total: u32,
    pub per_part: u32,
}

impl Parts {
    pub fn new(total: u32, chunk_len: u64, largest_deposit: u64) -> Self {
        let per_part = u32::try_from((largest_deposit / chunk_len.max(1)).max(1)).unwrap_or(u32::MAX);
        Self { total, per_part }
    }

    pub fn count(&self) -> u32 {
        self.total.div_ceil(self.per_part).max(1)
    }

    pub fn of(&self, chunk: u32) -> u32 {
        (chunk / self.per_part).min(self.count() - 1)
    }

    pub fn range(&self, part: u32) -> (u32, u32) {
        let first = u64::from(part) * u64::from(self.per_part);
        let end = (first + u64::from(self.per_part)).min(u64::from(self.total));
        (u32::try_from(first.min(u64::from(self.total))).unwrap_or(self.total), u32::try_from(end).unwrap_or(self.total))
    }
}

pub const OLDEST_KEY_TO_SEAL_TO: u64 = 7 * pombo_correio_core::keyring::LIFETIME;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PublishedKey {
    pub identity: PublicIdentity,
    pub key: SignedKey,
}

impl PublishedKey {
    pub fn checks(&self) -> bool {
        self.key.verify(&self.identity)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Deposit {
    pub offer: Offer,
    #[serde(with = "pombo_correio_core::b64::array")]
    pub withdraw: [u8; 32],
    pub sealed_len: u64,
    pub chunk_len: u64,
    #[serde(default)]
    pub first: u32,
}

impl Deposit {
    pub fn shape(&self) -> Shape {
        Shape { sealed_len: self.sealed_len, chunk_len: self.chunk_len }
    }

    pub fn total(&self) -> Option<u32> {
        self.shape().total()
    }

    pub fn offset_of(&self, chunk: u32) -> u64 {
        self.shape().offset_of(chunk)
    }

    pub fn whole_chunks_in(&self, bytes: u64) -> u32 {
        self.shape().whole_chunks_in(bytes)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Shape {
    pub sealed_len: u64,
    pub chunk_len: u64,
}

impl Shape {
    pub fn total(&self) -> Option<u32> {
        if self.chunk_len == 0 {
            return None;
        }
        u32::try_from(self.sealed_len.div_ceil(self.chunk_len)).ok()
    }

    pub fn offset_of(&self, chunk: u32) -> u64 {
        (u64::from(chunk) * self.chunk_len).min(self.sealed_len)
    }

    pub fn whole_chunks_in(&self, bytes: u64) -> u32 {
        if bytes >= self.sealed_len {
            return self.total().unwrap_or(0);
        }
        u32::try_from(bytes / self.chunk_len.max(1)).unwrap_or(u32::MAX)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Deposited {
    pub id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DepositState {
    Open,
    Delivered,
    Declined,
    Refused,
    Gone,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Status {
    pub state: DepositState,
    pub kept: u32,
    pub total: u32,
    #[serde(default)]
    pub has: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Waiting {
    pub id: String,
    pub deposit: Deposit,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Delivered {
    pub identity: PublicIdentity,
    pub acceptance: Acceptance,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Refused {
    pub identity: PublicIdentity,
    pub notice: crate::protocol::Cancellation,
}

impl Refused {
    pub fn signed(me: &Identity, offer: &Offer) -> Self {
        Self { identity: me.public(), notice: crate::protocol::sign_cancellation(me, crate::protocol::Side::Reception, &offer.session()) }
    }

    pub fn checks(&self, offer: &Offer) -> bool {
        self.notice.verify(&self.identity, crate::protocol::Side::Reception, &offer.session())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RelayAt {
    pub address: std::net::SocketAddr,
    pub fingerprint: [u8; 32],
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Signed<T> {
    pub body: T,
    pub signature: HybridSignature,
}

fn answer_message<T: Serialize>(nonce: &[u8; 16], body: &T) -> Vec<u8> {
    let mut m = nonce.to_vec();
    m.extend_from_slice(&serde_json::to_vec(body).expect("an answer always serializes"));
    m
}

impl<T: Serialize> Signed<T> {
    pub fn sign(relay: &Identity, nonce: &[u8; 16], body: T) -> Self {
        let signature = relay.sign(Domain::RelayAnswer, &answer_message(nonce, &body));
        Self { body, signature }
    }

    pub fn open(self, relay: &PublicIdentity, nonce: &[u8; 16]) -> Option<T> {
        relay.verify(Domain::RelayAnswer, &answer_message(nonce, &self.body), &self.signature).is_ok().then_some(self.body)
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct Asked {
    pub nonce: String,
}

impl Asked {
    pub fn bytes(&self) -> Option<[u8; 16]> {
        hex::decode(&self.nonce).ok()?.try_into().ok()
    }
}

pub const PROOF_HEADER: &str = "pombo-proof";
pub const PROOF_WITHIN: u64 = 5 * 60;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Proof {
    pub at: u64,
    pub signature: HybridSignature,
}

fn proof_message(relay: &[u8; 32], at: u64, path: &str) -> Vec<u8> {
    let mut m = relay.to_vec();
    m.extend_from_slice(&at.to_be_bytes());
    m.extend_from_slice(path.as_bytes());
    m
}

impl Proof {
    pub fn header(me: &Identity, relay: &[u8; 32], path: &str, at: u64) -> String {
        let proof = Self { at, signature: me.sign(Domain::CollectorProof, &proof_message(relay, at, path)) };
        serde_json::to_string(&proof).expect("a proof always serializes")
    }

    pub fn checks(header: &str, owner: &PublicIdentity, relay: &[u8; 32], path: &str, now: u64) -> bool {
        let Ok(proof) = serde_json::from_str::<Self>(header) else { return false };
        proof.at.abs_diff(now) <= PROOF_WITHIN
            && owner.verify(Domain::CollectorProof, &proof_message(relay, proof.at, path), &proof.signature).is_ok()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Withdrawal {
    #[serde(with = "pombo_correio_core::b64::array")]
    pub token: [u8; 32],
}

impl Withdrawal {
    pub fn hash(token: &[u8; 32]) -> [u8; 32] {
        *blake3::hash(token).as_bytes()
    }

    pub fn opens(&self, deposit: &Deposit) -> bool {
        self.matches(&deposit.withdraw)
    }

    pub fn matches(&self, hash: &[u8; 32]) -> bool {
        blake3::Hash::from_bytes(Self::hash(&self.token)) == blake3::Hash::from_bytes(*hash)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForAGuest {
    #[serde(with = "pombo_correio_core::b64::array")]
    pub number: [u8; 16],
    #[serde(with = "pombo_correio_core::b64::array")]
    pub claim: [u8; 32],
    #[serde(with = "pombo_correio_core::b64::array")]
    pub withdraw: [u8; 32],
    #[serde(with = "pombo_correio_core::b64::vec")]
    pub manifest: Vec<u8>,
    pub shape: Shape,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hash(#[serde(with = "pombo_correio_core::b64::array")] pub [u8; 32]);

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GuestDoor {
    pub addresses: Vec<std::net::SocketAddr>,
    pub hashes: Vec<Hash>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GuestState {
    Open,
    Collected,
    Expired,
    TooManyTries,
    ServedTooMuch,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GuestStatus {
    pub state: GuestState,
    pub kept: u32,
    pub total: u32,
    pub opened: Option<u64>,
    pub changed: u64,
}

pub fn new_token() -> [u8; 32] {
    let mut t = [0u8; 32];
    getrandom::fill(&mut t).expect("the system CSPRNG failed");
    t
}

pub fn new_nonce() -> [u8; 16] {
    let mut n = [0u8; 16];
    getrandom::fill(&mut n).expect("the system CSPRNG failed");
    n
}

pub fn fresh_enough(key: &SignedKey, now: u64) -> bool {
    key.published.saturating_add(OLDEST_KEY_TO_SEAL_TO) > now
}

pub fn key_for(published: &PublishedKey, wanted: &PublicIdentity, now: u64) -> Option<XWingPublic> {
    (published.identity.fingerprint() == wanted.fingerprint() && published.key.verify(wanted) && fresh_enough(&published.key, now))
        .then(|| published.key.key.clone())
}

pub const ROUTE_FAMILY: &str = "/r1/family";
pub const FAMILY_LIMIT: usize = 4 << 20;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Roster {
    #[serde(with = "pombo_correio_core::b64::array")]
    pub family: [u8; 32],
    pub number: u64,
    pub when: u64,
    pub members: std::collections::BTreeSet<String>,
    pub revoked: std::collections::BTreeSet<String>,
    #[serde(default)]
    pub suspended: std::collections::BTreeSet<String>,
    #[serde(default)]
    pub said: Said,
}

impl Roster {
    fn covers(&self, other: &Self) -> bool {
        other.said.iter().all(|(who, latest)| self.said.get(who).is_none_or(|mine| mine >= latest))
    }

    fn lets_in_the_same(&self, other: &Self) -> bool {
        self.members == other.members && self.suspended == other.suspended
    }

    fn with(self, other: Self) -> Self {
        let mut said = self.said;
        for (device, order) in other.said {
            let mine = said.entry(device).or_default();
            *mine = order.max(*mine);
        }
        Self {
            family: self.family,
            number: self.number.max(other.number),
            when: self.when.max(other.when),
            members: self.members.into_iter().chain(other.members).collect(),
            revoked: self.revoked.into_iter().chain(other.revoked).collect(),
            suspended: self.suspended.into_iter().chain(other.suspended).collect(),
            said,
        }
    }

}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FamilyAtRelay {
    pub root: pombo_correio_core::hybrid::HybridPublic,
    pub leadership: Vec<pombo_correio_core::family::Entry>,
    pub keys: Vec<pombo_correio_core::hybrid::HybridPublic>,
    pub admin: pombo_correio_core::hybrid::HybridPublic,
    pub roster: String,
    pub signature: HybridSignature,
}

pub const ROUTE_PASS: &str = "/r1/pass/{id}";
pub const PASS_HEADER: &str = "pombo-pass";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AsksForAPass {
    pub identity: PublicIdentity,
    pub proof: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Pass {
    #[serde(with = "pombo_correio_core::b64::array")]
    pub pass: [u8; 32],
}

impl Pass {
    pub fn opens(&self, shown: &str) -> bool {
        let shown = hex::decode(shown).ok().and_then(|bytes| <[u8; 32]>::try_from(bytes).ok());
        shown.is_some_and(|shown| blake3::Hash::from_bytes(self.pass) == blake3::Hash::from_bytes(shown))
    }
}

pub const WRITING_HEADER: &str = "pombo-writing";

pub fn roster_number(list: &pombo_correio_core::family::List, matured: &pombo_correio_core::family::Matured) -> u64 {
    use pombo_correio_core::family::Action;
    let acts: u64 = list
        .log()
        .iter()
        .map(|e| match e.action {
            Action::Presence | Action::Standing(_) => 0,
            _ => 1,
        })
        .sum();
    acts + matured.len() as u64
}

pub type Version = (u64, Said);
pub type Said = std::collections::BTreeMap<String, u64>;

fn said_by_each(list: &pombo_correio_core::family::List, matured: &pombo_correio_core::family::Matured) -> Said {
    list.latest_of_each(matured).into_iter().map(|(who, latest)| (hex::encode(who), latest)).collect()
}

pub fn roster_version(list: &pombo_correio_core::family::List, matured: &pombo_correio_core::family::Matured) -> Version {
    (roster_number(list, matured), said_by_each(list, matured))
}

impl FamilyAtRelay {
    pub fn new(
        list: &pombo_correio_core::family::List,
        matured: &pombo_correio_core::family::Matured,
        admin: &pombo_correio_core::family::FamilyKey,
        when: u64,
    ) -> Self {
        let root = list.root();
        let pombo_correio_core::family::Transport { keys, entries: leadership, .. } = list.leadership();
        let roster = Roster {
            family: root,
            number: roster_number(list, matured),
            when,
            members: list.members(matured).keys().map(hex::encode).collect(),
            revoked: list.revoked(matured).iter().map(hex::encode).collect(),
            suspended: list.suspended(matured).iter().map(|s| hex::encode(s.suspension.device)).collect(),
            said: said_by_each(list, matured),
        };
        let roster = serde_json::to_string(&roster).expect("a roster always serializes");
        let signature = admin.sign_message(Domain::RelayRoster, roster.as_bytes());
        Self { root: list.root_key().clone(), leadership, keys, admin: admin.public_key().clone(), roster, signature }
    }

    fn who_leads(&self) -> Option<pombo_correio_core::family::List> {
        use pombo_correio_core::family::{List, Rigor, Transport};
        let acts = Transport { root: self.root.clone(), keys: self.keys.clone(), entries: self.leadership.clone() };
        List::import(acts, Rigor::All).ok().filter(List::only_leadership)
    }

    fn signed_roster(&self) -> Option<Roster> {
        if !self.admin.verify(Domain::RelayRoster, self.roster.as_bytes(), &self.signature) {
            return None;
        }
        serde_json::from_str::<Roster>(&self.roster).ok().filter(|r| r.family == *self.root.hash())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeldFamily {
    acts: pombo_correio_core::family::Transport,
    by: std::collections::BTreeSet<String>,
    roster: Roster,
    #[serde(default)]
    seen: std::collections::BTreeMap<String, u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Handed {
    Taken,
    NotYetAnAdmin,
}

impl HeldFamily {
    pub fn after(held: Option<&Self>, handed: &FamilyAtRelay, now: u64) -> Option<(Self, Handed)> {
        use pombo_correio_core::family::{List, Rigor};
        let mut acts = handed.who_leads()?;
        if let Some(held) = held {
            acts.merge(&List::import(held.acts.clone(), Rigor::All).ok()?).ok()?;
        }
        let waits = acts.waits();
        let seen: std::collections::BTreeMap<String, u64> = waits
            .iter()
            .map(|w| (hex::encode(w.id), held.and_then(|h| h.seen.get(&hex::encode(w.id)).copied()).unwrap_or(now).min(now)))
            .collect();
        let matured = waits.iter().filter(|w| now >= seen[&hex::encode(w.id)].saturating_add(w.seconds)).map(|w| w.id).collect();
        let admins = acts.admins(&matured);
        let roster = handed.signed_roster()?;
        let on_its_way = !admins.contains_key(handed.admin.hash());
        if on_its_way && !acts.may_come_to_lead(handed.admin.hash(), &matured) {
            return None;
        }
        let acts = acts.export();
        if on_its_way {
            return held.map(|h| (Self { acts, seen, ..h.clone() }, Handed::NotYetAnAdmin));
        }
        let admin = hex::encode(handed.admin.hash());
        let Some(held) = held else {
            let first = Self { acts, by: [admin].into(), roster, seen };
            return Some((first, Handed::Taken));
        };
        let still_admins = admins.keys().map(hex::encode).collect();
        let (before, by_before) = (held.roster.clone(), held.by.clone());
        let revoked = before.revoked.union(&roster.revoked).cloned().collect();
        let (settled, by) = match (roster.covers(&before), before.covers(&roster)) {
            _ if !held.by.is_subset(&still_admins) => (roster, [admin].into()),
            (false, true) => (before, by_before),
            (true, true) if before.lets_in_the_same(&roster) => (before, by_before),
            (true, _) => (roster, [admin].into()),
            (false, false) => (before.with(roster), by_before.into_iter().chain([admin]).collect()),
        };
        Some((Self { acts, by, roster: Roster { revoked, ..settled }, seen }, Handed::Taken))
    }

    pub fn serves(&self, fingerprint: &str) -> bool {
        let Roster { members, revoked, suspended, .. } = &self.roster;
        members.contains(fingerprint) && !revoked.contains(fingerprint) && !suspended.contains(fingerprint)
    }

    pub fn shut_out(&self, fingerprint: &str) -> bool {
        self.roster.revoked.contains(fingerprint)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pombo_correio_core::{identity::Identity, keyring::Keyring};

    #[test]
    fn a_deposit_is_withdrawn_only_with_the_token_its_hash_was_made_from() {
        let (me, to) = (Identity::generate("me"), Identity::generate("to"));
        let key = pombo_correio_core::crypto::TransferKey::generate();
        let envelope = pombo_correio_core::crypto::Envelope::seal(&key, &to.public(), pombo_correio_core::crypto::Context::File);
        let token = new_token();
        let withdraw = Withdrawal::hash(&token);
        let d = Deposit { offer: Offer::signed(&me, &key, to.encrypting(), envelope, b"{}", 0), withdraw, sealed_len: 0, chunk_len: 1, first: 0 };
        assert!(Withdrawal { token }.opens(&d));
        assert!(!Withdrawal { token: new_token() }.opens(&d));
        assert!(!Withdrawal { token: withdraw }.opens(&d), "the hash the relay keeps withdrew the deposit");
    }

    #[test]
    fn the_resume_arithmetic_agrees_with_the_lean_model() {
        let Some(model) = std::env::var_os("POMBO_LEAN_RESUME_MODEL") else { return };
        let (me, to) = (Identity::generate("me"), Identity::generate("to"));
        let key = pombo_correio_core::crypto::TransferKey::generate();
        let envelope = pombo_correio_core::crypto::Envelope::seal(&key, &to.public(), pombo_correio_core::crypto::Context::File);
        let offer = Offer::signed(&me, &key, to.encrypting(), envelope, b"{}", 0);
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut next = move |n: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed % n
        };
        let mut cases = Vec::new();
        let (mut input, mut expected) = (String::new(), String::new());
        for _ in 0..2000 {
            let chunk_len = [1, 2, 3, 40, 1 << 10, (1 << 20) + 40, (4 << 20) + 40][usize::try_from(next(7)).unwrap()] + next(3);
            let sealed_len = match next(4) {
                0 => next(4) * chunk_len,
                1 => next(5) * chunk_len + next(chunk_len),
                2 => next(1 << 34),
                _ => next(1000),
            };
            let d = Deposit { offer: offer.clone(), withdraw: [0; 32], sealed_len, chunk_len, first: 0 };
            let Some(total) = d.total() else { continue };
            let chunk = u32::try_from(next(u64::from(total) + 3)).unwrap();
            let bytes = next(sealed_len + 2 * chunk_len + 1);
            input += &format!("{sealed_len} {chunk_len} {chunk} {bytes}\n");
            expected += &format!("{total} {} {}\n", d.offset_of(chunk), d.whole_chunks_in(bytes));
            cases.push((sealed_len, chunk_len, chunk, bytes));
        }
        let answered = asked_the_model(&model, &input);
        for ((case, rust), lean) in cases.iter().zip(expected.lines()).zip(answered.lines()) {
            assert_eq!(rust, lean, "sealed_len, chunk_len, chunk, bytes = {case:?}");
        }
        assert_eq!(expected.lines().count(), answered.lines().count(), "the model answered a different number of cases");
    }

    fn asked_the_model(model: &std::ffi::OsStr, input: &str) -> String {
        let mut child = std::process::Command::new(model)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .expect("the Lean model did not start");
        std::io::Write::write_all(child.stdin.as_mut().unwrap(), input.as_bytes()).unwrap();
        String::from_utf8(child.wait_with_output().unwrap().stdout).unwrap()
    }

    #[test]
    fn the_parts_agree_with_the_lean_model() {
        let Some(model) = std::env::var_os("POMBO_LEAN_PARTS_MODEL") else { return };
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        let mut next = move |n: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed % n
        };
        let (mut cases, mut input, mut expected) = (Vec::new(), String::new(), String::new());
        for _ in 0..3000 {
            let total = u32::try_from(match next(3) {
                0 => next(8),
                1 => next(1000),
                _ => next(u64::from(pombo_correio_core::chunk::MAX_CHUNKS) + 1),
            })
            .unwrap();
            let chunk_len = [1, 40, (1 << 18) + 40, (1 << 20) + 40, (4 << 20) + 40][usize::try_from(next(5)).unwrap()] + next(3);
            let largest = match next(3) {
                0 => next(4 * chunk_len),
                1 => next(64) * chunk_len + next(chunk_len),
                _ => next(1 << 44),
            };
            let parts = Parts::new(total, chunk_len, largest);
            let chunk = u32::try_from(next(u64::from(total) + 3)).unwrap();
            let part = u32::try_from(next(u64::from(parts.count()) + 2)).unwrap();
            let (first, end) = parts.range(part);
            input += &format!("{total} {chunk_len} {largest} {chunk} {part}\n");
            expected += &format!("{} {} {} {first} {end}\n", parts.per_part, parts.count(), parts.of(chunk));
            cases.push((total, chunk_len, largest, chunk, part));
        }
        let answered = asked_the_model(&model, &input);
        for ((case, rust), lean) in cases.iter().zip(expected.lines()).zip(answered.lines()) {
            assert_eq!(rust, lean, "total, chunk_len, largest, chunk, part = {case:?}");
        }
        assert_eq!(expected.lines().count(), answered.lines().count(), "the model answered a different number of cases");
    }

    #[test]
    fn chunks_and_offsets_follow_the_sealed_length() {
        let (me, to) = (Identity::generate("me"), Identity::generate("to"));
        let key = pombo_correio_core::crypto::TransferKey::generate();
        let envelope = pombo_correio_core::crypto::Envelope::seal(&key, &to.public(), pombo_correio_core::crypto::Context::File);
        let offer = Offer::signed(&me, &key, to.encrypting(), envelope, b"{}", 0);
        let d = Deposit { offer, withdraw: [0; 32], sealed_len: 2 * 100 + 30, chunk_len: 100, first: 0 };
        assert_eq!(d.total(), Some(3));
        assert_eq!(d.offset_of(2), 200);
        assert_eq!(d.offset_of(9), 230);
        assert_eq!(d.whole_chunks_in(199), 1);
        assert_eq!(d.whole_chunks_in(230), 3);
        assert_eq!(Deposit { chunk_len: 0, ..d }.total(), None);
    }

    #[test]
    fn an_answer_counts_only_signed_by_the_relay_for_this_request_and_this_kind() {
        let (relay, other) = (Identity::generate("relay"), Identity::generate("other"));
        let nonce = new_nonce();
        let status = Status { state: DepositState::Open, kept: 3, total: 3, has: 0 };
        let signed = Signed::sign(&relay, &nonce, status);
        assert!(signed.clone().open(&relay.public(), &nonce).is_some());
        assert!(signed.clone().open(&other.public(), &nonce).is_none());
        assert!(signed.clone().open(&relay.public(), &new_nonce()).is_none(), "an answer to another request counted");
        let mut changed = signed.clone();
        changed.body.kept = 4;
        assert!(changed.open(&relay.public(), &nonce).is_none());
        let as_deposit = Signed { body: Deposited { id: "x".into() }, signature: signed.signature };
        assert!(as_deposit.open(&relay.public(), &nonce).is_none(), "a signed status counted as a deposit");
    }

    #[test]
    fn a_proof_counts_only_from_the_collector_for_this_relay_this_route_and_about_now() {
        let (me, other) = (Identity::generate("collector"), Identity::generate("other"));
        let (relay, elsewhere) = ([1u8; 32], [2u8; 32]);
        let now = 1_000_000;
        let header = Proof::header(&me, &relay, "/r1/waiting/ab", now);
        assert!(Proof::checks(&header, &me.public(), &relay, "/r1/waiting/ab", now));
        assert!(Proof::checks(&header, &me.public(), &relay, "/r1/waiting/ab", now + PROOF_WITHIN));
        assert!(Proof::checks(&header, &me.public(), &relay, "/r1/waiting/ab", now - PROOF_WITHIN));
        assert!(!Proof::checks(&header, &me.public(), &relay, "/r1/waiting/ab", now + PROOF_WITHIN + 1), "an old proof counted");
        assert!(!Proof::checks(&header, &me.public(), &relay, "/r1/waiting/ab", now - PROOF_WITHIN - 1), "a proof from the future counted");
        assert!(!Proof::checks(&header, &other.public(), &relay, "/r1/waiting/ab", now));
        assert!(!Proof::checks(&header, &me.public(), &elsewhere, "/r1/waiting/ab", now), "a proof for another relay counted");
        assert!(!Proof::checks(&header, &me.public(), &relay, "/r1/deposit/x/chunks", now), "a proof for another route counted");
        assert!(!Proof::checks("not json", &me.public(), &relay, "/r1/waiting/ab", now));
    }

    #[test]
    fn the_key_counts_only_from_its_owner_and_while_it_is_fresh() {
        let (owner, other) = (Identity::generate("owner"), Identity::generate("other"));
        let mut ring = Keyring::empty();
        ring.refresh(1_800_000_000);
        let published = PublishedKey { identity: owner.public(), key: ring.newest(&owner).unwrap() };
        assert!(published.checks());
        assert!(key_for(&published, &owner.public(), 1_800_000_000 + OLDEST_KEY_TO_SEAL_TO - 1).is_some());
        assert!(key_for(&published, &owner.public(), 1_800_000_000 + OLDEST_KEY_TO_SEAL_TO).is_none(), "a key a week old was used");
        assert!(key_for(&published, &other.public(), 1_800_000_000).is_none());
        let posing = PublishedKey { identity: other.public(), key: published.key };
        assert!(!posing.checks());
    }

    fn family_of(admins: usize) -> (pombo_correio_core::family::FamilyKey, Vec<pombo_correio_core::family::FamilyKey>, pombo_correio_core::family::List) {
        use pombo_correio_core::family::{Action, FamilyKey, List};
        let root = FamilyKey::generate();
        let mut list = List::new(root.public_key());
        let keys: Vec<FamilyKey> = (0..admins).map(|_| FamilyKey::generate()).collect();
        for (n, k) in keys.iter().enumerate() {
            list.sign(&root, Action::Appoint { admin: k.public(), name: format!("admin {n}"), device: None }, 1).unwrap();
        }
        list.sign(&keys[0], Action::Enroll { fingerprint: [7; 32], name: "phone".into() }, 2).unwrap();
        (root, keys, list)
    }

    fn taken(held: Option<&HeldFamily>, handed: &FamilyAtRelay) -> Option<HeldFamily> {
        HeldFamily::after(held, handed, 10).filter(|(_, how)| *how == Handed::Taken).map(|(held, _)| held)
    }

    #[test]
    fn a_roster_counts_only_signed_by_an_admin_the_root_appointed_and_names_no_member() {
        use pombo_correio_core::family::{Action, FamilyKey};
        let (_, admins, mut list) = family_of(2);
        let handed = FamilyAtRelay::new(&list, &Default::default(), &admins[1], 3);
        let held = taken(None, &handed).expect("a roster from an appointed admin");
        assert!(held.serves(&hex::encode([7; 32])));
        assert!(!held.serves(&hex::encode([8; 32])));
        assert!(!handed.roster.contains("phone"), "the relay was told a member's name");

        let stranger = FamilyAtRelay::new(&list, &Default::default(), &FamilyKey::generate(), 3);
        assert!(taken(None, &stranger).is_none(), "a roster signed by a key the root never appointed");

        let mut altered = handed.clone();
        altered.roster = altered.roster.replace(&hex::encode([7; 32]), &hex::encode([8; 32]));
        assert!(taken(None, &altered).is_none(), "an altered roster");

        let mut forged = handed.clone();
        forged.leadership.push(list.sign(&admins[0], Action::Enroll { fingerprint: [9; 32], name: "x".into() }, 4).unwrap());
        assert!(taken(None, &forged).is_none(), "an act that says who is a member, by name");

        let (other_root, _, _) = family_of(1);
        let mut elsewhere = handed;
        elsewhere.root = other_root.public_key().clone();
        assert!(taken(None, &elsewhere).is_none(), "a roster shown under another family's root");
        elsewhere.leadership.clear();
        assert!(taken(None, &elsewhere).is_none(), "a roster shown under another family's root, without its acts");

        let mut of_another = FamilyAtRelay::new(&list, &Default::default(), &admins[1], 3);
        of_another.roster = of_another.roster.replace(&pombo_correio_core::b64::encode(&list.root()), &pombo_correio_core::b64::encode(&other_root.public()));
        of_another.signature = admins[1].sign_message(Domain::RelayRoster, of_another.roster.as_bytes());
        assert!(taken(None, &of_another).is_none(), "a roster written for another family");
    }

    #[test]
    fn an_admin_the_root_removed_is_refused_even_leaving_the_removal_out() {
        use pombo_correio_core::family::Action;
        let (root, admins, mut list) = family_of(2);
        let before = list.clone();
        let from_removed = taken(None, &FamilyAtRelay::new(&before, &Default::default(), &admins[1], 3)).unwrap();
        list.sign(&root, Action::Remove { admin: admins[1].public(), name: "admin 1".into(), keep: Vec::new() }, 5).unwrap();
        assert!(taken(None, &FamilyAtRelay::new(&list, &Default::default(), &admins[1], 6)).is_none(), "it carried its own removal");

        let held = taken(Some(&from_removed), &FamilyAtRelay::new(&list, &Default::default(), &admins[0], 6)).unwrap();
        let mut hiding = before;
        for n in 20..30 {
            hiding.sign(&admins[1], Action::Enroll { fingerprint: [n; 32], name: "x".into() }, 7).unwrap();
        }
        let hiding = FamilyAtRelay::new(&hiding, &Default::default(), &admins[1], 8);
        assert!(taken(None, &hiding).is_some(), "the roster has to be valid but for the removal it hides");
        assert!(taken(Some(&held), &hiding).is_none(), "a removed admin was believed by leaving its removal out");
    }

    #[test]
    fn a_roster_left_by_a_removed_admin_gives_way_whatever_its_number() {
        use pombo_correio_core::family::Action;
        let (root, admins, mut list) = family_of(2);
        let mut inflated = FamilyAtRelay::new(&list, &Default::default(), &admins[1], 3);
        let mut roster: Roster = serde_json::from_str(&inflated.roster).unwrap();
        roster.number = u64::MAX;
        roster.members = [hex::encode([9; 32])].into_iter().collect();
        inflated.roster = serde_json::to_string(&roster).unwrap();
        inflated.signature = admins[1].sign_message(Domain::RelayRoster, inflated.roster.as_bytes());
        let held = taken(None, &inflated).unwrap();
        list.sign(&root, Action::Remove { admin: admins[1].public(), name: "admin 1".into(), keep: Vec::new() }, 5).unwrap();
        let held = taken(Some(&held), &FamilyAtRelay::new(&list, &Default::default(), &admins[0], 6)).unwrap();
        assert!(held.serves(&hex::encode([7; 32])) && !held.serves(&hex::encode([9; 32])));
    }

    #[test]
    fn whatever_order_the_rosters_arrive_in_a_revocation_is_never_lost() {
        use pombo_correio_core::family::Action;
        let (_, admins, shared) = family_of(2);
        let (mut one, mut two) = (shared.clone(), shared.clone());
        one.sign(&admins[0], Action::Revoke { fingerprint: [7; 32], name: "phone".into() }, 5).unwrap();
        for n in 20..23 {
            two.sign(&admins[1], Action::Enroll { fingerprint: [n; 32], name: "x".into() }, 5).unwrap();
        }
        let hands = [
            FamilyAtRelay::new(&shared, &Default::default(), &admins[0], 4),
            FamilyAtRelay::new(&one, &Default::default(), &admins[0], 5),
            FamilyAtRelay::new(&two, &Default::default(), &admins[1], 5),
        ];
        for order in [[0, 1, 2], [0, 2, 1], [1, 0, 2], [1, 2, 0], [2, 0, 1], [2, 1, 0]] {
            let held = order.iter().fold(None, |held, &n| taken(held.as_ref(), &hands[n])).unwrap();
            assert!(!held.serves(&hex::encode([7; 32])) && held.shut_out(&hex::encode([7; 32])), "{order:?}: a roster behind the times let a revoked device back");
            assert!(held.serves(&hex::encode([20; 32])), "{order:?}: the newest roster did not stand");
        }
    }

    #[test]
    fn two_rosters_that_each_know_something_serve_both_in_any_order_until_one_covers_them() {
        use pombo_correio_core::family::Action;
        let (_, admins, shared) = family_of(2);
        let [mut one, mut two] = [(); 2].map(|()| shared.clone());
        one.sign(&admins[0], Action::Enroll { fingerprint: [20; 32], name: "x".into() }, 5).unwrap();
        two.sign(&admins[1], Action::Enroll { fingerprint: [21; 32], name: "y".into() }, 5).unwrap();
        let hand = |l: &pombo_correio_core::family::List, by: usize| FamilyAtRelay::new(l, &Default::default(), &admins[by], 5);
        let settled = |hands: &[&FamilyAtRelay]| hands.iter().fold(None, |held, handed| taken(held.as_ref(), handed)).unwrap();
        let (old, of_one, of_two) = (hand(&shared, 0), hand(&one, 0), hand(&two, 1));
        let served = |held: &HeldFamily| [20, 21].map(|n| held.serves(&hex::encode([n; 32])));
        assert_eq!(served(&settled(&[&of_one, &of_two, &old])), [true, true]);
        assert_eq!(settled(&[&of_one, &of_two, &old]).roster, settled(&[&of_two, &old, &of_one]).roster);

        let mut both = one.clone();
        both.merge(&two).unwrap();
        both.sign(&admins[1], Action::Revoke { fingerprint: [20; 32], name: "x".into() }, 6).unwrap();
        let newest = hand(&both, 1);
        for hands in [[&of_one, &of_two, &newest], [&newest, &of_one, &of_two], [&of_two, &newest, &of_one]] {
            assert_eq!(settled(&hands).roster, serde_json::from_str::<Roster>(&newest.roster).unwrap());
        }

        let mut busy = shared;
        for n in 30..40 {
            busy.sign(&admins[0], Action::Enroll { fingerprint: [n; 32], name: "x".into() }, 5).unwrap();
        }
        for hands in [[&of_two, &hand(&busy, 0)], [&hand(&busy, 0), &of_two]] {
            assert!(settled(&hands).serves(&hex::encode([21; 32])), "many acts of one admin hid the one of another");
        }
    }

    #[test]
    fn what_a_relay_keeps_of_a_family_has_the_form_the_relays_out_there_wrote() {
        let (_, admins, list) = family_of(1);
        let held = taken(None, &FamilyAtRelay::new(&list, &Default::default(), &admins[0], 5)).unwrap();
        let kept = serde_json::to_value(&held).unwrap();
        let fields = |of: &serde_json::Value| of.as_object().unwrap().keys().cloned().collect::<Vec<_>>().join(" ");
        let form = [fields(&kept), fields(&kept["acts"]), fields(&kept["acts"]["entries"][0]), fields(&kept["roster"])];
        let written = ["acts by roster seen", "entries keys root", "author body signature", "family members number revoked said suspended when"];
        assert_eq!(form, written, "a relay that is updated would not open its own families.json: read the old form too, with a test, and only then change this");
        assert!(kept["by"].is_array() && kept["roster"]["said"].is_object());
    }

    #[test]
    fn the_same_acts_read_after_something_came_into_force_replace_the_roster() {
        let (_, admins, list) = family_of(2);
        let first = FamilyAtRelay::new(&list, &Default::default(), &admins[0], 5);
        let held = taken(None, &first).unwrap();
        let read_later = |change: fn(&mut Roster)| {
            let mut later = FamilyAtRelay::new(&list, &Default::default(), &admins[1], 6);
            let mut roster: Roster = serde_json::from_str(&later.roster).unwrap();
            change(&mut roster);
            later.roster = serde_json::to_string(&roster).unwrap();
            later.signature = admins[1].sign_message(Domain::RelayRoster, later.roster.as_bytes());
            taken(Some(&held), &later).unwrap()
        };
        let (phone, other) = (hex::encode([7; 32]), hex::encode([9; 32]));
        assert!(held.serves(&phone) && !held.serves(&other));
        assert!(!read_later(|r| r.suspended = [hex::encode([7; 32])].into()).serves(&phone), "a suspension that came into force did not reach the relay");
        assert!(read_later(|r| r.members = [hex::encode([9; 32])].into()).serves(&other), "a member that came into force did not reach the relay");
        assert_eq!(read_later(|_| ()).by, held.by, "the same roster changed hands");
    }

    #[test]
    fn an_admin_another_admin_removed_does_not_hold_the_roster_of_who_stayed() {
        use pombo_correio_core::family::Action;
        let (_, admins, shared) = family_of(3);
        let hand = |l: &pombo_correio_core::family::List, by: usize, matured: &pombo_correio_core::family::Matured| FamilyAtRelay::new(l, matured, &admins[by], 5);
        let mut without = shared.clone();
        let request = without.sign(&admins[0], Action::RequestRemoval { admin: admins[1].public(), name: "admin 1".into(), keep: Vec::new() }, 5).unwrap().id();
        let matured = [request].into();
        let mut left_alone = shared;
        left_alone.sign(&admins[1], Action::Enroll { fingerprint: [66; 32], name: "x".into() }, 6).unwrap();
        let theirs = taken(None, &hand(&left_alone, 1, &Default::default())).unwrap();
        assert!(theirs.serves(&hex::encode([66; 32])));
        let settled = taken(Some(&theirs), &hand(&without, 0, &matured)).unwrap();
        assert!(!settled.serves(&hex::encode([66; 32])), "who a removed admin let in stayed");
        let behind = taken(Some(&settled), &hand(&without, 2, &Default::default())).unwrap();
        assert_eq!(behind.roster, settled.roster, "an admin that has not seen the removal come into force undid it");
    }

    fn says(list: &mut pombo_correio_core::family::List, who: &Identity, order: u64, suspends: &[[u8; 32]]) {
        use pombo_correio_core::family::{Action, Entry, FamilyKey, List, Rigor, Standing, Suspension};
        let suspends = suspends.iter().map(|d| Suspension { device: *d, mark: [1; 32], when: 1 }).collect();
        let standing = Standing { encrypting: Some(who.public().encrypting), suspends, lifts: Vec::new(), brings: Vec::new(), asks: None };
        let action = serde_json::to_value(Action::Standing(Box::new(standing))).unwrap();
        let body = serde_json::json!({ "family": pombo_correio_core::b64::encode(&list.root()), "order": order, "when": 0, "action": action }).to_string();
        let key = FamilyKey::of_device(who);
        let mut acts = list.export();
        acts.keys.push(key.public_key().clone());
        acts.entries.push(Entry { signature: key.sign_message(Domain::FamilyEntry, body.as_bytes()), author: key.public(), body });
        list.merge(&List::import(acts, Rigor::All).unwrap()).unwrap();
    }

    #[test]
    fn what_a_member_says_counts_only_against_itself_however_high_its_order() {
        use pombo_correio_core::family::Action;
        let (_, admins, mut shared) = family_of(2);
        let phone = Identity::generate("phone");
        shared.sign(&admins[0], Action::Enroll { fingerprint: phone.public().fingerprint(), name: "phone".into() }, 4).unwrap();
        let hand = |l: &pombo_correio_core::family::List, by: usize| FamilyAtRelay::new(l, &Default::default(), &admins[by], 5);
        let (mut inflated, mut honest) = (shared.clone(), shared.clone());
        says(&mut inflated, &phone, 1 << 32, &[[7; 32]]);
        honest.sign(&admins[1], Action::Enroll { fingerprint: [20; 32], name: "new".into() }, 5).unwrap();
        let [device, new] = [[7; 32], [20; 32]].map(hex::encode);
        for hands in [[hand(&inflated, 0), hand(&honest, 1)], [hand(&honest, 1), hand(&inflated, 0)]] {
            let held = hands.iter().fold(None, |held, handed| taken(held.as_ref(), handed)).unwrap();
            assert!(held.serves(&new), "a member's order kept a new one out");
            assert!(!held.serves(&device), "a suspension was lost to a roster that had not seen it");
            assert!(!held.shut_out(&device), "a suspension is not for good");
        }

        let (mut said, mut lifted) = (shared.clone(), shared.clone());
        says(&mut said, &phone, 1, &[[7; 32]]);
        says(&mut lifted, &phone, 2, &[]);
        assert_ne!(roster_version(&said, &Default::default()), roster_version(&lifted, &Default::default()), "a change nobody hands again");
        for hands in [[hand(&said, 0), hand(&lifted, 1)], [hand(&lifted, 1), hand(&said, 0)]] {
            let held = hands.iter().fold(None, |held, handed| taken(held.as_ref(), handed)).unwrap();
            assert!(held.serves(&device), "a lifted suspension came back");
        }

        let mut without = said.clone();
        without.sign(&admins[0], Action::Revoke { fingerprint: phone.public().fingerprint(), name: "phone".into() }, 6).unwrap();
        let held = [hand(&said, 0), hand(&without, 0)].iter().fold(None, |held, handed| taken(held.as_ref(), handed)).unwrap();
        assert_eq!(held.roster, serde_json::from_str::<Roster>(&hand(&without, 0).roster).unwrap(), "a device that left holds the roster back");
    }

    #[test]
    fn the_roster_number_grows_with_every_act_and_not_with_presence() {
        use pombo_correio_core::family::Action;
        let (_, admins, mut list) = family_of(1);
        let before = roster_number(&list, &Default::default());
        list.sign(&admins[0], Action::Presence, 10).unwrap();
        assert_eq!(roster_number(&list, &Default::default()), before);
        list.sign(&admins[0], Action::Revoke { fingerprint: [7; 32], name: "phone".into() }, 11).unwrap();
        assert_eq!(roster_number(&list, &Default::default()), before + 1);
        assert_eq!(roster_number(&list, &[[1; 32]].into_iter().collect()), before + 2, "a removal that came into force");
    }

    #[test]
    fn the_relay_takes_a_roster_from_a_substitute_only_after_its_own_wait() {
        use pombo_correio_core::family::{Action, FamilyKey, Matured, Named};
        let (_, admins, mut list) = family_of(1);
        let key = FamilyKey::generate();
        let who = Named { admin: key.public(), name: "phone".into(), device: [7; 32] };
        let naming = list.sign(&admins[0], Action::Substitute { who: Some(who), days: 2 }, 5).unwrap().id();
        let hand = |list: &pombo_correio_core::family::List, by: &FamilyKey| FamilyAtRelay::new(list, &Matured::new(), by, 6);
        let (first, _) = HeldFamily::after(None, &hand(&list, &admins[0]), 100).unwrap();
        assert!(HeldFamily::after(None, &hand(&list, &key), 100).is_none(), "a relay with no family yet took one from a substitute");
        let before_it = hand(&list, &admins[0]);
        list.sign(&key, Action::TakeOver { naming }, 7).unwrap();
        list.sign(&key, Action::Revoke { fingerprint: [7; 32], name: "phone".into() }, 8).unwrap();
        let wait = pombo_correio_core::family::TWO_DAYS;
        let (second, how) = HeldFamily::after(Some(&first), &hand(&list, &key), 200).unwrap();
        assert_eq!(how, Handed::NotYetAnAdmin);
        assert!(second.serves(&hex::encode([7; 32])), "what it said counted before its time");
        let (_, how) = HeldFamily::after(Some(&second), &hand(&list, &key), 200 + wait - 1).unwrap();
        assert_eq!(how, Handed::NotYetAnAdmin);
        let in_force: Matured = list.waits().into_iter().map(|w| w.id).collect();
        let (third, how) = HeldFamily::after(Some(&second), &FamilyAtRelay::new(&list, &in_force, &key, 6), 200 + wait).unwrap();
        assert_eq!(how, Handed::Taken);
        assert!(third.shut_out(&hex::encode([7; 32])), "what the substitute did once it leads was left out");
        assert_eq!(third.by, [hex::encode(key.public())].into());
        let (reminded, _) = HeldFamily::after(Some(&second), &before_it, 200 + wait / 2).unwrap();
        assert_eq!(reminded.seen, second.seen, "a list from before the substitute stepped in made the relay forget how long it has waited");
        let (_, how) = HeldFamily::after(Some(&reminded), &hand(&list, &key), 200 + wait).unwrap();
        assert_eq!(how, Handed::Taken);
    }

    #[test]
    fn an_older_roster_changes_nothing_but_what_leads_the_family() {
        use pombo_correio_core::family::{Action, FamilyKey, Matured, Named};
        let (root, admins, early) = family_of(2);
        let mut late = early.clone();
        for n in 1..=9 {
            late.sign(&admins[0], Action::Enroll { fingerprint: [n; 32], name: "x".into() }, 3).unwrap();
        }
        let hand = |list: &pombo_correio_core::family::List, by: &FamilyKey| FamilyAtRelay::new(list, &Matured::new(), by, 6);
        let first = taken(None, &hand(&late, &admins[0])).unwrap();
        let same = taken(Some(&first), &hand(&late, &admins[1])).unwrap();
        assert_eq!(same.by, [hex::encode(admins[0].public())].into(), "a roster with nothing new took the place of the first");
        let mut behind = early;
        let who = Named { admin: FamilyKey::generate().public(), name: "phone".into(), device: [7; 32] };
        behind.sign(&admins[0], Action::Substitute { who: Some(who), days: 2 }, 5).unwrap();
        behind.sign(&root, Action::Remove { admin: admins[1].public(), name: "x".into(), keep: Vec::new() }, 6).unwrap();
        assert!(taken(Some(&first), &hand(&late, &admins[1])).is_some());
        let after = taken(Some(&first), &hand(&behind, &admins[0])).unwrap();
        assert_eq!((after.roster.number, after.seen.len()), (first.roster.number, 1));
        assert!(after.serves(&hex::encode([9; 32])), "an older roster took members away");
        assert!(taken(Some(&after), &hand(&late, &admins[1])).is_none(), "the relay forgot that the root removed that admin");
    }

    #[test]
    fn a_file_in_parts_covers_every_chunk_once() {
        let parts = Parts { total: 10, per_part: 4 };
        assert_eq!(parts.count(), 3);
        assert_eq!([0, 1, 2, 3].map(|p| parts.range(p)), [(0, 4), (4, 8), (8, 10), (10, 10)]);
        assert_eq!([0, 3, 4, 7, 8, 9, 10, 99].map(|c| parts.of(c)), [0, 0, 1, 1, 2, 2, 2, 2]);
        assert_eq!((Parts { total: 0, per_part: 4 }).count(), 1);
    }

    #[test]
    fn a_nonce_is_read_as_it_was_asked_and_only_whole() {
        let asked = |nonce: &str| Asked { nonce: nonce.into() }.bytes();
        assert_eq!(asked(&hex::encode([9; 16])), Some([9; 16]));
        assert_eq!(asked("0909"), None);
    }

    #[test]
    fn the_times_and_sizes_agreed_with_the_relay_are_these() {
        assert_eq!((PROOF_WITHIN, FAMILY_LIMIT), (300, 4_194_304));
        assert_eq!(OLDEST_KEY_TO_SEAL_TO, 7 * 24 * 3600);
    }

    #[test]
    fn suspending_and_lifting_each_hand_the_relay_a_newer_roster() {
        use pombo_correio_core::family::{Action, FamilyKey};
        let (_, admins, mut list) = family_of(1);
        let (phone, tablet) = (Identity::generate("phone"), Identity::generate("tablet"));
        let old_enough = pombo_correio_core::family::Matured::new();
        for d in [&phone, &tablet] {
            let enroll = Action::Enroll { fingerprint: d.public().fingerprint(), name: d.label() };
            list.sign(&admins[0], enroll, 3).unwrap();
        }
        let target = tablet.public().fingerprint();
        let handed = |l: &pombo_correio_core::family::List| FamilyAtRelay::new(l, &old_enough, &admins[0], 5);
        let served = |held: &HeldFamily| held.serves(&hex::encode(target));
        let first = taken(None, &handed(&list)).unwrap();
        assert!(served(&first));
        let act = list.suspending(Some(&phone.public()), target, 4, &old_enough).unwrap();
        list.sign(&FamilyKey::of_device(&phone), act, 4).unwrap();
        let second = taken(Some(&first), &handed(&list)).unwrap();
        assert!(!served(&second), "the relay serves a suspended device");
        assert!(!second.shut_out(&hex::encode(target)), "suspending is not for good");
        let act = list.lifting(Some(&phone.public()), target, &old_enough).unwrap();
        list.sign(&FamilyKey::of_device(&phone), act, 5).unwrap();
        assert!(served(&taken(Some(&second), &handed(&list)).unwrap()), "lifted, and the relay still refuses it");
    }
}
