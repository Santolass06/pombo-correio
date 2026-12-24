use std::{collections::BTreeMap, sync::Arc};

use pombo_correio_core::identity::Identity;
use pombo_correio_net::{
    asks::{Answer, Asks},
    displayable,
    data_dir::DataDir,
    receive::unfinished_files,
    settings::{Folder, KEEP_RECEIVING, Language, SPOKEN_LANGUAGE, Settings, SettingsFile, Theme},
};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager};

use crate::{State, family::FamilyState};

#[derive(Serialize)]
pub(crate) struct Person {
    fingerprint: String,
    name: String,
    member: bool,
    without_asking: bool,
    blocked: bool,
}

#[derive(Serialize)]
pub(crate) struct SettingsView {
    set_up: bool,
    person: String,
    shown_as: String,
    language: Language,
    theme: Theme,
    large_text: bool,
    simple_mode: bool,
    hidden: bool,
    mobile_data: bool,
    notices: bool,
    keep_receiving: bool,
    look_for_updates: bool,
    install_updates: bool,
    folder: Option<String>,
    people: Vec<Person>,
}

#[derive(Serialize)]
pub(crate) struct Storage {
    total: u64,
    unfinished: u64,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum Change {
    SetUp,
    Person { name: String },
    Language { language: Language },
    Theme { theme: Theme },
    LargeText { on: bool },
    SimpleMode { on: bool },
    Hidden { on: bool },
    MobileData { on: bool },
    Notices { on: bool },
    KeepReceiving { on: bool },
    LookForUpdates { on: bool },
    InstallUpdates { on: bool },
    UsualFolder,
    WithoutAsking { fingerprint: String, on: bool },
    Blocked { fingerprint: String, on: bool },
}

fn view(settings: &Settings, device: &str, members: &BTreeMap<String, String>, accepted: &BTreeMap<String, String>) -> SettingsView {
    let mut names = settings.blocked.clone();
    for known in [&settings.without_asking, accepted, members] {
        names.extend(known.clone());
    }
    let people = names
        .into_iter()
        .map(|(fingerprint, name)| Person {
            name: displayable(&name),
            member: members.contains_key(&fingerprint),
            without_asking: settings.without_asking.contains_key(&fingerprint),
            blocked: settings.blocked.contains_key(&fingerprint),
            fingerprint,
        })
        .collect();
    SettingsView { set_up: settings.set_up, person: settings.person.clone(), shown_as: settings.label(device), language: settings.language, theme: settings.theme, large_text: settings.large_text, simple_mode: settings.simple_mode, hidden: settings.hidden, mobile_data: settings.mobile_data, notices: settings.notices, keep_receiving: settings.keep_receiving, look_for_updates: settings.look_for_updates, install_updates: settings.install_updates, folder: settings.folder.as_ref().map(|f| f.name.clone()), people }
}

fn mark(list: &mut BTreeMap<String, String>, fingerprint: String, name: Option<String>, on: bool) -> Result<(), String> {
    if !on {
        list.remove(&fingerprint);
        return Ok(());
    }
    list.insert(fingerprint, name.ok_or("this device is not known here")?);
    Ok(())
}

fn change(file: &SettingsFile, me: &Identity, device: &str, asks: &Asks, before: &SettingsView, change: Change) -> Result<(), String> {
    let name_of = |fingerprint: &str| before.people.iter().find(|p| p.fingerprint == fingerprint).map(|p| p.name.clone());
    let blocked = match &change {
        Change::Blocked { fingerprint, on: true } => Some(fingerprint.clone()),
        _ => None,
    };
    let mut done = Ok(());
    file.change(|s| {
        done = match change {
            Change::Person { name } => {
                s.person = displayable(name.trim());
                me.rename(s.label(device));
                Ok(())
            }
            Change::SetUp => {
                s.set_up = true;
                Ok(())
            }
            Change::LargeText { on } => {
                s.large_text = on;
                Ok(())
            }
            Change::Language { language } => {
                s.language = language;
                Ok(())
            }
            Change::Theme { theme } => {
                s.theme = theme;
                Ok(())
            }
            Change::SimpleMode { on } => {
                s.simple_mode = on;
                Ok(())
            }
            Change::Hidden { on } => {
                s.hidden = on;
                Ok(())
            }
            Change::MobileData { on } => {
                s.mobile_data = on;
                Ok(())
            }
            Change::Notices { on } => {
                s.notices = on;
                Ok(())
            }
            Change::LookForUpdates { on } => {
                s.look_for_updates = on;
                Ok(())
            }
            Change::InstallUpdates { on } => {
                s.install_updates = on;
                Ok(())
            }
            Change::KeepReceiving { on } => {
                s.keep_receiving = on;
                Ok(())
            }
            Change::UsualFolder => {
                s.folder = None;
                Ok(())
            }
            Change::WithoutAsking { fingerprint, on } => {
                let name = name_of(&fingerprint);
                mark(&mut s.without_asking, fingerprint, name, on)
            }
            Change::Blocked { fingerprint, on } => {
                let name = name_of(&fingerprint);
                mark(&mut s.blocked, fingerprint, name, on)
            }
        };
    })
    .map_err(|e| {
        me.rename(file.now().label(device));
        format!("{e:#}")
    })?;
    done?;
    if let Some(blocked) = blocked {
        for ask in asks.pending() {
            if pombo_correio_net::trusted::fingerprint(&ask.from) == blocked {
                asks.answer(&ask.id, Answer::No);
            }
        }
    }
    Ok(())
}

pub(crate) fn asks_unless_chosen(settings: &Arc<SettingsFile>) -> Arc<Asks> {
    let (chosen, sizes) = (settings.clone(), settings.clone());
    Asks::unless_and_for_the_size(
        Arc::new(move |who| chosen.now().receives_without_asking(&who.fingerprint())),
        Arc::new(move |size| sizes.asks_for_the_size(size)),
    )
}

fn view_now(app: &AppHandle) -> SettingsView {
    let (state, family) = (app.state::<State>(), &app.state::<FamilyState>().family);
    let mine = state.me.public().fingerprint();
    let members = family.list().map_or_default(|list| list.members(&family.matured()));
    let members = members.into_iter().filter(|(who, _)| *who != mine).map(|(who, name)| (hex::encode(who), name)).collect();
    view(&state.settings.now(), &state.device, &members, &state.trusted.known())
}

fn leave_for_the_service(data_dir: &std::path::Path, settings: &Settings) -> std::io::Result<()> {
    let language = match settings.language {
        Language::System => None,
        Language::English => Some("en"),
        Language::Portuguese => Some("pt"),
    };
    for (name, said) in [(KEEP_RECEIVING, settings.keep_receiving.then_some("")), (SPOKEN_LANGUAGE, language)] {
        let marker = data_dir.join(name);
        match said {
            Some(said) => std::fs::write(marker, said)?,
            None => match std::fs::remove_file(marker) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
                _ => {}
            },
        }
    }
    Ok(())
}

