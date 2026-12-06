//! The names inside the data folder, in one place, and the move from the
//! names before S7b (see plan/sprints/s07b-english-code.md). The terminal
//! and the app both go through here.

use std::path::{Path, PathBuf};

use pombo_correio_core::identity::Identity;

/// The data folder of a device.
#[derive(Debug, Clone)]
pub struct DataDir {
    root: PathBuf,
}

/// The suffix the family files from before S7b get when set aside.
pub const SET_ASIDE: &str = ".pre-s7b";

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

    pub fn received(&self) -> PathBuf {
        self.root.join("received")
    }

    pub fn family(&self) -> PathBuf {
        self.root.join(crate::family::FAMILY_FILE)
    }

    pub fn admin_key(&self) -> PathBuf {
        self.root.join(crate::family::ADMIN_KEY_FILE)
    }

    /// Moves what an older version left under the old names. Never deletes an
    /// identity without the new one read back with the same keys. Returns
    /// what a person should know (pt-PT), one sentence each.
    pub fn migrate(&self) -> Vec<String> {
        let mut notices = Vec::new();
        for (old, new) in [
            ("aceites.json", self.trusted()),
            ("destinos.json", self.destinations()),
            ("recebidos", self.received()),
        ] {
            let old = self.root.join(old);
            let Ok(meta) = std::fs::symlink_metadata(&old) else { continue };
            // `received` is where files land: only a real folder moves there.
            if new == self.received() && !meta.is_dir() {
                notices.push(format!("{} não é uma pasta e ficou onde estava", old.display()));
                continue;
            }
            if std::fs::symlink_metadata(&new).is_ok() {
                notices.push(format!("{} ficou onde estava: já existe {}", old.display(), new.display()));
            } else if let Err(e) = std::fs::rename(&old, &new) {
                notices.push(format!("não consegui mudar {} para {}: {e}", old.display(), new.display()));
            }
        }
        // The family entries are signed over the old names: they cannot be
        // moved, only set aside (only the keys' owners could sign again).
        // So are its copies (`.estragado-…`, `.saida-…`, `.novo`): they hold an
        // old family too, which repairs nothing here. The old lock goes with
        // them instead of being deleted, in case an old process still has it.
        let mut aside = Vec::new();
        let mut olds: Vec<PathBuf> = std::fs::read_dir(&self.root)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                let name = p.file_name().unwrap_or_default().to_string_lossy();
                (name.starts_with("familia") || name.starts_with("administracao")) && !name.ends_with(SET_ASIDE)
            })
            .collect();
        olds.sort();
        for old in olds {
            let mut to = old.clone().into_os_string();
            to.push(SET_ASIDE);
            match std::fs::rename(&old, &to) {
                Ok(()) => aside.push(PathBuf::from(to).display().to_string()),
                Err(e) => notices.push(format!("não consegui pôr de parte {}: {e}", old.display())),
            }
        }
        if !aside.is_empty() {
            notices.push(format!(
                "a família de uma versão anterior já não vale nesta e ficou posta de parte ({}); \
                 o código em papel e o ficheiro da raiz dessa família também deixam de servir; cria-a outra vez",
                aside.join(", ")
            ));
        }
        notices
    }

    /// The device's identity, moving `identidade` → `identity` on the way, and
    /// what a person should know about it (pt-PT). Call after [`Self::migrate`].
    ///
    /// Never makes a new identity while an old one is there and cannot be
    /// read: that would change the device's number behind its back, and
    /// everyone who knows it would stop recognizing it. The old one is only
    /// deleted once the new one, a regular file, reads back with the same
    /// keys. If the new one cannot be written (read-only folder, full disk),
    /// the old one is used as it is.
    pub fn open_identity(&self, label: impl Into<String>) -> anyhow::Result<(Identity, Vec<String>)> {
        let label = label.into();
        let old = self.root.join("identidade");
        let new = self.identity();
        if std::fs::symlink_metadata(&old).is_err() {
            return Ok((Identity::load_or_create(&new, label)?, Vec::new()));
        }
        let old_id = match Identity::load(&old) {
            Ok(id) => id,
            Err(e) if std::fs::symlink_metadata(&new).is_ok() => {
                // A new one exists: it is the identity; the old one is only kept.
                let id = Identity::load_or_create(&new, label)?;
                return Ok((id, vec![format!("a identidade antiga ({}) não se lê: {e}; ficou onde estava", old.display())]));
            }
            Err(e) => anyhow::bail!(
                "a identidade deste aparelho ({}) não se lê: {e}. Não crio outra, porque o número de segurança mudaria; repõe-na de uma cópia ou apaga-a para começar de novo",
                old.display()
            ),
        };
        let mut notices = Vec::new();
        if std::fs::symlink_metadata(&new).is_err()
            && let Err(e) = old_id.save(&new)
        {
            let _ = std::fs::remove_file(&new);
            notices.push(format!("não consegui gravar {}: {e}; continuo com a antiga, {}", new.display(), old.display()));
            return Ok((old_id, notices));
        }
        match Identity::load(&new) {
            Ok(id) if id.public() == old_id.public() => {
                let _ = std::fs::remove_file(&old);
                let _ = std::fs::remove_file(self.root.join("identidade.trinco"));
            }
            Ok(_) => notices.push(format!(
                "há duas identidades diferentes, {} e {}; vale a nova, e a antiga ficou onde estava",
                new.display(),
                old.display()
            )),
            Err(e) => anyhow::bail!("{} não se lê: {e}; a antiga, {}, ficou como estava", new.display(), old.display()),
        }
        Ok((Identity::load_or_create(&new, label)?, notices))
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

    #[test]
    fn the_old_names_move_and_the_old_family_is_set_aside() {
        let d = dir("move");
        let me = Identity::generate("Portátil");
        me.save(&d.join("identidade")).unwrap();
        std::fs::write(d.join("aceites.json"), b"{}").unwrap();
        std::fs::write(d.join("destinos.json"), b"{}").unwrap();
        std::fs::create_dir(d.join("recebidos")).unwrap();
        std::fs::write(d.join("recebidos/foto.jpg"), b"x").unwrap();
        std::fs::write(d.join("familia.json"), b"{}").unwrap();
        std::fs::write(d.join("administracao"), b"k").unwrap();
        std::fs::write(d.join("familia.json.estragado-1"), b"{}").unwrap();
        std::fs::write(d.join("familia.trava"), b"").unwrap();

        let data = DataDir::new(&d);
        let notices = data.migrate();
        let (id, more) = data.open_identity("Portátil").unwrap();
        assert_eq!(id.public(), me.public());
        assert!(more.is_empty(), "{more:?}");
        assert_eq!(Identity::load(&data.identity()).unwrap().public(), me.public());
        assert!(!d.join("identidade").exists());
        assert!(data.trusted().exists() && data.destinations().exists());
        assert_eq!(std::fs::read(data.received().join("foto.jpg")).unwrap(), b"x");
        assert!(d.join("familia.json.pre-s7b").exists() && d.join("administracao.pre-s7b").exists());
        assert!(d.join("familia.json.estragado-1.pre-s7b").exists(), "an old copy stayed as it was");
        assert!(d.join("familia.trava.pre-s7b").exists());
        assert!(!data.family().exists());
        assert_eq!(notices.len(), 1, "{notices:?}");
        // A second start finds nothing to do.
        assert!(data.migrate().is_empty());
        assert!(data.open_identity("Portátil").unwrap().1.is_empty());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn two_different_identities_keep_both_and_say_so() {
        let d = dir("two");
        Identity::generate("A").save(&d.join("identidade")).unwrap();
        let new = Identity::generate("B");
        new.save(&d.join("identity")).unwrap();
        let (id, notices) = DataDir::new(&d).open_identity("B").unwrap();
        assert!(d.join("identidade").exists(), "deleted an identity");
        assert_eq!(id.public(), new.public());
        assert_eq!(notices.len(), 1);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// A damaged old identity is an error, never a reason to make a new one:
    /// the device's number would change behind its back.
    #[test]
    fn a_damaged_old_identity_stops_the_start_and_no_new_one_is_made() {
        let d = dir("damaged");
        std::fs::write(d.join("identidade"), b"curta").unwrap();
        assert!(DataDir::new(&d).open_identity("x").is_err());
        assert!(d.join("identidade").exists() && !d.join("identity").exists());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// A link in the new name must not make the move delete the old one.
    #[cfg(unix)]
    #[test]
    fn a_link_in_the_new_name_keeps_the_old_identity() {
        let d = dir("link");
        let me = Identity::generate("A");
        me.save(&d.join("identidade")).unwrap();
        std::os::unix::fs::symlink(d.join("identidade"), d.join("identity")).unwrap();
        assert!(DataDir::new(&d).open_identity("A").is_err());
        assert_eq!(Identity::load(&d.join("identidade")).unwrap().public(), me.public());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// The new one cannot be written: the old one, valid, is used as it is.
    #[cfg(unix)]
    #[test]
    fn a_read_only_folder_starts_with_the_old_identity() {
        use std::os::unix::fs::PermissionsExt;
        let d = dir("readonly");
        let me = Identity::generate("A");
        me.save(&d.join("identidade")).unwrap();
        std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o500)).unwrap();
        let probe = std::fs::write(d.join("probe"), b"").is_ok(); // root ignores permissions
        let got = DataDir::new(&d).open_identity("A");
        std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o700)).unwrap();
        if !probe {
            let (id, notices) = got.unwrap();
            assert_eq!(id.public(), me.public());
            assert_eq!(notices.len(), 1, "{notices:?}");
            assert!(d.join("identidade").exists());
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_file_where_received_was_stays_and_is_said() {
        let d = dir("received-file");
        std::fs::write(d.join("recebidos"), b"x").unwrap();
        let data = DataDir::new(&d);
        let notices = data.migrate();
        assert!(!data.received().exists() && d.join("recebidos").is_file());
        assert_eq!(notices.len(), 1, "{notices:?}");
        let _ = std::fs::remove_dir_all(&d);
    }
}
