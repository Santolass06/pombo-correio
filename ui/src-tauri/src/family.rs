//! The Family tab: the bridge between the window and `net::panel`.
//!
//! The root code and passwords go through the bridge (small text); files do
//! not: the pickers open from here, and Rust reads and writes.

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
use tauri::{AppHandle, Manager};
use zeroize::Zeroizing;

use crate::{State, Neighbor, address_of};

/// The invitations that arrived and wait for the person, by inviter (one
/// each: the most recent). Shared with the server's listener.
pub(crate) type Invitations = Arc<Mutex<BTreeMap<String, Invitation>>>;

/// More than this, from different devices, is abuse: new ones are ignored.
const MAX_INVITATIONS: usize = 8;

/// Stores an invitation that arrived. Returns whether it was kept.
pub(crate) fn keep_invitation(invitations: &Invitations, invitation: Invitation) -> bool {
    let mut c = invitations.lock().unwrap();
    let key = hex::encode(invitation.from.fingerprint());
    if c.len() >= MAX_INVITATIONS && !c.contains_key(&key) {
        return false;
    }
    c.insert(key, invitation);
    true
}

/// A pending invitation, as the tab shows it.
#[derive(Serialize)]
pub(crate) struct InvitationView {
    #[serde(rename = "impressao")]
    fingerprint: String,
    #[serde(rename = "nome")]
    name: String,
    #[serde(rename = "numero_seguranca")]
    safety_number: String,
    /// The admin (in the list) whose key signed the invitation.
    #[serde(rename = "administrador")]
    admin: String,
    /// The start of the family root, as the panel shows it.
    #[serde(rename = "familia")]
    family: String,
    /// The `when` of the most recent entry of the list it carries: an old date
    /// may be an earlier copy.
    #[serde(rename = "atualizada")]
    updated: u64,
}

/// Who is at a destination, to compare the number before enrolling it.
#[derive(Serialize)]
pub(crate) struct Who {
    #[serde(rename = "nome")]
    name: String,
    #[serde(rename = "numero_seguranca")]
    safety_number: String,
}

/// The name the picker suggests for the root file.
const FILE_NAME: &str = "raiz.pombo";

pub(crate) struct FamilyState {
    pub(crate) family: Arc<Family>,
    data_dir: PathBuf,
    /// The family being born, between showing the code and creating it, with
    /// the groups to confirm. Memory only: closing the app drops it.
    founding: Mutex<Option<(Founding, [usize; 2])>>,
    /// The chosen root file, waiting for the password.
    file: Mutex<Option<Vec<u8>>>,
    invitations: Invitations,
}

impl FamilyState {
    pub(crate) fn new(family: Arc<Family>, data_dir: PathBuf, invitations: Invitations) -> Self {
        Self { family, data_dir, founding: Mutex::default(), file: Mutex::default(), invitations }
    }

    pub(crate) fn admin(&self) -> PathBuf {
        DataDir::new(&self.data_dir).admin_key()
    }

    fn view(&self, me: &PublicIdentity) -> View {
        // Already in a family, invitations are useless: they are dropped.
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
                let bytes = self.file.lock().unwrap().clone().context("escolhe primeiro o ficheiro da raiz")?;
                self.family.root_from_file(&bytes, &password)
            }
        }
    }
}

/// What the tab shows.
#[derive(Serialize)]
pub(crate) struct View {
    /// The `family.json` cannot be read or followed: a warning for the top of
    /// the app.
    #[serde(rename = "problema")]
    problem: Option<String>,
    /// `None` without a family.
    #[serde(rename = "painel")]
    panel: Option<Panel>,
    /// Pending invitations (only without a family).
    #[serde(rename = "convites")]
    invitations: Vec<InvitationView>,
}

