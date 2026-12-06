//! Network transfer: discovery, sending, receiving.
//!
//! Kept apart from `cli` because the graphical interface needs exactly the
//! same logic. The only difference between the two is what is done with the
//! events: the CLI prints them, the interface draws them.
//!
//! That is why this layer **does not write to the terminal**. It communicates
//! through [`Event`], delivered to a closure the caller provides.
#![cfg_attr(test, allow(clippy::disallowed_methods, reason = "os testes releem os ficheiros que eles próprios escreveram"))]

pub mod trusted;
pub mod discovery;
pub mod limit;
pub mod destinations;
mod disk;
pub mod send;
pub mod family;
pub mod panel;
pub mod exchange;
pub mod metrics;
pub mod data_dir;
pub mod device_name;
pub mod protocol;
pub mod receive;
pub mod texts;
mod registry;

pub use metrics::Metrics;
pub use registry::Cancellables;

use std::{sync::Arc, time::Duration};

use pombo_correio_core::identity::PublicIdentity;

/// How long to wait before giving the other side up as lost. The defaults
/// suit a home network; tests shorten them.
#[derive(Debug, Clone, Copy)]
pub struct Deadlines {
    /// Sender: how long it waits for a connection to the destination.
    pub link: Duration,
    /// Sender: how long it waits for a short reply from the destination.
    pub reply: Duration,
    /// How long a reception holds out without bytes arriving. The sender holds
    /// out twice as long, so the receiver's explanation arrives first.
    pub inactivity: Duration,
    /// How long an accepted offer waits for the chunks to be sent.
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
    /// Slack for the other side to read or sync `bytes` on disk, in the worst
    /// reasonable case (a slow card, at 20 MB/s).
    fn disk_slack(&self, bytes: u64) -> Duration {
        Duration::from_secs(bytes / 20_000_000)
    }
}

/// Everything that happens during a transfer.
///
/// One type for both sides: the interface puts them in the same panel, and
/// splitting them would mean duplicating the routing for nothing in return.
#[derive(Debug, Clone)]
pub enum Event {
    /// The server is up. `announced` is false if mDNS failed: that does not
    /// stop receiving, but the address has to be typed by hand.
    Listening { port: u16, announced: bool },

    /// A transfer proposal arrived.
    Offer {
        id: String,
        /// Tells this transfer apart from another of the same content. Empty when
        /// there are no chunks left to send.
        session: String,
        from: PublicIdentity,
        file: String,
        size: u64,
        /// Previous name, if the device was accepted under another name.
        previous_name: Option<String>,
        /// Chunks already on disk from an earlier attempt.
        resume: u32,
        total: u32,
    },

    /// For the receiver: a device not yet accepted wanted to send. The offer
    /// was rejected; if the person accepts it, the sender tries again.
    NotYetAccepted { from: PublicIdentity, file: String, size: u64 },

    /// For the sender: who it is talking to.
    Destination { who: PublicIdentity },

    /// Chunks completed so far, bytes moved in this session, and the speed in
    /// bytes per second.
    ///
    /// The speed is measured **here**, inside the transfer loop, where the time
    /// is exact. The interface cannot compute it from when events arrive: they
    /// cross the IPC in bursts, and the time between arrivals is not the real
    /// time of the transfer.
    Progress {
        id: String,
        done: u32,
        total: u32,
        bytes: u64,
        bytes_per_sec: f64,
    },

    /// File complete and verified.
    Received { id: String, path: std::path::PathBuf },

    /// Send complete.
    Sent { id: String },

    /// Cancelled by the sender. What already arrived stays on disk, so resuming
    /// still works: cancelling does not lose the work done.
    Cancelled { id: String },

    /// Something went wrong. The transfer can be resumed.
    Failed { id: String, error: String },

    /// For the receiver: an admin invited this device to the family, and the
    /// invitation checks out. Accepting is up to the person
    /// ([`exchange::accept`]), after comparing the inviter's number.
    Invitation(exchange::Invitation),
}

/// Source of a file to send.
///
/// Keeps `send` platform-agnostic: on desktop and in the CLI the source is a
/// path on disk; on Android it is a `content://` URI from the picker, which
/// is not a path but which the plugin resolves into a `std::fs::File`. `send`
/// only needs to know the name and to open a fresh reader (it opens twice,
/// once for the manifest and once for streaming), so `open` always gives a
/// new handle, positioned at the start.
pub trait Source: Send + Sync {
    fn name(&self) -> String;
    fn open(&self) -> std::io::Result<std::fs::File>;
}

/// Text from another machine, ready to display: no control characters (a
/// name with escape sequences takes over the terminal) nor the ones that
/// reverse reading direction (they make `fdp.exe` look like a PDF).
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

/// Longest name (of a device or a file) that is displayed.
pub const MAX_NAME: usize = 120;

/// Only the digits of a safety number count: it may arrive with spaces,
/// hyphens or nothing in between, depending on who wrote it.
pub fn digits(number: &str) -> String {
    number.chars().filter(char::is_ascii_digit).collect()
}

