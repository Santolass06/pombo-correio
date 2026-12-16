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
pub const ROUTE_WAITING: &str = "/r1/waiting/{id}";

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
    pub sealed_len: u64,
    pub chunk_len: u64,
}

impl Deposit {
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
    Gone,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Status {
    pub state: DepositState,
    pub kept: u32,
    pub total: u32,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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

#[cfg(test)]
mod tests {
    use super::*;
    use pombo_correio_core::{identity::Identity, keyring::Keyring};

    #[test]
    fn chunks_and_offsets_follow_the_sealed_length() {
        let (me, to) = (Identity::generate("me"), Identity::generate("to"));
        let key = pombo_correio_core::crypto::TransferKey::generate();
        let envelope = pombo_correio_core::crypto::Envelope::seal(&key, &to.public(), pombo_correio_core::crypto::Context::File);
        let offer = Offer::signed(&me, to.encrypting(), envelope, Vec::new(), 0);
        let d = Deposit { offer, sealed_len: 2 * 100 + 30, chunk_len: 100 };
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
        let status = Status { state: DepositState::Open, kept: 3, total: 3 };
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
}
