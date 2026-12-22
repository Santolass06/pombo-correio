use std::net::SocketAddr;

use serde::{Deserialize, Serialize};
use zeroize::{Zeroize, ZeroizeOnDrop};

use crate::crypto::{TransferKey, open_beacon, random_bytes, seal_beacon};

pub const MOST_ADDRESSES: usize = 4;
const PLAIN_LEN: usize = 256;

pub struct Keeper {
    seed: [u8; 32],
    secret: [u8; 32],
}

impl Drop for Keeper {
    fn drop(&mut self) {
        self.seed.zeroize();
        self.secret.zeroize();
    }
}

impl ZeroizeOnDrop for Keeper {}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Beacon {
    #[serde(with = "crate::b64::array")]
    pub key: [u8; 32],
    #[serde(with = "crate::b64::array")]
    secret: [u8; 32],
}

impl std::fmt::Debug for Beacon {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Beacon(..)")
    }
}

impl Keeper {
    pub fn generate() -> Self {
        Self { seed: random_bytes(), secret: random_bytes() }
    }

    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        let (seed, secret) = bytes.split_at_checked(32)?;
        Some(Self { seed: seed.try_into().ok()?, secret: secret.try_into().ok()? })
    }

    pub fn to_bytes(&self) -> zeroize::Zeroizing<Vec<u8>> {
        zeroize::Zeroizing::new([self.seed, self.secret].concat())
    }

    pub fn signing_seed(&self) -> &[u8; 32] {
        &self.seed
    }

    #[expect(clippy::disallowed_types, reason = "the public list (BEP 44) takes only Ed25519; the record is a hint, and the relay proves its hybrid key on connecting")]
    pub fn beacon(&self) -> Beacon {
        Beacon { key: ed25519_dalek::SigningKey::from_bytes(&self.seed).verifying_key().to_bytes(), secret: self.secret }
    }

    pub fn seal(&self, addresses: &[SocketAddr]) -> Vec<u8> {
        let mut plain = addresses.iter().take(MOST_ADDRESSES).map(SocketAddr::to_string).collect::<Vec<_>>().join("\n").into_bytes();
        plain.resize(PLAIN_LEN, b'\n');
        seal_beacon(&TransferKey::from_secret(self.secret), &plain)
    }
}

impl Beacon {
    pub fn open(&self, sealed: &[u8]) -> Option<Vec<SocketAddr>> {
        let plain = open_beacon(&TransferKey::from_secret(self.secret), sealed).ok()?;
        let lines = std::str::from_utf8(&plain).ok()?.lines().filter(|l| !l.is_empty());
        lines.take(MOST_ADDRESSES).map(|l| l.parse().ok()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_who_was_given_the_beacon_reads_the_addresses_and_their_number_does_not_show() {
        let keeper = Keeper::generate();
        let one: Vec<SocketAddr> = vec!["192.0.2.7:53912".parse().unwrap()];
        let longest: SocketAddr = "[2001:db8:1111:2222:3333:4444:5555:6666]:53912".parse().unwrap();
        let most = vec![longest; MOST_ADDRESSES];
        let given: Beacon = serde_json::from_str(&serde_json::to_string(&keeper.beacon()).unwrap()).unwrap();
        for addresses in [vec![], one.clone(), most.clone()] {
            assert_eq!(given.open(&keeper.seal(&addresses)), Some(addresses));
        }
        assert_eq!(keeper.seal(&one).len(), keeper.seal(&most).len());
        assert!(keeper.seal(&most).len() < 1000, "it does not fit a record of the public list");
        assert_eq!(Keeper::generate().beacon().open(&keeper.seal(&one)), None);
        let mut touched = keeper.seal(&one);
        touched[30] ^= 1;
        assert_eq!(given.open(&touched), None);
    }

    #[test]
    fn the_keeper_is_the_same_after_a_restart() {
        let keeper = Keeper::generate();
        let again = Keeper::from_bytes(&keeper.to_bytes()).unwrap();
        assert_eq!((again.beacon(), again.signing_seed()), (keeper.beacon(), keeper.signing_seed()));
        assert!(Keeper::from_bytes(&keeper.to_bytes()[..63]).is_none());
        assert_eq!(keeper.signing_seed()[..], keeper.to_bytes()[..32], "the record is signed by another key than the one handed out");
        assert_eq!(format!("{:?}", keeper.beacon()), "Beacon(..)");
    }
}
