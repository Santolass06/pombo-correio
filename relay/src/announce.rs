use std::{
    net::{IpAddr, SocketAddr},
    path::Path,
    time::Duration,
};

use pombo_correio_core::{beacon::Keeper, regular};
use pombo_correio_net::beacon::{self, Bootstrap};

const FILE: &str = "beacon";
const EVERY: Duration = Duration::from_secs(1800);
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

pub fn wanted(allowed: bool, listen: IpAddr) -> bool {
    allowed && !listen.is_loopback()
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
            let _ = tokio::time::timeout(pause, moved_from(here, address_on_the_network)).await;
        }
    }
}

async fn moved_from(here: Option<IpAddr>, address: impl Fn() -> Option<IpAddr>) {
    let mut look = tokio::time::interval(LOOK_AT_THE_NETWORK_EVERY);
    while address() == here {
        look.tick().await;
    }
}

pub fn news() -> impl FnMut(&anyhow::Result<Vec<SocketAddr>>) -> Option<String> {
    let mut last = None;
    move |published| {
        let line = match published {
            Ok(addresses) => format!("Can be found, by the family only, at {}", addresses.iter().map(ToString::to_string).collect::<Vec<_>>().join(" and ")),
            Err(e) => format!("Cannot be found away from home for now: {e:#}"),
        };
        (last.replace(line.clone()).as_ref() != Some(&line)).then_some(line)
    }
}

pub fn from_outside(addresses: &[SocketAddr]) -> Vec<SocketAddr> {
    let shared = |ip: std::net::Ipv4Addr| ip.octets()[0] == 100 && (64..128).contains(&ip.octets()[1]);
    let public = |ip: IpAddr| match ip {
        IpAddr::V4(ip) => !(ip.is_private() || ip.is_loopback() || ip.is_link_local() || ip.is_unspecified() || shared(ip)),
        IpAddr::V6(ip) => !(ip.is_loopback() || ip.is_unique_local() || ip.is_unicast_link_local() || ip.is_unspecified()),
    };
    addresses.iter().copied().filter(|a| public(a.ip())).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_names_only_addresses_reached_from_outside_the_home() {
        let of = |all: &[&str]| from_outside(&all.iter().map(|a| a.parse().unwrap()).collect::<Vec<_>>()).iter().map(ToString::to_string).collect::<Vec<_>>();
        let inside = ["10.0.0.5:1", "192.168.1.5:1", "172.16.0.1:1", "127.0.0.1:1", "169.254.1.1:1", "0.0.0.0:1", "100.64.0.1:1", "100.127.9.9:1", "[::1]:1", "[fd00::1]:1", "[fe80::1]:1", "[::]:1"];
        assert!(of(&inside).is_empty());
        let outside = ["203.0.113.9:53912", "100.63.0.1:1", "100.128.0.1:1", "101.64.0.1:1", "[2001:db8::7]:1"];
        assert_eq!(of(&outside), outside);
    }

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

    #[test]
    fn only_a_relay_others_can_reach_is_announced_and_only_if_allowed() {
        let (anywhere, alone): (IpAddr, IpAddr) = ([0, 0, 0, 0].into(), [127, 0, 0, 1].into());
        assert!(wanted(true, anywhere));
        assert!(!wanted(false, anywhere) && !wanted(true, alone) && !wanted(false, alone));
    }

    #[test]
    fn a_new_address_is_noticed_within_a_minute_and_the_same_one_never() {
        let clock = tokio::runtime::Builder::new_current_thread().enable_time().start_paused(true).build().unwrap();
        clock.block_on(noticing());
    }

    async fn noticing() {
        let home: IpAddr = [10, 0, 0, 5].into();
        let still = tokio::time::timeout(EVERY, moved_from(Some(home), || Some(home)));
        assert!(still.await.is_err(), "nothing moved");
        let start = tokio::time::Instant::now();
        let address = || Some(if start.elapsed() < Duration::from_secs(90) { home } else { [10, 0, 0, 6].into() });
        moved_from(Some(home), address).await;
        assert_eq!(start.elapsed(), Duration::from_secs(120));
    }

    #[test]
    fn the_person_is_told_only_what_changed() {
        let mut news = news();
        let at = |port: u16| Ok(vec![SocketAddr::from(([10, 0, 0, 5], port))]);
        assert_eq!(news(&at(1)).unwrap(), "Can be found, by the family only, at 10.0.0.5:1");
        assert_eq!(news(&at(1)), None);
        assert!(news(&Err(anyhow::anyhow!("no network"))).unwrap().ends_with("no network"));
        assert!(news(&at(1)).is_some() && news(&at(2)).is_some());
    }
}
