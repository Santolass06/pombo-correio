//! The family panel: the snapshot to display and the admins' actions.
//!
//! The app and the terminal both use this; they only differ in how they show
//! it. Names come out already cleaned ([`crate::displayable`]): they come
//! from entries others signed.

use std::path::Path;

use anyhow::{Context, Result, bail};
use pombo_correio_core::{
    family::{Action, Key, FamilyKey, Fingerprint, List, Membership},
    identity::PublicIdentity,
    root,
};
use serde::Serialize;

use crate::{
    family::{Family, load_admin_key, save_admin_key},
    displayable,
};

/// An admin in office.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct AdminView {
    /// The public key, in hexadecimal.
    #[serde(rename = "chave")]
    pub key: String,
    #[serde(rename = "nome")]
    pub name: String,
    /// It is this device's admin key.
    #[serde(rename = "este")]
    pub this_one: bool,
}

/// A removal request.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct RequestView {
    pub id: String,
    /// Who requested it.
    #[serde(rename = "autor")]
    pub author: String,
    /// Who leaves: the key (hexadecimal) and the name.
    #[serde(rename = "visado")]
    pub target_admin: String,
    #[serde(rename = "nome")]
    pub name: String,
    #[serde(rename = "cancelado")]
    pub cancelled: bool,
    /// It can no longer take effect: the requester or the target left meanwhile,
    /// or the target would be the last one.
    #[serde(rename = "nao_se_aplica")]
    pub not_applicable: bool,
    /// Hours left before it takes effect on this device; `None` if it already
    /// does, was cancelled or does not apply.
    #[serde(rename = "falta_horas")]
    pub hours_left: Option<u64>,
    /// It is against this device: it can cancel it.
    #[serde(rename = "contra_mim")]
    pub against_me: bool,
}

/// A device in the list.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Device {
    /// The full fingerprint, in hexadecimal.
    #[serde(rename = "impressao")]
    pub fingerprint: String,
    #[serde(rename = "nome")]
    pub name: String,
    /// It is this device.
    #[serde(rename = "este")]
    pub this_one: bool,
    /// The name of the admin whose key this device holds (in office), if the
    /// appointment said so. Revoking the device does not take away the key.
    #[serde(rename = "administra")]
    pub admin_of: Option<String>,
}

/// A line of the action log. The sentence is built by whoever displays it.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct LogLine {
    /// Seconds since 1970, by the signer's clock: display only.
    #[serde(rename = "quando")]
    pub when: u64,
    /// Who signed: the admin's name, or `None` if it was the root.
    #[serde(rename = "autor")]
    pub author: Option<String>,
    /// `nomear`, `inscrever`, `revogar`, `validade`, `retirar`,
    /// `pedir_retirada`, `cancelar_retirada` or `desconhecida` (presences do not
    /// appear).
    #[serde(rename = "acao")]
    pub action: &'static str,
    /// About whom: a name; for validity, the days or `nunca`.
    #[serde(rename = "alvo")]
    pub target: String,
}

/// The family snapshot, for display.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Panel {
    /// The start of the root key: identifies the family at a glance.
    #[serde(rename = "familia")]
    pub family: String,
    /// Days the list is still valid on this device; `None` if it does not
    /// expire.
    #[serde(rename = "resta_dias")]
    pub days_left: Option<u64>,
    /// The list expired on this device: members are no longer accepted
    /// (revocations still hold). It restarts with a new entry from an admin.
    #[serde(rename = "expirada")]
    pub expired: bool,
    /// The chosen validity, in days; `None` is never.
    #[serde(rename = "validade")]
    pub validity: Option<u32>,
    #[serde(rename = "administradores")]
    pub admins: Vec<AdminView>,
    /// Appointees waiting for a seat (rare); the root can remove them.
    #[serde(rename = "reserva")]
    pub standby: Vec<AdminView>,
    #[serde(rename = "pedidos")]
    pub requests: Vec<RequestView>,
    /// At most [`MAX_MEMBERS`], by name.
    #[serde(rename = "membros")]
    pub members: Vec<Device>,
    /// How many members there are.
    #[serde(rename = "membros_total")]
    pub members_total: usize,
    /// At most [`MAX_MEMBERS`]; first those that still hold an admin key in
    /// office (the panel warns).
    #[serde(rename = "revogados")]
    pub revoked: Vec<Device>,
    /// How many revoked devices there are.
    #[serde(rename = "revogados_total")]
    pub revoked_total: usize,
    /// No member recognizes this device (see [`Family::unknown`]): it may be a
    /// removed admin's stale copy. It can leave.
    #[serde(rename = "desconhecida")]
    pub unknown: bool,
    /// From most recent to oldest, at most [`LOG_LINES`].
    #[serde(rename = "registo")]
    pub log: Vec<LogLine>,
    /// How many lines the whole log has.
    #[serde(rename = "registo_total")]
    pub log_total: usize,
    /// This device is an admin in office.
    #[serde(rename = "administro")]
    pub i_administer: bool,
}

