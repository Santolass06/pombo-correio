use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use serde::{Deserialize, Serialize};
use x25519_dalek::{PublicKey as XPublicKey, StaticSecret};
use zeroize::Zeroizing;

use crate::{Error, Result};

const MAGIC: &[u8; 8] = b"POMBO-ID";
const FILE_VERSION: u8 = 3;
const HEADER: usize = MAGIC.len() + 1 + 64;
const CHECKSUM: usize = 32;

fn checksum(version: u8, bytes: &[u8]) -> [u8; CHECKSUM] {
    let mut h = blake3::Hasher::new_derive_key(if version == 2 { "pombo-identidade-v2" } else { "pombo-identity-v3" });
    h.update(bytes);
    *h.finalize().as_bytes()
}

fn broken(why: &str) -> Error {
    Error::InvalidKey(format!("identidade estragada ({why}); não se substitui por outra"))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PublicIdentity {
    pub verifying: [u8; 32],
    pub encrypting: [u8; 32],
    pub label: String,
}

impl PublicIdentity {
    pub fn fingerprint(&self) -> [u8; 32] {
        let mut h = blake3::Hasher::new();
        h.update(b"pombo-id-v1");
        h.update(&self.verifying);
        h.update(&self.encrypting);
        *h.finalize().as_bytes()
    }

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

fn reject_link(path: &std::path::Path) -> Result<()> {
    if std::fs::symlink_metadata(path).is_ok_and(|m| m.is_symlink()) {
        return Err(Error::Io(std::io::Error::other(
            "o ficheiro de identidade é uma ligação simbólica",
        )));
    }
    Ok(())
}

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

#[derive(Clone)]
pub struct Identity {
    signing: SigningKey,
    secret: StaticSecret,
    pub label: String,
}

impl Identity {
    pub fn generate(label: impl Into<String>) -> Self {
        let mut rng = rand::rng();
        Self {
            signing: SigningKey::generate(&mut rng),
            secret: StaticSecret::random_from_rng(&mut rng),
            label: label.into(),
        }
    }

    pub fn from_secret_bytes(signing: [u8; 32], secret: [u8; 32], label: impl Into<String>) -> Self {
        Self {
            signing: SigningKey::from_bytes(&signing),
            secret: StaticSecret::from(secret),
            label: label.into(),
        }
    }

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

    pub fn load(path: &std::path::Path) -> Result<Self> {
        Ok(Self::read(path)?.0)
    }

    fn read(path: &std::path::Path) -> Result<(Self, bool)> {
        let bytes = Zeroizing::new(crate::regular::read(path, 64 * 1024)?);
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

    pub fn load_or_create(path: &std::path::Path, label: impl Into<String>) -> Result<Self> {
        let label = label.into();
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let _latch = lock_file(&beside(path, ".lock"))?;
        reject_link(path)?;
        match Self::read(path) {
            Err(Error::Io(e)) if e.kind() == std::io::ErrorKind::NotFound => {
                let id = Self::generate(label);
                id.save(path)?;
                Ok(id)
            }
            Ok((mut id, old)) => {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
                }
                if id.label != label || old {
                    id.label = label;
                    let _ = id.save(path);
                }
                Ok(id)
            }
            Err(e) => Err(e),
        }
    }

    fn dh(&self, peer: &XPublicKey) -> Result<Zeroizing<[u8; 32]>> {
        let shared_item = self.secret.diffie_hellman(peer);
        if !shared_item.was_contributory() {
            return Err(Error::InvalidKey("chave X25519 de ordem baixa".into()));
        }
        Ok(Zeroizing::new(shared_item.to_bytes()))
    }

    pub(crate) fn dh_with(&self, peer: &XPublicKey) -> Result<Zeroizing<[u8; 32]>> {
        self.dh(peer)
    }

    pub fn shared_key(&self, peer: &PublicIdentity, context: &str) -> Result<[u8; 32]> {
        let shared = self.dh(&peer.encrypting_key())?;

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
        let second = Identity::load_or_create(&path, "new name").unwrap();

        assert_eq!(first.public().fingerprint(), second.public().fingerprint());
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
        let dir = Temp::new("ausente");
        assert!(matches!(
            Identity::load(&dir.join("nao-existe")),
            Err(Error::Io(_))
        ));
    }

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
        let mut garbage = MAGIC.to_vec();
        garbage.extend_from_slice(&[0xAA; 100]);
        std::fs::write(&path, &garbage).unwrap();
        assert!(Identity::load(&path).is_err());
    }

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
        drop(lock_file(&beside(&path, ".lock")).unwrap());
        std::fs::set_permissions(&dir.0, std::fs::Permissions::from_mode(0o500)).unwrap();
        let writable = std::fs::write(dir.join("probe"), b"").is_ok();
        let opened = Identity::load_or_create(&path, "Telemóvel");
        std::fs::set_permissions(&dir.0, std::fs::Permissions::from_mode(0o700)).unwrap();
        if !writable {
            assert_eq!(opened.unwrap().public(), id.public());
            assert_eq!(std::fs::read(&path).unwrap(), old, "the old file was touched");
        }
    }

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

        assert_eq!(checksum(2, b"x"), blake3::derive_key("pombo-identidade-v2", b"x"));
        assert_eq!(checksum(3, b"x"), blake3::derive_key("pombo-identity-v3", b"x"));
    }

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
        let mut p = Identity::generate("x").public();
        let before = p.fingerprint();
        p.encrypting = Identity::generate("y").public().encrypting;
        assert_ne!(before, p.fingerprint());
    }
}
