use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
};

use anyhow::Result;
use pombo_correio_core::{family::Membership, identity::PublicIdentity};

use crate::family::Family;

#[derive(Debug, Clone)]
pub struct ToConfirm {
    pub who: PublicIdentity,
    pub changed: bool,
}

impl std::fmt::Display for ToConfirm {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.changed {
            write!(f, "the destination changed key since it was confirmed; ")?;
        } else {
            write!(f, "destination not confirmed yet; ")?;
        }
        write!(f, "compare the safety number {}", self.who.safety_number())
    }
}

impl std::error::Error for ToConfirm {}

#[derive(Debug, Clone)]
pub struct Revoked {
    pub who: PublicIdentity,
}

impl std::fmt::Display for Revoked {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "«{}» was revoked by the family; nothing is sent to it", crate::displayable(&self.who.label))
    }
}

impl std::error::Error for Revoked {}

#[derive(Debug)]
pub struct Suspended {
    pub who: PublicIdentity,
}

impl std::fmt::Display for Suspended {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "«{}» is suspended by the family; nothing is sent to it until that is lifted", crate::displayable(&self.who.label))
    }
}

impl std::error::Error for Suspended {}

use crate::digits;

pub fn older_numbers(destinations: &Destinations, trusted: &crate::trusted::Trusted, name: &str, number: &str) -> Vec<String> {
    let mut older = crate::disk::others_called(destinations.path.as_deref(), &mut destinations.map.lock().unwrap(), name, number);
    older.extend(trusted.others_called(name, number));
    older.sort_unstable();
    older.dedup();
    older
}

pub fn forget_device(destinations: &Destinations, trusted: &crate::trusted::Trusted, number: &str) -> Result<bool> {
    let accepted = trusted.forget(number)?;
    Ok(destinations.forget(number)? || accepted)
}

pub struct Destinations {
    path: Option<PathBuf>,
    map: Mutex<crate::disk::Log>,
    family: Arc<Family>,
}

impl Destinations {
    pub fn load(path: PathBuf) -> Self {
        Self { path: Some(path), ..Self::in_memory() }
    }

    pub fn in_memory() -> Self {
        Self { path: None, map: Default::default(), family: Arc::new(Family::none()) }
    }

    pub fn with_family(self, family: Arc<Family>) -> Self {
        Self { family, ..self }
    }

    pub fn verify(&self, who: &PublicIdentity, confirm: Option<&str>) -> Result<()> {
        match self.family.membership(who)? {
            Membership::Revoked => return Err(Revoked { who: who.clone() }.into()),
            Membership::Suspended => return Err(Suspended { who: who.clone() }.into()),
            Membership::Member { .. } => return Ok(()),
            Membership::Outsider => {}
        }
        let key = hex::encode(who.fingerprint());
        let mut map = self.map.lock().unwrap();
        if let Some(path) = &self.path {
            crate::disk::refresh(path, &mut map);
        }
        if map.contains_key(&key) {
            return Ok(());
        }
        let matches = confirm.is_some_and(|n| digits(n) == digits(&who.safety_number()));
        if !matches {
            let changed = map.values().any(|name| *name == who.label);
            return Err(ToConfirm { who: who.clone(), changed }.into());
        }
        crate::disk::append(self.path.as_deref(), &mut map, key, who.label.clone())
    }

    pub fn forget(&self, number: &str) -> Result<bool> {
        crate::disk::forget(self.path.as_deref(), &mut self.map.lock().unwrap(), number)
    }

