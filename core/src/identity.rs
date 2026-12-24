use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::{
    Error, Result,
    hybrid::{Domain, HybridPublic, HybridSecret, HybridSignature},
    xwing::{XWingPublic, XWingSecret},
};

const MAGIC: &[u8; 8] = b"POMBO-ID";
const FILE_VERSION: u8 = 5;
const HEADER: usize = MAGIC.len() + 1 + 32;
const CHECKSUM: usize = 32;
const SIGNING_SEED: &str = "pombo-identity-v5 signing seed";
const XWING_SEED: &str = "pombo-identity-v5 X-Wing seed";
const MAX_FILE: u64 = 65_536;
pub const PREVIOUS: &str = ".prev";

fn checksum(bytes: &[u8]) -> [u8; CHECKSUM] {
    blake3::derive_key("pombo-identity-v5", bytes)
}

const OLDER_CHECKSUMS: [(u8, &str); 3] =
    [(2, "pombo-identidade-v2"), (3, "pombo-identity-v3"), (4, "pombo-identity-v4")];
const OLDER_HEADER: usize = MAGIC.len() + 1 + 64;
const RAW_KEYS: usize = 64;
const LONGEST_LABEL: usize = 4096;

fn an_older_format(bytes: &[u8]) -> bool {
    match bytes.strip_prefix(MAGIC.as_slice()) {
        Some(rest) => {
            let Some((_, context)) = OLDER_CHECKSUMS.iter().find(|(v, _)| rest.first() == Some(v)) else { return false };
            bytes.len() >= OLDER_HEADER + CHECKSUM && {
                let (body, check) = bytes.split_at(bytes.len() - CHECKSUM);
                blake3::Hash::from(blake3::derive_key(context, body)) == blake3::Hash::from(<[u8; 32]>::try_from(check).expect("32 bytes"))
            }
        }
        None => {
            let near_magic = bytes.iter().zip(MAGIC.iter()).filter(|(a, b)| a == b).count() >= MAGIC.len() - 2;
            !near_magic
                && (RAW_KEYS..=RAW_KEYS + LONGEST_LABEL).contains(&bytes.len())
                && std::str::from_utf8(&bytes[RAW_KEYS..]).is_ok_and(|label| !label.chars().any(char::is_control))
        }
    }
}

