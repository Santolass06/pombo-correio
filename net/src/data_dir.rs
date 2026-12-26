use std::path::{Path, PathBuf};

use anyhow::Context;
use pombo_correio_core::identity::{Identity, Loaded, PREVIOUS};

#[derive(Debug, Clone)]
pub struct DataDir {
    root: PathBuf,
}

pub const SET_ASIDE: &str = ".pre-s7d";

const BOUND_TO_THE_IDENTITY: [&str; 10] = [
    "identity",
    "trusted",
    "destinations",
    "family",
    "admin-key",
    "identidade",
    "aceites",
    "destinos",
    "familia",
    "administracao",
];
const NAMED_BEFORE_S7B: usize = 5;

impl DataDir {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn identity(&self) -> PathBuf {
        self.root.join("identity")
    }

    pub fn trusted(&self) -> PathBuf {
        self.root.join("trusted.json")
    }

    pub fn destinations(&self) -> PathBuf {
        self.root.join("destinations.json")
    }

    pub fn settings(&self) -> PathBuf {
        self.root.join("settings.json")
    }

    pub fn outbox(&self) -> PathBuf {
        self.root.join("outbox.json")
    }

    pub fn guests(&self) -> PathBuf {
        self.root.join("guests.json")
    }

    pub fn relays(&self) -> PathBuf {
        self.root.join("relays.json")
    }

    pub fn keys(&self) -> PathBuf {
        self.root.join(crate::keys::KEYS_FILE)
    }

    pub fn received(&self) -> PathBuf {
        self.root.join("received")
    }

    pub fn delivered(&self) -> PathBuf {
        self.root.join("delivered.json")
    }

    pub fn family(&self) -> PathBuf {
        self.root.join(crate::family::FAMILY_FILE)
    }

    pub fn admin_key(&self) -> PathBuf {
        self.root.join(crate::family::ADMIN_KEY_FILE)
    }

    pub fn open(&self, label: impl Into<String>) -> anyhow::Result<(Identity, Vec<String>)> {
        let mut notices = self.move_received();
        self.ensure_folders()?;
        notices.extend(self.set_aside_an_older_identity());
        let (identity, loaded) = Identity::load_or_create_reporting(&self.identity(), label)?;
        if loaded == Loaded::Current {
            notices.extend(self.set_aside_a_foreign_previous(&identity));
        }
        if loaded == Loaded::Previous {
            notices.push(format!(
                "{} is damaged: this device is using the copy from the previous save ({}{}), and the damaged file stays where it is",
                self.identity().display(),
                self.identity().display(),
                PREVIOUS
            ));
        }
        Ok((identity, notices))
    }

    fn ensure_folders(&self) -> anyhow::Result<()> {
        for folder in [self.root.clone(), self.received()] {
            if std::fs::metadata(&folder).is_ok_and(|m| m.is_dir()) {
                continue;
            }
            let mut new = std::fs::DirBuilder::new();
            new.recursive(true);
            #[cfg(unix)]
            std::os::unix::fs::DirBuilderExt::mode(&mut new, 0o700);
            new.create(&folder).with_context(|| format!("could not create {}", folder.display()))?;
        }
        Ok(())
    }

    fn set_aside_a_foreign_previous(&self, identity: &Identity) -> Vec<String> {
        let mut name = self.identity().as_os_str().to_owned();
        name.push(PREVIOUS);
        let previous = PathBuf::from(name);
        if std::fs::symlink_metadata(&previous).is_err() {
            return Vec::new();
        }
        match Identity::load(&previous) {
            Ok(old) if old.public().fingerprint() == identity.public().fingerprint() => Vec::new(),
            Ok(_) => self.set_aside_previous(&previous, "it belongs to another identity"),
            Err(_) => self.set_aside_previous(&previous, "it cannot be read"),
        }
    }

    fn set_aside_previous(&self, previous: &Path, why: &str) -> Vec<String> {
        match pombo_correio_core::regular::set_aside(previous, ".other") {
            Ok(to) => vec![format!(
                "{} {why}; it was set aside as {}",
                previous.display(),
                to.display()
            )],
            Err(e) => vec![format!("could not set aside {}: {e}", previous.display())],
        }
    }

