#![deny(unsafe_code)]
#![cfg_attr(test, allow(clippy::disallowed_methods, reason = "tests read back the files they wrote themselves"))]

pub mod trusted;
pub mod asks;
pub mod settings;
pub mod discovery;
pub mod limit;
pub mod destinations;
mod disk;
pub use disk::free_space;
pub mod send;
pub mod outbox;
pub mod beacon;
pub mod family;
pub mod guests;
pub mod panel;
pub mod exchange;
pub mod metrics;
pub mod data_dir;
pub mod keys;
pub mod relay_link;
pub mod relayed;
pub mod device_name;
pub mod protocol;
pub mod receive;
pub mod texts;
mod registry;

pub use metrics::Metrics;
pub use registry::Cancellables;

use std::{sync::Arc, time::Duration};

use pombo_correio_core::identity::PublicIdentity;

#[derive(Debug, Clone, Copy)]
pub struct Deadlines {
    pub link: Duration,
    pub reply: Duration,
    pub inactivity: Duration,
    pub pending_offer: Duration,
}

impl Default for Deadlines {
    fn default() -> Self {
        Self {
            link: Duration::from_secs(5),
            reply: Duration::from_secs(10),
            inactivity: Duration::from_secs(30),
            pending_offer: Duration::from_secs(60),
        }
    }
}

impl Deadlines {
    fn disk_slack(&self, bytes: u64) -> Duration {
        Duration::from_secs(bytes / 20_000_000)
    }

    fn reply_to_an_offer_of(&self, bytes: u64) -> Duration {
        self.reply + self.disk_slack(bytes)
    }

    fn reply_to_a_question_held(&self, held: Duration) -> Duration {
        self.reply + held
    }
}

#[derive(Debug, Clone)]
pub enum Event {
    Listening { port: u16, announced: bool },

    Offer {
        id: String,
        session: String,
        from: PublicIdentity,
        file: String,
        size: u64,
        previous_name: Option<String>,
        resume: u32,
        total: u32,
    },

    NotYetAccepted { from: PublicIdentity, file: String, size: u64 },

    Destination { who: PublicIdentity },

    Progress {
        id: String,
        done: u32,
        total: u32,
        bytes: u64,
        bytes_per_sec: f64,
    },

    Received { id: String, path: std::path::PathBuf },

    Sent { id: String },

    ThroughRelay,
    Deposited { left: outbox::Left },
    Waiting { id: String, file: String },
    AwaitingAnswer { id: String, file: String },
    Asked(asks::Ask),
    AskEnded { id: String },
    Kept { id: String },
    PartKept { id: String, part: u32, parts: u32, done: u32, total: u32 },

    Cancelled { id: String },

    Failed { id: String, error: String },

    Invitation(exchange::Invitation),
}

pub trait Source: Send + Sync {
    fn name(&self) -> String;
    fn open(&self) -> std::io::Result<std::fs::File>;
    fn place(&self) -> Option<String> {
        None
    }
}

pub fn readable(text: &str) -> String {
    text
        .chars()
        .map(|c| match c {
            '\u{200e}' | '\u{200f}' | '\u{061c}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' => '?',
            c if c.is_control() => '?',
            c => c,
        })
        .collect()
}

pub const MAX_NAME: usize = 120;

pub fn digits(number: &str) -> String {
    number.chars().filter(char::is_ascii_digit).collect()
}

pub fn displayable(name: &str) -> String {
    let clean = readable(name);
    if clean.chars().count() <= MAX_NAME {
        return clean;
    }
    clean.chars().take(MAX_NAME - 1).chain(std::iter::once('…')).collect()
}

pub struct PathSource(pub std::path::PathBuf);

impl Source for PathSource {
    fn name(&self) -> String {
        self.0
            .file_name().map_or_else(|| "file".into(), |n| n.to_string_lossy().into_owned())
    }
    fn open(&self) -> std::io::Result<std::fs::File> {
        pombo_correio_core::regular::open(&self.0)
    }
    fn place(&self) -> Option<String> {
        Some(self.0.to_str()?.into())
    }
}

#[derive(Clone, Default)]
pub struct Cancel(std::sync::Arc<CancelState>);

#[derive(Default)]
struct CancelState {
    set: std::sync::atomic::AtomicBool,
    woken: tokio::sync::Notify,
}

impl Cancel {
    pub fn cancel(&self) {
        self.0.set.store(true, std::sync::atomic::Ordering::SeqCst);
        self.0.woken.notify_waiters();
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.set.load(std::sync::atomic::Ordering::SeqCst)
    }

    pub async fn cancelled(&self) {
        loop {
            let woken = self.0.woken.notified();
            tokio::pin!(woken);
            woken.as_mut().enable();
            if self.is_cancelled() {
                return;
            }
            woken.await;
        }
    }

