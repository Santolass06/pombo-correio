use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};

use pombo_correio_core::regular;
use serde::{Deserialize, Serialize};

use crate::{
    Event, Listener,
    relayed::RelayAt,
    send::{self, Aftermath},
    texts,
};

pub const LOOK_EVERY: Duration = Duration::from_secs(120);
const FORGOTTEN_BY_THE_RELAY_AFTER: u64 = 8 * 24 * 60 * 60;
const ANSWER_WITHIN: Duration = Duration::from_secs(30);
const LARGEST_FILE: u64 = 16 << 20;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Left {
    pub relay: RelayAt,
    pub deposit: String,
    pub withdraw: [u8; 32],
    pub last: bool,
    pub at: u64,
}

impl Left {
    fn forgotten(&self, now: u64) -> bool {
        now >= self.at.saturating_add(FORGOTTEN_BY_THE_RELAY_AFTER)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Outgoing {
    pub file: String,
    pub place: String,
    pub to: [u8; 32],
    pub name: String,
    pub left: Option<Left>,
    pub kept: bool,
    #[serde(skip)]
    running: bool,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Saved {
    outgoing: BTreeMap<String, Outgoing>,
    #[serde(default)]
    to_withdraw: Vec<Left>,
}

pub struct Outbox {
    path: PathBuf,
    saved: Mutex<Saved>,
}

async fn within<T>(asking: impl Future<Output = anyhow::Result<T>>) -> Option<T> {
    tokio::time::timeout(ANSWER_WITHIN, asking).await.ok()?.ok()
}

impl Outbox {
    pub fn load(path: PathBuf) -> Self {
        let saved = match regular::read(&path, LARGEST_FILE) {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|_| {
                let _ = regular::set_aside(&path, ".unreadable");
                Saved::default()
            }),
            Err(_) => Saved::default(),
        };
        Self { path, saved: Mutex::new(saved) }
    }

    fn change<T>(&self, change: impl FnOnce(&mut Saved) -> T) -> T {
        let mut saved = self.saved.lock().unwrap();
        let changed = change(&mut saved);
        if let Ok(bytes) = serde_json::to_vec(&*saved) {
            let _ = regular::write_whole(&self.path, &bytes);
        }
        changed
    }

    pub fn add(&self, key: &str, source: &dyn crate::Source, to: [u8; 32], name: &str) {
        let Some(place) = source.place() else { return };
        let outgoing = Outgoing { file: source.name(), place, to, name: name.into(), left: None, kept: false, running: true };
        self.change(|s| s.outgoing.insert(key.into(), outgoing));
    }

    fn forget(&self, key: &str) -> bool {
        let known = self.saved.lock().unwrap().outgoing.contains_key(key);
        known && self.change(|s| s.outgoing.remove(key)).is_some()
    }

    pub fn give_up(&self, key: &str) {
        self.give_up_if(key, |_| true);
    }

    pub fn give_up_at_rest(&self, key: &str) -> bool {
        self.give_up_if(key, |o| !o.running)
    }

    fn give_up_if(&self, key: &str, which: impl Fn(&Outgoing) -> bool) -> bool {
        if !self.saved.lock().unwrap().outgoing.get(key).is_some_and(&which) {
            return false;
        }
        self.change(|s| {
            let given_up = s.outgoing.remove(key);
            let known = given_up.is_some();
            s.to_withdraw.extend(given_up.and_then(|o| o.left));
            known
        })
    }

    pub fn all(&self) -> Vec<(String, Outgoing)> {
        self.saved.lock().unwrap().outgoing.iter().map(|(key, o)| (key.clone(), o.clone())).collect()
    }

    pub fn follow(self: &Arc<Self>, key: String, then: Listener) -> Listener {
        let outbox = self.clone();
        Arc::new(move |e| {
            match &e {
                Event::Deposited { left } => outbox.update(&key, |o| o.left = Some(left.clone())),
                Event::Kept { .. } => outbox.update(&key, |o| (o.kept, o.running) = (true, false)),
                Event::Sent { .. } => drop(outbox.forget(&key)),
                Event::Cancelled { .. } | Event::Failed { .. } => outbox.give_up(&key),
                _ => {}
            }
            then(e);
        })
    }

    fn update(&self, key: &str, change: impl FnOnce(&mut Outgoing)) {
        self.change(|s| s.outgoing.get_mut(key).map(change));
    }

    fn send_again(&self, key: &str) -> Option<Outgoing> {
        self.change(|s| {
            let o = s.outgoing.get_mut(key)?;
            s.to_withdraw.extend(o.left.take());
            (o.kept, o.running) = (false, true);
            Some(o.clone())
        })
    }

    pub async fn look(&self, now: u64, tell: &(dyn Fn(&str, Event) + Send + Sync)) -> Vec<(String, Outgoing)> {
        let mut again = Vec::new();
        for (key, o) in self.all().into_iter().filter(|(_, o)| !o.running) {
            let found = match &o.left {
                Some(left) => within(send::look_back(left)).await,
                None => Some(Aftermath::Unfinished),
            };
            let ended = match found {
                Some(Aftermath::Delivered) => Some(Event::Sent { id: String::new() }),
                Some(Aftermath::Kept) => {
                    if !o.kept {
                        self.update(&key, |o| o.kept = true);
                        tell(&key, Event::Kept { id: String::new() });
                    }
                    continue;
                }
                Some(Aftermath::Gone) if o.kept => Some(Event::Failed { id: String::new(), error: texts::NOT_COLLECTED.into() }),
                Some(Aftermath::Refused) => Some(Event::Failed { id: String::new(), error: texts::for_sender(crate::protocol::Rejection::Declined).into() }),
                None if o.kept && o.left.as_ref().is_some_and(|left| left.forgotten(now)) => {
                    Some(Event::Failed { id: String::new(), error: texts::NEVER_KNOWN.into() })
                }
                None if o.kept => continue,
                _ => None,
            };
            if let Some(ended) = ended {
                if self.forget(&key) {
                    tell(&key, ended);
                }
            } else if let Some(o) = self.send_again(&key) {
                tell(&key, Event::Waiting { id: String::new(), file: o.file.clone() });
                again.push((key, o));
            }
        }
        self.withdraw_what_was_abandoned(now).await;
        again
    }

    pub async fn withdraw_what_was_abandoned(&self, now: u64) {
        let abandoned = self.saved.lock().unwrap().to_withdraw.clone();
        for left in abandoned {
            if left.forgotten(now) || within(send::withdraw(&left)).await.is_some() {
                self.change(|s| s.to_withdraw.retain(|l| *l != left));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("pombo-outbox-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir.join("outbox.json")
    }

    fn left() -> Left {
        let relay = RelayAt { address: "192.0.2.1:9".parse().unwrap(), fingerprint: [7; 32] };
        Left { relay, deposit: "d".into(), withdraw: [3; 32], last: true, at: 100 }
    }

    #[test]
    fn what_is_on_its_way_is_there_after_a_restart_until_it_ends() {
        let path = at("restart");
        let outbox = Arc::new(Outbox::load(path.clone()));
        let source = crate::PathSource("/photos/a.jpg".into());
        for key in ["sent", "failed", "cancelled", "kept", "midway"] {
            outbox.add(key, &source, [1; 32], "Phone");
        }
        let id = String::new;
        let told = Arc::new(Mutex::new(0));
        let count = told.clone();
        let tell = |key: &str, e: Event| {
            let count = count.clone();
            outbox.follow(key.into(), Arc::new(move |_| *count.lock().unwrap() += 1))(e);
        };
        for key in ["sent", "failed", "cancelled"] {
            tell(key, Event::Deposited { left: Left { deposit: key.into(), ..left() } });
        }
        tell("failed", Event::Failed { id: id(), error: "e".into() });
        tell("cancelled", Event::Cancelled { id: id() });
        tell("sent", Event::Sent { id: id() });
        tell("kept", Event::Deposited { left: left() });
        tell("kept", Event::Kept { id: id() });
        assert_eq!(*told.lock().unwrap(), 8, "every event goes on to the screen");

        let to_withdraw: Vec<_> = Outbox::load(path.clone()).saved.lock().unwrap().to_withdraw.iter().map(|l| l.deposit.clone()).collect();
        assert_eq!(to_withdraw, ["failed", "cancelled"], "what ended badly and is still at the relay has to be withdrawn");
        let again = Outbox::load(path).all();
        let seen: Vec<_> = again.iter().map(|(key, o)| (key.as_str(), o.kept, o.left.is_some(), o.running)).collect();
        assert_eq!(seen, [("kept", true, true, false), ("midway", false, false, false)]);
        assert_eq!((again[0].1.place.as_str(), again[0].1.file.as_str(), again[0].1.to), ("/photos/a.jpg", "a.jpg", [1; 32]));
    }

    #[test]
    fn a_source_that_cannot_be_opened_again_is_not_written_down() {
        struct Nowhere;
        impl crate::Source for Nowhere {
            fn name(&self) -> String {
                "a.jpg".into()
            }
            fn open(&self) -> std::io::Result<std::fs::File> {
                Err(std::io::ErrorKind::NotFound.into())
            }
        }
        let path = at("nowhere");
        let outbox = Outbox::load(path.clone());
        outbox.add("k", &Nowhere, [1; 32], "Phone");
        assert!(outbox.all().is_empty() && Outbox::load(path).all().is_empty());
    }

    #[test]
    fn an_unreadable_outbox_is_set_aside_and_a_new_one_works() {
        let path = at("unreadable");
        std::fs::write(&path, b"{half").unwrap();
        let outbox = Outbox::load(path.clone());
        assert!(outbox.all().is_empty());
        outbox.add("k", &crate::PathSource("/a".into()), [1; 32], "Phone");
        assert_eq!(Outbox::load(path.clone()).all().len(), 1);
        let kept_aside = std::fs::read_dir(path.parent().unwrap()).unwrap().count();
        assert_eq!(kept_aside, 2, "the unreadable file was thrown away");
    }
}
