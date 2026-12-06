//! Confirmed destinations: who this device agrees to encrypt for.
//!
//! The sender encrypts for the identity the address returns. Without this
//! list, whoever answered at that address would get the file. With it, a
//! destination only receives after someone compared its safety number with
//! the one the other device shows.
//!
//! The **full** fingerprint is stored, never the short one from the mDNS
//! announcement, which anyone can copy into their own.
//!
//! The check happens inside the send, on the identity about to be encrypted
//! for (see [`crate::send`]). Asking for it separately and sending afterwards
//! would let the identity be swapped in between.

use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
};

use anyhow::Result;
use pombo_correio_core::{family::Membership, identity::PublicIdentity};

use crate::family::Family;

/// The send stopped before opening any transfer: the destination's safety
/// number still has to be compared.
#[derive(Debug, Clone)]
pub struct ToConfirm {
    /// The identity the destination presented in this send.
    pub who: PublicIdentity,
    /// A device with this name was already confirmed, but with another key: the
    /// app was reinstalled, or someone is impersonating it.
    pub changed: bool,
}

impl std::fmt::Display for ToConfirm {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.changed {
            write!(f, "o destino mudou de chave desde que foi confirmado; ")?;
        } else {
            write!(f, "destino ainda não confirmado; ")?;
        }
        write!(f, "compara o número de segurança {}", self.who.safety_number())
    }
}

impl std::error::Error for ToConfirm {}

/// The send stopped before opening any transfer: the family revoked the
/// destination. Confirmed by hand or not, nothing is encrypted for it.
#[derive(Debug, Clone)]
pub struct Revoked {
    pub who: PublicIdentity,
}

impl std::fmt::Display for Revoked {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The revoked device picks the name: cleaned, so it cannot pass itself off
        // as something else.
        write!(f, "«{}» foi revogado pela família; não se envia para ele", crate::displayable(&self.who.label))
    }
}

impl std::error::Error for Revoked {}

use crate::digits;

pub struct Destinations {
    /// `None`: in memory only, for tests.
    path: Option<PathBuf>,
    /// Fingerprint in hexadecimal → name it was confirmed under.
    map: Mutex<crate::disk::Log>,
    /// The family list: members pass without comparison, revoked devices never.
    family: Arc<Family>,
}

impl Destinations {
    /// Reads the list. A missing or unreadable file is an empty list: the worst
    /// that happens is asking for confirmation again, never sending without it.
    pub fn load(path: PathBuf) -> Self {
        let map = crate::disk::read_record_map(&path);
        Self { path: Some(path), map: Mutex::new(map), ..Self::in_memory() }
    }

    /// A list that does not go to disk.
    pub fn in_memory() -> Self {
        Self { path: None, map: Default::default(), family: Arc::new(Family::none()) }
    }

    /// Starts listening to the family list.
    pub fn with_family(self, family: Arc<Family>) -> Self {
        Self { family, ..self }
    }

    /// Lets the send to `who` go ahead if it was already confirmed, or if
    /// `confirm` is the safety number of **this** identity; in that case it is
    /// saved.
    ///
    /// Otherwise returns [`ToConfirm`] (wrapped in `anyhow`, from which it is
    /// taken with `downcast_ref`). A known device with another key is never
    /// replaced on its own: only with the new number confirmed.
    pub fn verify(&self, who: &PublicIdentity, confirm: Option<&str>) -> Result<()> {
        match self.family.membership(who) {
            Membership::Revoked => return Err(Revoked { who: who.clone() }.into()),
            // The admin compared the number when enrolling it.
            Membership::Member { .. } => return Ok(()),
            Membership::Outsider => {}
        }
        let key = hex::encode(who.fingerprint());
        let mut map = self.map.lock().unwrap();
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use pombo_correio_core::identity::Identity;

    fn to_confirm(r: Result<()>) -> ToConfirm {
        r.unwrap_err().downcast::<ToConfirm>().expect("should ask for confirmation")
    }

    #[test]
    fn only_proceeds_with_this_identitys_number() {
        let d = Destinations::in_memory();
        let tablet = Identity::generate("Tablet").public();

        let p = to_confirm(d.verify(&tablet, None));
        assert!(!p.changed);
        assert_eq!(p.who, tablet);

        // Another device's number does not work.
        let other = Identity::generate("Outro").public();
        to_confirm(d.verify(&tablet, Some(&other.safety_number())));

        // The right one, written any old way, works and stays.
        let written = tablet.safety_number().replace(' ', "-");
        d.verify(&tablet, Some(&written)).unwrap();
        d.verify(&tablet, None).unwrap();
    }

    #[test]
    fn same_name_with_another_key_warns_and_does_not_replace() {
        let d = Destinations::in_memory();
        let old = Identity::generate("PC").public();
        d.verify(&old, Some(&old.safety_number())).unwrap();

        let impostor = Identity::generate("PC").public();
        assert!(to_confirm(d.verify(&impostor, None)).changed);
        // The old one stays confirmed: the warning erased nothing.
        d.verify(&old, None).unwrap();
    }

    #[test]
    fn the_confirmation_survives_reopening() {
        let dir = std::env::temp_dir().join(format!("pombo-destinos-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("destinations.json");
        let pc = Identity::generate("PC").public();

        Destinations::load(path.clone()).verify(&pc, Some(&pc.safety_number())).unwrap();
        Destinations::load(path.clone()).verify(&pc, None).unwrap();

        // Unreadable: asks again, does not let it through.
        std::fs::write(&path, b"lixo").unwrap();
        to_confirm(Destinations::load(path).verify(&pc, None));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