    pub(crate) fn same(&self, other: &Cancel) -> bool {
        std::sync::Arc::ptr_eq(&self.0, &other.0)
    }
}

pub fn no_cancellation() -> Cancel {
    Default::default()
}

pub const DEFAULT_PORT: u16 = 53318;

pub(crate) const ANSWER_LIMIT: usize = 64 << 10;

#[derive(Debug, Clone, Copy)]
pub struct Cut;

impl std::fmt::Display for Cut {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(texts::CONNECTION_ENDED)
    }
}

impl std::error::Error for Cut {}

pub(crate) fn unless_cut(e: anyhow::Error, what: &'static str) -> anyhow::Error {
    if e.is::<Cut>() { e } else { e.context(what) }
}

pub(crate) async fn body_within(mut reply: reqwest::Response, limit: usize) -> anyhow::Result<Vec<u8>> {
    if reply.content_length().is_some_and(|n| n > limit as u64) {
        anyhow::bail!("the answer is larger than {limit} bytes");
    }
    let mut body = Vec::new();
    while let Some(chunk) = reply.chunk().await.map_err(|_| anyhow::Error::new(Cut))? {
        if body.len() + chunk.len() > limit {
            anyhow::bail!("the answer is larger than {limit} bytes");
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

pub(crate) async fn json_within<T: serde::de::DeserializeOwned>(reply: reqwest::Response, limit: usize) -> anyhow::Result<T> {
    Ok(serde_json::from_slice(&body_within(reply, limit).await?)?)
}

pub(crate) async fn which_is_older(asked: &reqwest::Url) -> &'static str {
    use protocol::{Behind, ROUTE_VERSIONS, Rejection, SPOKEN, Versions};
    let undecided = texts::for_sender(Rejection::DifferentVersion);
    let Ok(url) = asked.join(ROUTE_VERSIONS) else { return undecided };
    let Ok(reply) = reqwest::Client::new().get(url).timeout(NOTICE_DEADLINE).send().await else { return undecided };
    if reply.status() == reqwest::StatusCode::NOT_FOUND {
        return texts::THEY_ARE_OLDER;
    }
    match json_within::<Versions>(reply, ANSWER_LIMIT).await.map(|theirs| SPOKEN.behind(theirs)) {
        Ok(Behind::Them) => texts::THEY_ARE_OLDER,
        Ok(Behind::Us) => texts::THIS_ONE_IS_OLDER,
        Ok(Behind::Neither) | Err(_) => undecided,
    }
}

pub(crate) async fn read_identity(
    request: reqwest::RequestBuilder,
    unreachable: &'static str,
) -> anyhow::Result<pombo_correio_core::identity::PublicIdentity> {
    use anyhow::Context;
    let reply = request.send().await.context(unreachable)?;
    if reply.status() == reqwest::StatusCode::NOT_FOUND {
        anyhow::bail!("{}", which_is_older(reply.url()).await);
    }
    json_within(reply, ANSWER_LIMIT).await.map_err(|e| unless_cut(e, "that device did not answer like a Pombo-Correio"))
}

pub(crate) async fn read_daily_key(
    request: reqwest::RequestBuilder,
    owner: &pombo_correio_core::identity::PublicIdentity,
) -> anyhow::Result<pombo_correio_core::xwing::XWingPublic> {
    let reply = request.send().await.map_err(|e| anyhow::anyhow!(send::friendly(&e)))?;
    if reply.status() == reqwest::StatusCode::NOT_FOUND {
        anyhow::bail!("{}", which_is_older(reply.url()).await);
    }
    let signed: pombo_correio_core::keyring::SignedKey =
        json_within(reply, ANSWER_LIMIT).await.map_err(|e| unless_cut(e, texts::KEY_NOT_PROVEN))?;
    anyhow::ensure!(signed.verify(owner), "{}", texts::KEY_NOT_PROVEN);
    Ok(signed.key)
}

pub(crate) const NOTICE_DEADLINE: std::time::Duration = std::time::Duration::from_secs(2);

pub(crate) async fn notify_cancellation(base: &str, session: &str, notice: &protocol::Cancellation) {
    let client = reqwest::Client::new();
    let url = format!("{base}{}", protocol::route_for(protocol::ROUTE_CANCEL, session));
    for _ in 0..3 {
        if client
            .post(&url)
            .json(notice)
            .timeout(NOTICE_DEADLINE)
            .send()
            .await
            .is_ok_and(|r| r.status().is_success())
        {
            return;
        }
        #[expect(clippy::disallowed_methods, reason = "the interval between attempts to notify the other side")]
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
}

pub type Listener = Arc<dyn Fn(Event) + Send + Sync>;

pub fn silence() -> Listener {
    Arc::new(|_| {})
}

#[cfg(test)]
mod readable_tests {
    #[test]
    fn strips_what_controls_the_terminal_and_keeps_the_rest() {
        assert_eq!(super::readable("a\u{1b}[2Jb\rc\nd\u{202e}e"), "a?[2Jb?c?d?e");
        assert_eq!(super::readable("holidays — beach (1).jpg 📷"), "holidays — beach (1).jpg 📷");
        let long = super::displayable(&"x".repeat(10_000));
        assert_eq!(long.chars().count(), super::MAX_NAME);
        assert!(long.ends_with('…'));
    }
}

#[cfg(test)]
mod notice_tests {
    use std::sync::{Arc, Mutex};

    async fn attempts_until_heard(refusals: usize) -> Vec<String> {
        let heard: Arc<Mutex<Vec<String>>> = Arc::default();
        let record = heard.clone();
        let app = axum::Router::new().fallback(move |uri: axum::http::Uri| {
            let mut heard = record.lock().unwrap();
            heard.push(uri.path().to_string());
            std::future::ready(if heard.len() > refusals { axum::http::StatusCode::OK } else { axum::http::StatusCode::BAD_GATEWAY })
        });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await });
        let me = pombo_correio_core::identity::Identity::generate("a");
        let notice = super::protocol::Cancellation { signature: me.sign(pombo_correio_core::hybrid::Domain::Cancellation, b"notice") };
        super::notify_cancellation(&base, "a1", &notice).await;
        heard.lock().unwrap().clone()
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_cancellation_is_told_once_and_again_only_if_it_was_not_taken() {
        let to = super::protocol::route_for(super::protocol::ROUTE_CANCEL, "a1");
        assert_eq!(attempts_until_heard(0).await, [to.as_str()]);
        assert_eq!(attempts_until_heard(1).await, [to.as_str(), to.as_str()]);
        assert_eq!(attempts_until_heard(9).await.len(), 3);
    }

    #[test]
    fn a_cut_connection_says_so() {
        assert_eq!(super::Cut.to_string(), super::texts::CONNECTION_ENDED);
    }
}

#[cfg(test)]
mod deadline_tests {
    #[test]
    fn a_big_file_gives_the_destination_one_more_second_per_20_mb_for_its_disk() {
        let d = super::Deadlines::default();
        assert_eq!(d.disk_slack(0), std::time::Duration::ZERO);
        assert_eq!(d.disk_slack(19_999_999), std::time::Duration::ZERO);
        assert_eq!(d.disk_slack(20_000_000), std::time::Duration::from_secs(1));
        assert_eq!(d.disk_slack(4_000_000_000), std::time::Duration::from_secs(200));
        assert_eq!(d.reply_to_an_offer_of(20_000_000), d.reply + std::time::Duration::from_secs(1));
    }

    #[test]
    fn asking_for_the_answer_outlasts_the_time_the_other_side_holds_the_question() {
        let d = super::Deadlines::default();
        let held = crate::send::HOLD_AN_ANSWER_FOR;
        assert_eq!(d.reply_to_a_question_held(held), held + d.reply, "a person who takes their time to say yes would end the send");
    }
}

#[cfg(test)]
mod answer_limit_tests {
    fn streamed(n: usize) -> axum::body::Body {
        let half = vec![b'x'; n / 2];
        let rest = vec![b'x'; n - n / 2];
        axum::body::Body::from_stream(futures_util::stream::iter([half, rest].map(|b| Ok::<_, std::io::Error>(bytes::Bytes::from(b)))))
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn an_answer_of_exactly_the_limit_is_read_and_one_byte_more_is_refused() {
        use axum::routing::get;
        let app = axum::Router::new()
            .route("/sized/100", get(|| async { vec![b'x'; 100] }))
            .route("/sized/101", get(|| async { vec![b'x'; 101] }))
            .route("/streamed/100", get(|| async { streamed(100) }))
            .route("/streamed/101", get(|| async { streamed(101) }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await });
        let client = reqwest::Client::new();
        for (path, fits) in [("sized/100", true), ("sized/101", false), ("streamed/100", true), ("streamed/101", false)] {
            let reply = client.get(format!("{base}/{path}")).send().await.unwrap();
            assert_eq!(reply.content_length().is_some(), path.starts_with("sized"), "{path}");
            assert_eq!(super::body_within(reply, 100).await.map(|b| b.len()).ok(), fits.then_some(100), "{path}");
        }
    }
}

#[cfg(test)]
mod contract {
    #[test]
    fn the_net_crate_does_not_write_to_the_terminal() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        for item in std::fs::read_dir(&dir).unwrap() {
            let path = item.unwrap().path();
            let code = std::fs::read_to_string(&path).unwrap();
            for forbidden in ["println!", "print!(", "eprintln!", "eprint!(", "dbg!("] {
                let found = code.lines().filter(|l| l.contains(forbidden) && !l.trim_start().starts_with("//")).count();
                let here = usize::from(path.ends_with("lib.rs"));
                assert!(found <= here, "{} uses {forbidden}", path.display());
            }
        }
    }
}