const DAY: u64 = 24 * 60 * 60;

/// How many log lines go in the panel: the log never shrinks, and a large
/// list must not freeze whoever displays it.
pub const LOG_LINES: usize = 200;

/// How many members go in the panel: a home has dozens; a hostile list may
/// have tens of thousands, and each one is a line with buttons.
pub const MAX_MEMBERS: usize = 500;

/// The largest `when` displayed (31-12-9999): it is set by whoever signs,
/// and an absurd value must not break whoever formats dates.
pub(crate) const MAX_WHEN: u64 = 253_402_300_799;

/// Reads a root file from `reader`, at most the size one can have.
pub fn read_root_from(reader: impl std::io::Read) -> Result<Vec<u8>> {
    use std::io::Read;
    let mut bytes = Vec::new();
    reader.take(root::MAX_FILE as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > root::MAX_FILE {
        bail!("não é um ficheiro da raiz (grande demais)");
    }
    Ok(bytes)
}

/// Reads the root file at `path`: only a regular file (opening a FIFO would
/// hang the program).
pub fn read_root_file(path: &Path) -> Result<Vec<u8>> {
    let kind = std::fs::metadata(path).with_context(|| format!("não consegui abrir {}", path.display()))?;
    if !kind.is_file() {
        bail!("{} não é um ficheiro da raiz", path.display());
    }
    let file = std::fs::File::open(path).with_context(|| format!("não consegui abrir {}", path.display()))?;
    read_root_from(file).with_context(|| path.display().to_string())
}

fn action_name(action: &Action) -> &'static str {
    match action {
        Action::Appoint { .. } => "nomear",
        Action::Enroll { .. } => "inscrever",
        Action::Revoke { .. } => "revogar",
        Action::Validity { .. } => "validade",
        Action::Remove { .. } => "retirar",
        Action::RequestRemoval { .. } => "pedir_retirada",
        Action::CancelRemoval { .. } => "cancelar_retirada",
        Action::Presence => "presenca",
        Action::Unknown => "desconhecida",
    }
}

/// The name the root appointed each admin with, also those who already left.
fn admin_names(list: &List) -> std::collections::BTreeMap<Key, String> {
    list
        .log()
        .into_iter()
        .filter_map(|e| match &e.action {
            Action::Appoint { admin, name, .. } if e.author == list.root() => {
                Some((*admin, displayable(name)))
            }
            _ => None,
        })
        .collect()
}

impl Family {
    /// This device's admin key, if it belongs to this family.
    pub fn my_key(&self, admin_path: &Path) -> Option<FamilyKey> {
        load_admin_key(admin_path, &self.list()?.root())
    }

