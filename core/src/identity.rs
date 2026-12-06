//! Device identity.
//!
//! Each device holds two key pairs:
//!
//! - **Ed25519** to *sign*: proof of who sent what.
//! - **X25519** to *encrypt*: the envelope of transfer keys.
//!
//! They are separate on purpose: using the same key for signing and key
//! agreement is possible but fragile, and the Ed25519→X25519 conversion opens
//! an unnecessary flank when generating two pairs costs microseconds.
//!
//! The public fingerprint is shown to the user in numeric groups, Signal
//! style, not in hexadecimal: the goal is that two relatives can compare it
//! out loud over the phone.

use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use serde::{Deserialize, Serialize};
use x25519_dalek::{PublicKey as XPublicKey, StaticSecret};
use zeroize::Zeroizing;

use crate::{Error, Result};

/// The start of the identity file in the format with a checksum (see
/// plan/sprints/s07/core-fixes.md). Without it, it is the old
/// format.
const MAGIC: &[u8; 8] = b"POMBO-ID";
const FILE_VERSION: u8 = 3;
/// Magic, version, the two keys.
const HEADER: usize = MAGIC.len() + 1 + 64;
const CHECKSUM: usize = 32;

/// The checksum that catches a damaged file (not an attacker: they would
/// recompute it).
/// Version 2 (until S7b) had a Portuguese context; it still reads, and is
/// saved again as 3.
fn checksum(version: u8, bytes: &[u8]) -> [u8; CHECKSUM] {
    let mut h = blake3::Hasher::new_derive_key(if version == 2 { "pombo-identidade-v2" } else { "pombo-identity-v3" });
    h.update(bytes);
    *h.finalize().as_bytes()
}

fn broken(why: &str) -> Error {
    Error::InvalidKey(format!("identidade estragada ({why}); não se substitui por outra"))
}

/// The public part of an identity: what is exchanged when pairing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PublicIdentity {
    /// Ed25519 verifying key.
    pub verifying: [u8; 32],
    /// X25519 public key.
    pub encrypting: [u8; 32],
    /// Readable name chosen by the user ("Blue phone").
    pub label: String,
}

impl PublicIdentity {
    /// Stable fingerprint, derived from **both** keys.
    ///
    /// Including both is deliberate: if it only covered the signing key, an
    /// attacker could swap the encryption key while keeping the fingerprint
    /// intact.
    pub fn fingerprint(&self) -> [u8; 32] {
        let mut h = blake3::Hasher::new();
        h.update(b"pombo-id-v1");
        h.update(&self.verifying);
        h.update(&self.encrypting);
        *h.finalize().as_bytes()
    }

    /// Fingerprint in six groups of five digits, to read out loud.
    pub fn safety_number(&self) -> String {
        let fp = self.fingerprint();
        fp.chunks(4)
            .take(6)
            .map(|w| {
                let n = u32::from_be_bytes([w[0], w[1], w[2], w[3]]);
                format!("{:05}", n % 100_000)
            })
            .collect::<Vec<_>>()
            .join(" ")
    }

    pub fn verifying_key(&self) -> Result<VerifyingKey> {
        VerifyingKey::from_bytes(&self.verifying)
            .map_err(|e| Error::InvalidKey(format!("Ed25519: {e}")))
    }

    pub fn encrypting_key(&self) -> XPublicKey {
        XPublicKey::from(self.encrypting)
    }

    /// Verifies a signature produced by this device. Strict, like the family
    /// list's: the lenient check accepts, from a low-order key, signatures that
    /// "verify" against any message.
    pub fn verify(&self, msg: &[u8], sig: &[u8; 64]) -> Result<()> {
        let vk = self.verifying_key()?;
        vk.verify_strict(msg, &Signature::from_bytes(sig))
            .map_err(|_| Error::BadSignature)
    }
}

fn beside(path: &std::path::Path, suffix: &str) -> std::path::PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    name.into()
}

/// A symbolic link in place of the identity would take the secret somewhere
/// else, or bring back another identity from there.
fn reject_link(path: &std::path::Path) -> Result<()> {
    if std::fs::symlink_metadata(path).is_ok_and(|m| m.is_symlink()) {
        return Err(Error::Io(std::io::Error::other(
            "o ficheiro de identidade é uma ligação simbólica",
        )));
    }
    Ok(())
}

