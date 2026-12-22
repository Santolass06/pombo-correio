#![allow(dead_code)]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use pombo_correio_net::{Deadlines, Event, Listener};

pub async fn daily_key(
    port: u16,
    owner: &pombo_correio_core::identity::PublicIdentity,
) -> pombo_correio_core::xwing::XWingPublic {
    let url = format!("http://127.0.0.1:{port}{}", pombo_correio_net::protocol::ROUTE_KEY);
    #[expect(clippy::disallowed_methods, reason = "the answer of this test's own local server")]
    let signed: pombo_correio_core::keyring::SignedKey = reqwest::get(url).await.unwrap().json().await.unwrap();
    assert!(signed.verify(owner), "the test receiver's key is not signed by it");
    signed.key
}

pub fn a_daily_key_of(me: &pombo_correio_core::identity::Identity) -> axum::routing::MethodRouter {
    let mut ring = pombo_correio_core::keyring::Keyring::empty();
    ring.refresh(pombo_correio_net::keys::now());
    let signed = ring.newest(me).unwrap();
    axum::routing::get(move || {
        let signed = signed.clone();
        async move { axum::Json(signed) }
    })
}

pub const PATIENCE: Duration = Duration::from_secs(120);

pub fn patient_deadlines() -> Deadlines {
    Deadlines { link: PATIENCE, reply: PATIENCE, ..Default::default() }
}

#[allow(clippy::too_many_arguments)]
pub async fn send_source_patiently(
    me: &pombo_correio_core::identity::Identity,
    source: &dyn pombo_correio_net::Source,
    destination: std::net::SocketAddr,
    listener: Listener,
    cancel: pombo_correio_net::Cancel,
    metrics: &pombo_correio_net::Metrics,
    reply_port: u16,
    gatekeeper: pombo_correio_net::send::Gatekeeper<'_>,
) -> anyhow::Result<pombo_correio_net::send::Outcome> {
    let deadlines = patient_deadlines();
    pombo_correio_net::send::send_source_with_deadlines(me, source, destination, listener, cancel, metrics, reply_port, gatekeeper, deadlines).await
}

#[allow(clippy::too_many_arguments)]
pub async fn send_patiently(
    me: &pombo_correio_core::identity::Identity,
    file: &std::path::Path,
    destination: std::net::SocketAddr,
    listener: Listener,
    cancel: pombo_correio_net::Cancel,
    metrics: &pombo_correio_net::Metrics,
    reply_port: u16,
    gatekeeper: pombo_correio_net::send::Gatekeeper<'_>,
) -> anyhow::Result<pombo_correio_net::send::Outcome> {
    let source = pombo_correio_net::PathSource(file.to_owned());
    send_source_patiently(me, &source, destination, listener, cancel, metrics, reply_port, gatekeeper).await
}

#[derive(Default)]
pub struct Events {
    seen: Mutex<Vec<Event>>,
    woken: tokio::sync::Notify,
}

impl Events {
    pub fn new() -> Arc<Self> {
        Arc::default()
    }

    pub fn listener(self: &Arc<Self>) -> Listener {
        let me = self.clone();
        Arc::new(move |e| {
            me.seen.lock().unwrap().push(e);
            me.woken.notify_waiters();
        })
    }

    pub fn all(&self) -> Vec<Event> {
        self.seen.lock().unwrap().clone()
    }

    pub fn any(&self, f: impl Fn(&Event) -> bool) -> bool {
        self.seen.lock().unwrap().iter().any(f)
    }

    pub async fn until<T>(&self, what: &str, f: impl Fn(&[Event]) -> Option<T>) -> T {
        let wait = async {
            loop {
                let woken = self.woken.notified();
                tokio::pin!(woken);
                woken.as_mut().enable();
                let found = f(&self.seen.lock().unwrap());
                if let Some(found) = found {
                    return found;
                }
                woken.await;
            }
        };
        tokio::time::timeout(PATIENCE, wait)
            .await
            .unwrap_or_else(|_| panic!("waited {PATIENCE:?} for {what}; saw {:?}", self.kinds()))
    }

    pub async fn until_any(&self, what: &str, f: impl Fn(&Event) -> bool) {
        self.until(what, |seen| seen.iter().any(&f).then_some(())).await;
    }

    pub async fn port(&self) -> u16 {
        self.until("the server to listen", |seen| {
            seen.iter().find_map(|e| match e {
                Event::Listening { port, .. } => Some(*port),
                _ => None,
            })
        })
        .await
    }

    pub fn kinds(&self) -> Vec<String> {
        self.seen.lock().unwrap().iter().map(|e| format!("{e:?}").split([' ', '{', '(']).next().unwrap_or("").to_string()).collect()
    }
}

pub async fn eventually(what: &str, f: impl Fn() -> bool) {
    let wait = async {
        let mut tick = tokio::time::interval(Duration::from_millis(5));
        while !f() {
            tick.tick().await;
        }
    };
    tokio::time::timeout(PATIENCE, wait).await.unwrap_or_else(|_| panic!("waited {PATIENCE:?} for {what}"));
}

#[allow(clippy::disallowed_methods, reason = "proving something does not happen needs a window of time")]
pub async fn nothing_within(window: Duration) {
    tokio::time::sleep(window).await;
}
