#![allow(dead_code)]

use std::{future::Future, time::Duration};

pub const PATIENCE: Duration = Duration::from_secs(120);

pub async fn until<T, F, Fut>(what: &str, mut probe: F) -> T
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Option<T>>,
{
    let wait = async {
        let mut tick = tokio::time::interval(Duration::from_millis(5));
        loop {
            if let Some(found) = probe().await {
                return found;
            }
            tick.tick().await;
        }
    };
    tokio::time::timeout(PATIENCE, wait).await.unwrap_or_else(|_| panic!("waited {PATIENCE:?} for {what}"))
}

pub fn proven(
    asking: reqwest::RequestBuilder,
    who: &pombo_correio_core::identity::Identity,
    relay: &pombo_correio_core::identity::PublicIdentity,
    path: &str,
) -> reqwest::RequestBuilder {
    let header = pombo_correio_net::relayed::Proof::header(who, &relay.fingerprint(), path, pombo_correio_net::keys::now());
    asking.header(pombo_correio_net::relayed::PROOF_HEADER, header)
}

pub async fn publish_own_key(http: &reqwest::Client, base: &str, who: &pombo_correio_core::identity::Identity) {
    let mut ring = pombo_correio_core::keyring::Keyring::empty();
    ring.refresh(pombo_correio_net::keys::now());
    let body = pombo_correio_net::relayed::PublishedKey { identity: who.public(), key: ring.newest(who).unwrap() };
    let reply = http.put(format!("{base}{}", pombo_correio_net::relayed::ROUTE_KEY)).json(&body).send().await.unwrap();
    assert!(reply.status().is_success(), "{}", reply.status());
}

pub async fn waiting(
    http: &reqwest::Client,
    base: &str,
    who: &pombo_correio_core::identity::Identity,
    relay: &pombo_correio_core::identity::PublicIdentity,
) -> Vec<pombo_correio_net::relayed::Waiting> {
    let path = pombo_correio_net::protocol::route_for(pombo_correio_net::relayed::ROUTE_WAITING, &hex::encode(who.public().fingerprint()));
    let reply = proven(http.get(format!("{base}{path}")), who, relay, &path).send().await.unwrap();
    assert!(reply.status().is_success(), "{}", reply.status());
    reply.json().await.unwrap()
}

pub async fn chunks(
    http: &reqwest::Client,
    base: &str,
    who: &pombo_correio_core::identity::Identity,
    relay: &pombo_correio_core::identity::PublicIdentity,
    id: &str,
    from: u32,
) -> reqwest::Response {
    let path = pombo_correio_net::protocol::route_for(pombo_correio_net::relayed::ROUTE_DEPOSIT_CHUNKS, id);
    proven(http.get(format!("{base}{path}?from={from}")), who, relay, &path).send().await.unwrap()
}