/// Locks until the returned file is dropped. Where the system cannot lock,
/// it carries on without a latch.
fn lock_file(path: &std::path::Path) -> Result<std::fs::File> {
    let file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)?;
    match file.lock() {
        Err(e) if e.kind() != std::io::ErrorKind::Unsupported => Err(e.into()),
        _ => Ok(file),
    }
}

/// Full identity, with the secret parts. Never leaves the device. Copying it
/// does not scatter loose secrets: each key is wiped on drop.
#[derive(Clone)]
pub struct Identity {
    signing: SigningKey,
    secret: StaticSecret,
    pub label: String,
}

impl Identity {
    /// Generates a new identity from the system CSPRNG.
    pub fn generate(label: impl Into<String>) -> Self {
        let mut rng = rand::rng();
        Self {
            signing: SigningKey::generate(&mut rng),
            secret: StaticSecret::random_from_rng(&mut rng),
            label: label.into(),
        }
    }

    /// Rebuilds from the material stored on disk.
    pub fn from_secret_bytes(signing: [u8; 32], secret: [u8; 32], label: impl Into<String>) -> Self {
        Self {
            signing: SigningKey::from_bytes(&signing),
            secret: StaticSecret::from(secret),
            label: label.into(),
        }
    }

    /// Secret material, only for saving: wiped on drop. For another copy of the
    /// identity, `clone`.
    fn secret_bytes(&self) -> (Zeroizing<[u8; 32]>, Zeroizing<[u8; 32]>) {
        (Zeroizing::new(self.signing.to_bytes()), Zeroizing::new(self.secret.to_bytes()))
    }

    pub fn public(&self) -> PublicIdentity {
        PublicIdentity {
            verifying: self.signing.verifying_key().to_bytes(),
            encrypting: XPublicKey::from(&self.secret).to_bytes(),
            label: self.label.clone(),
        }
    }

    pub fn sign(&self, msg: &[u8]) -> [u8; 64] {
        self.signing.sign(msg).to_bytes()
    }