#[tauri::command]
pub(crate) fn settings(app: AppHandle) -> SettingsView {
    view_now(&app)
}

#[tauri::command]
pub(crate) fn change_setting(app: AppHandle, to: Change) -> Result<SettingsView, String> {
    let state = app.state::<State>();
    let blocked = match &to {
        Change::Blocked { fingerprint, on: true } => Some(fingerprint.clone()),
        _ => None,
    };
    change(&state.settings, &state.me, &state.device, &state.asks, &view_now(&app), to)?;
    if let Ok(data_dir) = app.path().app_data_dir() {
        leave_for_the_service(&data_dir, &state.settings.now()).map_err(|e| e.to_string())?;
    }
    if let Some(blocked) = blocked {
        state.requests.lock().unwrap().remove(&blocked);
    }
    Ok(view_now(&app))
}

#[cfg(not(target_os = "android"))]
fn chosen_folder(_app: &AppHandle, place: Option<String>) -> Result<Option<Folder>, String> {
    let Some(place) = place else { return Ok(None) };
    let path = std::path::Path::new(&place);
    let trial = path.join(format!(".pombo-{}", std::process::id()));
    std::fs::write(&trial, b"").and_then(|()| std::fs::remove_file(&trial)).map_err(|e| format!("this folder cannot be written to: {e}"))?;
    Ok(Some(Folder { name: path.display().to_string(), place }))
}

#[cfg(target_os = "android")]
fn chosen_folder(app: &AppHandle, _place: Option<String>) -> Result<Option<Folder>, String> {
    use tauri_plugin_android_fs::AndroidFsExt;
    let afs = app.android_fs();
    let Some(folder) = afs.picker().pick_dir(None, false).map_err(|e| e.to_string())? else { return Ok(None) };
    afs.picker().persist_uri_permission(&folder).map_err(|e| e.to_string())?;
    let name = afs.get_name(&folder).map_err(|e| e.to_string())?;
    Ok(Some(Folder { place: serde_json::to_string(&folder).map_err(|e| e.to_string())?, name }))
}

