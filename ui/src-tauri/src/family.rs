use std::{collections::BTreeMap, path::PathBuf, sync::Mutex};

use anyhow::{Context, Result, bail};
use pombo_correio_core::{
    family::FamilyKey,
    identity::PublicIdentity,
    root,
};
use pombo_correio_net::{
    data_dir::DataDir,
    digits,
    family::{Family, Founding},
    displayable,
    panel::Panel,
    exchange::{self, InviteOutcome, Invitation},
};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tauri::{AppHandle, Emitter, Manager};
use zeroize::Zeroizing;

use crate::{State, Neighbor, address_of};

pub(crate) type Invitations = Arc<Mutex<BTreeMap<String, Invitation>>>;

const MAX_INVITATIONS: usize = 8;

pub(crate) fn keep_invitation(invitations: &Invitations, invitation: Invitation) -> bool {
    let mut c = invitations.lock().unwrap();
    let key = hex::encode(invitation.from.fingerprint());
    if c.len() >= MAX_INVITATIONS && !c.contains_key(&key) {
        return false;
    }
    c.insert(key, invitation);
    true
}

#[derive(Serialize)]
pub(crate) struct InvitationView {
    fingerprint: String,
    name: String,
    safety_number: String,
    admin: Option<String>,
    family: String,
    updated: u64,
}

#[derive(Serialize)]
pub(crate) struct Who {
    name: String,
    safety_number: String,
}

const FILE_NAME: &str = "root.pombo";

pub(crate) struct FamilyState {
    pub(crate) family: Arc<Family>,
    data_dir: PathBuf,
    founding: Mutex<Option<(Founding, [usize; 2])>>,
    file: Mutex<Option<Vec<u8>>>,
    pub(crate) invitations: Invitations,
}

impl FamilyState {
    pub(crate) fn new(family: Arc<Family>, data_dir: PathBuf, invitations: Invitations) -> Self {
        Self { family, data_dir, founding: Mutex::default(), file: Mutex::default(), invitations }
    }

    pub(crate) fn admin(&self) -> PathBuf {
        DataDir::new(&self.data_dir).admin_key()
    }

    fn view(&self, me: &PublicIdentity) -> View {
        if self.family.list().is_some() {
            self.invitations.lock().unwrap().clear();
        }
        let invitations = self
            .invitations
            .lock()
            .unwrap()
            .iter()
            .map(|(fingerprint, c)| InvitationView {
                fingerprint: fingerprint.clone(),
                name: displayable(&c.from.label),
                safety_number: c.from.safety_number(),
                admin: c.admin.clone(),
                family: c.family(),
                updated: c.updated(),
            })
            .collect();
        View {
            problem: self.family.problem(),
            panel: self.family.panel(&self.admin(), me),
            invitations,
        }
    }

    fn root(&self, root: Root) -> Result<FamilyKey> {
        match root {
            Root::Paper { code } => self.family.root_from_paper(&Zeroizing::new(code)),
            Root::File { password } => {
                let password = Zeroizing::new(password);
                let bytes = self.file.lock().unwrap().clone().context("choose the root file first")?;
                self.family.root_from_file(&bytes, &password)
            }
        }
    }
}

