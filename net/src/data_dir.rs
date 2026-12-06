//! The names inside the data folder, in one place, and the move from the
//! names before S7b (see «S7b: o código em inglês» in PLANO). The terminal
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
        if let Some(n) = self.migrate_identity() {
            notices.push(n);
        }
        for (old, new) in [
            ("aceites.json", self.trusted()),
            ("destinos.json", self.destinations()),
            ("recebidos", self.received()),
        ] {
            let old = self.root.join(old);
            if std::fs::symlink_metadata(&old).is_err() {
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
        let mut aside = Vec::new();
        for old in ["familia.json", "familia-raiz", "administracao"] {
            let old = self.root.join(old);
            if std::fs::symlink_metadata(&old).is_ok() {
                let mut to = old.clone().into_os_string();
                to.push(SET_ASIDE);
                match std::fs::rename(&old, &to) {
                    Ok(()) => aside.push(PathBuf::from(to).display().to_string()),
                    Err(e) => notices.push(format!("não consegui pôr de parte {}: {e}", old.display())),
                }
            }
        }
        let _ = std::fs::remove_file(self.root.join("familia.trava"));
        if !aside.is_empty() {
            notices.push(format!(
                "a família de uma versão anterior já não vale nesta e ficou posta de parte ({}); cria-a outra vez",
                aside.join(", ")
            ));
        }
        notices
    }

    /// `identidade` → `identity`: read, saved in full under the new name,
    /// read back and compared; only then is the old one deleted.
    fn migrate_identity(&self) -> Option<String> {
        let old = self.root.join("identidade");
        let new = self.identity();
        if std::fs::symlink_metadata(&old).is_err() {
            return None;
        }
        let old_id = match Identity::load(&old) {
            Ok(id) => id,
            Err(e) => return Some(format!("a identidade antiga ({}) não se lê: {e}; ficou onde estava", old.display())),
        };
        if std::fs::symlink_metadata(&new).is_err()
            && let Err(e) = old_id.save(&new)
        {
            return Some(format!("não consegui gravar {}: {e}; a antiga ficou", new.display()));
        }
        match Identity::load(&new) {
            Ok(id) if id.public() == old_id.public() => {
                let _ = std::fs::remove_file(&old);
                let _ = std::fs::remove_file(self.root.join("identidade.trinco"));
                None
            }
            Ok(_) => Some(format!(
                "há duas identidades diferentes, {} e {}; vale a nova, e a antiga ficou onde estava",
                new.display(),
                old.display()
            )),
            Err(e) => Some(format!("{} não se lê: {e}; a antiga ficou", new.display())),
        }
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

        let data = DataDir::new(&d);
        let notices = data.migrate();
        assert_eq!(Identity::load(&data.identity()).unwrap().public(), me.public());
        assert!(!d.join("identidade").exists());
        assert!(data.trusted().exists() && data.destinations().exists());
        assert_eq!(std::fs::read(data.received().join("foto.jpg")).unwrap(), b"x");
        assert!(d.join("familia.json.pre-s7b").exists() && d.join("administracao.pre-s7b").exists());
        assert!(!data.family().exists());
        assert_eq!(notices.len(), 1, "{notices:?}");
        // A second start finds nothing to do.
        assert!(data.migrate().is_empty());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn two_different_identities_keep_both_and_say_so() {
        let d = dir("two");
        Identity::generate("A").save(&d.join("identidade")).unwrap();
        let new = Identity::generate("B");
        new.save(&d.join("identity")).unwrap();
        let notices = DataDir::new(&d).migrate();
        assert!(d.join("identidade").exists(), "deleted an identity");
        assert_eq!(Identity::load(&d.join("identity")).unwrap().public(), new.public());
        assert_eq!(notices.len(), 1);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_damaged_old_identity_is_left_alone() {
        let d = dir("damaged");
        std::fs::write(d.join("identidade"), b"curta").unwrap();
        let notices = DataDir::new(&d).migrate();
        assert!(d.join("identidade").exists() && !d.join("identity").exists());
        assert_eq!(notices.len(), 1);
        let _ = std::fs::remove_dir_all(&d);
    }
}