    /// The snapshot to display; `None` without a family. `me` marks this device.
    pub fn panel(&self, admin_path: &Path, me: &PublicIdentity) -> Option<Panel> {
        let list = self.list()?;
        let matured = self.matured();
        let mine = self.my_key(admin_path).map(|k| k.public());
        let names = admin_names(&list);
        let name_of = |k: &Key| names.get(k).cloned().unwrap_or_else(|| hex::encode(&k[..4]));
        let in_office = list.admins(&matured);
        let seen = |(k, name): (Key, String)| AdminView { key: hex::encode(k), name: displayable(&name), this_one: Some(k) == mine };
        let admins: Vec<AdminView> = in_office.clone().into_iter().map(seen).collect();
        let standby = list.standby(&matured).into_iter().map(seen).collect();
        // Computed once: the log looks them up per line.
        let all_requests = list.requests();
        let requests = all_requests
            .iter()
            .map(|p| {
                let has_matured = matured.contains(&p.id);
                let target_in_office = in_office.contains_key(&p.admin);
                // Matured with the target still there, or not yet matured without the
                // requester or without the target in office: the view ignores it.
                let not_applicable = !p.cancelled
                    && if has_matured {
                        target_in_office
                    } else {
                        !target_in_office || !in_office.contains_key(&p.author) || in_office.len() < 2
                    };
                let missing = if p.cancelled || not_applicable { None } else { self.missing(&p.id).filter(|f| !f.is_zero()) };
                RequestView {
                    id: hex::encode(p.id),
                    author: name_of(&p.author),
                    target_admin: hex::encode(p.admin),
                    name: displayable(&p.name),
                    cancelled: p.cancelled,
                    not_applicable,
                    hours_left: missing.map(|f| f.as_secs().div_ceil(3600)),
                    against_me: !p.cancelled && !not_applicable && Some(p.admin) == mine,
                }
            })
            .collect();
        let request_name: std::collections::BTreeMap<_, _> =
            all_requests.iter().map(|p| (p.id, displayable(&p.name))).collect();
        let this_one = me.fingerprint();
        let admin_of: std::collections::BTreeMap<Fingerprint, String> = in_office
            .iter()
            .filter_map(|(k, name)| Some((list.device_of(k)?, displayable(name))))
            .collect();
        let device = |i: &Fingerprint, name: &str| Device {
            fingerprint: hex::encode(i),
            name: displayable(name),
            this_one: *i == this_one,
            admin_of: admin_of.get(i).cloned(),
        };
        let all_members = list.members(&matured);
        let members_total = all_members.len();
        let mut members: Vec<Device> = all_members
            .iter()
            .map(|(i, n)| device(i, n))
            .collect();
        members.sort_by(|a, b| b.this_one.cmp(&a.this_one).then_with(|| a.name.cmp(&b.name)));
        members.truncate(MAX_MEMBERS);
        let revoked_set = list.revoked(&matured);
        let mut already_listed = std::collections::BTreeSet::new();
        let mut revoked: Vec<Device> = Vec::new();
        let entries = list.log();
        for e in &entries {
            if let Action::Revoke { fingerprint, name } = &e.action
                && revoked_set.contains(fingerprint)
                && already_listed.insert(*fingerprint)
            {
                revoked.push(device(fingerprint, name));
            }
        }
        let revoked_total = revoked.len();
        revoked.sort_by_key(|r| r.admin_of.is_none());
        revoked.truncate(MAX_MEMBERS);
        // Presences are one per week per admin: they would fill the log without
        // telling its reader anything.
        let visible: Vec<_> = entries.iter().rev().filter(|e| !matches!(e.action, Action::Presence)).collect();
        let log_total = visible.len();
        let log = visible
            .into_iter()
            .take(LOG_LINES)
            .map(|e| {
                let author = (e.author != list.root()).then(|| name_of(&e.author));
                let target = match &e.action {
                    Action::Appoint { name, .. }
                    | Action::Enroll { name, .. }
                    | Action::Revoke { name, .. }
                    | Action::Remove { name, .. }
                    | Action::RequestRemoval { name, .. } => displayable(name),
                    Action::Validity { days } => days.map_or_else(|| "nunca".into(), |d| d.to_string()),
                    Action::CancelRemoval { request } => request_name.get(request).cloned().unwrap_or_default(),
                    Action::Presence | Action::Unknown => String::new(),
                };
                LogLine { when: e.when.min(MAX_WHEN), author, action: action_name(&e.action), target }
            })
            .collect();
        let remaining = self.remaining();
        Some(Panel {
            family: hex::encode(&list.root()[..8]),
            days_left: remaining.map(|r| r.as_secs().div_ceil(DAY)),
            expired: self.expired(),
            validity: list.validity_days(&matured),
            i_administer: admins.iter().any(|a| a.this_one),
            admins,
            standby,
            requests,
            members,
            members_total,
            revoked,
            revoked_total,
            unknown: self.unknown(me),
            log,
            log_total,
        })
    }