#[derive(Serialize)]
pub(crate) struct View {
    problem: Option<String>,
    panel: Option<Panel>,
    invitations: Vec<InvitationView>,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum Root {
    Paper { code: String },
    File { password: String },
}

#[derive(Serialize)]
pub(crate) struct Code {
    groups: Vec<String>,
    ask: [usize; 2],
}

#[derive(Serialize)]
pub(crate) struct Created {
    view: View,
    notice: Option<String>,
}

fn text(e: anyhow::Error) -> String {
    format!("{e:#}")
}

fn key(hex: &str) -> Result<[u8; 32]> {
    hex::decode(hex).ok().and_then(|v| v.try_into().ok()).context("invalid key")
}

async fn act(
    app: AppHandle,
    f: impl FnOnce(&FamilyState) -> Result<()> + Send + 'static,
) -> Result<View, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<FamilyState>();
        f(&state).map_err(text)?;
        *state.file.lock().unwrap() = None;
        Ok(state.view(&app.state::<State>().me.public()))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub(crate) async fn family_view(app: AppHandle) -> Result<View, String> {
    tauri::async_runtime::spawn_blocking(move || app.state::<FamilyState>().view(&app.state::<State>().me.public()))
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub(crate) async fn family_repair(app: AppHandle) -> Result<(View, String), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<FamilyState>();
        let copy = state.family.repair().map_err(text)?;
        Ok((state.view(&app.state::<State>().me.public()), copy.display().to_string()))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub(crate) fn family_begin(app: AppHandle) -> Result<Code, String> {
    let state = app.state::<FamilyState>();
    if let Some(problem) = state.family.problem() {
        return Err(problem);
    }
    if state.family.list().is_some() {
        return Err("this device is already in a family".into());
    }
    let founding = Founding::new(&app.state::<State>().me.public()).map_err(text)?;
    let groups = root::to_paper(founding.root()).to_vec();
    let ask = root::groups_to_confirm();
    *state.founding.lock().unwrap() = Some((founding, ask));
    Ok(Code { groups, ask })
}

#[tauri::command]
pub(crate) fn family_confirm(app: AppHandle, typed: [String; 2]) -> Result<(), String> {
    let state = app.state::<FamilyState>();
    let kept = state.founding.lock().unwrap();
    let (founding, ask) = kept.as_ref().ok_or("start again: the family being created was lost")?;
    let groups = root::to_paper(founding.root());
    for (index, written) in ask.iter().zip(&typed) {
        if !root::group_matches(&groups, *index, written) {
            return Err(format!("group {index} does not match; check what you wrote on the paper"));
        }
    }
    Ok(())
}

#[tauri::command]
pub(crate) fn family_suggest() -> String {
    root::suggest().to_string()
}

#[tauri::command]
pub(crate) fn family_rate_password(password: String) -> Option<String> {
    root::acceptable(&Zeroizing::new(password)).err()
}

#[tauri::command]
pub(crate) fn family_give_up(app: AppHandle) {
    let state = app.state::<FamilyState>();
    *state.founding.lock().unwrap() = None;
    *state.file.lock().unwrap() = None;
}

enum Destination {
    #[cfg(not(target_os = "android"))]
    Path(PathBuf),
    #[cfg(target_os = "android")]
    Document(tauri_plugin_android_fs::FsUri),
}

fn choose_destination(app: &AppHandle) -> Result<Option<Destination>> {
    #[cfg(not(target_os = "android"))]
    {
        use tauri_plugin_dialog::DialogExt;
        let Some(chosen) = app.dialog().file().set_file_name(FILE_NAME).blocking_save_file() else {
            return Ok(None);
        };
        let path = chosen.into_path().context("the picker gave no path")?;
        if std::fs::symlink_metadata(&path).is_ok() {
            bail!("{} already exists; choose another name", path.display());
        }
        Ok(Some(Destination::Path(path)))
    }
    #[cfg(target_os = "android")]
    {
        use tauri_plugin_android_fs::AndroidFsExt;
        let uri = app.android_fs().picker().save_file(None, FILE_NAME, Some("application/octet-stream"), false)?;
        Ok(uri.map(Destination::Document))
    }
}

fn save(app: &AppHandle, destination: &Destination, root: &FamilyKey, password: &str) -> Result<()> {
    let _ = app;
    match destination {
        #[cfg(not(target_os = "android"))]
        Destination::Path(path) => pombo_correio_net::family::save_encrypted_root(path, root, password),
        #[cfg(target_os = "android")]
        Destination::Document(uri) => {
            use tauri_plugin_android_fs::AndroidFsExt;
            let afs = app.android_fs();
            let bytes = root::encrypt(root, password);
            afs.write(uri, &bytes)?;
            let reread = pombo_correio_net::panel::read_root_from(afs.open_file_readable(uri)?)?;
            if reread != bytes {
                bail!("the saved file does not match what was written");
            }
            Ok(())
        }
    }
}

fn release(app: &AppHandle, destination: Destination) {
    let _ = app;
    match destination {
        #[cfg(not(target_os = "android"))]
        Destination::Path(_) => {}
        #[cfg(target_os = "android")]
        Destination::Document(uri) => {
            use tauri_plugin_android_fs::AndroidFsExt;
            let _ = app.android_fs().remove_file(&uri);
        }
    }
}

#[tauri::command]
pub(crate) async fn family_create(app: AppHandle, password: Option<String>) -> Result<Option<Created>, String> {
    let password = password.map(Zeroizing::new);
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<FamilyState>();
        if let Some(p) = &password
            && let Err(why) = root::acceptable(p)
        {
            return Err(why);
        }
        let destination = match &password {
            None => None,
            Some(_) => match choose_destination(&app).map_err(text)? {
                None => return Ok(None),
                d => d,
            },
        };
        let Some((founding, _)) = state.founding.lock().unwrap().take() else {
            if let Some(d) = destination {
                release(&app, d);
            }
            return Err("start again: the family being created was lost".into());
        };
        let root = FamilyKey::from_bytes(founding.root().bytes());
        if let Err(e) = state.family.create(founding, &state.admin()) {
            if let Some(d) = destination {
                release(&app, d);
            }
            return Err(text(e));
        }
        let notice = match (destination, password) {
            (Some(d), Some(p)) => save(&app, &d, &root, &p).err().map(|e| {
                release(&app, d);
                format!("the family was created, but the file was not ({e:#}); the paper still works")
            }),
            _ => None,
        };
        Ok(Some(Created { view: state.view(&app.state::<State>().me.public()), notice }))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub(crate) async fn family_open_file(app: AppHandle) -> Result<bool, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let bytes = {
            #[cfg(not(target_os = "android"))]
            {
                use tauri_plugin_dialog::DialogExt;
                let Some(chosen) = app.dialog().file().blocking_pick_file() else { return Ok(false) };
                let path = chosen.into_path().context("the picker gave no path")?;
                pombo_correio_net::panel::read_root_file(&path)?
            }
            #[cfg(target_os = "android")]
            {
                use tauri_plugin_android_fs::AndroidFsExt;
                let afs = app.android_fs();
                let Some(uri) = afs.picker().pick_file(None, &[], false)? else { return Ok(false) };
                pombo_correio_net::panel::read_root_from(afs.open_file_readable(&uri)?)?
            }
        };
        let state = app.state::<FamilyState>();
        state.family.verify_root_file(&bytes)?;
        *state.file.lock().unwrap() = Some(bytes);
        Ok(true)
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(text)
}

#[tauri::command]
pub(crate) async fn family_appoint_this(app: AppHandle, root: Root) -> Result<View, String> {
    let me = app.state::<State>().me.public();
    act(app, move |e| {
        e.family.appoint_this(&e.root(root)?, &me, &e.admin())
    })
    .await
}

#[tauri::command]
pub(crate) async fn family_remove(app: AppHandle, admin: String, root: Option<Root>) -> Result<View, String> {
    act(app, move |e| {
        let root = root.map(|r| e.root(r)).transpose()?;
        e.family.remove(&key(&admin)?, root.as_ref(), &e.admin())
    })
    .await
}

#[tauri::command]
pub(crate) async fn family_cancel(app: AppHandle, target_admin: Option<String>, root: Option<Root>) -> Result<View, String> {
    act(app, move |e| {
        let root = root.map(|r| e.root(r)).transpose()?;
        let target_admin = match (&root, target_admin) {
            (Some(_), Some(v)) => key(&v)?,
            (Some(_), None) => bail!("say against whom"),
            (None, _) => [0; 32],
        };
        match e.family.cancel_requests(&target_admin, root.as_ref(), &e.admin())? {
            0 => bail!("there are no requests to cancel"),
            _ => Ok(()),
        }
    })
    .await
}

#[tauri::command]
pub(crate) async fn family_revoke(app: AppHandle, fingerprint: String) -> Result<View, String> {
    act(app, move |e| e.family.revoke(&key(&fingerprint)?, &e.admin())).await
}

#[tauri::command]
pub(crate) async fn family_revoke_by_name(app: AppHandle, name: String) -> Result<View, String> {
    act(app, move |e| e.family.revoke_by_name(&name, &e.admin())).await
}

#[tauri::command]
pub(crate) async fn family_approve(app: AppHandle, fingerprint: String) -> Result<View, String> {
    act(app, move |e| e.family.approve(key(&fingerprint)?, &e.admin())).await
}

fn not_told_yet(family: &Family, told: &mut std::collections::BTreeSet<[u8; 32]>) -> Vec<(String, String)> {
    family.open_plans().into_iter().filter(|r| told.insert(r.id)).map(|r| (hex::encode(r.id), r.name)).collect()
}

pub(crate) async fn tell_what_changes(app: AppHandle, family: Arc<Family>, notices: crate::notices::Notices) {
    let mut changes = family.changes();
    let mut told = Default::default();
    not_told_yet(&family, &mut told);
    while changes.changed().await.is_ok() {
        for (id, name) in not_told_yet(&family, &mut told) {
            notices.tell(&app, &crate::notices::may_lead(&id, &name));
        }
        let _ = app.emit(crate::CHANNEL, crate::ToInterface::Family);
    }
}

#[tauri::command]
pub(crate) async fn family_ask(app: AppHandle) -> Result<View, String> {
    let me = app.state::<State>().me.clone();
    act(app, move |e| e.family.ask_to_be_admin(&me, &e.admin())).await
}

#[tauri::command]
pub(crate) async fn family_promote(app: AppHandle, fingerprint: String) -> Result<View, String> {
    act(app, move |e| e.family.promote(&key(&fingerprint)?, &e.admin())).await
}

#[tauri::command]
pub(crate) async fn family_substitute(app: AppHandle, fingerprint: Option<String>, days: u32) -> Result<View, String> {
    act(app, move |e| {
        let chosen = fingerprint.map(|f| anyhow::Ok((key(&f)?, days))).transpose()?;
        e.family.name_substitute(chosen, &e.admin())
    })
    .await
}

#[tauri::command]
pub(crate) async fn family_take_over(app: AppHandle) -> Result<View, String> {
    act(app, move |e| e.family.take_over(&e.admin())).await
}

#[tauri::command]
pub(crate) async fn family_hand_over(app: AppHandle, root: Option<Root>) -> Result<View, String> {
    act(app, move |e| {
        let root = root.map(|r| e.root(r)).transpose()?;
        e.family.hand_over(root.as_ref(), &e.admin())
    })
    .await
}

#[tauri::command]
pub(crate) async fn family_stop(app: AppHandle, request: String) -> Result<View, String> {
    act(app, move |e| e.family.stop(&key(&request)?, &e.admin())).await
}

#[tauri::command]
pub(crate) async fn family_suspend(app: AppHandle, fingerprint: String) -> Result<View, String> {
    let me = app.state::<State>().me.clone();
    act(app, move |e| e.family.suspend(&me, key(&fingerprint)?)).await
}

#[tauri::command]
pub(crate) async fn family_lift(app: AppHandle, fingerprint: String, root: Option<Root>) -> Result<View, String> {
    let me = app.state::<State>().me.clone();
    act(app, move |e| match root {
        Some(root) => e.family.lift_with_root(&e.root(root)?, key(&fingerprint)?),
        None => e.family.lift(&me, key(&fingerprint)?),
    })
    .await
}

#[tauri::command]
pub(crate) async fn family_members_suspend(app: AppHandle, on: bool) -> Result<View, String> {
    act(app, move |e| e.family.let_members_suspend(on, &e.admin())).await
}

#[tauri::command]
pub(crate) async fn family_leave(app: AppHandle) -> Result<View, String> {
    act(app, move |e| e.family.leave(&e.admin())).await
}

#[tauri::command]
pub(crate) async fn family_accept_invitation(app: AppHandle, fingerprint: String) -> Result<View, String> {
    act(app, move |e| {
        let invitation = e
            .invitations
            .lock()
            .unwrap()
            .get(&fingerprint)
            .cloned()
            .context("this invitation is no longer waiting")?;
        exchange::accept(&e.family, invitation)?;
        e.invitations.lock().unwrap().remove(&fingerprint);
        Ok(())
    })
    .await
}

#[tauri::command]
pub(crate) fn family_reject_invitation(app: AppHandle, fingerprint: String) -> View {
    let state = app.state::<FamilyState>();
    state.invitations.lock().unwrap().remove(&fingerprint);
    state.view(&app.state::<State>().me.public())
}

#[tauri::command]
pub(crate) async fn family_who_is(app: AppHandle, destination: Neighbor) -> Result<Who, String> {
    let address = address_of(&app, &destination).await?;
    let who = exchange::identity_at(address).await.map_err(text)?;
    Ok(Who { name: displayable(&who.label), safety_number: who.safety_number() })
}

#[tauri::command]
pub(crate) async fn family_enroll(app: AppHandle, destination: Neighbor, number: String) -> Result<View, String> {
    let address = address_of(&app, &destination).await?;
    let who = exchange::identity_at(address).await.map_err(text)?;
    if digits(&number) != digits(&who.safety_number()) {
        return Err("the number is no longer that device's: compare again".into());
    }
    let me = app.state::<State>().me.clone();
    let state = app.state::<FamilyState>();
    let outcome = exchange::invite(&me, &state.family, &state.admin(), address, &who).await.map_err(text)?;
    if outcome == InviteOutcome::AlreadyInFamily {
        return Err(format!(
            "\"{}\" is already in a family (this one or another): it did not join, and nothing changed here",
            displayable(&who.label)
        ));
    }
    Ok(state.view(&me.public()))
}

#[tauri::command]
pub(crate) async fn family_validity(app: AppHandle, days: Option<u32>) -> Result<View, String> {
    act(app, move |e| e.family.change_validity(days, &e.admin())).await
}

#[tauri::command]
pub(crate) async fn family_relay_who(address: String) -> Result<Who, String> {
    let found = pombo_correio_net::relay_link::who_is_at(&address).await.map_err(text)?;
    Ok(Who { name: found.domain.unwrap_or_else(|| found.at.address.to_string()), safety_number: found.identity.safety_number() })
}

#[tauri::command]
pub(crate) async fn family_relay(app: AppHandle, address: Option<String>, number: String) -> Result<View, String> {
    let relay = match address {
        None => None,
        Some(address) => {
            let found = pombo_correio_net::relay_link::who_is_at(&address).await.map_err(text)?;
            if digits(&number) != digits(&found.identity.safety_number()) {
                return Err("the number is no longer that relay's: compare again".into());
            }
            Some(found)
        }
    };
    act(app, move |e| e.family.use_relay(relay.as_ref(), &e.admin())).await
}

#[cfg(test)]
mod ipc_contract {
    use super::*;
    use pombo_correio_net::panel;
    use serde_json::to_value as json;

    #[test]
    fn family_structures() {
        let dir = std::env::temp_dir().join(format!("pombo-ipc-family-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let me = pombo_correio_core::identity::Identity::from_master(&[1; 32], "Me");
        let family = Family::load(DataDir::new(&dir).family());
        family.create(Founding::new(&me.public()).unwrap(), &DataDir::new(&dir).admin_key()).unwrap();
        let mut panel = family.panel(&DataDir::new(&dir).admin_key(), &me.public()).unwrap();
        panel.revoked = panel.members.clone();
        panel.standby = panel.admins.clone();
        panel.members[0].suspended = Some(panel::SuspendedView { by: vec![None, Some("x".into())], since: 1, can_lift: true });
        panel.members[0].let_in_by = Some("x".into());
        panel.substitute = Some(panel::SubstituteView { name: "x".into(), days: 7, this_one: false });
        panel.asks = vec![panel::AskerView { fingerprint: "0".into(), name: "x".into() }];
        panel.requests = vec![panel::RequestView {
            id: "0".into(), asked: panel::AskedView::TakingOver, days: None, can_stop: true, author: "x".into(), target_admin: "0".into(),
            name: "x".into(), cancelled: false, not_applicable: false, hours_left: Some(1), against_me: false,
        }];
        let s = |t: &str| t.to_string();
        let invitation = InvitationView {
            fingerprint: s("p"), name: s("n"), safety_number: s("1"), admin: Some(s("a")), family: s("f"), updated: 1,
        };
        let view = View { problem: Some(s("p")), panel: Some(panel), invitations: vec![invitation] };
        let mut view = json(view).unwrap();
        check_view_has_requests(&view);
        fn fix(v: &mut serde_json::Value) {
            match v {
                serde_json::Value::Object(m) => {
                    for (k, x) in m.iter_mut() {
                        match k.as_str() {
                            "family" | "key" | "fingerprint" | "code_for_relay" => *x = serde_json::json!("0"),
                            "when" => *x = serde_json::json!(0),
                            _ => fix(x),
                        }
                    }
                }
                serde_json::Value::Array(a) => a.iter_mut().for_each(fix),
                _ => {}
            }
        }
        fix(&mut view);
        crate::check_ts_fixture(
            "ipc_family.fixture.ts",
            &[
                ("view", "FamilyView", view.clone()),
                ("code", "Code", json(Code { groups: vec![s("ABCDE")], ask: [1, 2] }).unwrap()),
                ("who", "Who", json(Who { name: s("n"), safety_number: s("1") }).unwrap()),
                ("created", "Created", json(Created { view: View { problem: None, panel: None, invitations: vec![] }, notice: None }).unwrap()),
            ],
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn check_view_has_requests(view: &serde_json::Value) {
        assert!(view["panel"]["requests"].is_array());
    }
}