    fn move_received(&self) -> Vec<String> {
        let (old, new) = (self.root.join("recebidos"), self.received());
        let Ok(meta) = std::fs::symlink_metadata(&old) else { return Vec::new() };
        if !meta.is_dir() {
            return vec![format!("{} is not a folder and stayed where it was", old.display())];
        }
        if std::fs::symlink_metadata(&new).is_ok() {
            return vec![format!("{} stayed where it was: {} already exists", old.display(), new.display())];
        }
        match std::fs::rename(&old, &new) {
            Ok(()) => {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    if let Err(e) = std::fs::set_permissions(&new, std::fs::Permissions::from_mode(0o700)) {
                        return vec![format!("could not make {} owner-only: {e}", new.display())];
                    }
                }
                Vec::new()
            }
            Err(e) => vec![format!("could not move {} to {}: {e}", old.display(), new.display())],
        }
    }

    fn set_aside_an_older_identity(&self) -> Vec<String> {
        let present = |p: &Path| match std::fs::symlink_metadata(p) {
            Ok(_) => true,
            Err(e) => e.kind() != std::io::ErrorKind::NotFound,
        };
        let (current, pre_s7b_name) = (present(&self.identity()), present(&self.root.join("identidade")));
        if current && !Identity::is_older_file(&self.identity()) {
            return if pre_s7b_name { self.set_aside_names(&BOUND_TO_THE_IDENTITY[NAMED_BEFORE_S7B..], false) } else { Vec::new() };
        }
        if !current && !pre_s7b_name {
            return Vec::new();
        }
        self.set_aside_names(&BOUND_TO_THE_IDENTITY, true)
    }

    fn set_aside_names(&self, names: &[&str], everything: bool) -> Vec<String> {
        let mut olds: Vec<PathBuf> = std::fs::read_dir(&self.root)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                let name = p.file_name().unwrap_or_default().to_string_lossy();
                names.iter().any(|b| name.starts_with(b)) && !name.contains(".pre-s7")
            })
            .collect();
        olds.sort();
        let (mut aside, mut notices) = (Vec::new(), Vec::new());
        for old in olds {
            match pombo_correio_core::regular::set_aside(&old, SET_ASIDE) {
                Ok(to) => aside.push(to.display().to_string()),
                Err(e) => notices.push(format!("could not set aside {}: {e}", old.display())),
            }
        }
        if !everything {
            if !aside.is_empty() {
                notices.push(format!(
                    "files an earlier version left beside the current identity were set aside ({}); this device keeps its identity, family and accepted devices",
                    aside.join(", ")
                ));
            }
            return notices;
        }
        notices.push(format!(
            "the identity from an earlier version is no longer valid in this one and was set aside, with what depended on it ({}); \
             this device now has a new safety number: accept the other devices again and create the family again",
            aside.join(", ")
        ));
        notices
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("pombo-datadir-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn older_identity(path: &Path) {
        let mut raw = vec![7u8; 64];
        raw.extend_from_slice(b"Laptop");
        std::fs::write(path, raw).unwrap();
    }

    #[test]
    fn what_is_on_its_way_is_written_beside_the_identity() {
        assert_eq!(DataDir::new("/data").outbox(), Path::new("/data/outbox.json"));
        assert_eq!(DataDir::new("/data").settings(), Path::new("/data/settings.json"));
        assert_eq!(DataDir::new("/data").relays(), Path::new("/data/relays.json"));
        assert_eq!(DataDir::new("/data").keys(), Path::new("/data").join(crate::keys::KEYS_FILE));
        assert_eq!(DataDir::new("/data").delivered(), Path::new("/data/delivered.json"));
    }

    #[test]
    fn an_older_identity_is_set_aside_with_what_depended_on_it() {
        let d = dir("older");
        older_identity(&d.join("identity"));
        for name in ["identity.lock", "trusted.json", "destinations.json", "family.json", "family.lock", "family-root", "family-seal", "admin-key", "family.json.broken-1"] {
            std::fs::write(d.join(name), b"{}").unwrap();
        }
        std::fs::write(d.join("familia.json.pre-s7b"), b"{}").unwrap();
        std::fs::write(d.join("device-name"), b"Laptop").unwrap();
        std::fs::create_dir(d.join("received")).unwrap();
        std::fs::write(d.join("received/photo.jpg"), b"x").unwrap();

        let data = DataDir::new(&d);
        let (id, notices) = data.open("Laptop").unwrap();
        assert_eq!(notices.len(), 1, "{notices:?}");
        assert!(notices[0].contains("earlier version"));
        assert!(Identity::is_older_file(&d.join("identity.pre-s7d")), "the old identity was not kept");
        for name in ["trusted.json", "destinations.json", "family.json", "family-root", "admin-key", "family.json.broken-1"] {
            assert!(d.join(format!("{name}.pre-s7d")).exists(), "{name} was not set aside");
            assert!(!d.join(name).exists());
        }
        assert!(d.join("familia.json.pre-s7b").exists(), "an earlier set-aside was renamed again");
        assert_eq!(std::fs::read(d.join("device-name")).unwrap(), b"Laptop");
        assert_eq!(std::fs::read(data.received().join("photo.jpg")).unwrap(), b"x");
        assert_eq!(Identity::load(&data.identity()).unwrap().public(), id.public());

        let (again, notices) = data.open("Laptop").unwrap();
        assert!(notices.is_empty(), "{notices:?}");
        assert_eq!(again.public(), id.public());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn each_record_keeps_the_file_name_earlier_installs_wrote() {
        let data = DataDir::new("/data");
        let name = |p: PathBuf| p.strip_prefix("/data").unwrap().to_string_lossy().into_owned();
        assert_eq!(
            [data.identity(), data.trusted(), data.destinations(), data.received(), data.family(), data.admin_key()].map(name),
            ["identity", "trusted.json", "destinations.json", "received", "family.json", "admin-key"]
        );
    }

    #[test]
    fn a_second_set_aside_keeps_the_first_copy() {
        let d = dir("twice");
        older_identity(&d.join("identity"));
        std::fs::write(d.join("family.json"), b"first").unwrap();
        let data = DataDir::new(&d);
        data.open("x").unwrap();
        std::fs::remove_file(d.join("identity")).unwrap();
        older_identity(&d.join("identity"));
        std::fs::write(d.join("family.json"), b"second").unwrap();
        let (_, notices) = data.open("x").unwrap();
        assert!(notices[0].contains("family.json.pre-s7d-1"), "{notices:?}");
        assert_eq!(std::fs::read(d.join("family.json.pre-s7d")).unwrap(), b"first");
        assert_eq!(std::fs::read(d.join("family.json.pre-s7d-1")).unwrap(), b"second");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_pre_s7b_name_is_set_aside_too() {
        let d = dir("identidade");
        older_identity(&d.join("identidade"));
        std::fs::write(d.join("aceites.json"), b"{}").unwrap();
        std::fs::create_dir(d.join("recebidos")).unwrap();
        std::fs::write(d.join("recebidos/photo.jpg"), b"x").unwrap();
        let data = DataDir::new(&d);
        let (_, notices) = data.open("x").unwrap();
        assert_eq!(notices.len(), 1, "{notices:?}");
        assert!(notices[0].contains("new safety number"), "told it keeps an identity it lost: {notices:?}");
        assert!(d.join("identidade.pre-s7d").exists() && d.join("aceites.json.pre-s7d").exists());
        assert_eq!(std::fs::read(data.received().join("photo.jpg")).unwrap(), b"x");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(data.received()).unwrap().permissions().mode() & 0o777, 0o700);
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_current_identity_and_its_data_stay_where_they_are() {
        let d = dir("current");
        let me = Identity::generate("A");
        me.save(&d.join("identity")).unwrap();
        std::fs::write(d.join("trusted.json"), b"{}").unwrap();
        let (id, notices) = DataDir::new(&d).open("A").unwrap();
        assert!(notices.is_empty(), "{notices:?}");
        assert_eq!(id.public(), me.public());
        assert!(d.join("trusted.json").exists());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_damaged_current_identity_stops_the_start_and_is_not_set_aside() {
        let d = dir("damaged");
        let path = d.join("identity");
        Identity::generate("A").save(&path).unwrap();
        let mut bytes = std::fs::read(&path).unwrap();
        let last = bytes.len() - 1;
        bytes[last] ^= 1;
        std::fs::write(&path, &bytes).unwrap();
        assert!(DataDir::new(&d).open("A").is_err());
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
        assert!(!d.join("identity.pre-s7d").exists());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_file_where_received_was_stays_and_is_said() {
        let d = dir("received-file");
        std::fs::write(d.join("recebidos"), b"x").unwrap();
        let data = DataDir::new(&d);
        let notices = data.move_received();
        assert!(!data.received().exists() && d.join("recebidos").is_file());
        assert_eq!(notices.len(), 1, "{notices:?}");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_damaged_identity_opens_from_the_previous_save_and_says_so() {
        let d = dir("previous");
        let data = DataDir::new(&d);
        let (first, _) = data.open("Laptop").unwrap();
        let (_, notices) = data.open("Laptop 2").unwrap();
        assert!(notices.is_empty(), "{notices:?}");
        let mut bad = std::fs::read(data.identity()).unwrap();
        let last = bad.len() - 1;
        bad[last] ^= 1;
        std::fs::write(data.identity(), &bad).unwrap();
        let (back, notices) = data.open("Laptop 3").unwrap();
        assert_eq!(back.public().fingerprint(), first.public().fingerprint());
        assert!(notices.iter().any(|n| n.contains("previous save")), "{notices:?}");
        assert_eq!(std::fs::read(data.identity()).unwrap(), bad);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn an_old_name_left_beside_the_current_identity_never_costs_the_current_one() {
        let d = dir("beside");
        let me = Identity::generate("A");
        me.save(&d.join("identity")).unwrap();
        for (name, bytes) in [("trusted.json", &b"t"[..]), ("destinations.json", b"d"), ("family.json", b"f"), ("admin-key", b"k")] {
            std::fs::write(d.join(name), bytes).unwrap();
        }
        older_identity(&d.join("identidade"));
        std::fs::write(d.join("familia.json"), b"old").unwrap();
        let (id, notices) = DataDir::new(&d).open("A").unwrap();
        assert_eq!(id.public(), me.public(), "the current identity was replaced");
        for name in ["trusted.json", "destinations.json", "family.json", "admin-key"] {
            assert!(d.join(name).exists(), "{name} was set aside");
        }
        assert!(d.join("identidade.pre-s7d").exists() && d.join("familia.json.pre-s7d").exists());
        assert!(!d.join("identity.pre-s7d").exists());
        assert_eq!(notices.len(), 1, "{notices:?}");
        assert!(notices[0].contains("keeps its identity"), "{notices:?}");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_previous_copy_of_another_identity_is_set_aside() {
        let d = dir("foreign-previous");
        let a = Identity::generate("A");
        a.save(&d.join("identity")).unwrap();
        a.save(&d.join("identity")).unwrap();
        let b = Identity::generate("B");
        let b_path = d.join("b");
        b.save(&b_path).unwrap();
        std::fs::remove_file(d.join("identity")).unwrap();
        pombo_correio_core::regular::write_whole(&d.join("identity"), &std::fs::read(&b_path).unwrap()).unwrap();

        let (opened, notices) = DataDir::new(&d).open("B").unwrap();
        assert_eq!(opened.public().fingerprint(), b.public().fingerprint());
        assert!(notices.iter().any(|n| n.contains("another identity")), "{notices:?}");
        assert!(!d.join("identity.prev").exists(), "the foreign previous copy stayed in place");
        assert!(d.join("identity.prev.other").exists(), "the previous copy was not kept");

        let mut bad = std::fs::read(d.join("identity")).unwrap();
        let last = bad.len() - 1;
        bad[last] ^= 1;
        std::fs::write(d.join("identity"), &bad).unwrap();
        assert!(DataDir::new(&d).open("B").is_err(), "the old identity came back");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[cfg(unix)]
    #[test]
    fn the_data_and_received_folders_are_owner_only() {
        use std::os::unix::fs::PermissionsExt;
        let d = dir("owner-only").join("made-here");
        let data = DataDir::new(&d);
        data.open("A").unwrap();
        for path in [d.clone(), data.received()] {
            let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o700, "{} is {mode:o}", path.display());
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_the_person_chose_keeps_its_mode_and_received_may_be_a_link() {
        use std::os::unix::fs::PermissionsExt;
        let (d, other_disk) = (dir("chosen"), dir("chosen-elsewhere"));
        std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::os::unix::fs::symlink(&other_disk, d.join("received")).unwrap();
        DataDir::new(&d).open("A").unwrap();
        assert_eq!(std::fs::metadata(&d).unwrap().permissions().mode() & 0o777, 0o755);
        assert!(std::fs::symlink_metadata(d.join("received")).unwrap().is_symlink());
        for d in [d, other_disk] {
            let _ = std::fs::remove_dir_all(&d);
        }
    }

    #[test]
    fn a_current_identity_with_a_damaged_header_stops_and_nothing_is_set_aside() {
        let d = dir("magic");
        let path = d.join("identity");
        Identity::generate("A").save(&path).unwrap();
        std::fs::write(d.join("trusted.json"), b"t").unwrap();
        let mut bytes = std::fs::read(&path).unwrap();
        bytes[0] ^= 1;
        std::fs::write(&path, &bytes).unwrap();
        assert!(DataDir::new(&d).open("A").is_err());
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
        assert!(d.join("trusted.json").exists() && !d.join("trusted.json.pre-s7d").exists());
        let _ = std::fs::remove_dir_all(&d);
    }
}