#[tauri::command]
pub(crate) async fn choose_folder(app: AppHandle, place: Option<String>) -> Result<SettingsView, String> {
    tauri::async_runtime::spawn_blocking(move || {
        if let Some(folder) = chosen_folder(&app, place)? {
            app.state::<State>().settings.change(|s| s.folder = Some(folder)).map_err(|e| format!("{e:#}"))?;
        }
        Ok(view_now(&app))
    })
    .await
    .map_err(|e| e.to_string())?
}

fn size_of(folder: &std::path::Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(folder) else { return 0 };
    entries
        .flatten()
        .filter_map(|e| Some((e.path(), e.metadata().ok()?)))
        .map(|(path, m)| if m.is_dir() { size_of(&path) } else { m.len() })
        .sum()
}

fn storage_of(data_dir: &std::path::Path, now: std::time::SystemTime) -> Storage {
    let unfinished = unfinished_files(&DataDir::new(data_dir).received(), now);
    Storage { total: size_of(data_dir), unfinished: unfinished.iter().map(|(_, size)| size).sum() }
}

fn clear(data_dir: &std::path::Path, now: std::time::SystemTime) -> Storage {
    for (path, _) in unfinished_files(&DataDir::new(data_dir).received(), now) {
        let _ = std::fs::remove_file(path);
    }
    storage_of(data_dir, now)
}

async fn in_the_data_dir(app: AppHandle, look: fn(&std::path::Path, std::time::SystemTime) -> Storage) -> Result<Storage, String> {
    let data_dir = app.path().app_data_dir().map_err(|e| e.to_string())?;
    tauri::async_runtime::spawn_blocking(move || look(&data_dir, std::time::SystemTime::now())).await.map_err(|e| e.to_string())
}

#[tauri::command]
pub(crate) async fn storage(app: AppHandle) -> Result<Storage, String> {
    in_the_data_dir(app, storage_of).await
}

#[tauri::command]
pub(crate) async fn clear_unfinished(app: AppHandle) -> Result<Storage, String> {
    in_the_data_dir(app, clear).await
}