    /// The root from the paper code, if it is this family's.
    pub fn root_from_paper(&self, code: &str) -> Result<FamilyKey> {
        let key = root::from_paper(code)?;
        if !self.is_root(&key.public()) {
            bail!("é uma raiz válida, mas de outra família");
        }
        Ok(key)
    }

    /// Checks, without a password, that the file is this family's root.
    pub fn verify_root_file(&self, bytes: &[u8]) -> Result<()> {
        if !self.is_root(&root::root_from_file(bytes)?) {
            bail!("esse ficheiro é a raiz de outra família");
        }
        Ok(())
    }

    /// The root from the encrypted file, if it is this family's.
    pub fn root_from_file(&self, bytes: &[u8], password: &str) -> Result<FamilyKey> {
        self.verify_root_file(bytes)?;
        Ok(root::decrypt(bytes, password)?)
    }

    fn key_of_admin(&self, admin_path: &Path) -> Result<FamilyKey> {
        self.my_key(admin_path).context("este aparelho não tem chave de administração desta família")
    }

    /// With the root, appoints this device (`me`) as admin: generates the key,
    /// saves it to `admin_path` and signs. This is the recovery of a lost admin
    /// device.
    pub fn appoint_this(
        &self,
        root: &FamilyKey,
        me: &PublicIdentity,
        admin_path: &Path,
    ) -> Result<()> {
        let name = me.label.as_str();
        let list = self
            .list()
            .context("este aparelho não está em nenhuma família")?;
        let matured = self.matured();
        if self.my_key(admin_path).is_some_and(|k| list.admins(&matured).contains_key(&k.public())) {
            bail!("este aparelho já é administrador");
        }
        let new = FamilyKey::generate();
        let action = Action::Appoint {
            admin: new.public(),
            name: displayable(name),
            device: Some(me.fingerprint()),
        };
        // Before saving the key: if it would do nothing, nothing is left on disk.
        if let Some(why) = list.why_not(&root.public(), &action, &matured) {
            bail!("{why}");
        }
        // The list first: if it fails, no key that nobody appointed is left (nor
        // over an old one). If the key fails afterwards, an admin without a key is
        // left, which the root removes.
        self.sign(root, action)?;
        save_admin_key(admin_path, &list.root(), &new)
            .context("este aparelho foi nomeado, mas a chave não ficou gravada; retira-o com a raiz e nomeia de novo")
    }

    /// Removes the admin `admin`: with the `root`, immediately; without it, a
    /// request signed by this device's key, which waits 48 h.
    pub fn remove(&self, admin: &Key, root: Option<&FamilyKey>, admin_path: &Path) -> Result<()> {
        let list = self.list().context("este aparelho não está em nenhuma família")?;
        let matured = self.matured();
        let mut candidates = list.admins(&matured);
        // Only the root takes out someone on standby.
        if root.is_some() {
            candidates.extend(list.standby(&matured));
        }
        let name = candidates.remove(admin).context("não é administrador")?;
        let keep = list.entries_of(admin);
        // The removed admin's revocations only reach the devices known now.
        match root {
            Some(root) => self.sign(
                root,
                Action::Remove {
                    admin: *admin,
                    name,
                    keep,
                },
            ),
            None => {
                let me = self.key_of_admin(admin_path)?;
                self.sign(
                    &me,
                    Action::RequestRemoval {
                        admin: *admin,
                        name,
                        keep,
                    },
                )
            }
        }
    }