    pub fn named(&self, name: &str) -> Vec<[u8; 32]> {
        let mut map = self.map.lock().unwrap();
        if let Some(path) = &self.path {
            crate::disk::refresh(path, &mut map);
        }
        let called = |fp: &[u8; 32], label: &str| {
            label == name
                || (!digits(name).is_empty() && digits(name) == digits(&pombo_correio_core::identity::safety_number_of(fp)))
        };
        let mut found: Vec<[u8; 32]> = map
            .iter()
            .filter_map(|(key, label)| Some((<[u8; 32]>::try_from(hex::decode(key).ok()?).ok()?, label)))
            .filter(|(fp, label)| called(fp, label))
            .map(|(fp, _)| fp)
            .collect();
        if let Some(list) = self.family.list() {
            found.extend(list.members(&self.family.matured()).into_iter().filter(|(fp, member)| called(fp, member)).map(|(fp, _)| fp));
        }
        found.sort_unstable();
        found.dedup();
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pombo_correio_core::identity::Identity;

    fn to_confirm(r: Result<()>) -> ToConfirm {
        r.unwrap_err().downcast::<ToConfirm>().expect("should ask for confirmation")
    }

    #[test]
    fn a_member_is_found_by_the_name_in_the_list_without_ever_being_met() {
        use pombo_correio_core::family::{Action, FamilyKey, List};
        let (root, admin) = (FamilyKey::generate(), FamilyKey::generate());
        let tablet = Identity::generate("Tablet").public();
        let mut list = List::new(root.public_key());
        list.sign(&root, Action::Appoint { admin: admin.public(), name: "A".into(), device: None }, 1).unwrap();
        list.sign(&admin, Action::Enroll { fingerprint: tablet.fingerprint(), name: "Kitchen".into() }, 2).unwrap();
        let family = Arc::new(Family::none());
        family.follow(list).unwrap();
        let d = Destinations::in_memory().with_family(family.clone());
        assert_eq!(d.named("Kitchen"), [tablet.fingerprint()]);
        assert_eq!(d.named(&tablet.safety_number()), [tablet.fingerprint()], "two members may have the same name");
        assert!(d.named("Tablet").is_empty());
        family.sign(&admin, Action::Revoke { fingerprint: tablet.fingerprint(), name: "Kitchen".into() }).unwrap();
        assert!(d.named("Kitchen").is_empty());
    }

    #[test]
    fn a_confirmed_device_is_found_by_its_name_and_only_a_confirmed_one() {
        let d = Destinations::in_memory();
        let (tablet, other) = (Identity::generate("Tablet").public(), Identity::generate("Tablet").public());
        assert!(d.named("Tablet").is_empty());
        d.verify(&tablet, Some(&tablet.safety_number())).unwrap();
        assert_eq!(d.named("Tablet"), [tablet.fingerprint()]);
        assert!(d.named("tablet").is_empty());
        d.verify(&other, Some(&other.safety_number())).unwrap();
        assert_eq!(d.named("Tablet").len(), 2, "two devices with one name must both show, so nobody guesses");
        assert_eq!(d.named(&tablet.safety_number()), [tablet.fingerprint()]);
        assert_eq!(d.named(&digits(&other.safety_number())), [other.fingerprint()]);
        assert!(d.named(&Identity::generate("x").public().safety_number()).is_empty());
    }

    #[test]
    fn each_refusal_says_why_and_what_to_compare() {
        let who = Identity::generate("Tablet").public();
        let number = who.safety_number();
        let said = |changed| ToConfirm { who: who.clone(), changed }.to_string();
        assert_eq!(said(false), format!("destination not confirmed yet; compare the safety number {number}"));
        assert_eq!(
            said(true),
            format!("the destination changed key since it was confirmed; compare the safety number {number}")
        );
        assert_eq!(Revoked { who }.to_string(), "«Tablet» was revoked by the family; nothing is sent to it");
    }

    #[test]
    fn only_proceeds_with_this_identitys_number() {
        let d = Destinations::in_memory();
        let tablet = Identity::generate("Tablet").public();

        let p = to_confirm(d.verify(&tablet, None));
        assert!(!p.changed);
        assert_eq!(p.who, tablet);

        let other = Identity::generate("Other").public();
        to_confirm(d.verify(&tablet, Some(&other.safety_number())));

        let written = tablet.safety_number().replace(' ', "-");
        d.verify(&tablet, Some(&written)).unwrap();
        d.verify(&tablet, None).unwrap();
    }

    #[test]
    fn two_handles_on_the_same_file_keep_each_others_confirmations() {
        let dir = std::env::temp_dir().join(format!("pombo-destinations-two-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("destinations.json");
        let (app, terminal) = (Destinations::load(path.clone()), Destinations::load(path.clone()));
        let (pc, tablet) = (Identity::generate("PC").public(), Identity::generate("Tablet").public());
        app.verify(&pc, Some(&pc.safety_number())).unwrap();
        terminal.verify(&tablet, Some(&tablet.safety_number())).unwrap();
        app.verify(&tablet, None).unwrap();
        let fresh = Destinations::load(path);
        fresh.verify(&pc, None).unwrap();
        fresh.verify(&tablet, None).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn same_name_with_another_key_warns_and_does_not_replace() {
        let d = Destinations::in_memory();
        let old = Identity::generate("PC").public();
        d.verify(&old, Some(&old.safety_number())).unwrap();

        let impostor = Identity::generate("PC").public();
        assert!(to_confirm(d.verify(&impostor, None)).changed);
        d.verify(&old, None).unwrap();
    }

    #[test]
    fn the_same_device_reinstalled_takes_the_place_of_its_old_key_everywhere_even_where_it_was_open() {
        use crate::trusted::{Admission, Trusted};
        let dir = std::env::temp_dir().join(format!("pombo-replaced-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let open = || (Destinations::load(dir.join("destinations.json")), Trusted::load(dir.join("trusted.json")));
        let ((app, app_trusts), (terminal, terminal_trusts)) = (open(), open());
        let [old, new, twin, other] = ["PC", "PC", "PC", "Tablet"].map(|name| Identity::generate(name).public());
        for who in [&old, &twin, &other] {
            app.verify(who, Some(&who.safety_number())).unwrap();
        }
        app_trusts.accept(&old).unwrap();
        terminal.verify(&old, None).unwrap();
        assert!(matches!(terminal_trusts.item(&old).unwrap(), Admission::Acceptance { .. }));

        let mut both = vec![old.safety_number(), twin.safety_number()];
        both.sort_unstable();
        assert_eq!(older_numbers(&app, &app_trusts, "PC", &new.safety_number()), both);
        assert_eq!(older_numbers(&app, &app_trusts, "PC", &old.safety_number()), [twin.safety_number()]);
        assert_eq!(older_numbers(&Destinations::in_memory(), &app_trusts, "PC", &new.safety_number()), [old.safety_number()]);

        let (just_opened, just_opened_trusts) = open();
        assert_eq!(older_numbers(&just_opened, &just_opened_trusts, "PC", &new.safety_number()), both);
        let (just_opened, just_opened_trusts) = open();
        assert!(forget_device(&just_opened, &just_opened_trusts, &digits(&old.safety_number())).unwrap());
        app.verify(&new, Some(&new.safety_number())).unwrap();
        for (destinations, trusted) in [(&app, &app_trusts), (&terminal, &terminal_trusts)] {
            assert!(to_confirm(destinations.verify(&old, None)).changed);
            assert_eq!(trusted.item(&old).unwrap(), Admission::NotYetAccepted);
            for who in [&new, &twin, &other] {
                destinations.verify(who, None).unwrap();
            }
        }
        assert!(!forget_device(&app, &app_trusts, &old.safety_number()).unwrap());
        app_trusts.accept(&old).unwrap();
        assert!(forget_device(&app, &app_trusts, &old.safety_number()).unwrap(), "one only accepted here was not said to be forgotten");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_confirmation_survives_reopening() {
        let dir = std::env::temp_dir().join(format!("pombo-destinations-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("destinations.json");
        let pc = Identity::generate("PC").public();

        Destinations::load(path.clone()).verify(&pc, Some(&pc.safety_number())).unwrap();
        Destinations::load(path.clone()).verify(&pc, None).unwrap();

        std::fs::write(&path, b"junk").unwrap();
        to_confirm(Destinations::load(path).verify(&pc, None));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