    /// Saves the identity to disk.
    ///
    /// Format: `"POMBO-ID"`, the version (`2`), 32 bytes of signing key, 32 of
    /// encryption key, the name, and a 32-byte checksum of everything before it.
    /// No serializer: they are fixed-size fields and a remainder.
    ///
    /// It is written alongside and swapped in at the end: a write that fails
    /// midway leaves the old identity intact. On Unix the file is born `0600`,
    /// before it holds the secret.
    pub fn save(&self, path: &std::path::Path) -> Result<()> {
        reject_link(path)?;
        let (s, e) = self.secret_bytes();
        let mut bytes = Zeroizing::new(Vec::with_capacity(HEADER + self.label.len() + CHECKSUM));
        bytes.extend_from_slice(MAGIC);
        bytes.push(FILE_VERSION);
        bytes.extend_from_slice(&*s);
        bytes.extend_from_slice(&*e);
        bytes.extend_from_slice(self.label.as_bytes());
        let check = checksum(FILE_VERSION, &bytes);
        bytes.extend_from_slice(&check);

        let new = beside(path, ".new");
        // Leftover from an interrupted save.
        match std::fs::remove_file(&new) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
            _ => {}
        }
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }

        use std::io::Write;
        let written = opts.open(&new).and_then(|mut f| {
            f.write_all(&bytes)?;
            f.sync_all()
        });
        if let Err(e) = written.and_then(|()| std::fs::rename(&new, path)) {
            let _ = std::fs::remove_file(&new);
            return Err(e.into());
        }
        Ok(())
    }

    /// Reads the identity saved by [`Identity::save`] (or in the old format,
    /// without magic or checksum).
    pub fn load(path: &std::path::Path) -> Result<Self> {
        Ok(Self::read(path)?.0)
    }

    /// The identity, and whether it came in the old format (to save it again).
    fn read(path: &std::path::Path) -> Result<(Self, bool)> {
        // Only a regular file: a link would let a move read the keys through
        // it and delete the original, and reading a FIFO hangs the start.
        let meta = std::fs::symlink_metadata(path)?;
        if !meta.is_file() {
            return Err(Error::Io(std::io::Error::other(
                "o ficheiro de identidade não é um ficheiro normal (ligação, pasta ou FIFO)",
            )));
        }
        let bytes = Zeroizing::new(std::fs::read(path)?);
        let (keys, name, old) = if let Some(rest) = bytes.strip_prefix(MAGIC.as_slice()) {
            if bytes.len() < HEADER + CHECKSUM {
                return Err(broken("curta demais"));
            }
            let version = rest[0];
            if version != FILE_VERSION && version != 2 {
                return Err(Error::InvalidKey(format!("ficheiro de identidade da versão {version}, que esta não lê")));
            }
            let (body, check) = bytes.split_at(bytes.len() - CHECKSUM);
            if checksum(version, body) != check {
                return Err(broken("a soma não bate"));
            }
            (&body[MAGIC.len() + 1..HEADER], &body[HEADER..], version != FILE_VERSION)
        } else {
            if bytes.len() < 64 {
                return Err(Error::InvalidKey(format!(
                    "ficheiro de identidade tem {} bytes, precisa de pelo menos 64",
                    bytes.len()
                )));
            }
            (&bytes[..64], &bytes[64..], true)
        };

        let signing: [u8; 32] = keys[..32].try_into().expect("32-byte slice");
        let secret: [u8; 32] = keys[32..].try_into().expect("32-byte slice");
        let label = String::from_utf8(name.to_vec())
            .map_err(|_| Error::InvalidKey("o nome não é UTF-8 válido".into()))?;

        Ok((Self::from_secret_bytes(signing, secret, label), old))
    }

    /// Reads the identity if it exists; generates and saves it if it does not.
    ///
    /// If it exists but the name changed (for instance, the user renamed the
    /// device in the settings), it updates it and saves again. The keys do not
    /// change, so the fingerprint stays and the device remains known to the
    /// others; it just shows the new name.
    pub fn load_or_create(path: &std::path::Path, label: impl Into<String>) -> Result<Self> {
        let label = label.into();
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        // One at a time: two starts at once would generate two identities, and the
        // second would erase the first.
        let _latch = lock_file(&beside(path, ".lock"))?;
        reject_link(path)?;
        match Self::read(path) {
            Err(Error::Io(e)) if e.kind() == std::io::ErrorKind::NotFound => {
                let id = Self::generate(label);
                id.save(path)?;
                Ok(id)
            }
            Ok((mut id, old)) => {
                // A copy or an old version may have left it readable.
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
                }
                // The old format moves to the current one (with a checksum). If
                // saving fails (a full disk, a read-only folder), the identity
                // read is valid all the same: it is used, and the next start
                // tries again (review P11). The atomic save leaves the old file
                // whole.
                if id.label != label || old {
                    id.label = label;
                    let _ = id.save(path);
                }
                Ok(id)
            }
            Err(e) => Err(e),
        }
    }

    /// Diffie-Hellman shared secret with another device.
    ///
    /// The raw result must never be used as a key: it always goes through
    /// [`Identity::shared_key`], which applies derivation.
    ///
    /// Rejects a low-order key: the secret would be public (zero), and whoever
    /// saw the exchange would derive the key.
    fn dh(&self, peer: &XPublicKey) -> Result<Zeroizing<[u8; 32]>> {
        let shared_item = self.secret.diffie_hellman(peer);
        if !shared_item.was_contributory() {
            return Err(Error::InvalidKey("chave X25519 de ordem baixa".into()));
        }
        Ok(Zeroizing::new(shared_item.to_bytes()))
    }

    /// Diffie-Hellman with a standalone public key.
    ///
    /// Used by the envelope, where the other side is an ephemeral key that
    /// belongs to no known identity.
    pub(crate) fn dh_with(&self, peer: &XPublicKey) -> Result<Zeroizing<[u8; 32]>> {
        self.dh(peer)
    }

    /// Derived symmetric key, bound to a specific context.
    ///
    /// The `context` separates domains: the key that wraps a transfer must not
    /// be reusable elsewhere in the protocol.
    pub fn shared_key(&self, peer: &PublicIdentity, context: &str) -> Result<[u8; 32]> {
        let shared = self.dh(&peer.encrypting_key())?;

        // Sorting the two public keys makes the derivation symmetric: both sides
        // reach the same value without negotiating who is "first".
        let (mine, theirs) = (self.public().encrypting, peer.encrypting);
        let (a, b) = if mine <= theirs { (mine, theirs) } else { (theirs, mine) };

        let mut h = blake3::Hasher::new_derive_key("pombo-dh-v1");
        h.update(&*shared);
        h.update(context.as_bytes());
        h.update(&a);
        h.update(&b);
        Ok(*h.finalize().as_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signature_verifies_and_detects_tampering() {
        let id = Identity::generate("portátil");
        let pubk = id.public();
        let sig = id.sign("olá".as_bytes());

        assert!(pubk.verify("olá".as_bytes(), &sig).is_ok());
        assert!(
            pubk.verify("ola".as_bytes(), &sig).is_err(),
            "accepted an altered message"
        );
    }

    /// The identity point as key, identity R and s = 0: the lenient check
    /// accepts this for any message.
    #[test]
    fn only_strict_verification_counts() {
        let mut neutral = [0u8; 32];
        neutral[0] = 1;
        let fake = PublicIdentity { verifying: neutral, encrypting: [0; 32], label: "neutro".into() };
        let mut signature = [0u8; 64];
        signature[0] = 1;
        assert!(fake.verify(b"anything", &signature).is_err());
    }

    #[test]
    fn another_identity_does_not_verify_the_signature() {
        let a = Identity::generate("a");
        let b = Identity::generate("b");
        assert!(b.public().verify(b"x", &a.sign(b"x")).is_err());
    }

    #[test]
    fn dh_converges_on_both_sides() {
        let a = Identity::generate("a");
        let b = Identity::generate("b");

        assert_eq!(
            a.shared_key(&b.public(), "transfer").unwrap(),
            b.shared_key(&a.public(), "transfer").unwrap(),
            "both sides must derive the same key"
        );
    }

    #[test]
    fn broken_identity_is_not_replaced_by_another() {
        // Creating a new one on top would erase the keys: the device would become
        // another one, with nobody understanding why.
        let dir = std::env::temp_dir().join(format!("pombo-estragada-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("identity");
        std::fs::write(&file, b"too short").unwrap();
        assert!(Identity::load_or_create(&file, "x").is_err());
        assert_eq!(std::fs::read(&file).unwrap(), b"too short");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_shared_key_does_not_change_between_versions() {
        let a = Identity::from_secret_bytes([1; 32], [2; 32], "a");
        let b = Identity::from_secret_bytes([3; 32], [4; 32], "b");
        assert_eq!(hex::encode(a.shared_key(&b.public(), "teste").unwrap()), "bc0817c399e02126fb484b9689e5eb5097507a6ffd68d29f67a94d09aa50b304");
    }

    #[test]
    fn different_contexts_give_different_keys() {
        let a = Identity::generate("a");
        let b = Identity::generate("b");
        assert_ne!(
            a.shared_key(&b.public(), "transfer").unwrap(),
            a.shared_key(&b.public(), "pairing").unwrap(),
        );
    }

    #[test]
    fn persistence_keeps_the_identity() {
        let id = Identity::generate("pi");
        let (s, e) = id.secret_bytes();
        let restored = Identity::from_secret_bytes(*s, *e, "pi");
        assert_eq!(id.public(), restored.public());
    }

    #[test]
    fn safety_number_has_a_readable_form() {
        let n = Identity::generate("x").public().safety_number();
        let groups: Vec<_> = n.split(' ').collect();
        assert_eq!(groups.len(), 6);
        assert!(groups.iter().all(|g| g.len() == 5 && g.chars().all(|c| c.is_ascii_digit())));
    }

    /// Temporary directory that deletes itself at the end of the test.
    struct Temp(std::path::PathBuf);

    impl Temp {
        fn new(name: &str) -> Self {
            let d = std::env::temp_dir().join(format!("pombo-teste-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&d);
            std::fs::create_dir_all(&d).unwrap();
            Self(d)
        }
        fn join(&self, n: &str) -> std::path::PathBuf {
            self.0.join(n)
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn identity_survives_the_round_trip_to_disk() {
        let dir = Temp::new("disco");
        let path = dir.join("id");

        let original = Identity::generate("PC da sala");
        original.save(&path).unwrap();

        let read_back = Identity::load(&path).unwrap();
        assert_eq!(original.public(), read_back.public());
        assert_eq!(read_back.label, "PC da sala");
    }

    #[test]
    fn name_with_accents_survives() {
        // The name goes raw at the end of the file; if the cut were by miscounted
        // bytes, an accent would break the read.
        let dir = Temp::new("acentos");
        let path = dir.join("id");

        Identity::generate("Blue phone").save(&path).unwrap();
        assert_eq!(Identity::load(&path).unwrap().label, "Blue phone");
    }

    #[cfg(unix)]
    #[test]
    fn identity_file_is_0600() {
        use std::os::unix::fs::PermissionsExt;

        let dir = Temp::new("perms");
        let path = dir.join("id");
        Identity::generate("x").save(&path).unwrap();

        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "secret material readable by others");
    }

    /// Only a regular file is read: through a link a move would read the keys
    /// and delete the original; a FIFO would hang the start.
    #[cfg(unix)]
    #[test]
    fn a_link_or_a_fifo_is_not_read() {
        let dir = std::env::temp_dir().join(format!("pombo-id-kind-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let real = dir.join("real");
        Identity::generate("A").save(&real).unwrap();
        std::os::unix::fs::symlink(&real, dir.join("link")).unwrap();
        assert!(Identity::load(&dir.join("link")).is_err(), "read through a link");
        let fifo = dir.join("fifo");
        assert!(std::process::Command::new("mkfifo").arg(&fifo).status().unwrap().success());
        assert!(Identity::load(&fifo).is_err(), "tried to read a FIFO");
        assert!(Identity::load(&real).is_ok());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn load_or_create_reuses_keys_and_updates_the_name() {
        let dir = Temp::new("criar");
        let path = dir.join("sub/dir/id");

        let first = Identity::load_or_create(&path, "antigo").unwrap();
        // Second call with a different name, as if the device had been renamed.
        let second = Identity::load_or_create(&path, "new name").unwrap();

        // The keys do not change: the device stays the same for the others.
        assert_eq!(first.public().fingerprint(), second.public().fingerprint());
        // But the name updates, and is saved.
        assert_eq!(second.label, "new name");
        assert_eq!(Identity::load(&path).unwrap().label, "new name");
    }

    #[test]
    fn truncated_file_is_rejected() {
        let dir = Temp::new("truncado");
        let path = dir.join("id");
        std::fs::write(&path, b"far too short").unwrap();

        assert!(matches!(Identity::load(&path), Err(Error::InvalidKey(_))));
    }

    #[test]
    fn missing_file_gives_io_error() {
        // load_or_create depends on telling this case apart from other errors.
        let dir = Temp::new("ausente");
        assert!(matches!(
            Identity::load(&dir.join("nao-existe")),
            Err(Error::Io(_))
        ));
    }

    /// A flipped bit in the keys, or any 64 bytes, no longer read as another
    /// identity; and the reader does not save another on top (CORE-5).
    #[test]
    fn a_broken_identity_does_not_read_as_another() {
        let dir = Temp::new("soma");
        let path = dir.join("id");
        Identity::generate("x").save(&path).unwrap();
        let good = std::fs::read(&path).unwrap();
        assert!(good.starts_with(MAGIC));
        for position in [HEADER - 64, HEADER - 33, HEADER - 1, good.len() - 1] {
            let mut bad = good.clone();
            bad[position] ^= 0x40;
            std::fs::write(&path, &bad).unwrap();
            assert!(Identity::load(&path).is_err(), "byte {position} flipped still read");
            assert!(Identity::load_or_create(&path, "x").is_err());
            assert_eq!(std::fs::read(&path).unwrap(), bad, "saved over it");
        }
        // The magic followed by garbage, or an unknown version.
        let mut garbage = MAGIC.to_vec();
        garbage.extend_from_slice(&[0xAA; 100]);
        std::fs::write(&path, &garbage).unwrap();
        assert!(Identity::load(&path).is_err());
    }

    /// The old format (64 bytes and the name) is read, and `load_or_create`
    /// moves it to the current one without changing the identity.
    #[test]
    fn the_old_format_is_read_and_moves_to_the_new_one() {
        let dir = Temp::new("antigo");
        let path = dir.join("id");
        let id = Identity::generate("Telemóvel");
        let (s, e) = id.secret_bytes();
        let mut old = s.to_vec();
        old.extend_from_slice(&*e);
        old.extend_from_slice("Telemóvel".as_bytes());
        std::fs::write(&path, &old).unwrap();
        assert_eq!(Identity::load(&path).unwrap().public(), id.public());
        let opened = Identity::load_or_create(&path, "Telemóvel").unwrap();
        assert_eq!(opened.public(), id.public());
        assert!(std::fs::read(&path).unwrap().starts_with(MAGIC), "did not move to the new format");
        assert_eq!(Identity::load(&path).unwrap().public(), id.public());
    }

    /// An old-format identity in a folder that cannot be written is used as
    /// it is, and left whole: the app still starts (review P11).
    #[cfg(unix)]
    #[test]
    fn an_old_identity_that_cannot_be_saved_again_is_still_used() {
        use std::os::unix::fs::PermissionsExt;
        let dir = Temp::new("antigo-ro");
        let path = dir.join("id");
        let id = Identity::generate("Telemóvel");
        let (s, e) = id.secret_bytes();
        let mut old = s.to_vec();
        old.extend_from_slice(&*e);
        old.extend_from_slice("Telemóvel".as_bytes());
        std::fs::write(&path, &old).unwrap();
        drop(lock_file(&beside(&path, ".lock")).unwrap()); // an installation already has it
        std::fs::set_permissions(&dir.0, std::fs::Permissions::from_mode(0o500)).unwrap();
        let writable = std::fs::write(dir.join("probe"), b"").is_ok(); // root ignores permissions
        let opened = Identity::load_or_create(&path, "Telemóvel");
        std::fs::set_permissions(&dir.0, std::fs::Permissions::from_mode(0o700)).unwrap();
        if !writable {
            assert_eq!(opened.unwrap().public(), id.public());
            assert_eq!(std::fs::read(&path).unwrap(), old, "the old file was touched");
        }
    }

    /// Version 2 (until S7b, with the Portuguese checksum context) is read
    /// and `load_or_create` saves it again as 3; a 2 with the context of 3
    /// is a damaged file.
    #[test]
    fn version_2_is_read_and_moves_to_3() {
        let dir = Temp::new("v2");
        let path = dir.join("id");
        let id = Identity::generate("Portátil");
        let (s, e) = id.secret_bytes();
        let mut body = MAGIC.to_vec();
        body.push(2);
        body.extend_from_slice(&*s);
        body.extend_from_slice(&*e);
        body.extend_from_slice("Portátil".as_bytes());
        let mut v2 = body.clone();
        v2.extend_from_slice(&checksum(2, &body));
        std::fs::write(&path, &v2).unwrap();
        assert_eq!(Identity::load(&path).unwrap().public(), id.public());
        Identity::load_or_create(&path, "Portátil").unwrap();
        assert_eq!(std::fs::read(&path).unwrap()[MAGIC.len()], FILE_VERSION, "did not move to version 3");
        assert_eq!(Identity::load(&path).unwrap().public(), id.public());

        let mut wrong = body.clone();
        wrong.extend_from_slice(&checksum(FILE_VERSION, &body));
        std::fs::write(&path, &wrong).unwrap();
        assert!(Identity::load(&path).is_err(), "a 2 with the context of 3 was accepted");

        // The contexts are forever: stated here apart from `checksum`.
        assert_eq!(checksum(2, b"x"), blake3::derive_key("pombo-identidade-v2", b"x"));
        assert_eq!(checksum(3, b"x"), blake3::derive_key("pombo-identity-v3", b"x"));
    }

    /// A low-order X25519 key gives no secret (CORE-7).
    #[test]
    fn a_low_order_key_gives_no_secret() {
        let a = Identity::generate("a");
        let mut fake = Identity::generate("b").public();
        fake.encrypting = [0; 32];
        assert!(a.shared_key(&fake, "x").is_err());
        let mut one = [0u8; 32];
        one[0] = 1;
        fake.encrypting = one;
        assert!(a.shared_key(&fake, "x").is_err());
    }

    #[test]
    fn fingerprint_covers_the_encryption_key() {
        // Swapping only the encryption key must change the fingerprint, or pairing
        // verified out loud does not protect against substitution.
        let mut p = Identity::generate("x").public();
        let before = p.fingerprint();
        p.encrypting = Identity::generate("y").public().encrypting;
        assert_ne!(before, p.fingerprint());
    }
}
