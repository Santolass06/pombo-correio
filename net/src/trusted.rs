use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
};

use anyhow::Result;
use pombo_correio_core::{family::Membership, identity::PublicIdentity};

use crate::family::Family;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Admission {
    Acceptance { previous_name: Option<String> },
    NotYetAccepted,
    Revoked,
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
}

impl Trusted {
    pub fn load(path: PathBuf) -> Self {
        Self { path: Some(path), ..Self::in_memory() }
    }

    pub fn in_memory() -> Self {
        Self {
            path: None,
            map: Default::default(),
            numbers: Default::default(),
            family: Arc::new(Family::none()),
        }
    }

    pub fn with_family(self, family: Arc<Family>) -> Self {
        Self { family, ..self }
    }

    pub fn accept_number(&self, number: &str) {
        self.numbers.lock().unwrap().push(digits(number));
    }

    pub fn item(&self, who: &PublicIdentity) -> Result<Admission> {
        let membership = self.family.membership(who);
        if membership == Membership::Revoked {
            return Ok(Admission::Revoked);
        }
        let key = fingerprint(who);
        let mut map = self.map.lock().unwrap();
        if let (false, Some(path)) = (map.contains_key(&key), &self.path) {
            crate::disk::refresh(path, &mut map);
        }
        if let Some(name) = map.get(&key) {
            let previous_name = (*name != who.label).then(|| name.clone());
            return Ok(Admission::Acceptance { previous_name });
        }
        drop(map);
        if let Membership::Member { .. } = membership {
            return Ok(Admission::Acceptance { previous_name: None });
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
    fn a_number_given_in_advance_only_counts_for_that_identity() {
        let a = Trusted::in_memory();
        let tablet = Identity::generate("Tablet").public();
        a.accept_number(&tablet.safety_number().replace(' ', ""));
        assert_eq!(a.item(&Identity::generate("Other").public()).unwrap(), Admission::NotYetAccepted);
        assert!(matches!(a.item(&tablet).unwrap(), Admission::Acceptance { .. }));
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