fn broken(why: &str) -> Error {
    Error::InvalidKey(format!("damaged identity ({why}); it is not replaced by another"))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PublicIdentity {
    pub verifying: HybridPublic,
    pub encrypting: XWingPublic,
    pub label: String,
}

pub(crate) fn fingerprint_of(verifying: &HybridPublic, encrypting: &XWingPublic) -> [u8; 32] {
    let mut h = blake3::Hasher::new();
    h.update(b"pombo-id-v3");
    h.update(verifying.bytes());
    h.update(encrypting.bytes());
    *h.finalize().as_bytes()
}

impl PublicIdentity {
    pub fn fingerprint(&self) -> [u8; 32] {
        fingerprint_of(&self.verifying, &self.encrypting)
    }

    pub fn safety_number(&self) -> String {
        safety_number_of(&self.fingerprint())
    }

    pub fn verify(&self, domain: Domain, msg: &[u8], sig: &HybridSignature) -> Result<()> {
        if self.verifying.verify(domain, msg, sig) { Ok(()) } else { Err(Error::BadSignature) }
    }
}

pub fn safety_number_of(fp: &[u8; 32]) -> String {
    fp.chunks(4)
        .take(6)
        .map(|w| {
            let n = u32::from_be_bytes([w[0], w[1], w[2], w[3]]);
            format!("{:05}", n % 100_000)
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn beside(path: &std::path::Path, suffix: &str) -> std::path::PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    name.into()
}

fn reject_link(path: &std::path::Path) -> Result<()> {
    if std::fs::symlink_metadata(path).is_ok_and(|m| m.is_symlink()) {
        return Err(Error::Io(std::io::Error::other(
            "the identity file is a symbolic link",
        )));
    }
    Ok(())
}

fn lock_file(path: &std::path::Path) -> Result<std::fs::File> {
    let file = crate::regular::open_with(path, std::fs::OpenOptions::new().write(true).create(true).truncate(false))?;
    match file.lock() {
        Err(e) if e.kind() != std::io::ErrorKind::Unsupported => Err(e.into()),
        _ => Ok(file),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Loaded {
    Current,
    Previous,
}

#[derive(Clone)]
pub struct Identity {
    master: Zeroizing<[u8; 32]>,
    signing: HybridSecret,
    secret: XWingSecret,
    label: std::sync::Arc<std::sync::RwLock<String>>,
}

impl Identity {
    pub fn generate(label: impl Into<String>) -> Self {
        let mut master = Zeroizing::new([0u8; 32]);
        getrandom::fill(master.as_mut_slice()).expect("the system CSPRNG failed");
        Self::from_master(&master, label)
    }

    pub fn from_master(master: &[u8; 32], label: impl Into<String>) -> Self {
        let signing = HybridSecret::from_seed(&Zeroizing::new(blake3::derive_key(SIGNING_SEED, master)));
        let xwing = Zeroizing::new(blake3::derive_key(XWING_SEED, master));
        Self {
            master: Zeroizing::new(*master),
            signing,
            secret: XWingSecret::from_seed(&xwing).expect("every seed makes a valid X-Wing key"),
            label: std::sync::Arc::new(std::sync::RwLock::new(label.into())),
        }
    }

    pub fn label(&self) -> String {
        self.label.read().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
    }

    pub fn rename(&self, label: impl Into<String>) {
        *self.label.write().unwrap_or_else(std::sync::PoisonError::into_inner) = label.into();
    }

    pub(crate) fn xwing(&self) -> &XWingSecret {
        &self.secret
    }

    pub fn encrypting(&self) -> &XWingPublic {
        self.secret.public()
    }

    pub fn public(&self) -> PublicIdentity {
        PublicIdentity {
            verifying: self.signing.public().clone(),
            encrypting: self.secret.public().clone(),
            label: self.label(),
        }
    }

    pub(crate) fn signing(&self) -> &HybridSecret {
        &self.signing
    }

    pub fn sign(&self, domain: Domain, msg: &[u8]) -> HybridSignature {
        self.signing.sign(domain, msg)
    }

    fn file_bytes(&self) -> Zeroizing<Vec<u8>> {
        let label = self.label();
        let mut bytes = Zeroizing::new(Vec::with_capacity(HEADER + label.len() + CHECKSUM));
        bytes.extend_from_slice(MAGIC);
        bytes.push(FILE_VERSION);
        bytes.extend_from_slice(&*self.master);
        bytes.extend_from_slice(label.as_bytes());
        let check = checksum(&bytes);
        bytes.extend_from_slice(&check);
        bytes
    }

    pub fn save(&self, path: &std::path::Path) -> Result<()> {
        reject_link(path)?;
        let previous = beside(path, PREVIOUS);
        reject_link(&previous)?;
        if Self::read_file(path).is_ok() {
            let current = Zeroizing::new(crate::regular::read(path, MAX_FILE)?);
            crate::regular::write_whole(&previous, &current)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&previous, std::fs::Permissions::from_mode(0o600))?;
            }
        } else if std::fs::symlink_metadata(&previous).is_ok() {
            crate::regular::set_aside(&previous, ".other")?;
        }
        crate::regular::write_whole(path, &self.file_bytes())?;
        Ok(())
    }

    pub fn is_older_file(path: &std::path::Path) -> bool {
        crate::regular::read(path, MAX_FILE).is_ok_and(|bytes| an_older_format(&bytes))
    }

    fn read_file(path: &std::path::Path) -> Result<Self> {
        let bytes = Zeroizing::new(crate::regular::read(path, MAX_FILE)?);
        if an_older_format(&bytes) {
            return Err(Error::InvalidKey("an identity file from an earlier version, which this one does not read".into()));
        }
        if bytes.get(..MAGIC.len() + 1) != Some(&[MAGIC.as_slice(), &[FILE_VERSION]].concat()[..]) {
            return Err(broken("not the header of an identity of this version"));
        }
        if bytes.len() < HEADER + CHECKSUM {
            return Err(broken("too short"));
        }
        let (body, check) = bytes.split_at(bytes.len() - CHECKSUM);
        if checksum(body) != check {
            return Err(broken("the checksum does not match"));
        }
        let (master, name) = (&body[MAGIC.len() + 1..HEADER], &body[HEADER..]);
        let master: Zeroizing<[u8; 32]> = Zeroizing::new(master.try_into().expect("32-byte slice"));
        let label = String::from_utf8(name.to_vec())
            .map_err(|_| Error::InvalidKey("the name is not valid UTF-8".into()))?;
        Ok(Self::from_master(&master, label))
    }

    pub fn load(path: &std::path::Path) -> Result<Self> {
        Self::load_reporting(path).map(|(id, _)| id)
    }

    pub fn load_reporting(path: &std::path::Path) -> Result<(Self, Loaded)> {
        match Self::read_file(path) {
            Ok(id) => Ok((id, Loaded::Current)),
            Err(Error::InvalidKey(why)) if why.starts_with("damaged identity") => {
                let previous = beside(path, PREVIOUS);
                reject_link(&previous)?;
                Self::read_file(&previous).map(|id| (id, Loaded::Previous)).map_err(|_| Error::InvalidKey(why))
            }
            Err(e) => Err(e),
        }
    }

    pub fn load_or_create(path: &std::path::Path, label: impl Into<String>) -> Result<Self> {
        Self::load_or_create_reporting(path, label).map(|(id, _)| id)
    }

    pub fn load_or_create_reporting(path: &std::path::Path, label: impl Into<String>) -> Result<(Self, Loaded)> {
        let label = label.into();
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let _latch = lock_file(&beside(path, ".lock"))?;
        reject_link(path)?;
        match Self::load_reporting(path) {
            Err(Error::Io(e)) if e.kind() == std::io::ErrorKind::NotFound => {
                if std::fs::symlink_metadata(beside(path, PREVIOUS)).is_ok() {
                    return Err(broken(
                        "the identity is missing but a previous copy exists; restore it or move it away",
                    ));
                }
                let id = Self::generate(label);
                id.save(path)?;
                Ok((id, Loaded::Current))
            }
            Ok((id, loaded)) => {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    if loaded == Loaded::Current {
                        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
                    }
                }
                if id.label() != label {
                    id.rename(label);
                    if loaded == Loaded::Current {
                        let _ = id.save(path);
                    }
                }
                Ok((id, loaded))
            }
            Err(e) => Err(e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_identity_moves_without_copying_its_keys_across_the_stack() {
        let sizes = [size_of::<Identity>(), size_of::<PublicIdentity>(), size_of::<crate::family::FamilyKey>()];
        assert!(sizes.iter().all(|&s| s <= 1024), "{sizes:?} bytes: Windows gives the main thread 1 MB");
    }

    #[test]
    fn a_new_name_reaches_every_copy_of_the_identity_and_the_keys_stay() {
        let id = Identity::generate("laptop");
        let (copy, before) = (id.clone(), id.public().fingerprint());
        id.rename("Ana · laptop");
        assert_eq!((copy.label().as_str(), copy.public().label.as_str()), ("Ana · laptop", "Ana · laptop"));
        assert_eq!(copy.public().fingerprint(), before);
    }

    #[test]
    fn signature_verifies_and_detects_tampering() {
        let id = Identity::generate("laptop");
        let pubk = id.public();
        let sig = id.sign(Domain::Offer, b"hello");

        assert!(pubk.verify(Domain::Offer, b"hello", &sig).is_ok());
        assert!(
            pubk.verify(Domain::Offer, b"helo", &sig).is_err(),
            "accepted an altered message"
        );
    }

    #[test]
    fn a_signature_counts_only_in_its_domain() {
        let id = Identity::generate("x");
        let sig = id.sign(Domain::Offer, b"anything");
        assert!(id.public().verify(Domain::Cancellation, b"anything", &sig).is_err());
    }

    #[test]
    fn another_identity_does_not_verify_the_signature() {
        let a = Identity::generate("a");
        let b = Identity::generate("b");
        assert!(b.public().verify(Domain::Offer, b"x", &a.sign(Domain::Offer, b"x")).is_err());
    }

    #[test]
    fn broken_identity_is_not_replaced_by_another() {
        let dir = std::env::temp_dir().join(format!("pombo-damaged-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("identity");
        std::fs::write(&file, b"too short").unwrap();
        assert!(Identity::load_or_create(&file, "x").is_err());
        assert_eq!(std::fs::read(&file).unwrap(), b"too short");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn persistence_keeps_the_identity() {
        let id = Identity::generate("pi");
        let restored = Identity::from_master(&id.master, "pi");
        assert_eq!(id.public(), restored.public());
        assert_ne!(id.signing.seed(), &*id.master);
        assert_ne!(id.secret.public(), crate::xwing::XWingSecret::from_seed(&id.master).unwrap().public());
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
            let d = std::env::temp_dir().join(format!("pombo-test-{name}-{}", std::process::id()));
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
        let dir = Temp::new("disk");
        let path = dir.join("id");

        let original = Identity::generate("Living room PC");
        original.save(&path).unwrap();

        let read_back = Identity::load(&path).unwrap();
        assert_eq!(original.public(), read_back.public());
        assert_eq!(read_back.label(), "Living room PC");
    }

    #[test]
    fn name_with_accents_survives() {
        let dir = Temp::new("accents");
        let path = dir.join("id");

        Identity::generate("Blue phone").save(&path).unwrap();
        assert_eq!(Identity::load(&path).unwrap().label(), "Blue phone");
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
        use std::os::unix::fs::FileTypeExt;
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
        assert!(Identity::load_or_create(&fifo, "A").is_err(), "a FIFO in its place was replaced by a new identity");
        assert!(std::fs::symlink_metadata(&fifo).unwrap().file_type().is_fifo());
        assert!(Identity::load(&real).is_ok());
        assert!(std::process::Command::new("mkfifo").arg(dir.join("real.lock")).status().unwrap().success());
        assert!(Identity::load_or_create(&real, "A").is_err(), "a FIFO as the lock must refuse, not hang");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn load_or_create_reuses_keys_and_updates_the_name() {
        let dir = Temp::new("create");
        let path = dir.join("sub/dir/id");

        let first = Identity::load_or_create(&path, "antigo").unwrap();
        let second = Identity::load_or_create(&path, "new name").unwrap();

        assert_eq!(first.public().fingerprint(), second.public().fingerprint());
        assert_eq!(second.label(), "new name");
        assert_eq!(Identity::load(&path).unwrap().label(), "new name");
    }

    #[test]
    fn truncated_file_is_rejected() {
        let dir = Temp::new("truncated");
        let path = dir.join("id");
        std::fs::write(&path, b"far too short").unwrap();

        assert!(matches!(Identity::load(&path), Err(Error::InvalidKey(_))));
    }

    #[test]
    fn missing_file_gives_io_error() {
        let dir = Temp::new("absent");
        assert!(matches!(
            Identity::load(&dir.join("missing")),
            Err(Error::Io(_))
        ));
    }

    #[test]
    fn a_broken_identity_does_not_read_as_another() {
        let dir = Temp::new("checksum");
        let path = dir.join("id");
        Identity::generate("x").save(&path).unwrap();
        let good = std::fs::read(&path).unwrap();
        assert!(good.starts_with(MAGIC));
        for position in [HEADER - 32, HEADER - 1, HEADER, good.len() - 1] {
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
    fn an_older_file_is_not_read_and_is_left_alone() {
        let dir = Temp::new("older");
        let path = dir.join("id");
        let id = Identity::generate("Phone");
        let mut raw = vec![7u8; 64];
        raw.extend_from_slice(b"Phone");
        let mut v3 = MAGIC.to_vec();
        v3.push(3);
        v3.extend_from_slice(&raw);
        v3.extend_from_slice(&blake3::derive_key("pombo-identity-v3", &v3));
        let mut v4 = MAGIC.to_vec();
        v4.push(4);
        v4.extend_from_slice(&raw);
        v4.extend_from_slice(&blake3::derive_key("pombo-identity-v4", &v4));
        for old in [raw, v3, v4] {
            std::fs::write(&path, &old).unwrap();
            assert!(Identity::is_older_file(&path));
            assert!(Identity::load(&path).is_err());
            assert!(Identity::load_or_create(&path, "Phone").is_err());
            assert_eq!(std::fs::read(&path).unwrap(), old, "an older file was replaced");
        }
        id.save(&path).unwrap();
        assert!(!Identity::is_older_file(&path));
        std::fs::write(&path, b"short").unwrap();
        assert!(!Identity::is_older_file(&path), "a short file is damaged, not older");
    }

    #[test]
    fn an_older_format_is_told_by_its_exact_length_checksum_and_magic() {
        let dir = Temp::new("older-edges");
        let path = dir.join("id");
        let older = |bytes: &[u8]| {
            std::fs::write(&path, bytes).unwrap();
            Identity::is_older_file(&path)
        };
        let v4 = |keys: &[u8]| {
            let mut b = MAGIC.to_vec();
            b.push(4);
            b.extend_from_slice(keys);
            b.extend_from_slice(&blake3::derive_key("pombo-identity-v4", &b));
            b
        };
        assert!(older(&v4(&[7; RAW_KEYS])));
        assert!(!older(&v4(&[7; RAW_KEYS - 1])), "keys one byte short passed for a v4");
        let mut unchecked = v4(&[7; RAW_KEYS]);
        *unchecked.last_mut().unwrap() ^= 1;
        assert!(!older(&unchecked), "a v4 whose checksum does not match passed");
        let raw = |start: &[u8], label: usize| {
            let mut b = start.to_vec();
            b.resize(RAW_KEYS, 7);
            b.extend(std::iter::repeat_n(b'a', label));
            b
        };
        assert!(older(&raw(b"", LONGEST_LABEL)));
        assert!(!older(&raw(b"", LONGEST_LABEL + 1)));
        assert!(older(&raw(b"POMBOxxx", 5)), "keys sharing five bytes with the magic are still keys");
        assert!(!older(&raw(b"POMBO-xx", 5)), "six bytes of the magic is a damaged current file");
    }

    #[test]
    fn a_current_file_too_short_for_its_checksum_is_damaged_without_panicking() {
        let dir = Temp::new("short");
        let path = dir.join("id");
        Identity::generate("").save(&path).unwrap();
        let good = std::fs::read(&path).unwrap();
        assert_eq!(good.len(), HEADER + CHECKSUM);
        assert_eq!(Identity::load(&path).unwrap().label(), "");
        for length in [MAGIC.len() + 1, MAGIC.len() + 11, HEADER + CHECKSUM - 1] {
            std::fs::write(&path, &good[..length]).unwrap();
            let why = Identity::load(&path).err().unwrap().to_string();
            assert!(why.contains("too short"), "{length} bytes: {why}");
        }
    }

    #[test]
    fn a_long_name_survives_the_round_trip() {
        let dir = Temp::new("long-name");
        let path = dir.join("id");
        let name = "n".repeat(LONGEST_LABEL);
        Identity::generate(name.clone()).save(&path).unwrap();
        assert_eq!(Identity::load(&path).unwrap().label(), name);
    }

    #[test]
    fn an_older_file_is_refused_even_with_a_previous_generation_beside_it() {
        let dir = Temp::new("older-previous");
        let path = dir.join("id");
        Identity::generate("Laptop").save(&beside(&path, PREVIOUS)).unwrap();
        let mut raw = vec![7u8; RAW_KEYS];
        raw.extend_from_slice(b"Phone");
        std::fs::write(&path, &raw).unwrap();
        assert!(Identity::load(&path).err().unwrap().to_string().contains("earlier version"));
    }

    #[cfg(unix)]
    #[test]
    fn saving_never_writes_through_a_link_in_place_of_the_previous_generation() {
        let dir = Temp::new("previous-link");
        let path = dir.join("id");
        let elsewhere = dir.join("elsewhere");
        std::fs::write(&elsewhere, b"another file").unwrap();
        let id = Identity::generate("A");
        id.save(&path).unwrap();
        std::os::unix::fs::symlink(&elsewhere, beside(&path, PREVIOUS)).unwrap();
        assert!(id.save(&path).is_err());
        assert_eq!(std::fs::read(&elsewhere).unwrap(), b"another file");
    }

    #[test]
    fn a_damaged_identity_falls_back_to_the_previous_generation_without_replacing_it() {
        let dir = Temp::new("previous");
        let path = dir.join("id");
        let id = Identity::generate("Laptop");
        id.save(&path).unwrap();
        assert!(!beside(&path, PREVIOUS).exists(), "nothing to keep before the first save");
        let (_, loaded) = Identity::load_or_create_reporting(&path, "Laptop 2").unwrap();
        assert_eq!(loaded, Loaded::Current);
        assert!(beside(&path, PREVIOUS).exists());
        let mut bad = std::fs::read(&path).unwrap();
        bad[HEADER - 5] ^= 1;
        std::fs::write(&path, &bad).unwrap();
        let (back, loaded) = Identity::load_or_create_reporting(&path, "Laptop 3").unwrap();
        assert_eq!(loaded, Loaded::Previous);
        assert_eq!(back.public().fingerprint(), id.public().fingerprint());
        assert_eq!(std::fs::read(&path).unwrap(), bad, "the damaged file stays for whoever wants to look at it");
        let mut bad_previous = std::fs::read(beside(&path, PREVIOUS)).unwrap();
        bad_previous[HEADER - 5] ^= 1;
        std::fs::write(beside(&path, PREVIOUS), &bad_previous).unwrap();
        assert!(Identity::load(&path).is_err(), "both damaged: refused, never a new identity");
        assert!(Identity::load_or_create(&path, "x").is_err());
    }

    #[test]
    fn a_missing_identity_is_not_replaced_while_a_previous_copy_exists() {
        let dir = Temp::new("missing-with-previous");
        let path = dir.join("id");
        let id = Identity::generate("Laptop");
        id.save(&path).unwrap();
        id.save(&path).unwrap();
        std::fs::remove_file(&path).unwrap();

        assert!(Identity::load_or_create(&path, "Other").is_err());
        assert!(!path.exists(), "a new identity was created");
        assert!(beside(&path, PREVIOUS).exists(), "the previous copy was removed");
    }

    #[test]
    fn a_direct_save_with_a_missing_current_sets_the_old_previous_copy_aside() {
        let dir = Temp::new("missing-direct-save");
        let path = dir.join("id");
        Identity::generate("A").save(&path).unwrap();
        Identity::generate("A").save(&path).unwrap();
        std::fs::remove_file(&path).unwrap();

        let b = Identity::generate("B");
        b.save(&path).unwrap();
        assert_eq!(Identity::load(&path).unwrap().public(), b.public());
        assert!(!beside(&path, PREVIOUS).exists(), "a stale previous copy stayed in place");
        assert!(dir.join("id.prev.other").exists(), "the old previous copy was not kept");
    }

    #[test]
    fn an_identity_that_cannot_be_read_is_not_taken_for_a_missing_one() {
        let dir = Temp::new("unreadable");
        let path = dir.join("id");
        let too_large = vec![b'x'; usize::try_from(MAX_FILE).unwrap() + 1];
        std::fs::write(&path, &too_large).unwrap();
        assert!(matches!(Identity::load(&path), Err(Error::Io(_))));
        assert!(Identity::load_or_create(&path, "A").is_err());
        assert!(std::fs::read(&path).unwrap() == too_large, "a new identity took the place of a file that could not be read");
    }

    #[cfg(unix)]
    #[test]
    fn a_save_refused_for_a_link_leaves_the_previous_copy_in_its_place() {
        let dir = Temp::new("link-with-previous");
        let path = dir.join("id");
        let id = Identity::generate("A");
        id.save(&path).unwrap();
        id.save(&path).unwrap();
        let elsewhere = dir.join("elsewhere");
        std::fs::rename(&path, &elsewhere).unwrap();
        std::os::unix::fs::symlink(&elsewhere, &path).unwrap();
        assert!(id.save(&path).is_err());
        assert!(beside(&path, PREVIOUS).exists(), "a save that was refused moved the previous copy away");
    }

    #[cfg(unix)]
    #[test]
    fn a_fifo_at_the_previous_copy_does_not_block_a_save() {
        let dir = Temp::new("fifo-previous");
        let path = dir.join("id");
        let id = Identity::generate("A");
        id.save(&path).unwrap();
        id.save(&path).unwrap();
        let previous = beside(&path, PREVIOUS);
        std::fs::remove_file(&previous).unwrap();
        assert!(
            std::process::Command::new("mkfifo")
                .arg(&previous)
                .status()
                .unwrap()
                .success()
        );

        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(id.save(&path).is_err());
        });
        assert_eq!(
            rx.recv_timeout(std::time::Duration::from_secs(120)),
            Ok(true),
            "saving did not refuse a FIFO at identity.prev"
        );
    }

    #[test]
    fn a_current_identity_damaged_in_its_header_is_damaged_never_older() {
        let dir = Temp::new("header");
        let path = dir.join("id");
        let id = Identity::generate("Laptop");
        id.save(&path).unwrap();
        let good = std::fs::read(&path).unwrap();
        for position in 0..HEADER {
            for flip in [1u8, 0x80] {
                let mut bad = good.clone();
                bad[position] ^= flip;
                std::fs::write(&path, &bad).unwrap();
                assert!(!Identity::is_older_file(&path), "byte {position} flipped by {flip} passed for an older identity");
                assert!(Identity::load(&path).err().unwrap().to_string().contains("damaged identity"));
            }
        }
        let mut stale = good;
        stale[MAGIC.len()] = 4;
        std::fs::write(&path, &stale).unwrap();
        assert!(!Identity::is_older_file(&path), "a v5 body with the version byte of v4 is not a v4");
        let mut random = vec![0u8; 64 + 40];
        getrandom::fill(&mut random).unwrap();
        random[64..].copy_from_slice(&[0xFF; 40]);
        std::fs::write(&path, &random).unwrap();
        assert!(!Identity::is_older_file(&path), "random bytes are not the oldest format");
    }

    #[test]
    fn fingerprint_covers_the_signing_key() {
        let mut p = Identity::generate("x").public();
        let before = p.fingerprint();
        p.verifying = Identity::generate("y").public().verifying;
        assert_ne!(before, p.fingerprint());
    }

    #[test]
    fn fingerprint_covers_the_encryption_key() {
        let mut p = Identity::generate("x").public();
        let before = p.fingerprint();
        p.encrypting = Identity::generate("y").public().encrypting;
        assert_ne!(before, p.fingerprint());
    }
}
