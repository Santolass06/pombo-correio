use std::{collections::BTreeMap, sync::Arc};

use pombo_correio_net::{
    asks::{Answer, Asks},
    displayable,
    settings::{Settings, SettingsFile},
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
    simple_mode: bool,
    hidden: bool,
    people: Vec<Person>,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum Change {
    SimpleMode { on: bool },
    Hidden { on: bool },
    WithoutAsking { fingerprint: String, on: bool },
    Blocked { fingerprint: String, on: bool },
}

fn view(settings: &Settings, members: &BTreeMap<String, String>, accepted: &BTreeMap<String, String>) -> SettingsView {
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
    SettingsView { simple_mode: settings.simple_mode, hidden: settings.hidden, people }
}

fn mark(list: &mut BTreeMap<String, String>, fingerprint: String, name: Option<String>, on: bool) -> Result<(), String> {
    if !on {
        list.remove(&fingerprint);
        return Ok(());
    }
    list.insert(fingerprint, name.ok_or("this device is not known here")?);
    Ok(())
}

fn change(file: &SettingsFile, asks: &Asks, before: &SettingsView, change: Change) -> Result<(), String> {
    let name_of = |fingerprint: &str| before.people.iter().find(|p| p.fingerprint == fingerprint).map(|p| p.name.clone());
    let blocked = match &change {
        Change::Blocked { fingerprint, on: true } => Some(fingerprint.clone()),
        _ => None,
    };
    let mut done = Ok(());
    file.change(|s| {
        done = match change {
            Change::SimpleMode { on } => {
                s.simple_mode = on;
                Ok(())
            }
            Change::Hidden { on } => {
                s.hidden = on;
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
    .map_err(|e| format!("{e:#}"))?;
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
    let settings = settings.clone();
    Asks::unless(Arc::new(move |who| settings.now().receives_without_asking(&who.fingerprint())))
}

fn view_now(app: &AppHandle) -> SettingsView {
    let (state, family) = (app.state::<State>(), &app.state::<FamilyState>().family);
    let mine = state.me.public().fingerprint();
    let members = family.list().map_or_default(|list| list.members(&family.matured()));
    let members = members.into_iter().filter(|(who, _)| *who != mine).map(|(who, name)| (hex::encode(who), name)).collect();
    view(&state.settings.now(), &members, &state.trusted.known())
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
    change(&state.settings, &state.asks, &view_now(&app), to)?;
    if let Some(blocked) = blocked {
        state.requests.lock().unwrap().remove(&blocked);
    }
    Ok(view_now(&app))
}

#[tauri::command]
pub(crate) fn answer_ask(app: AppHandle, id: String, answer: Answer) -> Result<(), String> {
    app.state::<State>().asks.answer(&id, answer).then_some(()).ok_or_else(|| "this file is no longer waiting for an answer".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use pombo_correio_core::{chunk::Manifest, identity::Identity};
    use pombo_correio_net::asks::{Said, Through};

    fn named(who: &str, name: &str) -> BTreeMap<String, String> {
        [(who.to_string(), name.to_string())].into()
    }

    #[test]
    fn settings_structures() {
        let shown = view(&Settings { simple_mode: true, ..Default::default() }, &named("a", "Ana"), &named("b", "Rui"));
        assert_eq!(shown.people.iter().map(|p| (p.name.as_str(), p.member)).collect::<Vec<_>>(), [("Ana", true), ("Rui", false)]);
        crate::check_ts_fixture("ipc_settings.fixture.ts", &[("settings", "SettingsView", serde_json::to_value(shown).unwrap())]);
        for (kind, extra) in [("simple_mode", ""), ("hidden", ""), ("without_asking", r#","fingerprint":"a""#), ("blocked", r#","fingerprint":"a""#)] {
            serde_json::from_str::<Change>(&format!(r#"{{"kind":"{kind}","on":true{extra}}}"#)).unwrap();
        }
    }

    #[test]
    fn a_blocked_device_stays_in_the_list_to_be_unblocked_and_what_it_was_asking_is_refused() {
        let file = Arc::new(SettingsFile::in_memory(Settings::default()));
        let asks = asks_unless_chosen(&file);
        let ana = Identity::generate("Ana").public();
        let who = pombo_correio_net::trusted::fingerprint(&ana);
        let manifest = Manifest::from_reader("photo.jpg", 5, std::io::Cursor::new(b"photo".to_vec())).unwrap();
        asks.may_receive(&ana, &manifest, "session", Through::ThisNetwork);
        let shown = || view(&file.now(), &BTreeMap::new(), &BTreeMap::new());

        let unknown = change(&file, &asks, &shown(), Change::Blocked { fingerprint: who.clone(), on: true });
        assert!(unknown.is_err() && file.now().blocked.is_empty(), "a device nobody knows was blocked without a name");

        let known = view(&file.now(), &named(&who, "Ana"), &BTreeMap::new());
        change(&file, &asks, &known, Change::Blocked { fingerprint: who.clone(), on: true }).unwrap();
        assert_eq!(asks.said("session"), Some(Said::No));
        assert!(shown().people.iter().any(|p| p.fingerprint == who && p.blocked && p.name == "Ana"));
        change(&file, &asks, &shown(), Change::Blocked { fingerprint: who, on: false }).unwrap();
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
        let known = view(&file.now(), &named(&who, "Ana"), &BTreeMap::new());
        change(&file, &asks, &known, Change::WithoutAsking { fingerprint: who, on: true }).unwrap();
        assert!(asked(), "the simple mode is still off");
        change(&file, &asks, &known, Change::SimpleMode { on: true }).unwrap();
        assert!(!asked());
    }
}
