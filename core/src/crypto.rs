use chacha20poly1305::{
    XChaCha20Poly1305, XNonce,
    aead::{Aead, KeyInit, Payload},
};
use serde::{Deserialize, Serialize};
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

use crate::{
    Error, Result,
    identity::{Identity, PublicIdentity},
    xwing::{KEM_ID, XWingCiphertext, XWingPublic, XWingSecret},
};

pub(crate) fn random_bytes<const N: usize>() -> [u8; N] {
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

    pub(crate) fn from_secret(secret: [u8; 32]) -> Self {
        Self(secret)
    }

    fn cipher(&self) -> XChaCha20Poly1305 {
        XChaCha20Poly1305::new((&self.0).into())
    }
}

pub const ENVELOPE_VERSION: u32 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Context {
    File,
    List,
}

impl Context {
    fn label(self) -> &'static [u8] {
        match self {
            Context::File => b"file",
            Context::List => b"list",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Envelope {
    pub ciphertext: XWingCiphertext,
    #[serde(with = "crate::b64::array")]
    pub nonce: [u8; 24],
    #[serde(with = "crate::b64::vec")]
    pub sealed: Vec<u8>,
}

fn binding(recipient: &XWingPublic, context: Context) -> Vec<u8> {
    let mut b = ENVELOPE_VERSION.to_le_bytes().to_vec();
    b.extend_from_slice(KEM_ID.as_bytes());
    b.extend_from_slice(recipient.hash());
    b.extend_from_slice(context.label());
    b
}

fn wrap_key(shared: &[u8; 32], binding: &[u8]) -> Zeroizing<[u8; 32]> {
    let mut h = blake3::Hasher::new_derive_key("pombo-envelope-v2");
    h.update(shared);
    h.update(binding);
    Zeroizing::new(*h.finalize().as_bytes())
}

impl Envelope {
    pub fn seal(key: &TransferKey, recipient: &PublicIdentity, context: Context) -> Self {
        Self::seal_to(key, &recipient.encrypting, context)
    }

    pub fn seal_to(key: &TransferKey, recipient: &XWingPublic, context: Context) -> Self {
        let (ciphertext, shared) = recipient.encapsulate();
        let binding = binding(recipient, context);
        let wrapping = wrap_key(shared.bytes(), &binding);
        let nonce: [u8; 24] = random_bytes();
        let sealed = XChaCha20Poly1305::new((&*wrapping).into())
            .encrypt(&XNonce::from(nonce), Payload { msg: key.0.as_slice(), aad: &binding })
            .expect("sealing 32 bytes cannot fail");
        Self { ciphertext, nonce, sealed }
    }

    pub fn transcript(&self, recipient: &XWingPublic, context: Context) -> Vec<u8> {
        let mut t = binding(recipient, context);
        t.extend_from_slice(self.ciphertext.bytes());
        t.extend_from_slice(&self.nonce);
        t.extend_from_slice(&(self.sealed.len() as u64).to_le_bytes());
        t.extend_from_slice(&self.sealed);
        t
    }

    pub fn open(&self, me: &Identity, context: Context) -> Result<TransferKey> {
        self.open_with(me.xwing(), context)
    }

    pub(crate) fn open_with(&self, secret: &XWingSecret, context: Context) -> Result<TransferKey> {
        let shared = secret.decapsulate(&self.ciphertext)?;
        let binding = binding(secret.public(), context);
        let wrapping = wrap_key(shared.bytes(), &binding);
        let plain = Zeroizing::new(
            XChaCha20Poly1305::new((&*wrapping).into())
                .decrypt(&XNonce::from(self.nonce), Payload { msg: self.sealed.as_slice(), aad: &binding })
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

const AAD_BEACON: &[u8] = b"pombo-beacon-v1";

pub(crate) fn seal_beacon(key: &TransferKey, plaintext: &[u8]) -> Vec<u8> {
    seal_with(key, AAD_BEACON, plaintext)
}

pub(crate) fn open_beacon(key: &TransferKey, sealed: &[u8]) -> Result<Vec<u8>> {
    open_with(key, AAD_BEACON, sealed)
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
    fn an_empty_chunk_seals_and_reopens() {
        let k = TransferKey::generate();
        assert_eq!(open_chunk(&k, 0, &seal_chunk(&k, 0, b"")).unwrap(), b"");
    }

    #[test]
    fn truncated_sealed_does_not_crash() {
        let k = TransferKey::generate();
        assert!(open_chunk(&k, 0, b"short").is_err());
    }

    #[test]
    fn sealing_twice_gives_different_results() {
        let k = TransferKey::generate();
        assert_ne!(seal_chunk(&k, 0, b"equal"), seal_chunk(&k, 0, b"equal"));
    }

    #[test]
    fn envelope_delivers_the_key_to_the_recipient() {
        let destination = Identity::generate("phone");
        let key = TransferKey::generate();
        let recovered = Envelope::seal(&key, &destination.public(), Context::File).open(&destination, Context::File).unwrap();
        let sealed = seal_chunk(&key, 0, b"prova");
        assert_eq!(open_chunk(&recovered, 0, &sealed).unwrap(), b"prova");
    }

    #[test]
    fn someone_elses_envelope_does_not_open() {
        let destination = Identity::generate("destination");
        let intruder = Identity::generate("intruder");
        let env = Envelope::seal(&TransferKey::generate(), &destination.public(), Context::File);
        assert!(matches!(env.open(&intruder, Context::File), Err(Error::Decrypt)));
    }

    #[test]
    fn an_envelope_opens_only_in_its_own_context() {
        let destination = Identity::generate("destination");
        let env = Envelope::seal(&TransferKey::generate(), &destination.public(), Context::List);
        assert!(env.open(&destination, Context::List).is_ok());
        assert!(matches!(env.open(&destination, Context::File), Err(Error::Decrypt)));
    }

    #[test]
    fn an_envelope_crosses_as_json_and_still_opens() {
        let destination = Identity::generate("destination");
        let envelope = Envelope::seal(&TransferKey::generate(), &destination.public(), Context::File);
        let carried: Envelope = serde_json::from_str(&serde_json::to_string(&envelope).unwrap()).unwrap();
        assert_eq!(carried, envelope);
        assert!(carried.open(&destination, Context::File).is_ok());
    }

    #[test]
    fn a_tampered_envelope_does_not_open() {
        let destination = Identity::generate("destination");
        let good = Envelope::seal(&TransferKey::generate(), &destination.public(), Context::File);
        let mut ct = good.clone();
        ct.ciphertext.bytes_mut()[0] ^= 1;
        let mut low = good.clone();
        low.ciphertext.bytes_mut()[crate::xwing::CIPHERTEXT_LEN - 32..].fill(0);
        let mut nonce = good.clone();
        nonce.nonce[0] ^= 1;
        let mut sealed = good;
        sealed.sealed[0] ^= 1;
        for bad in [ct, low, nonce, sealed] {
            assert!(matches!(bad.open(&destination, Context::File), Err(Error::Decrypt)));
        }
    }

    #[test]
    fn the_key_is_wrapped_for_this_version_kem_recipient_and_context() {
        let d = Identity::generate("d").public();
        let other = Identity::generate("o").public();
        let base = binding(&d.encrypting, Context::File);
        assert!(base.starts_with(&ENVELOPE_VERSION.to_le_bytes()));
        assert!(base.windows(KEM_ID.len()).any(|w| w == KEM_ID.as_bytes()));
        assert_ne!(base, binding(&other.encrypting, Context::File));
        assert_ne!(base, binding(&d.encrypting, Context::List));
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
    fn a_version_1_envelope_does_not_parse() {
        let v1 = format!(r#"{{"ephemeral":{:?},"nonce":{:?},"sealed":[1,2,3]}}"#, [9u8; 32], [0u8; 24]);
        assert!(serde_json::from_str::<Envelope>(&v1).is_err());
    }

    #[test]
    fn the_transcript_changes_with_every_field() {
        let d = Identity::generate("d").public();
        let env = Envelope::seal(&TransferKey::generate(), &d, Context::File);
        let base = env.transcript(&d.encrypting, Context::File);
        let mut ct = env.clone();
        ct.ciphertext.bytes_mut()[7] ^= 1;
        let mut nonce = env.clone();
        nonce.nonce[3] ^= 1;
        let mut sealed = env.clone();
        sealed.sealed.push(0);
        for other in [ct, nonce, sealed] {
            assert_ne!(other.transcript(&d.encrypting, Context::File), base);
        }
        assert_ne!(env.transcript(&Identity::generate("o").public().encrypting, Context::File), base);
        assert_ne!(env.transcript(&d.encrypting, Context::List), base);
    }

    #[test]
    fn each_envelope_encapsulates_anew() {
        let d = Identity::generate("d").public();
        let a = Envelope::seal(&TransferKey::generate(), &d, Context::File);
        let b = Envelope::seal(&TransferKey::generate(), &d, Context::File);
        assert_ne!(a.ciphertext, b.ciphertext);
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
