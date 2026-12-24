use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
};

use anyhow::Result;
use pombo_correio_core::{family::Membership, identity::PublicIdentity};

use crate::{family::Family, settings::SettingsFile};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Admission {
    Acceptance { previous_name: Option<String> },
    NotYetAccepted,
    Revoked,
    Suspended,
    Blocked,
}

pub fn fingerprint(who: &PublicIdentity) -> String {
    hex::encode(who.fingerprint())
}

use crate::digits;

pub struct Trusted {
    path: Option<PathBuf>,
    map: Mutex<crate::disk::Log>,
    numbers: Mutex<Vec<String>>,
    family: Arc<Family>,
    names: (Option<PathBuf>, Mutex<crate::disk::Log>),
    settings: Arc<SettingsFile>,
}

impl Trusted {
    pub fn load(path: PathBuf) -> Self {
        let names = path.with_file_name("names.json");
        let seen = crate::disk::read_record_map(&names);
        Self { path: Some(path), names: (Some(names), Mutex::new(seen)), ..Self::in_memory() }
    }

    pub fn in_memory() -> Self {
        Self {
            path: None,
            map: Default::default(),
            numbers: Default::default(),
            family: Arc::new(Family::none()),
            names: Default::default(),
            settings: Arc::new(SettingsFile::in_memory(Default::default())),
        }
    }

    pub fn with_family(self, family: Arc<Family>) -> Self {
        Self { family, ..self }
    }

    pub fn with_settings(self, settings: Arc<SettingsFile>) -> Self {
        Self { settings, ..self }
    }

    pub fn known(&self) -> std::collections::BTreeMap<String, String> {
        self.map.lock().unwrap().iter().map(|(fingerprint, name)| (fingerprint.clone(), name.clone())).collect()
    }

    fn name_before(&self, who: &PublicIdentity) -> Option<String> {
        let (path, names) = &self.names;
        let (key, mut names) = (fingerprint(who), names.lock().unwrap());
        let before = names.get(&key).filter(|name| **name != who.label).cloned();
        if before.is_some() || !names.contains_key(&key) {
            let _ = crate::disk::append(path.as_deref(), &mut names, key, who.label.clone());
        }
        before
    }

    pub(crate) fn others_called(&self, name: &str, number: &str) -> Vec<String> {
        crate::disk::others_called(self.path.as_deref(), &mut self.map.lock().unwrap(), name, number)
    }

    pub fn forget(&self, number: &str) -> Result<bool> {
        crate::disk::forget(self.path.as_deref(), &mut self.map.lock().unwrap(), number)
    }

    pub fn accept_number(&self, number: &str) {
        self.numbers.lock().unwrap().push(digits(number));
    }

    pub fn item(&self, who: &PublicIdentity) -> Result<Admission> {
        if self.settings.now().blocks(&who.fingerprint()) {
            return Ok(Admission::Blocked);
        }
        let membership = self.family.membership(who)?;
        if membership == Membership::Revoked {
            return Ok(Admission::Revoked);
        }
        if membership == Membership::Suspended {
            return Ok(Admission::Suspended);
        }
        let key = fingerprint(who);
        let mut map = self.map.lock().unwrap();
        if let Some(path) = &self.path {
            crate::disk::refresh(path, &mut map);
        }
        if let Some(name) = map.get(&key) {
            let previous_name = (*name != who.label).then(|| name.clone());
            return Ok(Admission::Acceptance { previous_name });
        }
        drop(map);
        if let Membership::Member { .. } = membership {
            return Ok(Admission::Acceptance { previous_name: self.name_before(who) });
        }
        let number = digits(&who.safety_number());
        if self.numbers.lock().unwrap().contains(&number) {
            self.accept(who)?;
            self.numbers.lock().unwrap().retain(|n| *n != number);
            return Ok(Admission::Acceptance { previous_name: None });
        }
        Ok(Admission::NotYetAccepted)
    }

