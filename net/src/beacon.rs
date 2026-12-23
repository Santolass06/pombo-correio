use std::{
    collections::{BTreeSet, HashMap},
    net::SocketAddr,
    path::PathBuf,
    sync::Mutex,
    time::Duration,
};

use anyhow::{Context, Result};
use futures_util::StreamExt;
use mainline::{MutableItem, async_dht::AsyncDht};
use pombo_correio_core::beacon::{Beacon, Keeper};
use serde::{Deserialize, Serialize};

use crate::relayed::RelayAt;

pub const SEARCH_WITHIN: Duration = Duration::from_secs(60);

pub type Bootstrap = Option<Vec<String>>;

pub async fn enter(bootstrap: &Bootstrap) -> Result<AsyncDht> {
    let bootstrap = bootstrap.clone();
    let entered = tokio::task::spawn_blocking(move || {
        let mut builder = mainline::Dht::builder();
        if let Some(nodes) = &bootstrap {
            builder.bootstrap(nodes).bind_address(std::net::Ipv4Addr::LOCALHOST);
        }
        builder.build()
    });
    Ok(entered.await?.context("could not enter the public list")?.as_async())
}

#[expect(clippy::disallowed_types, reason = "the public list (BEP 44) takes only Ed25519; the record is a hint, and the relay proves its hybrid key on connecting")]
pub async fn publish(dht: &AsyncDht, keeper: &Keeper, addresses: &[SocketAddr], now: u64) -> Result<()> {
    let signer = mainline::SigningKey::from_bytes(keeper.signing_seed());
    let item = MutableItem::new(signer, &keeper.seal(addresses), i64::try_from(now)?, None);
    dht.put_mutable(item, None).await.map(|_| ()).map_err(|e| anyhow::anyhow!("the public list did not take the record: {e}"))
}

pub async fn find(dht: &AsyncDht, beacon: &Beacon, relay: &RelayAt) -> Option<SocketAddr> {
    let mut records = dht.get_mutable(&beacon.key, None, None);
    let mut tried = BTreeSet::new();
    let mut trying = tokio::task::JoinSet::new();
    let mut more = true;
    let search = async {
        while more || !trying.is_empty() {
            tokio::select! {
                record = records.next(), if more => match record {
                    Some(record) => {
                        for address in beacon.open(record.value()).unwrap_or_default() {
                            if tried.insert(address) {
                                let there = RelayAt { address, ..*relay };
                                trying.spawn(async move { crate::relay_link::link_at(&there).await.ok().map(|_| address) });
                            }
                        }
                    }
                    None => more = false,
                },
                Some(Ok(Some(found))) = trying.join_next(), if !trying.is_empty() => return Some(found),
                else => {}
            }
        }
        None
    };
    tokio::time::timeout(SEARCH_WITHIN, search).await.ok().flatten()
}

#[derive(Clone, Serialize, Deserialize)]
struct Held {
    beacon: Beacon,
    last: Option<SocketAddr>,
}

pub struct Beacons {
    path: Option<PathBuf>,
    held: Mutex<HashMap<String, Held>>,
}

impl Beacons {
    pub fn load(path: PathBuf) -> Self {
        let held: HashMap<String, Held> =
            crate::disk::read(&path).and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default();
        for (relay, h) in &held {
            if let (Some(relay), Some(last)) = (fingerprint(relay), h.last) {
                crate::relay_link::moved(relay, last);
            }
        }
        Self { path: Some(path), held: Mutex::new(held) }
    }

    pub fn none() -> Self {
        Self { path: None, held: Mutex::default() }
    }

    pub fn of(&self, relay: &RelayAt) -> Option<Beacon> {
        self.held.lock().unwrap().get(&hex::encode(relay.fingerprint)).map(|h| h.beacon.clone())
    }

    pub fn keep(&self, relay: &RelayAt, beacon: Beacon) {
        self.change(|held| {
            let last = held.get(&hex::encode(relay.fingerprint)).and_then(|h| h.last);
            held.insert(hex::encode(relay.fingerprint), Held { beacon, last });
        });
    }

    pub fn found(&self, relay: &RelayAt, address: SocketAddr) {
        crate::relay_link::moved(relay.fingerprint, address);
        self.change(|held| {
            if let Some(h) = held.get_mut(&hex::encode(relay.fingerprint)) {
                h.last = Some(address);
            }
        });
    }

    fn change(&self, change: impl FnOnce(&mut HashMap<String, Held>)) {
        let mut held = self.held.lock().unwrap();
        change(&mut held);
        if let (Some(path), Ok(bytes)) = (&self.path, serde_json::to_vec(&*held)) {
            let _ = crate::disk::write_whole(path, &bytes);
        }
    }
}

fn fingerprint(text: &str) -> Option<[u8; 32]> {
    hex::decode(text).ok()?.try_into().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn where_a_relay_was_found_is_kept_beside_its_beacon_and_read_again() {
        let path = std::env::temp_dir().join(format!("pombo-beacons-{}.json", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let at = RelayAt { address: "127.0.0.1:1".parse().unwrap(), fingerprint: [9; 32] };
        let (first, second) = (Keeper::generate().beacon(), Keeper::generate().beacon());
        let beacons = Beacons::load(path.clone());
        beacons.found(&at, "127.0.0.1:2".parse().unwrap());
        assert!(beacons.of(&at).is_none(), "an address with no beacon was kept");
        beacons.keep(&at, first);
        beacons.found(&at, "127.0.0.1:3".parse().unwrap());
        beacons.keep(&at, second.clone());
        let again = Beacons::load(path.clone());
        assert!(again.of(&at).is_some_and(|b| b.key == second.key));
        assert_eq!(again.held.lock().unwrap()[&hex::encode([9; 32])].last, Some("127.0.0.1:3".parse().unwrap()));
        assert_eq!((fingerprint(&hex::encode([9; 32])), fingerprint("0909")), (Some([9; 32]), None));
        let _ = std::fs::remove_file(&path);
    }
}
