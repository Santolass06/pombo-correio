use std::{path::PathBuf, sync::Mutex};

use pombo_correio_core::{
    crypto::{Context, Envelope, TransferKey},
    identity::Identity,
    keyring::{Keyring, SignedKey},
};

pub const KEYS_FILE: &str = "keys";
const LONGEST_FILE: u64 = 64 * 1024;

pub struct Keys {
    path: Option<PathBuf>,
    ring: Mutex<Keyring>,
}

pub fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

impl Keys {
    pub fn in_memory() -> Self {
        Self { path: None, ring: Mutex::new(Keyring::empty()) }
    }

    pub fn load(path: PathBuf) -> Self {
        let ring = crate::disk::read_with_limit(&path, LONGEST_FILE)
            .and_then(|bytes| Keyring::from_bytes(&bytes).ok())
            .unwrap_or_else(Keyring::empty);
        Self { path: Some(path), ring: Mutex::new(ring) }
    }

    fn refreshed<T>(&self, at: u64, then: impl FnOnce(&Keyring) -> T) -> T {
        let mut ring = self.ring.lock().unwrap();
        if ring.refresh(at)
            && let Some(path) = &self.path
        {
            let _ = crate::disk::write_whole(path, &ring.to_bytes());
        }
        then(&ring)
    }

    pub fn newest(&self, me: &Identity, at: u64) -> SignedKey {
        self.refreshed(at, |ring| ring.newest(me).expect("a refreshed ring holds a key"))
    }

    pub fn holds(&self, hash: &[u8; 32], at: u64) -> Option<pombo_correio_core::xwing::XWingPublic> {
        self.refreshed(at, |ring| ring.public_for(hash))
    }

    pub fn open(&self, envelope: &Envelope, at: u64) -> pombo_correio_core::Result<TransferKey> {
        self.refreshed(at, |ring| ring.open(envelope, Context::File))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_is_held_by_its_hash_and_the_clock_is_this_centurys() {
        let me = Identity::generate("me");
        let keys = Keys::in_memory();
        let newest = keys.newest(&me, 1_800_000_000).key;
        assert_eq!(keys.holds(newest.hash(), 1_800_000_000), Some(newest));
        assert!(keys.holds(&[0; 32], 1_800_000_000).is_none());
        assert!(now() > 1_700_000_000);
        assert_eq!(LONGEST_FILE, 65_536);
    }

    #[test]
    fn the_keys_survive_a_restart_and_a_damaged_file_is_replaced() {
        let dir = std::env::temp_dir().join(format!("pombo-keys-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(KEYS_FILE);
        let me = Identity::generate("me");
        let first = Keys::load(path.clone()).newest(&me, 1_800_000_000);
        let again = Keys::load(path.clone()).newest(&me, 1_800_000_100);
        assert_eq!(again.key, first.key, "a restart made a new key");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        }
        std::fs::write(&path, b"damaged").unwrap();
        let after = Keys::load(path).newest(&me, 1_800_000_200);
        assert_ne!(after.key, first.key);
        assert!(after.verify(&me.public()));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
