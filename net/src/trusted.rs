//! Accepted devices: the ones this device receives from.
//!
//! The first time a device wants to send, the receiver sees its safety number
//! and decides. Offers only get through once it is accepted.
//!
//! The key is the full fingerprint, never the name: the device's owner picks
//! the name; the fingerprint only changes if the device is a different one,
//! which is precisely the case worth catching.

use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
};

use anyhow::Result;
use pombo_correio_core::{family::Membership, identity::PublicIdentity};

use crate::family::Family;

/// What the receiver does with an offer from `who`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Admission {
    /// Passes. `previous_name` if the device changed name since it was accepted.
    Acceptance { previous_name: Option<String> },
    /// Nobody has accepted it yet: rejected, and the person decides.
    NotYetAccepted,
    /// The family revoked it: always rejected, even if accepted by hand.
    Revoked,
}

/// The full fingerprint in hexadecimal: the key of the records, and what
/// identifies a request in the window.
pub fn fingerprint(who: &PublicIdentity) -> String {
    hex::encode(who.fingerprint())
}

use crate::digits;

pub struct Trusted {
    /// `None`: in memory only.
    path: Option<PathBuf>,
    /// Fingerprint in hexadecimal → name it was accepted under.
    map: Mutex<crate::disk::Log>,
    /// Numbers accepted in advance (in the terminal, `--aceitar`), still without
    /// an identity: they count for the first one with that number, and stay there.
    numbers: Mutex<Vec<String>>,
    /// The family list: members get in without a question, revoked devices never.
    family: Arc<Family>,
}

impl Trusted {
    /// Reads the record. Missing or unreadable is empty: the worst that happens
    /// is asking again, never accepting without asking.
    pub fn load(path: PathBuf) -> Self {
        let map = crate::disk::read_record_map(&path);
        Self { path: Some(path), map: Mutex::new(map), ..Self::in_memory() }
    }

    pub fn in_memory() -> Self {
        Self {
            path: None,
            map: Default::default(),
            numbers: Default::default(),
            family: Arc::new(Family::none()),
        }
    }

    /// Starts listening to the family list.
    pub fn with_family(self, family: Arc<Family>) -> Self {
        Self { family, ..self }
    }

    /// Accepts in advance the device whose safety number is `number`.
    pub fn accept_number(&self, number: &str) {
        self.numbers.lock().unwrap().push(digits(number));
    }

    /// Decides on an offer from `who`.
    pub fn item(&self, who: &PublicIdentity) -> Result<Admission> {
        // Revocation always wins, local acceptance included.
        let membership = self.family.membership(who);
        if membership == Membership::Revoked {
            return Ok(Admission::Revoked);
        }
        let key = fingerprint(who);
        if let Some(name) = self.map.lock().unwrap().get(&key) {
            let previous_name = (*name != who.label).then(|| name.clone());
            return Ok(Admission::Acceptance { previous_name });
        }
        if let Membership::Member { .. } = membership {
            return Ok(Admission::Acceptance { previous_name: None });
        }
        let number = digits(&who.safety_number());
        // The number is only spent after the acceptance is saved: if saving fails,
        // it keeps waiting for that identity.
        if self.numbers.lock().unwrap().contains(&number) {
            self.accept(who)?;
            self.numbers.lock().unwrap().retain(|n| *n != number);
            return Ok(Admission::Acceptance { previous_name: None });
        }
        Ok(Admission::NotYetAccepted)
    }

    /// Saves `who` as accepted.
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

        // Changing name does not make it a stranger, and its old name is shown.
        let mut renamed = pc.clone();
        renamed.label = "PC da sala".into();
        assert_eq!(a.item(&renamed).unwrap(), Admission::Acceptance { previous_name: Some("PC".into()) });

        // Another device with the same name stays a stranger.
        assert_eq!(a.item(&Identity::generate("PC").public()).unwrap(), Admission::NotYetAccepted);
    }

    #[test]
    fn a_number_given_in_advance_only_counts_for_that_identity() {
        let a = Trusted::in_memory();
        let tablet = Identity::generate("Tablet").public();
        a.accept_number(&tablet.safety_number().replace(' ', ""));
        assert_eq!(a.item(&Identity::generate("Outro").public()).unwrap(), Admission::NotYetAccepted);
        assert!(matches!(a.item(&tablet).unwrap(), Admission::Acceptance { .. }));
    }

    #[test]
    fn survives_reopening_and_unreadable_asks_again() {
        let dir = std::env::temp_dir().join(format!("pombo-aceites-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("aceites.json");
        let pc = Identity::generate("PC").public();
        Trusted::load(path.clone()).accept(&pc).unwrap();
        assert!(matches!(Trusted::load(path.clone()).item(&pc).unwrap(), Admission::Acceptance { .. }));
        std::fs::write(&path, b"lixo").unwrap();
        assert_eq!(Trusted::load(path).item(&pc).unwrap(), Admission::NotYetAccepted);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