/// Where the root comes from, for the entries that need it.
#[derive(Deserialize)]
#[serde(tag = "tipo", rename_all = "snake_case")]
pub(crate) enum Root {
    /// The 14 paper groups.
    #[serde(rename = "papel")]
    Paper { #[serde(rename = "codigo")] code: String },
    /// The file chosen earlier with `family_open_file`.
    #[serde(rename = "ficheiro")]
    File { #[serde(rename = "palavra_passe")] password: String },
}

/// The code to put on paper, and the two groups to ask back.
#[derive(Serialize)]
pub(crate) struct Code {
    #[serde(rename = "grupos")]
    groups: Vec<String>,
    #[serde(rename = "pedir")]
    ask: [usize; 2],
}

/// What came out of creating.
#[derive(Serialize)]
pub(crate) struct Created {
    #[serde(rename = "vista")]
    view: View,
    /// The family exists, but the file was not saved.
    #[serde(rename = "aviso")]
    notice: Option<String>,
}

fn text(e: anyhow::Error) -> String {
    format!("{e:#}")
}

fn key(hex: &str) -> Result<[u8; 32]> {
    hex::decode(hex).ok().and_then(|v| v.try_into().ok()).context("chave inválida")
}

/// Runs `f` off the interface thread (the root's Argon2 is slow, on purpose)
/// and returns the new view.
async fn act(
    app: AppHandle,
    f: impl FnOnce(&FamilyState) -> Result<()> + Send + 'static,
) -> Result<View, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<FamilyState>();
        f(&state).map_err(text)?;
        // The file's root has been used: it does not wait around for another time.
        *state.file.lock().unwrap() = None;
        Ok(state.view(&app.state::<State>().me.public()))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub(crate) async fn family_view(app: AppHandle) -> Result<View, String> {
    // Off the window thread: the view reads the disk and walks the whole list.
    tauri::async_runtime::spawn_blocking(move || app.state::<FamilyState>().view(&app.state::<State>().me.public()))
        .await
        .map_err(|e| e.to_string())
}

/// Repairs the `family.json` with invalid entries (see [`Family::repair`])
/// and returns the new view and where the copy went.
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

/// Generates the family being born and returns the code. Saves nothing yet.
#[tauri::command]
pub(crate) fn family_begin(app: AppHandle) -> Result<Code, String> {
    let state = app.state::<FamilyState>();
    if let Some(problem) = state.family.problem() {
        return Err(problem);
    }
    if state.family.list().is_some() {
        return Err("este aparelho já está numa família".into());
    }
    let founding = Founding::new(&app.state::<State>().me.public()).map_err(text)?;
    let groups = root::to_paper(founding.root()).to_vec();
    let ask = root::groups_to_confirm();
    *state.founding.lock().unwrap() = Some((founding, ask));
    Ok(Code { groups, ask })
}

/// Checks the two groups that were asked for, in the order of `ask`.
#[tauri::command]
pub(crate) fn family_confirm(app: AppHandle, typed: [String; 2]) -> Result<(), String> {
    let state = app.state::<FamilyState>();
    let kept = state.founding.lock().unwrap();
    let (founding, ask) = kept.as_ref().ok_or("começa de novo: a família a criar perdeu-se")?;
    let groups = root::to_paper(founding.root());
    for (index, written) in ask.iter().zip(&typed) {
        if !root::group_matches(&groups, *index, written) {
            return Err(format!("o grupo {index} não confere; vê o que escreveste no papel"));
        }
    }
    Ok(())
}

#[tauri::command]
pub(crate) fn family_suggest() -> String {
    root::suggest().to_string()
}

/// Why the password will not do, or `None` if it will.
#[tauri::command]
pub(crate) fn family_rate_password(password: String) -> Option<String> {
    root::acceptable(&Zeroizing::new(password)).err()
}

/// Drops the family being born and the chosen file.
#[tauri::command]
pub(crate) fn family_give_up(app: AppHandle) {
    let state = app.state::<FamilyState>();
    *state.founding.lock().unwrap() = None;
    *state.file.lock().unwrap() = None;
}

/// Where to save the root file, chosen before creating.
enum Destination {
    #[cfg(not(target_os = "android"))]
    Path(PathBuf),
    #[cfg(target_os = "android")]
    Document(tauri_plugin_android_fs::FsUri),
}

/// Opens the save picker. `None` if the person gave up.
fn choose_destination(app: &AppHandle) -> Result<Option<Destination>> {
    #[cfg(not(target_os = "android"))]
    {
        use tauri_plugin_dialog::DialogExt;
        let Some(chosen) = app.dialog().file().set_file_name(FILE_NAME).blocking_save_file() else {
            return Ok(None);
        };
        let path = chosen.into_path().context("o seletor não deu um caminho")?;
        // The dialog may have asked whether to replace; the root is never saved
        // over anything (it could be the only copy of another).
        if std::fs::symlink_metadata(&path).is_ok() {
            bail!("{} já existe; escolhe outro nome", path.display());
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
        // SAF does not rename atomically: it writes to the final document and reads
        // it back to check. If it does not check out, the caller deletes it (no
        // empty or partial backup is left looking good).
        #[cfg(target_os = "android")]
        Destination::Document(uri) => {
            use tauri_plugin_android_fs::AndroidFsExt;
            let afs = app.android_fs();
            let bytes = root::encrypt(root, password);
            afs.write(uri, &bytes)?;
            let reread = pombo_correio_net::panel::read_root_from(afs.open_file_readable(uri)?)?;
            if reread != bytes {
                bail!("o ficheiro gravado não confere com o que se escreveu");
            }
            Ok(())
        }
    }
}

/// Drops the destination that ended up unused. On Android the picker already
/// created an empty document; on desktop there is nothing.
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

/// Creates the family being born. With `password`, first picks where to save
/// the encrypted file and only saves it after the family exists. `None` if
/// the person gave up on the picker: nothing changed, and the family being
/// born carries on.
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
            return Err("começa de novo: a família a criar perdeu-se".into());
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
                format!("a família foi criada, mas o ficheiro não ({e:#}); o papel vale na mesma")
            }),
            _ => None,
        };
        Ok(Some(Created { view: state.view(&app.state::<State>().me.public()), notice }))
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Opens the picker, reads the root file and checks it belongs to this
/// family, without a password. It is kept until the entry that needs it.
/// `false` if the person gave up on the picker.
#[tauri::command]
pub(crate) async fn family_open_file(app: AppHandle) -> Result<bool, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let bytes = {
            #[cfg(not(target_os = "android"))]
            {
                use tauri_plugin_dialog::DialogExt;
                let Some(chosen) = app.dialog().file().blocking_pick_file() else { return Ok(false) };
                let path = chosen.into_path().context("o seletor não deu um caminho")?;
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

/// With the root, this device becomes an admin.
#[tauri::command]
pub(crate) async fn family_appoint_this(app: AppHandle, root: Root) -> Result<View, String> {
    let me = app.state::<State>().me.public();
    act(app, move |e| {
        e.family.appoint_this(&e.root(root)?, &me, &e.admin())
    })
    .await
}

/// Removes an admin: with the root immediately, without it a request.
#[tauri::command]
pub(crate) async fn family_remove(app: AppHandle, admin: String, root: Option<Root>) -> Result<View, String> {
    act(app, move |e| {
        let root = root.map(|r| e.root(r)).transpose()?;
        e.family.remove(&key(&admin)?, root.as_ref(), &e.admin())
    })
    .await
}

/// Cancels the requests against `target_admin` (with the root) or against
/// this device.
#[tauri::command]
pub(crate) async fn family_cancel(app: AppHandle, target_admin: Option<String>, root: Option<Root>) -> Result<View, String> {
    act(app, move |e| {
        let root = root.map(|r| e.root(r)).transpose()?;
        let target_admin = match (&root, target_admin) {
            (Some(_), Some(v)) => key(&v)?,
            (Some(_), None) => bail!("diz contra quem"),
            (None, _) => [0; 32],
        };
        match e.family.cancel_requests(&target_admin, root.as_ref(), &e.admin())? {
            0 => bail!("não há pedidos por cancelar"),
            _ => Ok(()),
        }
    })
    .await
}

#[tauri::command]
pub(crate) async fn family_revoke(app: AppHandle, fingerprint: String) -> Result<View, String> {
    act(app, move |e| e.family.revoke(&key(&fingerprint)?, &e.admin())).await
}

/// Revokes by name or by the start of the fingerprint, in the whole list:
/// useful when the panel shows only part of the members.
#[tauri::command]
pub(crate) async fn family_revoke_by_name(app: AppHandle, name: String) -> Result<View, String> {
    act(app, move |e| e.family.revoke_by_name(&name, &e.admin())).await
}

/// Leaves the family; the `family.json` is kept alongside.
#[tauri::command]
pub(crate) async fn family_leave(app: AppHandle) -> Result<View, String> {
    act(app, move |e| e.family.leave(&e.admin())).await
}

/// Accepts the invitation from whoever has this fingerprint: the person
/// compared the number.
#[tauri::command]
pub(crate) async fn family_accept_invitation(app: AppHandle, fingerprint: String) -> Result<View, String> {
    act(app, move |e| {
        // The card only goes away if it joins: if that fails (the disk, for
        // instance), it stays to try again.
        let invitation = e
            .invitations
            .lock()
            .unwrap()
            .get(&fingerprint)
            .cloned()
            .context("este convite já não está à espera")?;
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

/// Who is at `destination`, for the person to compare the number before
/// enrolling.
#[tauri::command]
pub(crate) async fn family_who_is(app: AppHandle, destination: Neighbor) -> Result<Who, String> {
    let address = address_of(&app, &destination).await?;
    let who = exchange::identity_at(address).await.map_err(text)?;
    Ok(Who { name: displayable(&who.label), safety_number: who.safety_number() })
}

/// Enrolls whoever is at `destination` and sends them the invitation.
/// `number` is what the person said matches; it is checked against the
/// identity the destination presents now.
#[tauri::command]
pub(crate) async fn family_enroll(app: AppHandle, destination: Neighbor, number: String) -> Result<View, String> {
    let address = address_of(&app, &destination).await?;
    let who = exchange::identity_at(address).await.map_err(text)?;
    if digits(&number) != digits(&who.safety_number()) {
        return Err("o número já não é o desse aparelho — compara outra vez".into());
    }
    let me = app.state::<State>().me.clone();
    let state = app.state::<FamilyState>();
    let outcome = exchange::invite(&me, &state.family, &state.admin(), address, &who).await.map_err(text)?;
    if outcome == InviteOutcome::AlreadyInFamily {
        return Err(format!(
            "\"{}\" já está numa família (esta ou outra): não entrou, e nada mudou aqui",
            displayable(&who.label)
        ));
    }
    Ok(state.view(&me.public()))
}

#[tauri::command]
pub(crate) async fn family_validity(app: AppHandle, days: Option<u32>) -> Result<View, String> {
    act(app, move |e| e.family.change_validity(days, &e.admin())).await
}

#[cfg(test)]
mod ipc_contract {
    use super::*;
    use serde_json::to_value as json;

    #[test]
    fn family_structures() {
        let dir = std::env::temp_dir().join(format!("pombo-ipc-family-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let me = pombo_correio_core::identity::Identity::from_secret_bytes([1; 32], [2; 32], "Me");
        let family = Family::load(DataDir::new(&dir).family());
        family.create(Founding::new(&me.public()).unwrap(), &DataDir::new(&dir).admin_key()).unwrap();
        let mut panel = family.panel(&DataDir::new(&dir).admin_key(), &me.public()).unwrap();
        // Fill the lists, so their element types are checked too.
        panel.revoked = panel.members.clone();
        panel.standby = panel.admins.clone();
        let s = |t: &str| t.to_string();
        let invitation = InvitationView {
            fingerprint: s("p"), name: s("n"), safety_number: s("1"), admin: s("a"), family: s("f"), updated: 1,
        };
        let view = View { problem: Some(s("p")), panel: Some(panel), invitations: vec![invitation] };
        let mut view = json(view).unwrap();
        check_view_has_requests(&view);
        // The root is random and the log has today's dates: fixed values,
        // since only the shape matters here.
        fn fix(v: &mut serde_json::Value) {
            match v {
                serde_json::Value::Object(m) => {
                    for (k, x) in m.iter_mut() {
                        match k.as_str() {
                            "familia" | "chave" | "impressao" => *x = serde_json::json!("0"),
                            "quando" => *x = serde_json::json!(0),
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

    /// The panel's request list is empty in a new family: its element type is
    /// only checked by the core snapshots, not here.
    fn check_view_has_requests(view: &serde_json::Value) {
        assert!(view["painel"]["pedidos"].is_array());
    }
}
