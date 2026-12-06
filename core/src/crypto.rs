use chacha20poly1305::{
    XChaCha20Poly1305, XNonce,
    aead::{Aead, KeyInit, Payload},
};
use serde::{Deserialize, Serialize};
use x25519_dalek::{EphemeralSecret, PublicKey as XPublicKey};
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

use crate::{Error, Result, identity::{Identity, PublicIdentity}};

fn random_bytes<const N: usize>() -> [u8; N] {
    let mut b = [0u8; N];
    getrandom::fill(&mut b).expect("the system CSPRNG failed");
    b
}

pub struct TransferKey([u8; 32]);

impl Drop for TransferKey {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

impl ZeroizeOnDrop for TransferKey {}

impl TransferKey {
    pub fn generate() -> Self {
        Self(random_bytes())
    }

    fn cipher(&self) -> XChaCha20Poly1305 {
        XChaCha20Poly1305::new((&self.0).into())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Envelope {
    pub ephemeral: [u8; 32],
    pub nonce: [u8; 24],
    pub sealed: Vec<u8>,
}

fn wrap_key(shared: &[u8; 32], ephemeral: &[u8; 32], recipient: &[u8; 32]) -> Zeroizing<[u8; 32]> {
    let mut h = blake3::Hasher::new_derive_key("pombo-envelope-v1");
    h.update(shared);
    h.update(ephemeral);
    h.update(recipient);
    Zeroizing::new(*h.finalize().as_bytes())
}

impl Envelope {
    pub fn seal(key: &TransferKey, recipient: &PublicIdentity) -> Result<Self> {
        let secret = EphemeralSecret::random_from_rng(&mut rand::rng());
        let ephemeral = XPublicKey::from(&secret).to_bytes();
        let shared_item = secret.diffie_hellman(&recipient.encrypting_key());
        if !shared_item.was_contributory() {
            return Err(Error::InvalidKey("a chave de cifra do destino não serve (ordem baixa)".into()));
        }
        let shared = Zeroizing::new(shared_item.to_bytes());

        let wrapping = wrap_key(&shared, &ephemeral, &recipient.encrypting);
        let cipher = XChaCha20Poly1305::new((&*wrapping).into());
        let nonce: [u8; 24] = random_bytes();

        let sealed = cipher
            .encrypt(&XNonce::from(nonce), key.0.as_slice())
            .expect("sealing 32 bytes cannot fail");

        Ok(Self { ephemeral, nonce, sealed })
    }

    pub fn open(&self, me: &Identity) -> Result<TransferKey> {
        let shared = me.dh_with(&XPublicKey::from(self.ephemeral)).map_err(|_| Error::Decrypt)?;
        let wrapping = wrap_key(&shared, &self.ephemeral, &me.public().encrypting);

        let plain = Zeroizing::new(
            XChaCha20Poly1305::new((&*wrapping).into())
                .decrypt(&XNonce::from(self.nonce), self.sealed.as_slice())
                .map_err(|_| Error::Decrypt)?,
        );

        let bytes: [u8; 32] = plain.as_slice().try_into().map_err(|_| Error::Decrypt)?;
        Ok(TransferKey(bytes))
    }
}

pub const SEAL_OVERHEAD: usize = 24 + 16;

fn seal_with(key: &TransferKey, aad: &[u8], plaintext: &[u8]) -> Vec<u8> {
    let nonce: [u8; 24] = random_bytes();
    let ct = key
        .cipher()
        .encrypt(&XNonce::from(nonce), Payload { msg: plaintext, aad })
        .expect("sealing cannot fail");

    let mut out = Vec::with_capacity(24 + ct.len());
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&ct);
    out
}

fn open_with(key: &TransferKey, aad: &[u8], sealed: &[u8]) -> Result<Vec<u8>> {
    if sealed.len() < SEAL_OVERHEAD {
        return Err(Error::Decrypt);
    }
    let (nonce, ct) = sealed.split_at(24);
    let nonce: [u8; 24] = nonce.try_into().expect("24-byte slice already checked");

    key.cipher()
        .decrypt(&XNonce::from(nonce), Payload { msg: ct, aad })
        .map_err(|_| Error::Decrypt)
}

pub fn seal_chunk(key: &TransferKey, index: u32, plaintext: &[u8]) -> Vec<u8> {
    seal_with(key, &index.to_le_bytes(), plaintext)
}

pub fn open_chunk(key: &TransferKey, index: u32, sealed: &[u8]) -> Result<Vec<u8>> {
    open_with(key, &index.to_le_bytes(), sealed)
}

const AAD_MANIFEST: &[u8] = b"pombo-manifest-v1";

pub fn seal_manifest(key: &TransferKey, plaintext: &[u8]) -> Vec<u8> {
    seal_with(key, AAD_MANIFEST, plaintext)
}

pub fn open_manifest(key: &TransferKey, sealed: &[u8]) -> Result<Vec<u8>> {
    open_with(key, AAD_MANIFEST, sealed)
}

const AAD_LIST: &[u8] = b"pombo-list-v1";

pub fn seal_list(key: &TransferKey, plaintext: &[u8]) -> Vec<u8> {
    seal_with(key, AAD_LIST, plaintext)
}

pub fn open_list(key: &TransferKey, sealed: &[u8]) -> Result<Vec<u8>> {
    open_with(key, AAD_LIST, sealed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sealed_chunk_reopens_identical() {
        let k = TransferKey::generate();
        let data = b"some photo";
        assert_eq!(open_chunk(&k, 7, &seal_chunk(&k, 7, data)).unwrap(), data);
    }

    #[test]
    fn wrong_key_does_not_open() {
        let sealed = seal_chunk(&TransferKey::generate(), 0, b"x");
        assert!(open_chunk(&TransferKey::generate(), 0, &sealed).is_err());
    }

    #[test]
    fn wrong_index_does_not_open() {
        let k = TransferKey::generate();
        assert!(open_chunk(&k, 1, &seal_chunk(&k, 0, b"x")).is_err());
    }

    #[test]
    fn tampered_chunk_does_not_open() {
        let k = TransferKey::generate();
        let mut sealed = seal_chunk(&k, 0, b"important content");
        let last = sealed.len() - 1;
        sealed[last] ^= 1;
        assert!(open_chunk(&k, 0, &sealed).is_err());
    }

    #[test]
    fn truncated_sealed_does_not_crash() {
        let k = TransferKey::generate();
        assert!(open_chunk(&k, 0, b"curto").is_err());
    }

    #[test]
    fn sealing_twice_gives_different_results() {
        let k = TransferKey::generate();
        assert_ne!(seal_chunk(&k, 0, b"igual"), seal_chunk(&k, 0, b"igual"));
    }

    #[test]
    fn envelope_delivers_the_key_to_the_recipient() {
        let destination = Identity::generate("telemóvel");
        let key = TransferKey::generate();

        let recovered = Envelope::seal(&key, &destination.public()).unwrap().open(&destination).unwrap();

        let sealed = seal_chunk(&key, 0, b"prova");
        assert_eq!(open_chunk(&recovered, 0, &sealed).unwrap(), b"prova");
    }

    #[test]
    fn someone_elses_envelope_does_not_open() {
        let destination = Identity::generate("destino");
        let intruder = Identity::generate("intruso");
        let env = Envelope::seal(&TransferKey::generate(), &destination.public()).unwrap();
        assert!(env.open(&intruder).is_err());
    }

    #[test]
    fn tampered_envelope_does_not_open() {
        let destination = Identity::generate("destino");
        let mut env = Envelope::seal(&TransferKey::generate(), &destination.public()).unwrap();
        env.ephemeral[0] ^= 1;
        assert!(env.open(&destination).is_err());
    }

    #[test]
    fn low_order_keys_are_rejected_on_both_sides() {
        let mut fake = Identity::generate("d").public();
        let mut one = [0u8; 32];
        one[0] = 1;
        for low in [[0u8; 32], one] {
            fake.encrypting = low;
            assert!(Envelope::seal(&TransferKey::generate(), &fake).is_err());
        }
        let destination = Identity::generate("destino");
        let mut env = Envelope::seal(&TransferKey::generate(), &destination.public()).unwrap();
        env.ephemeral = [0; 32];
        assert!(matches!(env.open(&destination), Err(Error::Decrypt)));
    }

    #[test]
    fn the_transfer_key_is_wiped_on_drop() {
        fn wipes<T: ZeroizeOnDrop>() {}
        wipes::<TransferKey>();
        assert!(std::mem::needs_drop::<TransferKey>());
    }

    #[test]
    fn the_list_and_the_manifest_have_separate_domains() {
        let k = TransferKey::generate();
        assert_eq!(open_list(&k, &seal_list(&k, b"l")).unwrap(), b"l");
        assert!(open_list(&k, &seal_manifest(&k, b"m")).is_err());
        assert!(open_manifest(&k, &seal_list(&k, b"l")).is_err());
    }

    #[test]
    fn each_envelope_uses_a_new_ephemeral_key() {
        let d = Identity::generate("d").public();
        let a = Envelope::seal(&TransferKey::generate(), &d).unwrap();
        let b = Envelope::seal(&TransferKey::generate(), &d).unwrap();
        assert_ne!(a.ephemeral, b.ephemeral);
    }

    #[test]
    fn sealed_manifest_reopens_identical() {
        let k = TransferKey::generate();
        let m = b"{\"name\":\"ferias.mp4\"}";
        assert_eq!(open_manifest(&k, &seal_manifest(&k, m)).unwrap(), m);
    }

    #[test]
    fn a_manifest_does_not_pass_as_a_chunk_nor_the_reverse() {
        let k = TransferKey::generate();
        assert!(open_chunk(&k, 0, &seal_manifest(&k, b"x")).is_err());
        assert!(open_manifest(&k, &seal_chunk(&k, 0, b"x")).is_err());
    }

    #[test]
    fn announced_overhead_matches_the_real_one() {
        let k = TransferKey::generate();
        let data = vec![0u8; 1000];
        assert_eq!(seal_chunk(&k, 0, &data).len(), data.len() + SEAL_OVERHEAD);
    }
}