    /// Cancels the open requests against `target_admin`: with the `root`,
    /// against anyone; without it, only against this device (and `target_admin`
    /// is ignored). Returns how many it cancelled.
    pub fn cancel_requests(&self, target_admin: &Key, root: Option<&FamilyKey>, admin_path: &Path) -> Result<usize> {
        let list = self.list().context("este aparelho não está em nenhuma família")?;
        let (key, target_admin) = match root {
            Some(root) => (FamilyKey::from_bytes(root.bytes()), *target_admin),
            None => {
                let me = self.key_of_admin(admin_path)?;
                let k = me.public();
                (me, k)
            }
        };
        let open_ones: Vec<_> = list.requests().into_iter().filter(|p| !p.cancelled && p.admin == target_admin).collect();
        for p in &open_ones {
            self.sign(&key, Action::CancelRemoval { request: p.id })?;
        }
        Ok(open_ones.len())
    }

    /// Revokes a member, forever, with this device's key.
    pub fn revoke(&self, fingerprint: &Fingerprint, admin_path: &Path) -> Result<()> {
        let list = self.list().context("este aparelho não está em nenhuma família")?;
        // Revoking an already revoked device is rejected by `why_not`, like the
        // other useless entries.
        let name = match list.membership(fingerprint, &self.matured()) {
            Membership::Member { name } => name,
            Membership::Revoked => String::new(),
            Membership::Outsider => bail!("não é membro desta família"),
        };
        let me = self.key_of_admin(admin_path)?;
        self.sign(&me, Action::Revoke { fingerprint: *fingerprint, name })
    }

    /// Revokes the member with this name, or whose fingerprint starts with
    /// `name` (at least 4 digits). Searches the whole list, not the panel, which
    /// only shows the first [`MAX_MEMBERS`].
    pub fn revoke_by_name(&self, name: &str, admin_path: &Path) -> Result<()> {
        let list = self.list().context("este aparelho não está em nenhuma família")?;
        let members: Vec<(String, String)> =
            list.members(&self.matured()).into_iter().map(|(i, n)| (hex::encode(i), displayable(&n))).collect();
        let fingerprint = choose(members.iter().map(|(i, n)| (i.as_str(), n.as_str())), name, "nenhum membro")?;
        let fingerprint: Fingerprint = hex::decode(fingerprint).ok().and_then(|v| v.try_into().ok()).expect("hexadecimal from the list");
        self.revoke(&fingerprint, admin_path)
    }

    /// Changes the list's validity: one of the `VALIDITIES`, or `None` (never).
    pub fn change_validity(&self, days: Option<u32>, admin_path: &Path) -> Result<()> {
        let me = self.key_of_admin(admin_path)?;
        self.sign(&me, Action::Validity { days })
    }
}