    pub fn accept(&self, who: &PublicIdentity) -> Result<()> {
        let mut map = self.map.lock().unwrap();
        crate::disk::append(self.path.as_deref(), &mut map, fingerprint(who), who.label.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pombo_correio_core::identity::Identity;

    #[test]
    fn passes_only_after_acceptance_and_the_name_does_not_count() {
        let a = Trusted::in_memory();
        let pc = Identity::generate("PC").public();
        assert_eq!(a.item(&pc).unwrap(), Admission::NotYetAccepted);
        a.accept(&pc).unwrap();
        assert_eq!(a.item(&pc).unwrap(), Admission::Acceptance { previous_name: None });

        let mut renamed = pc;
        renamed.label = "Living room PC".into();
        assert_eq!(a.item(&renamed).unwrap(), Admission::Acceptance { previous_name: Some("PC".into()) });

        assert_eq!(a.item(&Identity::generate("PC").public()).unwrap(), Admission::NotYetAccepted);
    }

    #[test]
    fn two_handles_on_the_same_file_keep_each_others_acceptances() {
        let dir = std::env::temp_dir().join(format!("pombo-trusted-two-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("trusted.json");
        let (app, terminal) = (Trusted::load(path.clone()), Trusted::load(path.clone()));
        let (pc, tablet) = (Identity::generate("PC").public(), Identity::generate("Tablet").public());
        app.accept(&pc).unwrap();
        terminal.accept(&tablet).unwrap();
        assert!(matches!(app.item(&tablet).unwrap(), Admission::Acceptance { .. }), "the app did not see the terminal's");
        let fresh = Trusted::load(path);
        assert!(matches!(fresh.item(&pc).unwrap(), Admission::Acceptance { .. }), "the terminal wrote over the app's");
        assert!(matches!(fresh.item(&tablet).unwrap(), Admission::Acceptance { .. }));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_blocked_device_does_not_pass_even_when_it_was_accepted() {
        let settings = Arc::new(SettingsFile::in_memory(Default::default()));
        let a = Trusted::in_memory().with_settings(settings.clone());
        let pc = Identity::generate("PC").public();
        a.accept(&pc).unwrap();
        assert_eq!(a.known(), [(fingerprint(&pc), "PC".to_string())].into());
        settings.change(|s| drop(s.blocked.insert(fingerprint(&pc), "PC".into()))).unwrap();
        assert_eq!(a.item(&pc).unwrap(), Admission::Blocked);
        settings.change(|s| s.blocked.clear()).unwrap();
        assert!(matches!(a.item(&pc).unwrap(), Admission::Acceptance { .. }));
    }

    #[test]
    fn a_member_that_changed_its_name_is_told_once_with_the_name_it_had() {
        let dir = std::env::temp_dir().join(format!("pombo-names-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let a = Trusted::load(dir.join("trusted.json"));
        let mut ana = Identity::generate("Ana").public();
        assert_eq!(a.name_before(&ana), None);
        ana.label = "Ana M.".into();
        let again = Trusted::load(dir.join("trusted.json"));
        assert_eq!(again.name_before(&ana).as_deref(), Some("Ana"));
        assert_eq!(again.name_before(&ana), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_number_given_in_advance_only_counts_for_that_identity() {
        let a = Trusted::in_memory();
        let tablet = Identity::generate("Tablet").public();
        a.accept_number(&tablet.safety_number().replace(' ', ""));
        assert_eq!(a.item(&Identity::generate("Other").public()).unwrap(), Admission::NotYetAccepted);
        assert!(matches!(a.item(&tablet).unwrap(), Admission::Acceptance { .. }));
    }

    #[test]
    fn with_a_family_list_that_cannot_be_read_nobody_passes_not_even_a_device_accepted_before() {
        use pombo_correio_core::family::{Action, FamilyKey, List};
        let dir = std::env::temp_dir().join(format!("pombo-damaged-family-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (root, admin) = (FamilyKey::generate(), FamilyKey::generate());
        let stolen = Identity::generate("Stolen").public();
        let mut list = List::new(root.public_key());
        list.sign(&root, Action::Appoint { admin: admin.public(), name: "A".into(), device: None }, 1).unwrap();
        list.sign(&admin, Action::Revoke { fingerprint: stolen.fingerprint(), name: "Stolen".into() }, 2).unwrap();
        let path = dir.join("family.json");
        Family::load(path.clone()).follow(list).unwrap();
        let both = || {
            let family = Arc::new(Family::load(path.clone()));
            let trusted = Trusted::load(dir.join("trusted.json")).with_family(family.clone());
            let destinations = crate::destinations::Destinations::load(dir.join("destinations.json")).with_family(family);
            (trusted, destinations)
        };
        let number = stolen.safety_number();
        Trusted::load(dir.join("trusted.json")).accept(&stolen).unwrap();
        crate::destinations::Destinations::load(dir.join("destinations.json")).verify(&stolen, Some(&number)).unwrap();
        assert_eq!(both().0.item(&stolen).unwrap(), Admission::Revoked);

        std::fs::write(&path, b"junk").unwrap();
        let (trusted, destinations) = both();
        assert!(trusted.item(&stolen).unwrap_err().to_string().contains("could not read"));
        assert!(destinations.verify(&stolen, Some(&number)).unwrap_err().to_string().contains("could not read"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn using_one_number_given_in_advance_keeps_the_others() {
        let a = Trusted::in_memory();
        let (tablet, phone) = (Identity::generate("Tablet").public(), Identity::generate("Phone").public());
        a.accept_number(&tablet.safety_number());
        a.accept_number(&phone.safety_number());
        assert!(matches!(a.item(&tablet).unwrap(), Admission::Acceptance { .. }));
        assert_eq!(a.numbers.lock().unwrap().len(), 1, "the number used stayed behind");
        assert!(matches!(a.item(&phone).unwrap(), Admission::Acceptance { .. }), "the other number was lost");
    }

    #[test]
    fn survives_reopening_and_unreadable_asks_again() {
        let dir = std::env::temp_dir().join(format!("pombo-aceites-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("trusted.json");
        let pc = Identity::generate("PC").public();
        Trusted::load(path.clone()).accept(&pc).unwrap();
        assert!(matches!(Trusted::load(path.clone()).item(&pc).unwrap(), Admission::Acceptance { .. }));
        std::fs::write(&path, b"junk").unwrap();
        assert_eq!(Trusted::load(path).item(&pc).unwrap(), Admission::NotYetAccepted);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