#[tauri::command]
pub(crate) fn answer_ask(app: AppHandle, id: String, answer: Answer) -> Result<(), String> {
    app.state::<State>().asks.answer(&id, answer).then_some(()).ok_or_else(|| "this file is no longer waiting for an answer".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use pombo_correio_core::chunk::Manifest;
    use pombo_correio_net::asks::{Said, Through};

    fn named(who: &str, name: &str) -> BTreeMap<String, String> {
        [(who.to_string(), name.to_string())].into()
    }

    #[test]
    fn settings_structures() {
        let shown = view(&Settings { simple_mode: true, ..Default::default() }, "laptop", &named("a", "Ana"), &named("b", "Rui"));
        assert_eq!(shown.people.iter().map(|p| (p.name.as_str(), p.member)).collect::<Vec<_>>(), [("Ana", true), ("Rui", false)]);
        crate::check_ts_fixture("ipc_settings.fixture.ts", &[
            ("settings", "SettingsView", serde_json::to_value(shown).unwrap()),
            ("storage", "Storage", serde_json::to_value(Storage { total: 2, unfinished: 1 }).unwrap()),
        ]);
        for (kind, extra) in [("set_up", ""), ("large_text", ""), ("simple_mode", ""), ("hidden", ""), ("mobile_data", ""), ("notices", ""), ("keep_receiving", ""), ("look_for_updates", ""), ("install_updates", ""), ("without_asking", r#","fingerprint":"a""#), ("blocked", r#","fingerprint":"a""#)] {
            serde_json::from_str::<Change>(&format!(r#"{{"kind":"{kind}","on":true{extra}}}"#)).unwrap();
        }
    }

    #[test]
    fn a_new_name_is_the_one_others_see_from_then_on() {
        let (file, me) = (SettingsFile::in_memory(Settings::default()), Identity::generate("laptop"));
        let shown = || view(&file.now(), "laptop", &BTreeMap::new(), &BTreeMap::new());
        change(&file, &me, "laptop", &Asks::nobody(), &shown(), Change::Person { name: " Ana ".into() }).unwrap();
        assert_eq!((me.label().as_str(), shown().shown_as.as_str(), shown().person.as_str()), ("Ana · laptop", "Ana · laptop", "Ana"));
        change(&file, &me, "laptop", &Asks::nobody(), &shown(), Change::Person { name: String::new() }).unwrap();
        assert_eq!(me.label(), "laptop");
    }

    #[test]
    fn the_service_is_told_only_what_was_chosen() {
        let dir = std::env::temp_dir().join(format!("pombo-service-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let left = |s: Settings| {
            leave_for_the_service(&dir, &s).unwrap();
            (dir.join(KEEP_RECEIVING).exists(), std::fs::read_to_string(dir.join(SPOKEN_LANGUAGE)).ok())
        };
        assert_eq!(left(Settings { keep_receiving: true, language: Language::Portuguese, ..Default::default() }), (true, Some("pt".into())));
        assert_eq!(left(Settings { language: Language::English, ..Default::default() }), (false, Some("en".into())));
        assert_eq!(left(Settings::default()), (false, None));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn being_set_up_turns_on_nothing_else() {
        let (file, me) = (SettingsFile::in_memory(Settings::default()), Identity::generate("laptop"));
        let shown = view(&file.now(), "laptop", &BTreeMap::new(), &BTreeMap::new());
        assert!(!shown.set_up);
        change(&file, &me, "laptop", &Asks::nobody(), &shown, Change::SetUp).unwrap();
        assert_eq!(file.now(), Settings { set_up: true, ..Default::default() });
    }

    #[test]
    fn clearing_deletes_only_what_stopped_arriving_and_says_what_is_left() {
        let dir = std::env::temp_dir().join(format!("pombo-storage-{}", std::process::id()));
        let received = DataDir::new(&dir).received();
        std::fs::create_dir_all(&received).unwrap();
        std::fs::write(received.join("a.partial"), [0; 700]).unwrap();
        std::fs::write(received.join("whole.jpg"), [0; 200]).unwrap();
        let now = std::time::SystemTime::now();
        let seen = |s: Storage| (s.total, s.unfinished);
        assert_eq!(seen(clear(&dir, now)), (900, 0), "a file still arriving was deleted");
        let later = now + pombo_correio_net::receive::STILL_ARRIVING_WITHIN * 2;
        assert_eq!((seen(storage_of(&dir, later)), seen(clear(&dir, later))), ((900, 700), (200, 0)));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_blocked_device_stays_in_the_list_to_be_unblocked_and_what_it_was_asking_is_refused() {
        let file = Arc::new(SettingsFile::in_memory(Settings::default()));
        let asks = asks_unless_chosen(&file);
        let ana = Identity::generate("Ana").public();
        let who = pombo_correio_net::trusted::fingerprint(&ana);
        let manifest = Manifest::from_reader("photo.jpg", 5, std::io::Cursor::new(b"photo".to_vec())).unwrap();
        asks.may_receive(&ana, &manifest, "session", Through::ThisNetwork);
        let shown = || view(&file.now(), "laptop", &BTreeMap::new(), &BTreeMap::new());

        let unknown = change(&file, &Identity::generate("laptop"), "laptop", &asks, &shown(), Change::Blocked { fingerprint: who.clone(), on: true });
        assert!(unknown.is_err() && file.now().blocked.is_empty(), "a device nobody knows was blocked without a name");

        let known = view(&file.now(), "laptop", &named(&who, "Ana"), &BTreeMap::new());
        change(&file, &Identity::generate("laptop"), "laptop", &asks, &known, Change::Blocked { fingerprint: who.clone(), on: true }).unwrap();
        assert_eq!(asks.said("session"), Some(Said::No));
        assert!(shown().people.iter().any(|p| p.fingerprint == who && p.blocked && p.name == "Ana"));
        change(&file, &Identity::generate("laptop"), "laptop", &asks, &shown(), Change::Blocked { fingerprint: who, on: false }).unwrap();
        assert!(shown().people.is_empty());
    }

    #[test]
    fn a_device_chosen_in_the_simple_mode_is_not_asked_about_from_then_on() {
        let file = Arc::new(SettingsFile::in_memory(Settings::default()));
        let asks = asks_unless_chosen(&file);
        let ana = Identity::generate("Ana").public();
        let who = pombo_correio_net::trusted::fingerprint(&ana);
        let manifest = Manifest::from_reader("photo.jpg", 5, std::io::Cursor::new(b"photo".to_vec())).unwrap();
        let asked = || !matches!(asks.may_receive(&ana, &manifest, "session", Through::ThisNetwork), pombo_correio_net::asks::Verdict::Go);
        let known = view(&file.now(), "laptop", &named(&who, "Ana"), &BTreeMap::new());
        change(&file, &Identity::generate("laptop"), "laptop", &asks, &known, Change::WithoutAsking { fingerprint: who, on: true }).unwrap();
        assert!(asked(), "the simple mode is still off");
        change(&file, &Identity::generate("laptop"), "laptop", &asks, &known, Change::SimpleMode { on: true }).unwrap();
        assert!(!asked());
    }
}
