use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, SystemTime},
};

use pombo_correio_net::{displayable, settings::SettingsFile};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, utils::config::BundleType};
use tauri_plugin_updater::{Error, Update, UpdaterExt};

use crate::{CHANNEL, State, ToInterface};

const BETWEEN_LOOKS: Duration = Duration::from_hours(24);
const IS_IT_TIME: Duration = Duration::from_hours(1);
const IS_IT_QUIET: Duration = Duration::from_secs(2);
const LONGEST_NOTES: usize = 600;

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Stage {
    Offered,
    Downloading,
    Waiting,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct UpdateView {
    version: String,
    notes: String,
    installs: bool,
    stage: Stage,
}

#[derive(Debug, PartialEq, Serialize)]
pub(crate) struct UpdatesView {
    possible: bool,
    newer: Option<UpdateView>,
}

struct Found {
    update: Update,
    stage: Stage,
}

pub(crate) struct Updates {
    last_look: PathBuf,
    found: Mutex<Option<Found>>,
}

impl Updates {
    pub(crate) fn beside(data_dir: &Path) -> Self {
        Self { last_look: data_dir.join("last-look"), found: Mutex::new(None) }
    }

    fn looked_at(&self) -> Option<SystemTime> {
        std::fs::symlink_metadata(&self.last_look).ok()?.modified().ok()
    }

    fn looked_now(&self) {
        if let Err(e) = pombo_correio_core::regular::write_whole(&self.last_look, b"") {
            eprintln!("Could not record that updates were looked for: {e}");
        }
    }

    fn at(&self, stage: Stage) {
        if let Some(found) = self.found.lock().unwrap().as_mut() {
            found.stage = stage;
        }
    }

    fn start(&self) -> Option<Update> {
        let mut found = self.found.lock().unwrap();
        let found = found.as_mut().filter(|f| f.stage == Stage::Offered)?;
        found.stage = Stage::Downloading;
        Some(found.update.clone())
    }
}

fn is_time(last: Option<SystemTime>, now: SystemTime) -> bool {
    last.is_none_or(|last| now.duration_since(last).map_or(true, |since| since >= BETWEEN_LOOKS))
}

fn installs(bundle: Option<&BundleType>) -> bool {
    matches!(bundle, Some(BundleType::AppImage | BundleType::Nsis | BundleType::Msi | BundleType::App))
}

fn not_ours(error: &Error) -> bool {
    matches!(
        error,
        Error::Minisign(_) | Error::Base64(_) | Error::SignatureUtf8(_) | Error::SignedVersionMismatch { .. } | Error::MissingSignedVersion
    )
}

fn why(error: &Error) -> String {
    if not_ours(error) { "this update is not ours: nothing was installed".into() } else { format!("the update was not installed: {error}") }
}

fn unanswered(error: &Error) -> bool {
    matches!(error, Error::Reqwest(e) if e.is_connect() || e.is_timeout())
}

fn possible(app: &AppHandle) -> bool {
    app.config().plugins.0.get("updater").and_then(|u| u["pubkey"].as_str()).is_some_and(|key| !key.is_empty())
}

fn changed(app: &AppHandle) {
    let _ = app.emit(CHANNEL, ToInterface::Update);
}

async fn look(app: &AppHandle) {
    let updates = app.state::<Updates>();
    let answer = match app.updater() {
        Ok(updater) => updater.check().await,
        Err(e) => Err(e),
    };
    if !answer.as_ref().is_err_and(unanswered) {
        updates.looked_now();
    }
    match answer {
        Ok(Some(update)) => {
            let mut found = updates.found.lock().unwrap();
            if found.as_ref().is_none_or(|f| f.stage == Stage::Offered) {
                *found = Some(Found { update, stage: Stage::Offered });
            }
        }
        Ok(None) => {}
        Err(e) => eprintln!("Could not look for updates: {e}"),
    }
    changed(app);
}

pub(crate) async fn look_every_day(app: AppHandle, settings: Arc<SettingsFile>) {
    if !possible(&app) {
        return;
    }
    let mut clock = tokio::time::interval(IS_IT_TIME);
    clock.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut changes = settings.changes();
    loop {
        tokio::select! {
            _ = clock.tick() => {}
            Ok(()) = changes.changed() => {}
        }
        let chosen = settings.now();
        if !chosen.set_up || !chosen.look_for_updates || settings.on_mobile_data() {
            continue;
        }
        if is_time(app.state::<Updates>().looked_at(), SystemTime::now()) {
            look(&app).await;
        }
        if chosen.install_updates
            && installs(tauri::utils::platform::bundle_type().as_ref())
            && let Err(text) = install(&app).await
        {
            let _ = app.emit(CHANNEL, ToInterface::Alert { text });
        }
    }
}

fn previous(app: &AppHandle) -> Option<PathBuf> {
    let place = if cfg!(target_os = "linux") { tauri::process::current_binary(&app.env()).ok()? } else { return None };
    let mut name = place.file_name()?.to_owned();
    name.push(".previous");
    Some(place.with_file_name(name))
}

fn keep(place: &Path, previous: &Path) -> std::io::Result<()> {
    let _ = std::fs::remove_file(previous);
    std::fs::hard_link(place, previous).or_else(|_| std::fs::copy(place, previous).map(|_| ()))
}

pub(crate) fn started(app: &AppHandle) {
    if let Some(previous) = previous(app) {
        let _ = std::fs::remove_file(previous);
    }
}

async fn install(app: &AppHandle) -> Result<(), String> {
    let updates = app.state::<Updates>();
    let Some(update) = updates.start() else { return Ok(()) };
    changed(app);
    let done = match update.download(|_, _| {}, || {}).await {
        Ok(bytes) => {
            updates.at(Stage::Waiting);
            changed(app);
            let mut clock = tokio::time::interval(IS_IT_QUIET);
            while app.state::<State>().cancellables.moving() {
                clock.tick().await;
            }
            put_in_place(app, &update, bytes).await
        }
        Err(e) => Err(e),
    };
    match done {
        Ok(()) => {
            app.request_restart();
            Ok(())
        }
        Err(e) => {
            if not_ours(&e) {
                *updates.found.lock().unwrap() = None;
            }
            updates.at(Stage::Offered);
            changed(app);
            Err(why(&e))
        }
    }
}

async fn put_in_place(app: &AppHandle, update: &Update, bytes: Vec<u8>) -> Result<(), Error> {
    let (app, update) = (app.clone(), update.clone());
    let placed = tauri::async_runtime::spawn_blocking(move || {
        if let (Some(previous), Ok(place)) = (previous(&app), tauri::process::current_binary(&app.env())) {
            keep(&place, &previous)?;
        }
        update.install(bytes).inspect_err(|_| started(&app))
    });
    placed.await?
}

#[tauri::command]
pub(crate) fn updates(app: AppHandle) -> UpdatesView {
    let state = app.state::<Updates>();
    let found = state.found.lock().unwrap();
    let newer = found.as_ref().map(|f| UpdateView {
        version: displayable(&f.update.version),
        notes: f.update.body.as_deref().unwrap_or_default().chars().take(LONGEST_NOTES).collect(),
        installs: installs(tauri::utils::platform::bundle_type().as_ref()),
        stage: f.stage,
    });
    UpdatesView { possible: possible(&app), newer }
}

#[tauri::command]
pub(crate) async fn install_update(app: AppHandle) -> Result<(), String> {
    install(&app).await
}

#[tauri::command]
pub(crate) fn update_later(app: AppHandle) {
    let state = app.state::<Updates>();
    let mut found = state.found.lock().unwrap();
    if found.as_ref().is_some_and(|f| f.stage == Stage::Offered) {
        *found = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::check_ts_fixture;
    use serde_json::to_value as json;

    #[test]
    fn updates_structures() {
        let newer = UpdateView { version: "0.2.0".into(), notes: "n".into(), installs: true, stage: Stage::Waiting };
        check_ts_fixture(
            "ipc_updates.fixture.ts",
            &[
                ("newer", "UpdatesView", json(UpdatesView { possible: true, newer: Some(newer) }).unwrap()),
                ("none", "UpdatesView", json(UpdatesView { possible: false, newer: None }).unwrap()),
            ],
        );
    }

    #[test]
    fn it_looks_at_most_once_a_day_and_a_clock_put_back_does_not_stop_it() {
        let now = SystemTime::now();
        assert!(is_time(None, now));
        assert!(!is_time(Some(now - Duration::from_hours(23)), now));
        assert!(is_time(Some(now - Duration::from_hours(24)), now));
        assert!(is_time(Some(now + Duration::from_hours(48)), now));
    }

    #[test]
    fn only_what_the_app_put_there_itself_is_replaced_by_it() {
        for ours in [BundleType::AppImage, BundleType::Nsis, BundleType::Msi, BundleType::App] {
            assert!(installs(Some(&ours)));
        }
        for of_the_system in [None, Some(BundleType::Deb), Some(BundleType::Rpm)] {
            assert!(!installs(of_the_system.as_ref()));
        }
    }

    #[test]
    fn an_old_version_under_a_new_number_is_said_not_to_be_ours() {
        let ours = "this update is not ours: nothing was installed";
        assert_eq!(why(&Error::SignedVersionMismatch { signed: "0.1.0".into(), announced: "9.0.0".into() }), ours);
        assert_eq!(why(&Error::MissingSignedVersion), ours);
        assert_eq!(why(&Error::Network("503".into())), "the update was not installed: `503`");
    }

    #[test]
    fn the_app_that_was_replaced_is_kept_beside() {
        let dir = std::env::temp_dir().join(format!("pombo-updates-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (place, previous) = (dir.join("app"), dir.join("app.previous"));
        std::fs::write(&place, "old").unwrap();
        std::fs::write(&previous, "older").unwrap();
        keep(&place, &previous).unwrap();
        std::fs::remove_file(&place).unwrap();
        std::fs::write(&place, "new").unwrap();
        assert_eq!(pombo_correio_core::regular::read_text(&previous, 16).unwrap(), "old");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_day_is_remembered_when_the_app_opens_again() {
        let dir = std::env::temp_dir().join(format!("pombo-last-look-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(Updates::beside(&dir).looked_at(), None);
        Updates::beside(&dir).looked_now();
        assert!(!is_time(Updates::beside(&dir).looked_at(), SystemTime::now()));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
