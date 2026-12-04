//! Transfer encryption.
//!
//! Each transfer has its own random key. Chunks are sealed one by one with
//! that key, and the key is wrapped for each recipient's X25519 public key.
//!
//! This separation is what lets the relay store files without being able to
//! read them: it sees sealed chunks and an envelope it cannot open.

use chacha20poly1305::{
    XChaCha20Poly1305, XNonce,
    aead::{Aead, KeyInit, Payload},
};
use serde::{Deserialize, Serialize};
use x25519_dalek::{EphemeralSecret, PublicKey as XPublicKey};
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

use crate::{Error, Result, identity::{Identity, PublicIdentity}};

/// Bytes from the system CSPRNG.
///
/// Failing here means the operating system cannot provide randomness. There
/// is nothing sensible to do next, and carrying on with weak material would be
/// worse than stopping.
fn random_bytes<const N: usize>() -> [u8; N] {
    let mut b = [0u8; N];
    getrandom::fill(&mut b).expect("the system CSPRNG failed");
    b
}

/// Symmetric key of one transfer. It lives only as long as the transfer, is
/// wiped from memory on drop, and is not copied.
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

/// A transfer key, wrapped for one recipient.
///
/// Travels with the manifest. One envelope per recipient; the sealed chunks
/// are shared by all, because the key that opens them is the same.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Envelope {
    /// Ephemeral public key of the sender.
    pub ephemeral: [u8; 32],
    pub nonce: [u8; 24],
    /// Encrypted transfer key (32 bytes + 16 of authentication).
    pub sealed: Vec<u8>,
}

/// Derives the key that wraps the envelope from the Diffie-Hellman secret.
///
/// Both public keys go into the derivation to bind the resulting key to this
/// exact pair; without that, the same secret could be reused in another
/// context.
fn wrap_key(shared: &[u8; 32], ephemeral: &[u8; 32], recipient: &[u8; 32]) -> Zeroizing<[u8; 32]> {
    let mut h = blake3::Hasher::new_derive_key("pombo-envelope-v1");
    h.update(shared);
    h.update(ephemeral);
    h.update(recipient);
    Zeroizing::new(*h.finalize().as_bytes())
}

impl Envelope {
    /// Wraps a transfer key for one recipient.
    ///
    /// Uses an ephemeral pair instead of the sender's static key, the way `age`
    /// does. **There is no forward secrecy** against theft of the recipient's key:
    /// whoever later gets their static key reopens any envelopes they kept. The
    /// ephemeral key only ensures that stealing the sender's key does not open
    /// them.
    ///
    /// Rejects a low-order recipient key: the shared secret would be zero, and
    /// anyone who saw the envelope could open it.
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

    /// Opens the envelope with the recipient's private key.
    pub fn open(&self, me: &Identity) -> Result<TransferKey> {
        // A low-order ephemeral key would let its sender choose the key.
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

/// How much sealing adds: 24 of nonce + 16 of authentication.
pub const SEAL_OVERHEAD: usize = 24 + 16;

/// The nonce goes before the ciphertext. With XChaCha20's 192 bits, picking
/// it at random is safe, which avoids managing counters and the risk of
/// repeating them, a risk that resuming would make real, because the counter
/// would have to survive between sessions.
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

/// Seals a chunk, binding it to its index.
///
/// The index goes in as associated data: it is authenticated without being
/// encrypted, and it is what stops already sealed chunks from being swapped
/// around without failing to open.
pub fn seal_chunk(key: &TransferKey, index: u32, plaintext: &[u8]) -> Vec<u8> {
    seal_with(key, &index.to_le_bytes(), plaintext)
}

/// Opens a sealed chunk, checking that it matches the given index.
pub fn open_chunk(key: &TransferKey, index: u32, sealed: &[u8]) -> Result<Vec<u8>> {
    open_with(key, &index.to_le_bytes(), sealed)
}

/// Associated data of the manifest. Distinct from any chunk index, so that a
/// sealed manifest can never be accepted in place of a chunk.
const AAD_MANIFEST: &[u8] = b"pombo-manifest-v1";

/// Seals the manifest.
///
/// The manifest carries the file name. Without sealing it, the name would
/// travel in the clear even with the chunks encrypted, and the name often says
/// more about the content than the bytes themselves.
pub fn seal_manifest(key: &TransferKey, plaintext: &[u8]) -> Vec<u8> {
    seal_with(key, AAD_MANIFEST, plaintext)
}

pub fn open_manifest(key: &TransferKey, sealed: &[u8]) -> Result<Vec<u8>> {
    open_with(key, AAD_MANIFEST, sealed)
}

const AAD_LIST: &[u8] = b"pombo-lista-v1";

/// Seals the family list for its recipient: it carries device names,
/// fingerprints and admin keys, which are nobody else's business.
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
        let data_dir = b"some photo";
        assert_eq!(open_chunk(&k, 7, &seal_chunk(&k, 7, data_dir)).unwrap(), data_dir);
    }

    #[test]
    fn wrong_key_does_not_open() {
        let sealed = seal_chunk(&TransferKey::generate(), 0, b"x");
        assert!(open_chunk(&TransferKey::generate(), 0, &sealed).is_err());
    }

    #[test]
    fn wrong_index_does_not_open() {
        // What stops already sealed chunks from being swapped around.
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
        // Random nonce per chunk: two seals of the same content must not coincide,
        // or repetitions inside the file could be inferred.
        let k = TransferKey::generate();
        assert_ne!(seal_chunk(&k, 0, b"igual"), seal_chunk(&k, 0, b"igual"));
    }

    #[test]
    fn envelope_delivers_the_key_to_the_recipient() {
        let destination = Identity::generate("telemóvel");
        let key = TransferKey::generate();

        let recovered = Envelope::seal(&key, &destination.public()).unwrap().open(&destination).unwrap();

        // The proof is functional: a chunk sealed with the original opens with the
        // recovered key.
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

    /// A low-order key is not sealed to (the secret would be zero, and anyone
    /// could open it); a low-order ephemeral key is not opened (CORE-7).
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

    /// The transfer key is wiped on drop and not copied (CORE-10).
    #[test]
    fn the_transfer_key_is_wiped_on_drop() {
        fn wipes<T: ZeroizeOnDrop>() {}
        wipes::<TransferKey>();
        assert!(std::mem::needs_drop::<TransferKey>());
    }

    /// A sealed manifest does not open as a list, nor the other way round.
    #[test]
    fn the_list_and_the_manifest_have_separate_domains() {
        let k = TransferKey::generate();
        assert_eq!(open_list(&k, &seal_list(&k, b"l")).unwrap(), b"l");
        assert!(open_list(&k, &seal_manifest(&k, b"m")).is_err());
        assert!(open_manifest(&k, &seal_list(&k, b"l")).is_err());
    }

    #[test]
    fn each_envelope_uses_a_new_ephemeral_key() {
        // A repeated ephemeral key would link the envelopes to one another.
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
        // Separate domains: neither can be accepted in place of the other.
        let k = TransferKey::generate();
        assert!(open_chunk(&k, 0, &seal_manifest(&k, b"x")).is_err());
        assert!(open_manifest(&k, &seal_chunk(&k, 0, b"x")).is_err());
    }

    #[test]
    fn announced_overhead_matches_the_real_one() {
        let k = TransferKey::generate();
        let data_dir = vec![0u8; 1000];
        assert_eq!(seal_chunk(&k, 0, &data_dir).len(), data_dir.len() + SEAL_OVERHEAD);
    }
}
