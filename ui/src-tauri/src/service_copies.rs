use std::path::{Path, PathBuf};
use std::time::Duration;

use pombo_correio_core::regular;
use serde::{Deserialize, Serialize};

const TAKEN_WITHIN: Duration = Duration::from_secs(30);
const LOOK_EVERY: Duration = Duration::from_millis(200);
const ANSWER_LIMIT: u64 = 64 << 10;

#[derive(Debug, Serialize)]
pub(crate) struct Request {
    pub(crate) path: PathBuf,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) folder: Option<String>,
}

#[derive(Debug, PartialEq, Deserialize)]
pub(crate) struct Copy {
    pub(crate) uri: String,
    pub(crate) name: String,
    pub(crate) in_folder: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Answer {
    Copied(Copy),
    Failed(String),
}

#[derive(Clone)]
pub(crate) struct ServiceCopies {
    folder: PathBuf,
}

impl ServiceCopies {
    pub(crate) fn beside(data_dir: &Path) -> Self {
        let folder = data_dir.join("copies");
        for left in std::fs::read_dir(&folder).into_iter().flatten().flatten() {
            let _ = std::fs::remove_file(left.path());
        }
        let _ = std::fs::create_dir_all(&folder);
        Self { folder }
    }

    pub(crate) async fn copy(&self, id: &str, request: &Request) -> anyhow::Result<Copy> {
        let (asked, answer) = (self.folder.join(format!("{id}.json")), self.folder.join(format!("{id}.answer")));
        regular::write_whole(&asked, &serde_json::to_vec(request)?)?;
        let mut look = tokio::time::interval(LOOK_EVERY);
        let withdrawn_at = tokio::time::Instant::now() + TAKEN_WITHIN;
        while !answer.exists() {
            if tokio::time::Instant::now() >= withdrawn_at && std::fs::remove_file(&asked).is_ok() {
                anyhow::bail!("the service did not take the file");
            }
            look.tick().await;
        }
        let text = regular::read_text(&answer, ANSWER_LIMIT);
        let _ = std::fs::remove_file(&answer);
        match serde_json::from_str(&text?)? {
            Answer::Copied(copy) => Ok(copy),
            Answer::Failed(why) => anyhow::bail!(why),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn on_a_stopped_clock(test: impl Future<Output = ()>) {
        tokio::runtime::Builder::new_current_thread().enable_time().start_paused(true).build().unwrap().block_on(test);
    }

    fn copies(name: &str) -> ServiceCopies {
        let dir = std::env::temp_dir().join(format!("pombo-copies-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        ServiceCopies::beside(&dir)
    }

    fn request() -> Request {
        Request { path: "/inside/photo.jpg".into(), folder: None }
    }

    async fn take(copies: &ServiceCopies) -> String {
        let asked = copies.folder.join("a1.json");
        let mut look = tokio::time::interval(LOOK_EVERY);
        while !asked.exists() {
            look.tick().await;
        }
        let text = regular::read_text(&asked, ANSWER_LIMIT).unwrap();
        std::fs::remove_file(asked).unwrap();
        text
    }

    #[test]
    fn a_copy_taken_is_waited_for_however_long_it_lasts() {
        on_a_stopped_clock(async {
            let (copies, request) = (copies("taken"), request());
            let service = async {
                assert_eq!(take(&copies).await, r#"{"path":"/inside/photo.jpg"}"#);
                tokio::time::sleep_until(tokio::time::Instant::now() + TAKEN_WITHIN * 20).await;
                let answer = br#"{"copied":{"uri":"content://1","name":"photo (1).jpg","in_folder":false}}"#;
                regular::write_whole(&copies.folder.join("a1.answer"), answer).unwrap();
            };
            let (copy, ()) = tokio::join!(copies.copy("a1", &request), service);
            assert_eq!(copy.unwrap(), Copy { uri: "content://1".into(), name: "photo (1).jpg".into(), in_folder: false });
            assert_eq!(std::fs::read_dir(&copies.folder).unwrap().count(), 0);
        });
    }

    #[test]
    fn a_request_nobody_takes_is_withdrawn_so_the_service_cannot_copy_it_later() {
        on_a_stopped_clock(async {
            let copies = copies("withdrawn");
            let asked = tokio::time::Instant::now();
            assert!(copies.copy("a1", &request()).await.is_err());
            assert!(asked.elapsed() >= TAKEN_WITHIN);
            assert_eq!(std::fs::read_dir(&copies.folder).unwrap().count(), 0);
        });
    }

    #[test]
    fn a_copy_that_failed_says_why() {
        on_a_stopped_clock(async {
            let (copies, request) = (copies("failed"), request());
            let service = async {
                take(&copies).await;
                regular::write_whole(&copies.folder.join("a1.answer"), br#"{"failed":"no space"}"#).unwrap();
            };
            let (copy, ()) = tokio::join!(copies.copy("a1", &request), service);
            assert_eq!(copy.unwrap_err().to_string(), "no space");
        });
    }

    #[test]
    fn what_a_process_that_died_left_is_not_an_answer_to_the_next() {
        let copies = copies("left");
        std::fs::write(copies.folder.join("a1.answer"), "old").unwrap();
        let again = ServiceCopies::beside(copies.folder.parent().unwrap());
        assert_eq!(std::fs::read_dir(&again.folder).unwrap().count(), 0);
    }
}
