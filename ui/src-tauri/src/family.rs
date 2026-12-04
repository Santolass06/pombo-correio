//! A aba Família: a ponte entre a janela e `rede::painel`.
//!
//! O código da raiz e as palavras-passe passam pela ponte (texto pequeno); os
//! ficheiros não: os seletores abrem-se daqui, e é o Rust que lê e grava.

use std::{collections::BTreeMap, path::PathBuf, sync::Mutex};

use anyhow::{Context, Result, bail};
use pombo_correio_core::{
    family::FamilyKey,
    identity::PublicIdentity,
    root,
};
use pombo_correio_net::{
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

/// Os convites que chegaram e esperam pela pessoa, por quem convida (um de
/// cada: o mais recente). Partilhado com o ouvinte do servidor.
pub(crate) type Invitations = Arc<Mutex<BTreeMap<String, Invitation>>>;

/// Mais do que isto, de aparelhos diferentes, é abuso: os novos ignoram-se.
const MAX_INVITATIONS: usize = 8;

/// Guarda um convite que chegou. Devolve se ficou.
pub(crate) fn keep_invitation(invitations: &Invitations, invitation: Invitation) -> bool {
    let mut c = invitations.lock().unwrap();
    let key = hex::encode(invitation.from.fingerprint());
    if c.len() >= MAX_INVITATIONS && !c.contains_key(&key) {
        return false;
    }
    c.insert(key, invitation);
    true
}

/// Um convite por decidir, como a aba o mostra.
#[derive(Serialize)]
pub(crate) struct InvitationView {
    #[serde(rename = "impressao")]
    fingerprint: String,
    #[serde(rename = "nome")]
    name: String,
    #[serde(rename = "numero_seguranca")]
    safety_number: String,
    /// O administrador (na lista) cuja chave assinou o convite.
    #[serde(rename = "administrador")]
    admin: String,
    /// O início da raiz da família, como o painel o mostra.
    #[serde(rename = "familia")]
    family: String,
    /// O `quando` do ato mais recente da lista que traz: uma data velha pode
    /// ser uma cópia de antes.
    #[serde(rename = "atualizada")]
    updated: u64,
}

/// Quem está num destino, para comparar o número antes de o inscrever.
#[derive(Serialize)]
pub(crate) struct Who {
    #[serde(rename = "nome")]
    name: String,
    #[serde(rename = "numero_seguranca")]
    safety_number: String,
}

/// O nome que o seletor sugere para o ficheiro da raiz.
const FILE_NAME: &str = "raiz.pombo";

pub(crate) struct FamilyState {
    pub(crate) family: Arc<Family>,
    data_dir: PathBuf,
    /// A família a nascer, entre mostrar o código e criar, com os grupos a
    /// confirmar. Só em memória: fechar a app larga-a.
    founding: Mutex<Option<(Founding, [usize; 2])>>,
    /// O ficheiro da raiz escolhido, à espera da palavra-passe.
    file: Mutex<Option<Vec<u8>>>,
    invitations: Invitations,
}

impl FamilyState {
    pub(crate) fn new(family: Arc<Family>, data_dir: PathBuf, invitations: Invitations) -> Self {
        Self { family, data_dir, founding: Mutex::default(), file: Mutex::default(), invitations }
    }

    pub(crate) fn admin(&self) -> PathBuf {
        self.data_dir.join("administracao")
    }

    fn view(&self, me: &PublicIdentity) -> View {
        // Já numa família, os convites não servem: largam-se.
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

/// O que a aba mostra.
#[derive(Serialize)]
pub(crate) struct View {
    /// O `familia.json` não se lê ou não se segue: aviso para o topo da app.
    #[serde(rename = "problema")]
    problem: Option<String>,
    /// `None` sem família.
    #[serde(rename = "painel")]
    panel: Option<Panel>,
    /// Convites por decidir (só sem família).
    #[serde(rename = "convites")]
    invitations: Vec<InvitationView>,
}

/// De onde vem a raiz, para os atos que a pedem.
#[derive(Deserialize)]
#[serde(tag = "tipo", rename_all = "snake_case")]
pub(crate) enum Root {
    /// Os 14 grupos do papel.
    #[serde(rename = "papel")]
    Paper { #[serde(rename = "codigo")] code: String },
    /// O ficheiro escolhido antes com `familia_abrir_ficheiro`.
    #[serde(rename = "ficheiro")]
    File { #[serde(rename = "palavra_passe")] password: String },
}

/// O código para passar a papel, e os dois grupos a pedir de volta.
#[derive(Serialize)]
pub(crate) struct Code {
    #[serde(rename = "grupos")]
    groups: Vec<String>,
    #[serde(rename = "pedir")]
    ask: [usize; 2],
}

/// O que resultou de criar.
#[derive(Serialize)]
pub(crate) struct Created {
    #[serde(rename = "vista")]
    view: View,
    /// A família existe, mas o ficheiro não ficou.
    #[serde(rename = "aviso")]
    notice: Option<String>,
}

fn text(e: anyhow::Error) -> String {
    format!("{e:#}")
}

fn key(hex: &str) -> Result<[u8; 32]> {
    hex::decode(hex).ok().and_then(|v| v.try_into().ok()).context("chave inválida")
}

/// Corre `f` fora da thread da interface (o Argon2 da raiz demora, de
/// propósito) e devolve a vista nova.
async fn act(
    app: AppHandle,
    f: impl FnOnce(&FamilyState) -> Result<()> + Send + 'static,
) -> Result<View, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<FamilyState>();
        f(&state).map_err(text)?;
        // A raiz do ficheiro já serviu: não fica à espera de outra vez.
        *state.file.lock().unwrap() = None;
        Ok(state.view(&app.state::<State>().me.public()))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub(crate) async fn family_view(app: AppHandle) -> Result<View, String> {
    // Fora da thread da janela: a vista lê o disco e percorre a lista toda.
    tauri::async_runtime::spawn_blocking(move || app.state::<FamilyState>().view(&app.state::<State>().me.public()))
        .await
        .map_err(|e| e.to_string())
}

/// Repara o `familia.json` com atos que não valem (ver
/// [`Familia::reparar`]) e devolve a vista nova e onde ficou a cópia.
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

/// Gera a família a nascer e devolve o código. Ainda não grava nada.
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

/// Confere os dois grupos que se pediram, pela ordem de `pedir`.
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

/// Porque é que a palavra-passe não serve, ou `None` se serve.
#[tauri::command]
pub(crate) fn family_rate_password(password: String) -> Option<String> {
    root::acceptable(&Zeroizing::new(password)).err()
}

/// Larga a família a nascer e o ficheiro escolhido.
#[tauri::command]
pub(crate) fn family_give_up(app: AppHandle) {
    let state = app.state::<FamilyState>();
    *state.founding.lock().unwrap() = None;
    *state.file.lock().unwrap() = None;
}

/// Onde gravar o ficheiro da raiz, escolhido antes de criar.
enum Destination {
    #[cfg(not(target_os = "android"))]
    Path(PathBuf),
    #[cfg(target_os = "android")]
    Document(tauri_plugin_android_fs::FsUri),
}

/// Abre o seletor de gravar. `None` se a pessoa desistiu.
fn choose_destination(app: &AppHandle) -> Result<Option<Destination>> {
    #[cfg(not(target_os = "android"))]
    {
        use tauri_plugin_dialog::DialogExt;
        let Some(chosen) = app.dialog().file().set_file_name(FILE_NAME).blocking_save_file() else {
            return Ok(None);
        };
        let path = chosen.into_path().context("o seletor não deu um caminho")?;
        // O diálogo pode ter perguntado se substitui; a raiz nunca se grava
        // por cima (podia ser a única cópia de outra).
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
        // O SAF não troca nomes de forma atómica: escreve-se no documento
        // final e relê-se para conferir. Se não conferir, quem chama apaga-o
        // (não fica um backup vazio ou parcial com ar de bom).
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

/// Larga o destino que não chegou a servir. No Android o seletor já criou um
/// documento vazio; no desktop não há nada.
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

/// Cria a família a nascer. Com `palavra_passe`, escolhe primeiro onde gravar
/// o ficheiro cifrado e só o grava depois de a família existir. `None` se a
/// pessoa desistiu do seletor: nada mudou, e a família a nascer continua.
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

/// Abre o seletor, lê o ficheiro da raiz e confere que é desta família, sem
/// palavra-passe. Fica guardado até ao ato que a pedir. `false` se a pessoa
/// desistiu do seletor.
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

/// Com a raiz, este aparelho passa a administrador.
#[tauri::command]
pub(crate) async fn family_appoint_this(app: AppHandle, root: Root) -> Result<View, String> {
    let me = app.state::<State>().me.public();
    act(app, move |e| {
        e.family.appoint_this(&e.root(root)?, &me, &e.admin())
    })
    .await
}

/// Retira um administrador: com a raiz na hora, sem ela um pedido.
#[tauri::command]
pub(crate) async fn family_remove(app: AppHandle, admin: String, root: Option<Root>) -> Result<View, String> {
    act(app, move |e| {
        let root = root.map(|r| e.root(r)).transpose()?;
        e.family.remove(&key(&admin)?, root.as_ref(), &e.admin())
    })
    .await
}

/// Cancela os pedidos contra `visado` (com a raiz) ou contra este aparelho.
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

/// Revoga pelo nome ou pelo início da impressão, na lista inteira: serve
/// quando o painel mostra só parte dos membros.
#[tauri::command]
pub(crate) async fn family_revoke_by_name(app: AppHandle, name: String) -> Result<View, String> {
    act(app, move |e| e.family.revoke_by_name(&name, &e.admin())).await
}

/// Sai da família; o `familia.json` fica guardado ao lado.
#[tauri::command]
pub(crate) async fn family_leave(app: AppHandle) -> Result<View, String> {
    act(app, move |e| e.family.leave(&e.admin())).await
}

/// Aceita o convite de quem tem esta impressão: a pessoa comparou o número.
#[tauri::command]
pub(crate) async fn family_accept_invitation(app: AppHandle, fingerprint: String) -> Result<View, String> {
    act(app, move |e| {
        // O cartão só sai se entrar: se falhar (o disco, por exemplo), fica
        // para tentar outra vez.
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

/// Quem está em `destino`, para a pessoa comparar o número antes de inscrever.
#[tauri::command]
pub(crate) async fn family_who_is(app: AppHandle, destination: Neighbor) -> Result<Who, String> {
    let address = address_of(&app, &destination).await?;
    let who = exchange::identity_at(address).await.map_err(text)?;
    Ok(Who { name: displayable(&who.label), safety_number: who.safety_number() })
}

/// Inscreve quem está em `destino` e manda-lhe o convite. `numero` é o que a
/// pessoa disse ser igual; confere-se com a identidade que o destino
/// apresentar agora.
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
        let family = Family::load(dir.join("familia.json"));
        family.create(Founding::new(&me.public()).unwrap(), &dir.join("administracao")).unwrap();
        let mut panel = family.panel(&dir.join("administracao"), &me.public()).unwrap();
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
                ("view", "VistaDaFamilia", view.clone()),
                ("code", "Codigo", json(Code { groups: vec![s("ABCDE")], ask: [1, 2] }).unwrap()),
                ("who", "Quem", json(Who { name: s("n"), safety_number: s("1") }).unwrap()),
                ("created", "Criada", json(Created { view: View { problem: None, panel: None, invitations: vec![] }, notice: None }).unwrap()),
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