/// A name from the network, ready to display: [`readable`] and capped, so a
/// huge name does not stretch the window or the terminal.
pub fn displayable(name: &str) -> String {
    let clean = readable(name);
    if clean.chars().count() <= MAX_NAME {
        return clean;
    }
    clean.chars().take(MAX_NAME - 1).chain(std::iter::once('…')).collect()
}

/// The most common source: a path on disk (desktop, CLI).
pub struct PathSource(pub std::path::PathBuf);

impl Source for PathSource {
    fn name(&self) -> String {
        self.0
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "ficheiro".into())
    }
    fn open(&self) -> std::io::Result<std::fs::File> {
        pombo_correio_core::regular::open(&self.0)
    }
}

/// Cancellation signal shared between the transfer and whoever says stop.
/// It can be awaited: nobody polls it with a timer.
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

/// A signal that never fires, for those who do not need to cancel: the CLI
/// is interrupted with Ctrl+C, which kills the process.
pub fn no_cancellation() -> Cancel {
    Default::default()
}

/// Port every device listens on. Outside the reserved ranges and easy to
/// remember.
pub const DEFAULT_PORT: u16 = 53318;

/// Tells the other side that a transfer was cancelled.
///
/// On a **new connection**, on purpose: the cancellation cannot travel over
/// the transfer's connection, which is precisely being cut; the notice would
/// die with it. Each device runs a server, so whoever cancels knocks on the
/// other's door to tell it.
///
/// Best-effort: if the other side has no server (the CLI sending, for
/// instance) or has already disconnected, there is nothing to do and it is
/// not an error.
///
/// It carries the session, so the other side stops only this transfer and not
/// another of the same content, and the canceller's signature, without which
/// the other side does not stop.
/// The identity a Pombo-Correio publishes, from `request` (a `GET` of
/// [`protocol::ROUTE_IDENTITY`]). A 404 there is another version (the routes
/// changed in S7b): it is said as such, not as a JSON error.
pub(crate) async fn read_identity(
    request: reqwest::RequestBuilder,
    unreachable: &'static str,
) -> anyhow::Result<pombo_correio_core::identity::PublicIdentity> {
    use anyhow::Context;
    let reply = request.send().await.context(unreachable)?;
    if reply.status() == reqwest::StatusCode::NOT_FOUND {
        anyhow::bail!("{}", texts::for_sender(protocol::Rejection::DifferentVersion));
    }
    reply.json().await.context("esse aparelho não respondeu como um Pombo-Correio")
}

pub(crate) async fn notify_cancellation(base: &str, id: &str, session: &str, notice: &protocol::Cancellation) {
    let client = reqwest::Client::new();
    let url = format!("{base}{}?session={session}", protocol::route_for(protocol::ROUTE_CANCEL, id));
    // Tries more than once: the notice must arrive before the other side gives
    // up on the cut stream, and a single POST can fail or be delayed if the
    // other side's server is busy receiving. Best-effort: if no attempt gets
    // through, it is not an error (the other side may not even have a server).
    for _ in 0..3 {
        if client
            .post(&url)
            .json(notice)
            .timeout(std::time::Duration::from_secs(2))
            .send()
            .await
            .is_ok_and(|r| r.status().is_success())
        {
            return;
        }
        #[expect(clippy::disallowed_methods, reason = "intervalo entre tentativas de avisar o outro lado")]
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
}

/// Where the events go.
pub type Listener = Arc<dyn Fn(Event) + Send + Sync>;

/// A listener that throws everything away, for tests and for those who do
/// not care.
pub fn silence() -> Listener {
    Arc::new(|_| {})
}

#[cfg(test)]
mod readable_tests {
    #[test]
    fn strips_what_controls_the_terminal_and_keeps_the_rest() {
        assert_eq!(super::readable("a\u{1b}[2Jb\rc\nd\u{202e}e"), "a?[2Jb?c?d?e");
        assert_eq!(super::readable("férias — praia (1).jpg 📷"), "férias — praia (1).jpg 📷");
        let long = super::displayable(&"x".repeat(10_000));
        assert_eq!(long.chars().count(), super::MAX_NAME);
        assert!(long.ends_with('…'));
    }
}

#[cfg(test)]
mod contract {
    /// This layer does not write to the terminal: it communicates through
    /// `Event`. A `println!` here would break the app without a console, and
    /// with `stdout` closed (`| head`) `std` panics (paid for twice already).
    #[test]
    fn the_net_crate_does_not_write_to_the_terminal() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        for item in std::fs::read_dir(&dir).unwrap() {
            let path = item.unwrap().path();
            let code = std::fs::read_to_string(&path).unwrap();
            for forbidden in ["println!", "print!(", "eprintln!", "eprint!(", "dbg!("] {
                let found = code.lines().filter(|l| l.contains(forbidden) && !l.trim_start().starts_with("//")).count();
                // This function names them, and is the only exception.
                let here = path.ends_with("lib.rs") as usize;
                assert!(found <= here, "{} usa {forbidden}", path.display());
            }
        }
    }
}