/// The single candidate `(key, name)` with this name, or whose key (in
/// hexadecimal) starts with `name`; returns the key.
pub fn choose<'a>(candidates: impl Iterator<Item = (&'a str, &'a str)>, name: &str, what: &str) -> Result<String> {
    let name_hex = name.to_ascii_lowercase();
    // By key, not by neighbours: the same target may have several requests.
    let found: Vec<&str> = candidates
        .filter(|(key, n)| *n == name || (name.len() >= 4 && key.starts_with(&name_hex)))
        .map(|(key, _)| key)
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
    match found.as_slice() {
        [one] => Ok((*one).to_string()),
        [] => bail!("não há {what} «{}»", displayable(name)),
        _ => bail!("há mais de um «{}»: usa o início da impressão ou da chave", displayable(name)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::family::Founding;
    use pombo_correio_core::identity::Identity;

    struct Home {
        dir: std::path::PathBuf,
        family: Family,
        root: FamilyKey,
        me: PublicIdentity,
    }

    impl Drop for Home {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    impl Home {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("pombo-painel-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            let me = Identity::generate("Portátil").public();
            let family = Family::load(dir.join("familia.json"));
            let founding = Founding::new(&me).unwrap();
            let root = FamilyKey::from_bytes(founding.root().bytes());
            family.create(founding, &dir.join("administracao")).unwrap();
            Self { dir, family, root, me }
        }

        fn admin(&self) -> std::path::PathBuf {
            self.dir.join("administracao")
        }

        fn panel(&self) -> Panel {
            self.family.panel(&self.admin(), &self.me).unwrap()
        }
    }

    /// 10 000 revocations and an absurd `when`: the panel comes out quickly, with
    /// the log cut, and the date does not go past 9999.
    #[test]
    fn the_same_target_in_separate_requests_is_one() {
        let candidates = [("aaaa1111", "Tablet"), ("bbbb2222", "Telefone"), ("aaaa1111", "Tablet")];
        assert_eq!(choose(candidates.into_iter(), "Tablet", "nada").unwrap(), "aaaa1111");
        assert_eq!(choose(candidates.into_iter(), "BBBB", "nada").unwrap(), "bbbb2222");
        assert!(choose(candidates.into_iter(), "bbb", "nada").is_err(), "fewer than 4 digits");
    }

    #[test]
    fn a_large_or_hostile_list_does_not_freeze_or_break_the_panel() {
        let home = Home::new("grande");
        let key = home.family.my_key(&home.admin()).unwrap();
        let mut l = home.family.list().unwrap();
        for i in 0..10_000u32 {
            let mut fingerprint = [0u8; 32];
            fingerprint[..4].copy_from_slice(&i.to_be_bytes());
            l.sign(&key, Action::Revoke { fingerprint, name: format!("n{i}") }, 1).unwrap();
        }
        l.sign(&key, Action::Validity { days: Some(365) }, u64::MAX).unwrap();
        home.family.merge(&l).unwrap();
        let start = std::time::Instant::now();
        let p = home.panel();
        let took = start.elapsed();
        assert!(took < std::time::Duration::from_secs(3), "the panel took {took:?}");
        assert_eq!(p.revoked.len(), MAX_MEMBERS);
        assert_eq!(p.revoked_total, 10_000);
        assert_eq!(p.log.len(), LOG_LINES);
        assert_eq!(p.log_total, 10_003);
        assert_eq!(p.log[0].when, MAX_WHEN);
    }

    /// B requests A's removal; the root removes B first: the request no longer
    /// counts, and the panel does not count hours for it.
    #[test]
    fn a_request_that_can_no_longer_count_is_shown() {
        let home = Home::new("nao-se-aplica");
        let b = FamilyKey::generate();
        home.family
            .sign(
                &home.root,
                Action::Appoint {
                    admin: b.public(),
                    name: "B".into(),
                    device: None,
                },
            )
            .unwrap();
        let a = home
            .panel()
            .admins
            .into_iter()
            .find(|x| x.this_one)
            .unwrap()
            .key;
        let a: Key = hex::decode(a).unwrap().try_into().unwrap();
        home.family
            .sign(
                &b,
                Action::RequestRemoval {
                    admin: a,
                    name: "A".into(),
                    keep: vec![],
                },
            )
            .unwrap();
        assert!(!home.panel().requests[0].not_applicable);
        assert!(home.panel().requests[0].against_me);
        home.family
            .sign(
                &home.root,
                Action::Remove {
                    admin: b.public(),
                    name: "B".into(),
                    keep: vec![],
                },
            )
            .unwrap();
        let p = home.panel();
        assert!(p.requests[0].not_applicable && p.requests[0].hours_left.is_none() && !p.requests[0].against_me);
    }

    /// The founding device holds the admin key, and the panel says so (revoking
    /// it does not take the key away). Many members: only the first 500.
    #[test]
    fn the_panel_says_which_device_administers_and_caps_the_members() {
        let home = Home::new("administra");
        let p = home.panel();
        let me = p.members.iter().find(|m| m.this_one).unwrap();
        assert_eq!(me.admin_of.as_deref(), Some("Portátil"));
        let key = home.family.my_key(&home.admin()).unwrap();
        let mut l = home.family.list().unwrap();
        for i in 0..600u32 {
            let mut fingerprint = [0u8; 32];
            fingerprint[..4].copy_from_slice(&(i + 1).to_be_bytes());
            l.sign(
                &key,
                Action::Enroll {
                    fingerprint,
                    name: format!("m{i:03}"),
                },
                1,
            )
            .unwrap();
        }
        home.family.merge(&l).unwrap();
        let p = home.panel();
        assert_eq!(p.members.len(), MAX_MEMBERS);
        assert_eq!(p.members_total, 601);
        assert!(p.members[0].this_one, "este aparelho vem primeiro");
    }

    #[test]
    fn the_standby_shows_in_the_panel() {
        let home = Home::new("reserva");
        let mut l = home.family.list().unwrap();
        for name in ["B", "C", "D"] {
            l.sign(
                &home.root,
                Action::Appoint {
                    admin: FamilyKey::generate().public(),
                    name: name.into(),
                    device: None,
                },
                1,
            )
            .unwrap();
        }
        home.family.merge(&l).unwrap();
        let p = home.panel();
        assert_eq!(p.admins.len(), 3);
        assert_eq!(p.standby.iter().map(|a| a.name.as_str()).collect::<Vec<_>>(), ["D"]);
    }

    #[test]
    fn the_panel_of_a_new_family() {
        let c = Home::new("nova");
        let p = c.panel();
        assert!(p.i_administer);
        assert_eq!(p.admins.len(), 1);
        assert!(p.admins[0].this_one);
        assert_eq!(p.members.len(), 1);
        assert!(p.members[0].this_one);
        assert_eq!(p.validity, Some(90));
        assert_eq!(p.days_left, Some(90));
        // The log, most recent first: enrolling this device, appointment by the
        // root.
        let actions: Vec<_> = p.log.iter().map(|l| (l.action, l.author.is_none())).collect();
        assert_eq!(actions, [("inscrever", false), ("nomear", true)]);
    }

    #[test]
    fn revoke_and_validity_show_in_the_panel_and_the_log() {
        let c = Home::new("revogar");
        let other = Identity::generate("Tablet").public();
        let me = c.family.my_key(&c.admin()).unwrap();
        c.family
            .sign(&me, Action::Enroll { fingerprint: other.fingerprint(), name: "Tablet\u{202e}".into() })
            .unwrap();
        c.family.revoke(&other.fingerprint(), &c.admin()).unwrap();
        assert!(c.family.revoke(&other.fingerprint(), &c.admin()).is_err(), "revogar duas vezes");
        assert!(c.family.revoke(&[9; 32], &c.admin()).is_err(), "a non-member");
        c.family.change_validity(Some(365), &c.admin()).unwrap();
        assert!(c.family.change_validity(Some(7), &c.admin()).is_err(), "a validity that does not exist");
        let p = c.panel();
        assert_eq!(p.members.len(), 1);
        assert_eq!(p.revoked.len(), 1);
        // The name comes out cleaned, without the character that flips the text.
        assert!(!p.revoked[0].name.contains('\u{202e}'));
        assert_eq!(p.validity, Some(365));
        assert_eq!(p.log[0].action, "validade");
        assert_eq!(p.log[0].target, "365");
        assert_eq!(p.log[1].action, "revogar");
    }

    #[test]
    fn remove_and_cancel_through_the_panel() {
        let c = Home::new("retirar");
        // A second admin, appointed by the root in another data folder.
        let other = c.dir.join("outro");
        std::fs::create_dir_all(&other).unwrap();
        c.family
            .appoint_this(
                &c.root,
                &Identity::generate("Outro").public(),
                &other.join("administracao"),
            )
            .unwrap();
        assert!(
            c.family
                .appoint_this(&c.root, &Identity::generate("Outro").public(), &c.admin())
                .is_err(),
            "already an admin"
        );
        let p = c.panel();
        assert_eq!(p.admins.len(), 2);
        let target_admin: Key = hex::decode(&p.admins.iter().find(|a| !a.this_one).unwrap().key).unwrap().try_into().unwrap();

        // A request, waiting; the target cancels it.
        c.family.remove(&target_admin, None, &c.admin()).unwrap();
        let p = c.panel();
        assert_eq!(p.requests.len(), 1);
        assert!(p.requests[0].hours_left.is_some_and(|h| h == 48));
        assert!(!p.requests[0].against_me);
        let seen_by_target = c.family.panel(&other.join("administracao"), &c.me).unwrap();
        assert!(seen_by_target.requests[0].against_me);
        assert_eq!(c.family.cancel_requests(&[0; 32], None, &other.join("administracao")).unwrap(), 1);
        assert!(c.panel().requests[0].cancelled);

        // Another request, which the root cancels (the target need not be there).
        c.family.remove(&target_admin, None, &c.admin()).unwrap();
        assert_eq!(c.family.cancel_requests(&target_admin, Some(&c.root), &c.admin()).unwrap(), 1);
        assert!(c.panel().requests.iter().all(|x| x.cancelled));
        assert_eq!(c.panel().admins.len(), 2);

        // With the root, immediately.
        c.family.remove(&target_admin, Some(&c.root), &c.admin()).unwrap();
        assert_eq!(c.panel().admins.len(), 1);
        assert_eq!(c.panel().log[0].action, "retirar");
    }

    #[test]
    fn appoint_that_does_not_save_the_list_leaves_no_orphan_key() {
        let c = Home::new("orfa");
        // A broken entry in the file: the list is not saved over.
        let path = c.dir.join("familia.json");
        let mut g: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        // The enrollment (breaking the appointment would leave no family, and the
        // error would be a different one).
        let i = g["lista"]["atos"]
            .as_array()
            .unwrap()
            .iter()
            .position(|a| a["corpo"].as_str().unwrap().contains("\"inscrever\""))
            .unwrap();
        let signature = g["lista"]["atos"][i]["assinatura"].as_str().unwrap().to_string();
        let swapped = format!("{}{}", if signature.starts_with('0') { '1' } else { '0' }, &signature[1..]);
        g["lista"]["atos"][i]["assinatura"] = swapped.into();
        std::fs::write(&path, serde_json::to_vec(&g).unwrap()).unwrap();
        let family = Family::load(path);
        assert!(family.problem().is_some_and(|p| p.contains("não valem")));
        let other = c.dir.join("outro-administracao");
        assert!(
            family
                .appoint_this(&c.root, &Identity::generate("Outro").public(), &other)
                .is_err()
        );
        assert!(!other.exists(), "a key the list does not have was left");
    }

    /// The other side of D5: the list saves, the key does not. An admin without
    /// a key is left in the list, which the root removes, and the error says how.
    #[test]
    fn appoint_that_does_not_save_the_key_says_how_to_recover() {
        let c = Home::new("chave-falha");
        // A folder in place of the key file: saving fails.
        let other = c.dir.join("outra-administracao");
        std::fs::create_dir_all(other.join("x")).unwrap();
        let error = c
            .family
            .appoint_this(&c.root, &Identity::generate("Outro").public(), &other)
            .unwrap_err()
            .to_string();
        assert!(error.contains("retira-o com a raiz"), "{error}");
        assert_eq!(c.panel().admins.len(), 2, "the appointment stayed in the list");
    }

    #[test]
    fn the_root_only_counts_if_it_is_this_familys() {
        let c = Home::new("raiz");
        let paper = root::to_paper(&c.root).join(" ");
        assert!(c.family.root_from_paper(&paper).is_ok());
        let other = root::to_paper(&FamilyKey::generate()).join(" ");
        assert!(c.family.root_from_paper(&other).unwrap_err().to_string().contains("outra família"));
        let file = root::encrypt(&c.root, "uma frase qualquer de teste");
        assert!(c.family.root_from_file(&file, "uma frase qualquer de teste").is_ok());
        assert!(c.family.root_from_file(&file, "errada").is_err());
        let foreign = root::encrypt(&FamilyKey::generate(), "x");
        assert!(c.family.verify_root_file(&foreign).is_err());
    }

    #[test]
    fn reading_the_root_file_has_a_limit() {
        assert!(read_root_from(&[0u8; root::MAX_FILE][..]).is_ok());
        assert!(read_root_from(&[0u8; root::MAX_FILE + 1][..]).is_err());
        assert!(read_root_file(&std::env::temp_dir()).is_err(), "a folder");
    }
}
