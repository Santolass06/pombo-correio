use std::{path::Path, time::Duration};

use anyhow::{Context, Result, bail};
use pombo_correio_core::{
    family::{Action, Asked, Key, FamilyKey, Fingerprint, List, Membership, Named, RelayPlace},
    identity::{Identity, PublicIdentity},
    root,
};
use serde::Serialize;

use crate::{
    family::{Family, load_admin_key, save_admin_key},
    displayable,
};

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct AdminView {
    pub key: String,
    pub name: String,
    pub this_one: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct RequestView {
    pub id: String,
    pub asked: AskedView,
    pub days: Option<u32>,
    pub can_stop: bool,
    pub author: String,
    pub target_admin: String,
    pub name: String,
    pub cancelled: bool,
    pub not_applicable: bool,
    pub hours_left: Option<u64>,
    pub against_me: bool,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AskedView {
    Removal,
    Promotion,
    Naming,
    TakingOver,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct SubstituteView {
    pub name: String,
    pub days: u32,
    pub this_one: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct AskerView {
    pub fingerprint: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Device {
    pub fingerprint: String,
    pub name: String,
    pub this_one: bool,
    pub admin_of: Option<String>,
    pub suspended: Option<SuspendedView>,
    pub let_in_by: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct SuspendedView {
    pub by: Vec<Option<String>>,
    pub since: u64,
    pub can_lift: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct LogLine {
    pub when: u64,
    pub author: Option<String>,
    pub action: LogAction,
    pub target: String,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct RelayView {
    pub address: String,
    pub safety_number: String,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Panel {
    pub family: String,
    pub days_left: Option<u64>,
    pub expired: bool,
    pub validity: Option<u32>,
    pub relay: Option<RelayView>,
    pub code_for_relay: String,
    pub admins: Vec<AdminView>,
    pub standby: Vec<AdminView>,
    pub requests: Vec<RequestView>,
    pub substitute: Option<SubstituteView>,
    pub asks: Vec<AskerView>,
    pub i_may_ask: bool,
    pub i_may_take_over: bool,
    pub expires_soon: bool,
    pub members: Vec<Device>,
    pub members_total: usize,
    pub revoked: Vec<Device>,
    pub revoked_total: usize,
    pub unknown: bool,
    pub log: Vec<LogLine>,
    pub log_total: usize,
    pub i_administer: bool,
    pub i_may_suspend: bool,
    pub i_may_let_in: bool,
    pub members_suspend: bool,
}

const DAY: u64 = 24 * 60 * 60;
const EXPIRES_SOON: Duration = Duration::from_secs(21 * DAY);

pub const LOG_LINES: usize = 200;

pub const MAX_MEMBERS: usize = 500;

pub(crate) const MAX_WHEN: u64 = 253_402_300_799;

pub fn read_root_from(reader: impl std::io::Read) -> Result<Vec<u8>> {
    use std::io::Read;
    let mut bytes = Vec::new();
    reader.take(root::MAX_FILE as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > root::MAX_FILE {
        bail!("not a root file (too large)");
    }
    Ok(bytes)
}

pub fn read_root_file(path: &Path) -> Result<Vec<u8>> {
    let file = pombo_correio_core::regular::open(path).with_context(|| format!("could not open {}", path.display()))?;
    read_root_from(file).with_context(|| path.display().to_string())
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum LogAction {
    Appoint,
    Enroll,
    Revoke,
    Validity,
    Relay,
    Remove,
    RequestRemoval,
    CancelRemoval,
    Presence,
    MembersSuspend,
    Standing,
    Promote,
    Substitute,
    TakeOver,
    HandOver,
    Unknown,
}

fn action_name(action: &Action) -> LogAction {
    match action {
        Action::Appoint { .. } => LogAction::Appoint,
        Action::Enroll { .. } => LogAction::Enroll,
        Action::Revoke { .. } => LogAction::Revoke,
        Action::Validity { .. } => LogAction::Validity,
        Action::Relay { .. } => LogAction::Relay,
        Action::Remove { .. } => LogAction::Remove,
        Action::RequestRemoval { .. } => LogAction::RequestRemoval,
        Action::CancelRemoval { .. } => LogAction::CancelRemoval,
        Action::Presence => LogAction::Presence,
        Action::MembersSuspend { .. } => LogAction::MembersSuspend,
        Action::Standing(_) => LogAction::Standing,
        Action::Promote { .. } => LogAction::Promote,
        Action::Substitute { .. } => LogAction::Substitute,
        Action::TakeOver { .. } => LogAction::TakeOver,
        Action::HandOver { .. } => LogAction::HandOver,
        Action::Unknown => LogAction::Unknown,
    }
}

fn admin_names(list: &List) -> std::collections::BTreeMap<Key, String> {
    list
        .log()
        .into_iter()
        .filter_map(|e| match &e.action {
            Action::Appoint { admin, name, .. } => Some((*admin, displayable(name))),
            _ => None,
        })
        .collect()
}

impl Family {
    pub fn my_key(&self, admin_path: &Path) -> Option<FamilyKey> {
        load_admin_key(admin_path, &self.list()?.root())
    }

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
        let all_requests = list.requests(&matured);
        let i_administer = mine.is_some_and(|k| in_office.contains_key(&k));
        let requests = all_requests
            .iter()
            .filter(|p| p.asked == Asked::Removal || !(p.cancelled || matured.contains(&p.id) || in_office.contains_key(&p.admin)))
            .map(|p| {
                let has_matured = matured.contains(&p.id);
                let target_in_office = in_office.contains_key(&p.admin);
                let not_applicable = p.asked == Asked::Removal
                    && !p.cancelled
                    && if has_matured {
                        target_in_office
                    } else {
                        !target_in_office || !in_office.contains_key(&p.author) || in_office.len() < 2
                    };
                let missing = if p.cancelled || not_applicable { None } else { self.missing(&p.id).filter(|f| !f.is_zero()) };
                RequestView {
                    id: hex::encode(p.id),
                    asked: match p.asked {
                        Asked::Removal => AskedView::Removal,
                        Asked::Promotion => AskedView::Promotion,
                        Asked::Naming { .. } => AskedView::Naming,
                        Asked::TakingOver => AskedView::TakingOver,
                    },
                    days: if let Asked::Naming { days } = p.asked { Some(days) } else { None },
                    can_stop: p.asked != Asked::Removal && i_administer,
                    author: name_of(&p.author),
                    target_admin: hex::encode(p.admin),
                    name: displayable(&p.name),
                    cancelled: p.cancelled,
                    not_applicable,
                    hours_left: missing.map(|f| f.as_secs().div_ceil(3600)),
                    against_me: p.asked == Asked::Removal && !p.cancelled && !not_applicable && Some(p.admin) == mine,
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
        let all_members = list.members(&matured);
        let roll = list.roll(&matured);
        let suspended = list.suspended(&matured);
        let i_am_suspended = suspended.iter().any(|s| s.suspension.device == this_one);
        let from_an_admins_device = admin_of.contains_key(&this_one);
        let suspended_view = |i: &Fingerprint| {
            let on_it: Vec<_> = suspended.iter().filter(|s| s.suspension.device == *i).collect();
            Some(SuspendedView {
                since: on_it.iter().map(|s| s.suspension.when.min(MAX_WHEN)).min()?,
                can_lift: !i_am_suspended && (from_an_admins_device || on_it.iter().all(|s| s.by == Some(this_one))),
                by: on_it.iter().map(|s| Some(all_members.get(&s.by?).map_or_default(|n| displayable(n)))).collect(),
            })
        };
        let device = |i: &Fingerprint, name: &str| Device {
            fingerprint: hex::encode(i),
            name: displayable(name),
            this_one: *i == this_one,
            admin_of: admin_of.get(i).cloned(),
            suspended: suspended_view(i),
            let_in_by: roll.brought.get(i).map(|(_, by)| all_members.get(by).map_or_default(|n| displayable(n))),
        };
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
        let visible: Vec<_> = entries.iter().rev().filter(|e| !matches!(e.action, Action::Presence | Action::Standing(_))).collect();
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
                    | Action::RequestRemoval { name, .. }
                    | Action::Promote { name, .. }
                    | Action::Substitute { who: Some(Named { name, .. }), .. } => displayable(name),
                    Action::Substitute { who: None, .. } => "none".into(),
                    Action::TakeOver { naming } | Action::HandOver { naming } => request_name.get(naming).cloned().unwrap_or_default(),
                    Action::Validity { days } => days.map_or_else(|| "never".into(), |d| d.to_string()),
                    Action::Relay { relay } => relay.as_ref().map_or_else(|| "none".into(), |place| displayable(place.shown())),
                    Action::CancelRemoval { request } => request_name.get(request).cloned().unwrap_or_default(),
                    Action::MembersSuspend { on } => if *on { "on" } else { "off" }.into(),
                    Action::Presence | Action::Standing(_) | Action::Unknown => String::new(),
                };
                LogLine { when: e.when.min(MAX_WHEN), author, action: action_name(&e.action), target }
            })
            .collect();
        let remaining = self.remaining();
        let substitute = list.substitute(&matured);
        let i_am_the_substitute = substitute.as_ref().is_some_and(|s| Some(s.who.admin) == mine);
        let i_asked = list.standing_of(me.verifying.hash()).is_some_and(|s| s.asks.is_some() && s.asks == mine);
        let coming = mine.is_some_and(|k| list.may_come_to_lead(&k, &matured));
        let already_asked = |asked| all_requests.iter().any(|r| r.asked == asked && Some(r.author) == mine && !r.cancelled);
        Some(Panel {
            family: hex::encode(&list.root()[..8]),
            days_left: remaining.map(|r| r.as_secs().div_ceil(DAY)),
            expired: self.expired(),
            validity: list.validity_days(&matured),
            code_for_relay: hex::encode(list.root()),
            relay: list.relay(&matured).map(|place| RelayView {
                address: displayable(place.shown()),
                safety_number: pombo_correio_core::identity::safety_number_of(&place.fingerprint),
            }),
            i_administer,
            substitute: substitute.map(|s| SubstituteView { name: displayable(&s.who.name), days: s.days, this_one: i_am_the_substitute }),
            asks: list.asks(&matured).into_iter().map(|a| AskerView { fingerprint: hex::encode(a.device), name: displayable(&a.name) }).collect(),
            i_may_ask: !i_administer && !i_am_suspended && roll.full(&this_one) && !(i_asked || coming),
            i_may_take_over: i_am_the_substitute && !i_administer && !i_am_suspended && !already_asked(Asked::TakingOver),
            expires_soon: !self.expired() && remaining.is_some_and(|r| r <= EXPIRES_SOON),
            i_may_suspend: !i_am_suspended && list.may_suspend(&this_one, &matured),
            i_may_let_in: !i_am_suspended && roll.full(&this_one),
            members_suspend: list.members_suspend(&matured),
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

    pub fn root_from_paper(&self, code: &str) -> Result<FamilyKey> {
        let key = root::from_paper(code)?;
        if !self.is_root(&key.public()) {
            bail!("it is a valid root, but of another family");
        }
        Ok(key)
    }

    pub fn verify_root_file(&self, bytes: &[u8]) -> Result<()> {
        if !self.is_root(&root::root_from_file(bytes)?) {
            bail!("that file is the root of another family");
        }
        Ok(())
    }

    pub fn root_from_file(&self, bytes: &[u8], password: &str) -> Result<FamilyKey> {
        self.verify_root_file(bytes)?;
        Ok(root::decrypt(bytes, password)?)
    }

    fn key_of_admin(&self, admin_path: &Path) -> Result<FamilyKey> {
        self.my_key(admin_path).context("this device has no admin key for this family")
    }

    pub fn appoint_this(
        &self,
        root: &FamilyKey,
        me: &PublicIdentity,
        admin_path: &Path,
    ) -> Result<()> {
        let name = me.label.as_str();
        let list = self
            .list()
            .context("this device is not in any family")?;
        let matured = self.matured();
        if self.my_key(admin_path).is_some_and(|k| list.admins(&matured).contains_key(&k.public())) {
            bail!("this device is already an admin");
        }
        let new = FamilyKey::generate();
        let action = Action::Appoint {
            admin: new.public(),
            name: displayable(name),
            device: Some(me.fingerprint()),
        };
        if let Some(why) = list.why_not(&root.public(), &action, &matured) {
            bail!("{why}");
        }
        self.sign(root, action)?;
        save_admin_key(admin_path, &list.root(), &new)
            .context("this device was appointed, but the key was not saved; remove it with the root and appoint it again")
    }

    pub fn remove(&self, admin: &Key, root: Option<&FamilyKey>, admin_path: &Path) -> Result<()> {
        let list = self.list().context("this device is not in any family")?;
        let matured = self.matured();
        let mut candidates = list.admins(&matured);
        if root.is_some() {
            candidates.extend(list.standby(&matured));
        }
        let name = candidates.remove(admin).context("not an admin")?;
        let keep = list.entries_of(admin);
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

    pub fn cancel_requests(&self, target_admin: &Key, root: Option<&FamilyKey>, admin_path: &Path) -> Result<usize> {
        let list = self.list().context("this device is not in any family")?;
        let (key, target_admin) = match root {
            Some(root) => (FamilyKey::from_bytes(root.bytes()), *target_admin),
            None => {
                let me = self.key_of_admin(admin_path)?;
                let k = me.public();
                (me, k)
            }
        };
        let open_ones: Vec<_> =
            list.requests(&self.matured()).into_iter().filter(|p| p.asked == Asked::Removal && !p.cancelled && p.admin == target_admin).collect();
        for p in &open_ones {
            self.sign(&key, Action::CancelRemoval { request: p.id })?;
        }
        Ok(open_ones.len())
    }

    pub fn open_plans(&self) -> Vec<pombo_correio_core::family::Request> {
        let matured = self.matured();
        let requests = self.list().map_or_default(|l| l.requests(&matured));
        requests.into_iter().filter(|r| r.asked != Asked::Removal && !r.cancelled && !matured.contains(&r.id)).collect()
    }

    pub fn stop(&self, request: &Key, admin_path: &Path) -> Result<()> {
        self.sign(&self.key_of_admin(admin_path)?, Action::CancelRemoval { request: *request })
    }

    pub fn stop_by_name(&self, name: &str, admin_path: &Path) -> Result<()> {
        let open: Vec<(String, String)> = self.open_plans().iter().map(|r| (hex::encode(r.id), displayable(&r.name))).collect();
        self.stop(&from_hex(&choose(open.iter().map(|(i, n)| (i.as_str(), n.as_str())), name, "request for")?), admin_path)
    }

    pub fn ask_to_be_admin(&self, me: &Identity, admin_path: &Path) -> Result<()> {
        let list = self.list().context("this device is not in any family")?;
        let matured = self.matured();
        let kept = self.my_key(admin_path);
        if kept.as_ref().is_some_and(|k| list.admins(&matured).contains_key(&k.public())) {
            bail!("this device is already an admin");
        }
        let kept = kept.filter(|k| !list.removed_for_good(&k.public()));
        let new = kept.is_none();
        let key = kept.unwrap_or_else(FamilyKey::generate);
        let act = list.asking(&me.public(), key.public(), &matured).map_err(anyhow::Error::msg)?;
        if new {
            save_admin_key(admin_path, &list.root(), &key)?;
        }
        self.sign(&FamilyKey::of_device(me), act)
    }

    fn who_asked(&self, device: &Fingerprint) -> Result<Named> {
        let list = self.list().context("this device is not in any family")?;
        let matured = self.matured();
        let named = list.substitute(&matured).map(|s| s.who);
        list.asks(&matured).into_iter().chain(named).find(|a| a.device == *device).context("that device has not asked to be an admin")
    }

    pub fn promote(&self, device: &Fingerprint, admin_path: &Path) -> Result<()> {
        let Named { admin, name, device } = self.who_asked(device)?;
        self.sign(&self.key_of_admin(admin_path)?, Action::Promote { admin, name, device })
    }

    pub fn name_substitute(&self, chosen: Option<(Fingerprint, u32)>, admin_path: &Path) -> Result<()> {
        let action = match chosen {
            Some((device, days)) => Action::Substitute { who: Some(self.who_asked(&device)?), days },
            None => Action::Substitute { who: None, days: pombo_correio_core::family::DAYS_BY_DEFAULT },
        };
        self.sign(&self.key_of_admin(admin_path)?, action)
    }

    pub fn take_over(&self, admin_path: &Path) -> Result<()> {
        let list = self.list().context("this device is not in any family")?;
        let (Some(key), Some(s)) = (self.my_key(admin_path), list.substitute(&self.matured())) else {
            bail!("this device is not the family's substitute")
        };
        self.sign(&key, Action::TakeOver { naming: s.naming })
    }

    pub fn hand_over(&self, root: Option<&FamilyKey>, admin_path: &Path) -> Result<()> {
        let list = self.list().context("this device is not in any family")?;
        let matured = self.matured();
        let on_its_way = |r: &pombo_correio_core::family::Request| matches!(r.asked, Asked::Naming { .. }) && !r.cancelled;
        let naming = match (list.substitute(&matured), root) {
            (Some(s), _) => s.naming,
            (None, Some(_)) => list.requests(&matured).into_iter().rev().find(on_its_way).context("the family has no substitute")?.id,
            (None, None) => bail!("the family has no substitute"),
        };
        match root {
            Some(root) => self.sign(root, Action::HandOver { naming }),
            None => self.sign(&self.key_of_admin(admin_path)?, Action::HandOver { naming }),
        }
    }

    pub fn revoke(&self, fingerprint: &Fingerprint, admin_path: &Path) -> Result<()> {
        let list = self.list().context("this device is not in any family")?;
        let matured = self.matured();
        let name = match (list.membership(fingerprint, &matured), list.members(&matured).remove(fingerprint)) {
            (Membership::Revoked, _) => String::new(),
            (_, Some(name)) => name,
            (_, None) => bail!("not a member of this family"),
        };
        let me = self.key_of_admin(admin_path)?;
        self.sign(&me, Action::Revoke { fingerprint: *fingerprint, name })
    }

    pub fn revoke_by_name(&self, name: &str, admin_path: &Path) -> Result<()> {
        self.revoke(&self.member_named(name)?, admin_path)
    }

    pub fn member_named(&self, name: &str) -> Result<Fingerprint> {
        let list = self.list().context("this device is not in any family")?;
        let members: Vec<(String, String)> =
            list.members(&self.matured()).into_iter().map(|(i, n)| (hex::encode(i), displayable(&n))).collect();
        let fingerprint = choose(members.iter().map(|(i, n)| (i.as_str(), n.as_str())), name, "member")?;
        Ok(from_hex(&fingerprint))
    }

    pub fn approve(&self, device: Fingerprint, admin_path: &Path) -> Result<()> {
        let list = self.list().context("this device is not in any family")?;
        let (name, _) = list.roll(&self.matured()).brought.remove(&device).context("that device is not waiting for an admin")?;
        self.sign(&self.key_of_admin(admin_path)?, Action::Enroll { fingerprint: device, name })
    }

    pub fn suspend(&self, me: &Identity, device: Fingerprint) -> Result<()> {
        let list = self.list().context("this device is not in any family")?;
        let act = list.suspending(Some(&me.public()), device, crate::family::clock(), &self.matured()).map_err(anyhow::Error::msg)?;
        self.sign(&FamilyKey::of_device(me), act)
    }

    pub fn lift(&self, me: &Identity, device: Fingerprint) -> Result<()> {
        let list = self.list().context("this device is not in any family")?;
        let act = list.lifting(Some(&me.public()), device, &self.matured()).map_err(anyhow::Error::msg)?;
        self.sign(&FamilyKey::of_device(me), act)
    }

    pub fn lift_with_root(&self, root: &FamilyKey, device: Fingerprint) -> Result<()> {
        let list = self.list().context("this device is not in any family")?;
        let act = list.lifting(None, device, &self.matured()).map_err(anyhow::Error::msg)?;
        self.sign(root, act)
    }

    pub fn let_members_suspend(&self, on: bool, admin_path: &Path) -> Result<()> {
        let me = self.key_of_admin(admin_path)?;
        self.sign(&me, Action::MembersSuspend { on })
    }

    pub fn change_validity(&self, days: Option<u32>, admin_path: &Path) -> Result<()> {
        let me = self.key_of_admin(admin_path)?;
        self.sign(&me, Action::Validity { days })
    }

    pub fn use_relay(&self, relay: Option<&crate::relay_link::Found>, admin_path: &Path) -> Result<()> {
        let me = self.key_of_admin(admin_path)?;
        let relay = relay.map(|found| RelayPlace {
            fingerprint: found.at.fingerprint,
            address: found.at.address.to_string(),
            domain: found.domain.clone(),
        });
        self.sign(&me, Action::Relay { relay })
    }
}

fn from_hex(text: &str) -> Key {
    hex::decode(text).ok().and_then(|v| v.try_into().ok()).expect("hexadecimal from the list")
}

pub fn choose<'a>(candidates: impl Iterator<Item = (&'a str, &'a str)>, name: &str, what: &str) -> Result<String> {
    let name_hex = name.to_ascii_lowercase();
    let found: Vec<&str> = candidates
        .filter(|(key, n)| *n == name || (name.len() >= 4 && key.starts_with(&name_hex)))
        .map(|(key, _)| key)
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
    match found.as_slice() {
        [one] => Ok((*one).to_string()),
        [] => bail!("there is no {what} «{}»", displayable(name)),
        _ => bail!("there is more than one «{}»: use the start of the fingerprint or of the key", displayable(name)),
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
            let me = Identity::generate("Laptop").public();
            let family = Family::load(dir.join("family.json"));
            let founding = Founding::new(&me).unwrap();
            let root = FamilyKey::from_bytes(founding.root().bytes());
            family.create(founding, &dir.join("admin-key")).unwrap();
            Self { dir, family, root, me }
        }

        fn admin(&self) -> std::path::PathBuf {
            self.dir.join("admin-key")
        }

        fn panel(&self) -> Panel {
            self.family.panel(&self.admin(), &self.me).unwrap()
        }
    }

    #[test]
    fn the_same_target_in_separate_requests_is_one() {
        let candidates = [("aaaa1111", "Tablet"), ("bbbb2222", "Telefone"), ("aaaa1111", "Tablet")];
        assert_eq!(choose(candidates.into_iter(), "Tablet", "thing").unwrap(), "aaaa1111");
        assert_eq!(choose(candidates.into_iter(), "BBBB", "thing").unwrap(), "bbbb2222");
        let short = choose(candidates.into_iter(), "bbb", "thing").unwrap_err().to_string();
        assert!(short.contains("there is no thing"), "fewer than 4 digits: {short}");
    }

    #[test]
    fn a_large_or_hostile_list_does_not_freeze_or_break_the_panel() {
        let home = Home::new("large");
        let key = home.family.my_key(&home.admin()).unwrap();
        let mut l = home.family.list().unwrap();
        let revocations = u32::try_from(pombo_correio_core::family::MAX_ENTRIES - l.len() - 1).unwrap();
        for i in 0..revocations {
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
        assert_eq!(p.revoked_total, revocations as usize);
        assert_eq!(p.log.len(), LOG_LINES);
        assert_eq!(p.log_total, pombo_correio_core::family::MAX_ENTRIES);
        assert_eq!(p.log[0].when, MAX_WHEN);
    }

    #[test]
    fn a_request_that_can_no_longer_count_is_shown() {
        let home = Home::new("not-applicable");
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

    #[test]
    fn with_three_admins_a_request_counts_until_its_author_or_its_target_leaves() {
        let appoint = |home: &Home| {
            let (b, c) = (FamilyKey::generate(), FamilyKey::generate());
            for (k, name) in [(&b, "B"), (&c, "C")] {
                home.family.sign(&home.root, Action::Appoint { admin: k.public(), name: name.into(), device: None }).unwrap();
            }
            let a = home.family.my_key(&home.admin()).unwrap().public();
            home.family.sign(&b, Action::RequestRemoval { admin: a, name: "A".into(), keep: vec![] }).unwrap();
            (a, b)
        };
        let remove = |home: &Home, admin: Key| {
            home.family.sign(&home.root, Action::Remove { admin, name: "x".into(), keep: vec![] }).unwrap();
        };
        let home = Home::new("three-author");
        let (_, b) = appoint(&home);
        let p = home.panel();
        assert!(!p.requests[0].not_applicable, "a request among three admins did not count");
        assert_eq!(p.requests[0].author, "B");
        let mut names: Vec<_> = p.admins.iter().map(|a| a.name.as_str()).collect();
        names.sort_unstable();
        assert_eq!(names, ["B", "C", "Laptop"]);
        remove(&home, b.public());
        assert!(home.panel().requests[0].not_applicable, "its author left and it still counted");
        let home = Home::new("three-target");
        let (a, _) = appoint(&home);
        remove(&home, a);
        assert!(home.panel().requests[0].not_applicable, "its target left and it still counted");
    }

    #[test]
    fn the_panel_says_which_device_administers_and_caps_the_members() {
        let home = Home::new("administra");
        let p = home.panel();
        let me = p.members.iter().find(|m| m.this_one).unwrap();
        assert_eq!(me.admin_of.as_deref(), Some("Laptop"));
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
        assert!(p.members[0].this_one, "this device comes first");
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
        let c = Home::new("new");
        let p = c.panel();
        assert!(p.i_administer);
        assert_eq!(p.admins.len(), 1);
        assert!(p.admins[0].this_one);
        assert_eq!(p.members.len(), 1);
        assert!(p.members[0].this_one);
        assert_eq!(p.validity, Some(90));
        assert_eq!(p.days_left, Some(90));
        let actions: Vec<_> = p.log.iter().map(|l| (l.action, l.author.is_none())).collect();
        assert_eq!(actions, [(LogAction::Enroll, false), (LogAction::Appoint, true)]);
    }

    #[test]
    fn the_relay_the_admin_chooses_is_the_familys_until_taken_away() {
        let c = Home::new("relay");
        let identity = Identity::generate("relay").public();
        let at = crate::relayed::RelayAt { address: "192.0.2.1:53912".parse().unwrap(), fingerprint: identity.fingerprint() };
        let found = crate::relay_link::Found { at, domain: None, identity };
        c.family.use_relay(Some(&found), &c.admin()).unwrap();
        assert_eq!(c.family.relay(), Some(at));
        c.family.use_relay(None, &c.admin()).unwrap();
        assert_eq!(c.family.relay(), None);
    }

    #[test]
    fn revoke_and_validity_show_in_the_panel_and_the_log() {
        let c = Home::new("revoke");
        let other = Identity::generate("Tablet").public();
        let me = c.family.my_key(&c.admin()).unwrap();
        c.family
            .sign(&me, Action::Enroll { fingerprint: other.fingerprint(), name: "Tablet\u{202e}".into() })
            .unwrap();
        c.family.revoke(&other.fingerprint(), &c.admin()).unwrap();
        assert!(c.family.revoke(&other.fingerprint(), &c.admin()).is_err(), "revoked twice");
        assert!(c.family.revoke(&[9; 32], &c.admin()).is_err(), "a non-member");
        c.family.change_validity(Some(365), &c.admin()).unwrap();
        assert!(c.family.change_validity(Some(7), &c.admin()).is_err(), "a validity that does not exist");
        let p = c.panel();
        assert_eq!(p.members.len(), 1);
        assert_eq!(p.revoked.len(), 1);
        assert!(!p.revoked[0].name.contains('\u{202e}'));
        assert_eq!(p.validity, Some(365));
        assert_eq!(p.log[0].action, LogAction::Validity);
        assert_eq!(p.log[0].target, "365");
        assert_eq!(p.log[1].action, LogAction::Revoke);
    }

    #[test]
    fn a_member_is_revoked_by_its_name() {
        let c = Home::new("revoke-by-name");
        let tablet = Identity::generate("Tablet").public();
        let me = c.family.my_key(&c.admin()).unwrap();
        c.family.sign(&me, Action::Enroll { fingerprint: tablet.fingerprint(), name: "Tablet".into() }).unwrap();
        assert!(c.family.revoke_by_name("Phone", &c.admin()).is_err());
        c.family.revoke_by_name("Tablet", &c.admin()).unwrap();
        assert_eq!(c.family.membership(&tablet).unwrap(), Membership::Revoked);
    }

    #[test]
    fn a_suspension_shows_in_the_panel_with_who_made_it_and_is_lifted() {
        let c = Home::new("suspend");
        let (laptop, tablet) = (Identity::generate("Other laptop"), Identity::generate("Tablet"));
        let me = c.family.my_key(&c.admin()).unwrap();
        for d in [&laptop, &tablet] {
            c.family.sign(&me, Action::Enroll { fingerprint: d.public().fingerprint(), name: d.label() }).unwrap();
        }
        let device = tablet.public().fingerprint();
        let shown = |p: Panel| p.members.into_iter().find(|m| m.name == "Tablet").unwrap().suspended;
        assert!(c.panel().i_may_suspend && c.panel().i_may_let_in);
        assert_eq!(shown(c.panel()), None);
        c.family.sign(&c.root, c.family.list().unwrap().suspending(None, device, 7, &c.family.matured()).unwrap()).unwrap();
        assert_eq!(c.family.membership(&tablet.public()).unwrap(), Membership::Suspended);
        assert_eq!(shown(c.panel()), Some(SuspendedView { by: vec![None], since: 7, can_lift: true }));
        let theirs = c.family.panel(&c.admin(), &laptop.public()).unwrap();
        assert!(!shown(theirs).unwrap().can_lift, "a member may not lift what the root suspended");
        assert!(!c.family.panel(&c.admin(), &tablet.public()).unwrap().i_may_suspend);
        c.family.lift_with_root(&c.root, device).unwrap();
        assert_eq!(shown(c.panel()), None);
        c.family.let_members_suspend(false, &c.admin()).unwrap();
        let p = c.panel();
        assert!(!p.members_suspend);
        assert_eq!((p.log[0].action, p.log[0].target.as_str()), (LogAction::MembersSuspend, "off"));
    }

    #[test]
    fn a_newcomer_shows_who_let_it_in_and_waits_until_an_admin_approves_it() {
        let c = Home::new("let-in");
        let (laptop, new) = (Identity::generate("Other laptop"), Identity::generate("New"));
        let (me, device) = (c.family.my_key(&c.admin()).unwrap(), new.public().fingerprint());
        c.family.sign(&me, Action::Enroll { fingerprint: laptop.public().fingerprint(), name: laptop.label() }).unwrap();
        let act = c.family.list().unwrap().bringing(&laptop.public(), device, "New", 7, &c.family.matured()).unwrap();
        c.family.sign(&FamilyKey::of_device(&laptop), act).unwrap();
        let shown = || c.panel().members.into_iter().find(|m| m.name == "New").unwrap().let_in_by;
        assert_eq!(shown().as_deref(), Some("Other laptop"));
        let theirs = |d: &Identity| c.family.panel(&c.admin(), &d.public()).unwrap();
        assert!(!theirs(&new).i_may_suspend && !theirs(&new).i_may_let_in && theirs(&laptop).i_may_let_in);
        assert!(c.family.suspend(&new, laptop.public().fingerprint()).unwrap_err().to_string().contains("48 hours"));
        c.family.approve(device, &c.admin()).unwrap();
        assert_eq!(shown(), None);
        assert!(theirs(&new).i_may_suspend && theirs(&new).i_may_let_in);
        assert!(c.family.approve(device, &c.admin()).is_err());
    }

    #[test]
    fn a_suspended_member_can_still_be_revoked() {
        let c = Home::new("suspended-revoked");
        let tablet = Identity::generate("Tablet");
        let (me, device) = (c.family.my_key(&c.admin()).unwrap(), tablet.public().fingerprint());
        c.family.sign(&me, Action::Enroll { fingerprint: device, name: "Tablet".into() }).unwrap();
        c.family.sign(&c.root, c.family.list().unwrap().suspending(None, device, 7, &c.family.matured()).unwrap()).unwrap();
        c.family.revoke_by_name("Tablet", &c.admin()).unwrap();
        assert_eq!(c.family.membership(&tablet.public()).unwrap(), Membership::Revoked);
    }

    #[test]
    fn remove_and_cancel_through_the_panel() {
        let c = Home::new("retirar");
        let other = c.dir.join("other");
        std::fs::create_dir_all(&other).unwrap();
        c.family
            .appoint_this(
                &c.root,
                &Identity::generate("Other").public(),
                &other.join("admin-key"),
            )
            .unwrap();
        assert!(
            c.family
                .appoint_this(&c.root, &Identity::generate("Other").public(), &c.admin())
                .is_err(),
            "already an admin"
        );
        let p = c.panel();
        assert_eq!(p.admins.len(), 2);
        let target_admin: Key = hex::decode(&p.admins.iter().find(|a| !a.this_one).unwrap().key).unwrap().try_into().unwrap();

        c.family.remove(&target_admin, None, &c.admin()).unwrap();
        let p = c.panel();
        assert_eq!(p.requests.len(), 1);
        assert!(p.requests[0].hours_left.is_some_and(|h| h == 48));
        assert!(!p.requests[0].against_me);
        let seen_by_target = c.family.panel(&other.join("admin-key"), &c.me).unwrap();
        assert!(seen_by_target.requests[0].against_me);
        assert_eq!(c.family.cancel_requests(&[0; 32], None, &other.join("admin-key")).unwrap(), 1);
        assert!(c.panel().requests[0].cancelled);

        c.family.remove(&target_admin, None, &c.admin()).unwrap();
        assert_eq!(c.family.cancel_requests(&target_admin, Some(&c.root), &c.admin()).unwrap(), 1);
        assert!(c.panel().requests.iter().all(|x| x.cancelled));
        assert_eq!(c.panel().admins.len(), 2);

        c.family.remove(&target_admin, Some(&c.root), &c.admin()).unwrap();
        assert_eq!(c.panel().admins.len(), 1);
        assert_eq!(c.panel().log[0].action, LogAction::Remove);
    }

    #[test]
    fn appoint_that_does_not_save_the_list_leaves_no_orphan_key() {
        let c = Home::new("orfa");
        let path = c.dir.join("family.json");
        let mut g: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        let i = g["list"]["entries"]
            .as_array()
            .unwrap()
            .iter()
            .position(|a| a["body"].as_str().unwrap().contains("\"enroll\""))
            .unwrap();
        let written = g["list"]["entries"][i]["signature"].as_str().unwrap().to_string();
        let swapped = format!("{}{}", if written.starts_with('0') { '1' } else { '0' }, &written[1..]);
        g["list"]["entries"][i]["signature"] = swapped.into();
        std::fs::write(&path, serde_json::to_vec(&g).unwrap()).unwrap();
        let family = Family::load(path);
        assert!(family.problem().is_some_and(|p| p.contains("do not apply")));
        let other = c.dir.join("other-admin-key");
        assert!(
            family
                .appoint_this(&c.root, &Identity::generate("Other").public(), &other)
                .is_err()
        );
        assert!(!other.exists(), "a key the list does not have was left");
    }

    #[test]
    fn appoint_that_does_not_save_the_key_says_how_to_recover() {
        let c = Home::new("key-failure");
        let other = c.dir.join("another-admin-key");
        std::fs::create_dir_all(other.join("x")).unwrap();
        let error = c
            .family
            .appoint_this(&c.root, &Identity::generate("Other").public(), &other)
            .unwrap_err()
            .to_string();
        assert!(error.contains("remove it with the root"), "{error}");
        assert_eq!(c.panel().admins.len(), 2, "the appointment stayed in the list");
    }

    #[test]
    fn the_root_only_counts_if_it_is_this_familys() {
        let c = Home::new("root");
        let paper = root::to_paper(&c.root).join(" ");
        assert!(c.family.root_from_paper(&paper).is_ok());
        let other = root::to_paper(&FamilyKey::generate()).join(" ");
        assert!(c.family.root_from_paper(&other).unwrap_err().to_string().contains("another family"));
        let file = root::encrypt(&c.root, "any test phrase at all");
        assert!(c.family.root_from_file(&file, "any test phrase at all").is_ok());
        assert!(c.family.root_from_file(&file, "wrong").is_err());
        let foreign = root::encrypt(&FamilyKey::generate(), "x");
        assert!(c.family.verify_root_file(&foreign).is_err());
    }

    #[test]
    fn reading_the_root_file_has_a_limit() {
        assert!(read_root_from(&vec![0u8; root::MAX_FILE][..]).is_ok());
        assert!(read_root_from(&vec![0u8; root::MAX_FILE + 1][..]).is_err());
        assert!(read_root_file(&std::env::temp_dir()).is_err(), "a folder");
    }
}
