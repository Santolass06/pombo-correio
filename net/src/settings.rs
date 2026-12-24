use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::Mutex,
};

use anyhow::Context;
use pombo_correio_core::regular;
use serde::{Deserialize, Serialize};

pub const LARGEST_WITHOUT_ASKING_ON_MOBILE_DATA: u64 = 100_000_000;
const LARGEST_FILE: u64 = 1 << 20;
pub const ON_MOBILE_DATA: &str = "on-mobile-data";
pub const KEEP_RECEIVING: &str = "keep-receiving";
pub const SPOKEN_LANGUAGE: &str = "language";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Language {
    #[default]
    System,
    English,
    Portuguese,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Theme {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Folder {
    pub place: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
#[expect(clippy::struct_excessive_bools, reason = "each is one switch on the settings screen")]
pub struct Settings {
    pub set_up: bool,
    pub person: String,
    pub language: Language,
    pub theme: Theme,
    pub large_text: bool,
    pub simple_mode: bool,
    pub without_asking: BTreeMap<String, String>,
    pub blocked: BTreeMap<String, String>,
    pub hidden: bool,
    pub mobile_data: bool,
    pub notices: bool,
    pub keep_receiving: bool,
    pub look_for_updates: bool,
    pub install_updates: bool,
    pub folder: Option<Folder>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            set_up: false,
            person: String::new(),
            language: Language::System,
            theme: Theme::System,
            large_text: false,
            simple_mode: false,
            without_asking: BTreeMap::new(),
            blocked: BTreeMap::new(),
            hidden: false,
            mobile_data: false,
            notices: true,
            keep_receiving: false,
            look_for_updates: true,
            install_updates: false,
            folder: None,
        }
    }
}

impl Settings {
    pub fn blocks(&self, fingerprint: &[u8; 32]) -> bool {
        self.blocked.contains_key(&hex::encode(fingerprint))
    }

    pub fn receives_without_asking(&self, fingerprint: &[u8; 32]) -> bool {
        self.simple_mode && !self.blocks(fingerprint) && self.without_asking.contains_key(&hex::encode(fingerprint))
    }

    pub fn asks_before_sending(&self, size: u64, metered: bool) -> bool {
        metered && !self.mobile_data && size >= LARGEST_WITHOUT_ASKING_ON_MOBILE_DATA
    }

    pub fn label(&self, device: &str) -> String {
        let person = crate::displayable(self.person.trim());
        let both = if person.is_empty() { device.to_string() } else { format!("{person} · {device}") };
        crate::device_name::limit_to(&both)
    }
}

pub struct SettingsFile {
    path: Option<PathBuf>,
    now: Mutex<Settings>,
    changed: tokio::sync::watch::Sender<()>,
}

impl SettingsFile {
    pub fn load(path: PathBuf) -> (Self, Option<String>) {
        let (now, notice) = match regular::read(&path, LARGEST_FILE) {
            Ok(bytes) => match serde_json::from_slice(&bytes) {
                Ok(settings) => (settings, None),
                Err(_) => (Settings::default(), Some(set_aside(&path))),
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (Settings::default(), None),
            Err(_) => (Settings::default(), Some(set_aside(&path))),
        };
        (Self { path: Some(path), now: Mutex::new(now), changed: tokio::sync::watch::channel(()).0 }, notice)
    }

    pub fn in_memory(now: Settings) -> Self {
        Self { path: None, now: Mutex::new(now), changed: tokio::sync::watch::channel(()).0 }
    }

    pub fn now(&self) -> Settings {
        self.now.lock().unwrap().clone()
    }

    pub fn on_mobile_data(&self) -> bool {
        self.path.as_ref().is_some_and(|path| path.with_file_name(ON_MOBILE_DATA).exists())
    }

    pub fn asks_for_the_size(&self, size: u64) -> bool {
        self.now().asks_before_sending(size, self.on_mobile_data())
    }

    pub fn changes(&self) -> tokio::sync::watch::Receiver<()> {
        self.changed.subscribe()
    }

    pub fn change(&self, change: impl FnOnce(&mut Settings)) -> anyhow::Result<Settings> {
        let mut now = self.now.lock().unwrap();
        let mut new = now.clone();
        change(&mut new);
        if let Some(path) = &self.path {
            regular::write_whole(path, &serde_json::to_vec_pretty(&new)?).context("could not save the settings")?;
        }
        *now = new.clone();
        self.changed.send_replace(());
        Ok(new)
    }
}

fn set_aside(path: &Path) -> String {
    let kept = regular::set_aside(path, ".unreadable").map_or_else(|_| "it could not be kept".into(), |to| format!("it was kept as {}", to.display()));
    format!("the settings could not be read and are back to the safe ones ({kept}): blocked devices have to be blocked again")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("pombo-settings-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn a_file_too_large_to_be_ours_is_set_aside_and_said() {
        let path = dir("too-large").join("settings.json");
        std::fs::write(&path, vec![b' '; usize::try_from(LARGEST_FILE).unwrap() + 1]).unwrap();
        let (file, notice) = SettingsFile::load(path.clone());
        assert_eq!(file.now(), Settings::default());
        assert!(notice.is_some() && !path.exists());
    }

    #[test]
    fn what_was_chosen_survives_and_what_an_older_file_lacks_gets_the_safe_value() {
        let path = dir("survives").join("settings.json");
        let (file, notice) = SettingsFile::load(path.clone());
        assert_eq!((file.now(), notice), (Settings::default(), None));
        let mut changes = file.changes();
        file.change(|s| {
            s.simple_mode = true;
            s.without_asking.insert(hex::encode([1; 32]), "Ana".into());
        })
        .unwrap();
        assert!(changes.has_changed().unwrap());
        changes.borrow_and_update();
        let (again, notice) = SettingsFile::load(path.clone());
        assert_eq!((again.now(), notice), (file.now(), None));

        regular::write_whole(&path, br#"{"hidden":true,"from_tomorrow":1}"#).unwrap();
        assert_eq!(SettingsFile::load(path).0.now(), Settings { hidden: true, ..Settings::default() });
    }

    #[test]
    fn unreadable_settings_go_back_to_the_safe_ones_and_say_so() {
        let folder = dir("unreadable");
        let path = folder.join("settings.json");
        regular::write_whole(&path, b"{\"simple_mode\":tr").unwrap();
        let (file, notice) = SettingsFile::load(path);
        assert!(!file.now().simple_mode && notice.unwrap().contains("blocked again"));
        assert_eq!(std::fs::read_dir(folder).unwrap().count(), 1, "the damaged file was not kept");
    }

    #[test]
    fn only_a_chosen_device_in_the_simple_mode_and_not_blocked_is_received_without_asking() {
        let (ana, rui) = ([1u8; 32], [2u8; 32]);
        let mut s = Settings::default();
        s.without_asking.insert(hex::encode(ana), "Ana".into());
        assert!(!s.receives_without_asking(&ana), "the simple mode is off");
        s.simple_mode = true;
        assert!(s.receives_without_asking(&ana) && !s.receives_without_asking(&rui));
        s.blocked.insert(hex::encode(ana), "Ana".into());
        assert!(!s.receives_without_asking(&ana) && s.blocks(&ana) && !s.blocks(&rui));
    }

    #[test]
    fn mobile_data_asks_from_a_hundred_megabytes_unless_told_not_to() {
        let mut s = Settings::default();
        let limit = LARGEST_WITHOUT_ASKING_ON_MOBILE_DATA;
        assert!(s.asks_before_sending(limit, true) && !s.asks_before_sending(limit - 1, true) && !s.asks_before_sending(limit, false));
        s.mobile_data = true;
        assert!(!s.asks_before_sending(limit, true));
    }

    #[test]
    fn the_phone_says_it_is_on_mobile_data_with_a_file_beside_the_settings() {
        let folder = dir("mobile");
        let (file, _) = SettingsFile::load(folder.join("settings.json"));
        let large = LARGEST_WITHOUT_ASKING_ON_MOBILE_DATA;
        assert!(!file.asks_for_the_size(large));
        std::fs::write(folder.join(ON_MOBILE_DATA), "").unwrap();
        assert!(file.asks_for_the_size(large) && !file.asks_for_the_size(large - 1));
    }

    #[test]
    fn the_name_others_see_is_the_persons_with_the_device_beside_it() {
        let mut s = Settings::default();
        assert_eq!(s.label("laptop"), "laptop");
        s.person = " Ana\u{202e} ".into();
        assert_eq!(s.label("laptop"), "Ana? · laptop");
        s.person = "a".repeat(200);
        assert!(s.label("laptop").len() <= crate::device_name::MAX_NAME);
    }
}
