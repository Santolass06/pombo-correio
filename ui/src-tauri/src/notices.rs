use std::path::PathBuf;

use pombo_correio_net::{Event, displayable, texts, trusted::fingerprint};
use serde::Serialize;

#[derive(Debug, PartialEq, Serialize)]
pub(crate) struct Notice {
    #[serde(skip)]
    tag: String,
    channel: &'static str,
    title: String,
    body: String,
    over: bool,
}

pub(crate) fn notice_of(e: &Event) -> Option<Notice> {
    let notice = |tag: String, title: String, body: String| Some(Notice { tag, channel: texts::FILES, title, body, over: false });
    match e {
        Event::Asked(ask) => notice(ask.id.clone(), texts::wants_to_send(&displayable(&ask.from.label)), displayable(&ask.file)),
        Event::NotYetAccepted { from, file, .. } => notice(fingerprint(from), texts::wants_to_send(&displayable(&from.label)), displayable(file)),
        Event::Received { id, path } => {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            notice(id.clone(), texts::ARRIVED.into(), displayable(&name))
        }
        Event::AskEnded { id } => Some(Notice { tag: id.clone(), channel: "", title: String::new(), body: String::new(), over: true }),
        _ => None,
    }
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
        assert_eq!((asked.tag.as_str(), asked.title.contains("Ana"), asked.body.as_str(), asked.over), ("a1", true, "photo.jpg", false));
        let ended = notice_of(&Event::AskEnded { id: "a1".into() }).unwrap();
        assert_eq!((ended.tag.as_str(), ended.over), ("a1", true));
        let arrived = notice_of(&Event::Received { id: "b2".into(), path: "/downloads/photo.jpg".into() }).unwrap();
        assert_eq!(arrived.body, "photo.jpg");
        assert_eq!(notice_of(&Event::Progress { id: "b2".into(), done: 1, total: 2, bytes: 1, bytes_per_sec: 1.0 }), None);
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
        assert!(std::fs::read_to_string(dir.join("notices/a1.json")).unwrap().contains(r#""over":true"#));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
