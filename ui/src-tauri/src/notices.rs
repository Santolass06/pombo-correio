use std::path::PathBuf;

use pombo_correio_net::{Event, displayable, trusted::fingerprint};
use serde::Serialize;
use tauri::AppHandle;
#[cfg(desktop)]
use tauri::{Emitter, Manager};

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Kind {
    WantsToSend,
    Arrived,
    Over,
    Family,
}

#[derive(Debug, PartialEq, Serialize)]
pub(crate) struct Notice {
    #[serde(skip)]
    tag: String,
    kind: Kind,
    from: String,
    file: String,
}

pub(crate) fn notice_of(e: &Event) -> Option<Notice> {
    let notice = |tag: String, kind: Kind, from: &str, file: &str| Some(Notice { tag, kind, from: displayable(from), file: displayable(file) });
    match e {
        Event::Asked(ask) => notice(ask.id.clone(), Kind::WantsToSend, &ask.from.label, &ask.file),
        Event::NotYetAccepted { from, file, .. } => notice(fingerprint(from), Kind::WantsToSend, &from.label, file),
        Event::Received { id, path } => notice(id.clone(), Kind::Arrived, "", &path.file_name().unwrap_or_default().to_string_lossy()),
        Event::AskEnded { id } => notice(id.clone(), Kind::Over, "", ""),
        _ => None,
    }
}

pub(crate) fn may_lead(request: &str, name: &str) -> Notice {
    Notice { tag: request.into(), kind: Kind::Family, from: displayable(name), file: String::new() }
}

pub(crate) struct Notices {
    folder: PathBuf,
}

impl Notices {
    pub(crate) fn beside(data_dir: &std::path::Path) -> Self {
        Self { folder: data_dir.join("notices") }
    }

    pub(crate) fn show(&self, notice: &Notice) {
        if let Ok(bytes) = serde_json::to_vec(notice)
            && self.folder.is_dir()
        {
            let _ = pombo_correio_core::regular::write_whole(&self.folder.join(format!("{}.json", notice.tag)), &bytes);
        }
    }

    pub(crate) fn tell(&self, app: &AppHandle, notice: &Notice) {
        self.show(notice);
        #[cfg(desktop)]
        if brings_the_app_to_mind(notice, app.webview_windows().values().any(|w| w.is_focused().unwrap_or(false))) {
            let _ = app.emit(crate::CHANNEL, crate::ToInterface::Notice { about: notice.kind, from: notice.from.clone(), file: notice.file.clone() });
        }
        #[cfg(not(desktop))]
        let _ = app;
    }
}

#[cfg(desktop)]
fn brings_the_app_to_mind(notice: &Notice, in_front: bool) -> bool {
    !in_front && notice.kind != Kind::Over
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn without_markup(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

#[tauri::command]
pub(crate) fn show_notice(app: AppHandle, title: String, body: String) -> Result<(), String> {
    #[cfg(desktop)]
    {
        use tauri_plugin_notification::NotificationExt;
        let body = if cfg!(target_os = "linux") { without_markup(&body) } else { body };
        app.notification().builder().title(title).body(body).show().map_err(|e| e.to_string())
    }
    #[cfg(not(desktop))]
    {
        let _ = (app, title, body);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pombo_correio_core::identity::Identity;
    use pombo_correio_net::asks::Ask;

    #[test]
    fn a_question_is_noticed_and_taken_down_when_it_ends_and_progress_is_not() {
        let ask = Ask { id: "a1".into(), from: Identity::generate("Ana").public(), file: "photo.jpg".into(), size: 5 };
        let asked = notice_of(&Event::Asked(ask)).unwrap();
        assert_eq!((asked.tag.as_str(), asked.kind, asked.from.as_str(), asked.file.as_str()), ("a1", Kind::WantsToSend, "Ana", "photo.jpg"));
        let ended = notice_of(&Event::AskEnded { id: "a1".into() }).unwrap();
        assert_eq!((ended.tag.as_str(), ended.kind), ("a1", Kind::Over));
        let arrived = notice_of(&Event::Received { id: "b2".into(), path: "/downloads/photo.jpg".into() }).unwrap();
        assert_eq!((arrived.kind, arrived.file.as_str()), (Kind::Arrived, "photo.jpg"));
        assert_eq!(notice_of(&Event::Progress { id: "b2".into(), done: 1, total: 2, bytes: 1, bytes_per_sec: 1.0 }), None);
    }

    #[test]
    fn the_desktop_is_told_only_away_from_the_window_and_never_that_a_question_is_over() {
        let family = may_lead("c3", "Phone");
        assert!(brings_the_app_to_mind(&family, false));
        assert!(!brings_the_app_to_mind(&family, true));
        assert!(!brings_the_app_to_mind(&notice_of(&Event::AskEnded { id: "a1".into() }).unwrap(), false));
    }

    #[test]
    fn a_file_name_cannot_dress_up_as_a_link_in_a_notice() {
        assert_eq!(without_markup(r#"<a href="x">R&D</a>.pdf"#), r#"&lt;a href="x"&gt;R&amp;D&lt;/a&gt;.pdf"#);
    }

    #[test]
    fn a_notice_is_written_only_where_somebody_reads_them() {
        let dir = std::env::temp_dir().join(format!("pombo-notices-{}", std::process::id()));
        let notices = Notices::beside(&dir);
        let one = notice_of(&Event::AskEnded { id: "a1".into() }).unwrap();
        notices.show(&one);
        assert!(!dir.exists());
        std::fs::create_dir_all(dir.join("notices")).unwrap();
        notices.show(&one);
        assert!(std::fs::read_to_string(dir.join("notices/a1.json")).unwrap().contains(r#""kind":"over""#));
        notices.show(&may_lead("c3", "Phone"));
        assert_eq!(std::fs::read_to_string(dir.join("notices/c3.json")).unwrap(), r#"{"kind":"family","from":"Phone","file":""}"#);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
