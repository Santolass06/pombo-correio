use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::{
    Error, Result,
    crypto::{Context, Envelope, TransferKey},
    hybrid::{Domain, HybridSignature},
    identity::{Identity, PublicIdentity},
    xwing::{XWingPublic, XWingSecret},
};

pub const LIFETIME: u64 = 24 * 60 * 60;
pub const KEPT_AFTER_THE_NEXT: u64 = 8 * LIFETIME;

const MAGIC: &[u8; 10] = b"POMBO-KEYS";
const FILE_VERSION: u8 = 1;
const ENTRY: usize = 8 + 8 + 32;
const CHECKSUM: usize = 32;
pub const MOST_HELD: usize = 64;

struct Held {
    number: u64,
    published: u64,
    secret: XWingSecret,
}

pub struct Keyring {
    oldest_first: Vec<Held>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SignedKey {
    pub number: u64,
    pub published: u64,
    pub key: XWingPublic,
    pub signature: HybridSignature,
}

fn message(owner: &PublicIdentity, number: u64, published: u64, key: &XWingPublic) -> Vec<u8> {
    let mut m = owner.fingerprint().to_vec();
    m.extend_from_slice(&number.to_le_bytes());
    m.extend_from_slice(&published.to_le_bytes());
    m.extend_from_slice(key.bytes());
    m
}

impl SignedKey {
    pub fn verify(&self, owner: &PublicIdentity) -> bool {
        owner.verify(Domain::RotatingKey, &message(owner, self.number, self.published, &self.key), &self.signature).is_ok()
    }
}

fn checksum(bytes: &[u8]) -> [u8; CHECKSUM] {
    blake3::derive_key("pombo-keys-v1", bytes)
}

fn damaged(why: &str) -> Error {
    Error::InvalidKey(format!("damaged key file ({why})"))
}

impl Keyring {
    pub fn empty() -> Self {
        Self { oldest_first: Vec::new() }
    }

    pub fn refresh(&mut self, now: u64) -> bool {
        self.refresh_making(now, XWingSecret::generate)
    }

    fn refresh_making(&mut self, now: u64, mut make: impl FnMut() -> XWingSecret) -> bool {
        let before = self.oldest_first.len();
        let newest = self.oldest_first.last().map(|h| (h.number, h.published));
        let due = match newest {
            None => true,
            Some((_, published)) => now >= published.saturating_add(LIFETIME) || published > now.saturating_add(LIFETIME),
        };
        let mut added = false;
        if due {
            let number = newest.map_or(0, |(n, _)| n.wrapping_add(1));
            self.oldest_first.push(Held { number, published: now, secret: make() });
            added = true;
        }
        let successors: Vec<u64> = self.oldest_first.iter().skip(1).map(|h| h.published).chain([u64::MAX]).collect();
        let mut kept = successors.iter().map(|&next| next == u64::MAX || now < next.saturating_add(KEPT_AFTER_THE_NEXT));
        self.oldest_first.retain(|_| kept.next().unwrap_or(true));
        let excess = self.oldest_first.len().saturating_sub(MOST_HELD);
        self.oldest_first.drain(..excess);
        added || self.oldest_first.len() != before
    }

    pub fn newest(&self, me: &Identity) -> Option<SignedKey> {
        let h = self.oldest_first.last()?;
        let key = h.secret.public().clone();
        let signature = me.sign(Domain::RotatingKey, &message(&me.public(), h.number, h.published, &key));
        Some(SignedKey { number: h.number, published: h.published, key, signature })
    }

    pub fn open(&self, envelope: &Envelope, context: Context) -> Result<TransferKey> {
        self.oldest_first.iter().rev().find_map(|h| envelope.open_with(&h.secret, context).ok()).ok_or(Error::Decrypt)
    }

    pub fn public_for(&self, hash: &[u8; 32]) -> Option<XWingPublic> {
        self.oldest_first.iter().map(|h| h.secret.public()).find(|p| p.hash() == hash).cloned()
    }

    pub fn held(&self) -> Vec<(u64, u64)> {
        self.oldest_first.iter().map(|h| (h.number, h.published)).collect()
    }

