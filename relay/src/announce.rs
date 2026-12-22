use std::{
    net::{IpAddr, SocketAddr},
    path::Path,
    time::Duration,
};

use pombo_correio_core::{beacon::Keeper, regular};
use pombo_correio_net::beacon::{self, Bootstrap};

const FILE: &str = "beacon";
const EVERY: Duration = Duration::from_secs(30 * 60);
const AFTER_A_FAILURE: Duration = Duration::from_secs(60);
const LOOK_AT_THE_NETWORK_EVERY: Duration = Duration::from_secs(60);

pub fn load_or_create(dir: &Path) -> anyhow::Result<Keeper> {
    let path = dir.join(FILE);
    if std::fs::symlink_metadata(&path).is_ok() {
        let bytes = regular::read(&path, 1 << 10)?;
        return Keeper::from_bytes(&bytes)
            .ok_or_else(|| anyhow::anyhow!("the relay's file {} is damaged; move it aside to make a new one", path.display()));
    }
    let made = Keeper::generate();
    regular::save_new(&path, &made.to_bytes())?;
    Ok(made)
}

pub fn address_on_the_network() -> Option<IpAddr> {
    let socket = std::net::UdpSocket::bind(("0.0.0.0", 0)).ok()?;
    socket.connect(("192.0.2.1", 9)).ok()?;
    Some(socket.local_addr().ok()?.ip())
}

pub struct Announcement {
    pub port: u16,
    pub public: Option<SocketAddr>,
    pub list: Bootstrap,
}

impl Announcement {
    fn addresses(&self, here: Option<IpAddr>, seen_from_outside: Option<IpAddr>) -> Vec<SocketAddr> {
        let outside = self.public.or_else(|| seen_from_outside.map(|ip| (ip, self.port).into()));
        let mut all: Vec<SocketAddr> = outside.into_iter().chain(here.map(|ip| (ip, self.port).into())).collect();
        all.dedup();
        all
    }

    pub async fn publish_once(&self, keeper: &Keeper, now: u64) -> anyhow::Result<Vec<SocketAddr>> {
        let dht = beacon::enter(&self.list).await?;
        dht.bootstrapped().await;
        let seen = async || dht.info().await.public_address().map(|a| IpAddr::V4(*a.ip()));
        let mut addresses = self.addresses(address_on_the_network(), seen().await);
        beacon::publish(&dht, keeper, &addresses, now).await?;
        let after = self.addresses(address_on_the_network(), seen().await);
        if after != addresses {
            beacon::publish(&dht, keeper, &after, now + 1).await?;
            addresses = after;
        }
        Ok(addresses)
    }

    pub async fn keep_published(self, keeper: Keeper, mut said: impl FnMut(&anyhow::Result<Vec<SocketAddr>>)) {
        loop {
            let here = address_on_the_network();
            let published = self.publish_once(&keeper, crate::now()).await;
            said(&published);
            let pause = if published.is_ok() { EVERY } else { AFTER_A_FAILURE };
            let until = tokio::time::Instant::now() + pause;
            let mut look = tokio::time::interval(LOOK_AT_THE_NETWORK_EVERY);
            while tokio::time::Instant::now() < until && address_on_the_network() == here {
                look.tick().await;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_address_given_by_hand_wins_over_the_one_seen_from_outside() {
        let (here, seen): (IpAddr, IpAddr) = ([10, 0, 0, 5].into(), [192, 0, 2, 7].into());
        let given: SocketAddr = "203.0.113.9:4000".parse().unwrap();
        let with = |public| Announcement { port: 53912, public, list: None };
        assert_eq!(with(None).addresses(Some(here), Some(seen)), [(seen, 53912).into(), (here, 53912).into()]);
        assert_eq!(with(Some(given)).addresses(Some(here), Some(seen)), [given, (here, 53912).into()]);
        assert_eq!(with(None).addresses(Some(seen), Some(seen)), [(seen, 53912).into()], "a rented server has one address");
        assert!(with(None).addresses(None, None).is_empty());
    }
}