    pub fn to_bytes(&self) -> Zeroizing<Vec<u8>> {
        let mut b = Zeroizing::new(Vec::with_capacity(MAGIC.len() + 1 + self.oldest_first.len() * ENTRY + CHECKSUM));
        b.extend_from_slice(MAGIC);
        b.push(FILE_VERSION);
        for h in &self.oldest_first {
            b.extend_from_slice(&h.number.to_le_bytes());
            b.extend_from_slice(&h.published.to_le_bytes());
            b.extend_from_slice(h.secret.seed());
        }
        let check = checksum(&b);
        b.extend_from_slice(&check);
        b
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self> {
        let header = MAGIC.len() + 1;
        if bytes.len() < header + CHECKSUM || !bytes.starts_with(MAGIC) || bytes[MAGIC.len()] != FILE_VERSION {
            return Err(damaged("not a key file of this version"));
        }
        let (body, check) = bytes.split_at(bytes.len() - CHECKSUM);
        if blake3::Hash::from(checksum(body)) != blake3::Hash::from(<[u8; CHECKSUM]>::try_from(check).expect("32 bytes")) {
            return Err(damaged("checksum"));
        }
        let entries = &body[header..];
        if entries.len() % ENTRY != 0 || entries.len() / ENTRY > MOST_HELD {
            return Err(damaged("length"));
        }
        let mut oldest_first = Vec::with_capacity(entries.len() / ENTRY);
        for e in entries.as_chunks::<ENTRY>().0 {
            let number = u64::from_le_bytes(e[..8].try_into().expect("8 bytes"));
            let published = u64::from_le_bytes(e[8..16].try_into().expect("8 bytes"));
            let seed = Zeroizing::new(<[u8; 32]>::try_from(&e[16..]).expect("32 bytes"));
            oldest_first.push(Held { number, published, secret: XWingSecret::from_seed(&seed)? });
        }
        Ok(Self { oldest_first })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    const DAY: u64 = LIFETIME;
    const T0: u64 = 1_800_000_000;

    #[test]
    fn a_new_ring_publishes_one_key_and_waits_a_day_for_the_next() {
        let mut ring = Keyring::empty();
        assert!(ring.refresh(T0));
        assert_eq!(ring.held(), [(0, T0)]);
        assert!(!ring.refresh(T0 + DAY - 1));
        assert!(ring.refresh(T0 + DAY));
        assert_eq!(ring.held(), [(0, T0), (1, T0 + DAY)]);
    }

    #[test]
    fn a_key_is_deleted_eight_days_after_the_next_and_no_sooner() {
        let mut ring = Keyring::empty();
        ring.refresh(T0);
        ring.refresh(T0 + DAY);
        ring.refresh(T0 + DAY + KEPT_AFTER_THE_NEXT - 1);
        assert!(ring.held().iter().any(|&(n, _)| n == 0));
        ring.refresh(T0 + DAY + KEPT_AFTER_THE_NEXT);
        assert!(ring.held().iter().all(|&(n, _)| n != 0));
    }

    #[test]
    fn a_clock_that_jumped_back_gets_a_new_key_instead_of_keeping_one_from_the_future() {
        let mut ring = Keyring::empty();
        ring.refresh(T0 + 30 * DAY);
        assert!(ring.refresh(T0));
        assert_eq!(ring.held().last(), Some(&(1, T0)));
        assert!(ring.held().iter().any(|&(n, _)| n == 0), "the key from the future is kept until its successor ages");
    }

    #[test]
    fn an_envelope_opens_while_its_key_is_held_and_never_after() {
        let me = Identity::generate("me");
        let mut ring = Keyring::empty();
        ring.refresh(T0);
        let signed = ring.newest(&me).unwrap();
        assert!(signed.verify(&me.public()));
        let transfer = TransferKey::generate();
        let envelope = Envelope::seal_to(&transfer, &signed.key, Context::File);
        let sealed = crate::crypto::seal_chunk(&transfer, 0, b"x");
        assert_eq!(crate::crypto::open_chunk(&ring.open(&envelope, Context::File).unwrap(), 0, &sealed).unwrap(), b"x");
        ring.refresh(T0 + DAY);
        assert!(ring.open(&envelope, Context::File).is_ok(), "yesterday's key no longer opens");
        ring.refresh(T0 + DAY + KEPT_AFTER_THE_NEXT);
        assert!(ring.open(&envelope, Context::File).is_err(), "a deleted key still opens");
        let to_identity = Envelope::seal(&transfer, &me.public(), Context::File);
        assert!(ring.open(&to_identity, Context::File).is_err(), "the identity's own key counts as a daily key");
    }

    #[test]
    fn a_signed_key_counts_only_for_its_owner_and_as_it_was_signed() {
        let (me, other) = (Identity::generate("me"), Identity::generate("other"));
        let mut ring = Keyring::empty();
        ring.refresh(T0);
        let signed = ring.newest(&me).unwrap();
        assert!(!signed.verify(&other.public()));
        for altered in [
            SignedKey { number: signed.number + 1, ..signed.clone() },
            SignedKey { published: signed.published + 1, ..signed.clone() },
            SignedKey { key: XWingSecret::generate().public().clone(), ..signed },
        ] {
            assert!(!altered.verify(&me.public()));
        }
    }

    #[test]
    fn the_file_reads_back_and_a_damaged_one_is_refused() {
        let mut ring = Keyring::empty();
        ring.refresh(T0);
        ring.refresh(T0 + DAY);
        let bytes = ring.to_bytes();
        let back = Keyring::from_bytes(&bytes).unwrap();
        assert_eq!(back.held(), ring.held());
        let envelope = Envelope::seal_to(&TransferKey::generate(), ring.oldest_first[0].secret.public(), Context::File);
        assert!(back.open(&envelope, Context::File).is_ok());
        for i in 0..bytes.len() {
            let mut bad = bytes.to_vec();
            bad[i] ^= 1;
            assert!(Keyring::from_bytes(&bad).is_err(), "byte {i} changed and it still read");
        }
        assert!(Keyring::from_bytes(&bytes[..bytes.len() - 1]).is_err());
    }

    #[test]
    fn a_key_lives_a_day_and_is_kept_eight_more_after_the_next() {
        assert_eq!((LIFETIME, KEPT_AFTER_THE_NEXT), (86_400, 691_200));
        let mut ring = Keyring::empty();
        ring.refresh(T0 + DAY);
        assert!(!ring.refresh(T0), "a clock a day behind is not a broken one");
        assert!(ring.refresh(T0 - 1));

        let mut ring = Keyring::empty();
        ring.refresh(T0);
        ring.refresh(T0 + DAY);
        assert!(ring.refresh(T0 + 9 * DAY), "one key in and one out is a change to save");
        assert_eq!(ring.held().iter().map(|&(n, _)| n).collect::<Vec<_>>(), [1, 2]);
    }

    #[test]
    fn a_key_is_found_by_its_hash_and_no_other_is() {
        let mut ring = Keyring::empty();
        ring.refresh(T0);
        ring.refresh(T0 + DAY);
        for held in &ring.oldest_first {
            assert_eq!(ring.public_for(&held.secret.public().hash()).unwrap(), *held.secret.public());
        }
        assert!(ring.public_for(&[0; 32]).is_none());
    }

    #[test]
    fn a_whole_file_of_another_kind_or_length_is_refused_and_a_full_one_reads() {
        let file = |magic: &[u8], version: u8, keys: usize, extra: usize| {
            let mut b = [magic, &[version]].concat();
            b.extend(std::iter::repeat_n(7, keys * ENTRY + extra));
            let check = checksum(&b);
            [b, check.to_vec()].concat()
        };
        let held = |bytes: &[u8]| Keyring::from_bytes(bytes).ok().map(|r| r.held().len());
        assert_eq!(held(&file(MAGIC, FILE_VERSION, 0, 0)), Some(0));
        assert_eq!(held(&file(MAGIC, FILE_VERSION, MOST_HELD, 0)), Some(MOST_HELD));
        assert_eq!(held(&file(MAGIC, FILE_VERSION, MOST_HELD + 1, 0)), None);
        assert_eq!(held(&file(MAGIC, FILE_VERSION, 1, 1)), None);
        assert_eq!(held(&file(MAGIC, FILE_VERSION + 1, 1, 0)), None);
        assert_eq!(held(&file(b"POMBO-KEYZ", FILE_VERSION, 1, 0)), None);
        assert_eq!((held(MAGIC), held(&[])), (None, None));
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(256))]

        #[test]
        fn a_key_that_was_the_newest_is_held_for_eight_days_after(
            steps in proptest::collection::vec(0u64..3 * DAY, 1..60),
        ) {
            let mut ring = Keyring::empty();
            let mut now = T0;
            let mut newest_at: Vec<(u64, u64)> = Vec::new();
            for step in steps {
                now += step;
                ring.refresh_making(now, || XWingSecret::from_seed(&[7; 32]).unwrap());
                let held = ring.held();
                newest_at.push((held.last().unwrap().0, now));
                for &(number, seen) in &newest_at {
                    if now < seen + KEPT_AFTER_THE_NEXT {
                        prop_assert!(held.iter().any(|&(n, _)| n == number), "key {number}, newest at {seen}, gone at {now}");
                    }
                }
                prop_assert!(held.len() <= 10, "{} keys held", held.len());
                prop_assert!(now < held.last().unwrap().1 + DAY);
            }
        }
    }
}
