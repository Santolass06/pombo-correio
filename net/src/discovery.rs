use std::{collections::HashMap, net::SocketAddr, time::Duration};

use anyhow::{Context, Result};
use mdns_sd::{ServiceDaemon, ServiceEvent, ServiceInfo};
use pombo_correio_core::identity::PublicIdentity;

const SERVICE: &str = "_pombo._tcp.local.";

const FP_KEY: &str = "fp";

pub struct Discovered {
    pub name: String,
    pub address: SocketAddr,
    pub fingerprint: Option<String>,
}

pub struct Announcement {
    daemon: ServiceDaemon,
    full_name: String,
}

impl Drop for Announcement {
    fn drop(&mut self) {
        let _ = self.daemon.unregister(&self.full_name);
        let _ = self.daemon.shutdown();
    }
}

pub fn short_fingerprint(me: &PublicIdentity) -> String {
    hex::encode(me.fingerprint())[..16].to_string()
}

const HIDDEN: char = '~';
const SALT: usize = 16;

fn hidden_mark(family: &[u8; 32], salt: &str, member: &[u8; 32]) -> String {
    let mut said = salt.as_bytes().to_vec();
    said.extend_from_slice(member);
    let key = blake3::derive_key("pombo-correio 2026-12-23 hidden announcement", family);
    format!("{HIDDEN}{salt}{}", hex::encode(&blake3::keyed_hash(&key, &said).as_bytes()[..8]))
}

fn member_behind<'a>(mark: &str, family: &[u8; 32], members: &'a [([u8; 32], String)]) -> Option<&'a ([u8; 32], String)> {
    let salt = mark.strip_prefix(HIDDEN)?.get(..SALT)?;
    members.iter().find(|(member, _)| hidden_mark(family, salt, member) == mark)
}

type Members = ([u8; 32], Vec<([u8; 32], String)>);

fn seen_by_the_family(found: Vec<Discovered>, family: Option<&Members>, ignore: Option<&str>) -> Vec<Discovered> {
    let known = |d: Discovered| match d.fingerprint.as_deref() {
        Some(mark) if mark.starts_with(HIDDEN) => {
            let (root, members) = family?;
            let (member, name) = member_behind(mark, root, members)?;
            Some(Discovered { name: name.clone(), fingerprint: Some(hex::encode(member)[..16].to_string()), ..d })
        }
        _ => Some(d),
    };
    found.into_iter().filter_map(known).filter(|d| !ignored(d.fingerprint.as_deref(), ignore)).collect()
}

fn new_salt() -> String {
    hex::encode(&crate::relayed::new_token()[..SALT / 2])
}

pub fn announce_hidden(me: &PublicIdentity, family: &[u8; 32], port: u16) -> Result<Announcement> {
    let salt = new_salt();
    register(&salt, hidden_mark(family, &salt, &me.fingerprint()), &salt, port)
}

pub fn announce(me: &PublicIdentity, port: u16) -> Result<Announcement> {
    let fp = short_fingerprint(me);
    register(&crate::device_name::limit_to(&me.label), fp.clone(), &fp, port)
}

fn register(name: &str, fp: String, host: &str, port: u16) -> Result<Announcement> {
    let daemon = ServiceDaemon::new().context("could not start mDNS")?;
    let host = format!("pombo-{host}.local.");

    let properties: HashMap<String, String> =
        HashMap::from([(FP_KEY.to_string(), fp)]);

    let info = ServiceInfo::new(SERVICE, name, &host, "", port, properties)
        .context("invalid announcement data")?
        .enable_addr_auto();

    let full_name = info.get_fullname().to_string();
    daemon.register(info).context("could not announce")?;

    Ok(Announcement { daemon, full_name })
}

fn preference(ip: &std::net::IpAddr) -> u8 {
    match ip {
        std::net::IpAddr::V4(a) => {
            let o = a.octets();
            u8::from(o[0] == 100 && (64..=127).contains(&o[1]))
        }
        std::net::IpAddr::V6(_) => 2,
    }
}

fn choose_ip(addresses: impl Iterator<Item = std::net::IpAddr>) -> Option<std::net::IpAddr> {
    let mut ips: Vec<_> = addresses.filter(|i| !i.is_loopback()).collect();
    ips.sort_by_key(|i| (preference(i), i.to_string()));
    ips.into_iter().next()
}

pub const SAME_NAME_GRACE: Duration = Duration::from_millis(250);

pub fn search(deadline: Duration, ignore: Option<&str>) -> Result<Vec<Discovered>> {
    Ok(seen_by_the_family(browse(deadline, ignore, None)?, None, ignore))
}

pub fn search_with(deadline: Duration, ignore: Option<&str>, family: &crate::family::Family) -> Result<Vec<Discovered>> {
    Ok(seen_by_the_family(browse(deadline, ignore, None)?, members_of(family).as_ref(), ignore))
}

fn members_of(family: &crate::family::Family) -> Option<Members> {
    family.list().map(|list| (list.root(), list.members(&family.matured()).into_iter().collect()))
}

fn candidates(addresses: &std::collections::BTreeSet<std::net::IpAddr>, port: u16) -> Vec<SocketAddr> {
    let mut ips: Vec<_> = addresses.iter().copied().filter(|i| !i.is_loopback()).collect();
    ips.sort_by_key(|i| (preference(i), i.to_string()));
    ips.into_iter().map(|ip| SocketAddr::new(ip, port)).collect()
}

type Addresses = std::collections::BTreeSet<std::net::IpAddr>;

struct Search<'a> {
    until_named: Option<&'a str>,
    end: std::time::Instant,
    named_until: Option<std::time::Instant>,
    found: HashMap<String, (Discovered, Addresses)>,
    probed: std::collections::BTreeSet<SocketAddr>,
    answered: HashMap<String, SocketAddr>,
}

impl<'a> Search<'a> {
    fn new(deadline: Duration, until_named: Option<&'a str>, now: std::time::Instant) -> Self {
        Self {
            until_named,
            end: now + deadline,
            named_until: None,
            found: HashMap::new(),
            probed: std::collections::BTreeSet::new(),
            answered: HashMap::new(),
        }
    }

    fn is_wanted(&self, name: &str) -> bool {
        self.until_named.is_some_and(|wanted| name.eq_ignore_ascii_case(wanted))
    }

    fn resolved(
        &mut self,
        fullname: &str,
        fingerprint: Option<String>,
        heard: impl IntoIterator<Item = std::net::IpAddr>,
        port: u16,
        now: std::time::Instant,
    ) -> Vec<SocketAddr> {
        let mut addresses: Addresses = heard.into_iter().collect();
        if let Some((_, before)) = self.found.get(fullname) {
            addresses.extend(before);
        }
        let Some(ip) = choose_ip(addresses.iter().copied()) else {
            return vec![];
        };
        let name = fullname.strip_suffix(&format!(".{SERVICE}")).unwrap_or(fullname).to_string();
        if self.is_wanted(&name) {
            self.named_until.get_or_insert(now + SAME_NAME_GRACE);
        }
        let to_probe = if self.until_named.is_none() || self.is_wanted(&name) {
            candidates(&addresses, port).into_iter().filter(|a| self.probed.insert(*a)).collect()
        } else {
            vec![]
        };
        self.found.insert(
            fullname.to_string(),
            (Discovered { name, address: SocketAddr::new(ip, port), fingerprint }, addresses),
        );
        to_probe
    }

    fn answered(&mut self, fullname: String, address: SocketAddr) {
        self.answered.entry(fullname).or_insert(address);
    }

    fn next_wake(&self, now: std::time::Instant) -> Option<std::time::Instant> {
        if now >= self.end {
            return None;
        }
        match self.named_until {
            Some(grace) if grace > now => Some(grace),
            Some(_) if self.found.iter().filter(|(_, (d, _))| self.is_wanted(&d.name)).all(|(n, _)| self.answered.contains_key(n)) => None,
            _ => Some(self.end),
        }
    }

    fn finish(self) -> Vec<Discovered> {
        let answered = self.answered;
        let mut list: Vec<_> = self
            .found
            .into_iter()
            .map(|(fullname, (mut discovered, _))| {
                discovered.address = answered.get(&fullname).copied().unwrap_or(discovered.address);
                discovered
            })
            .collect();
        list.sort_by(|a, b| a.name.cmp(&b.name));
        list
    }
}

enum Heard {
    Mdns(ServiceEvent),
    Answered(String, SocketAddr),
}

fn ignored(fingerprint: Option<&str>, ignore: Option<&str>) -> bool {
    ignore.is_some() && fingerprint == ignore
}

fn browse(deadline: Duration, ignore: Option<&str>, until_named: Option<&str>) -> Result<Vec<Discovered>> {
    let daemon = ServiceDaemon::new().context("could not start mDNS")?;
    let receiver = daemon.browse(SERVICE).context("could not browse")?;
    let (heard, hearing) = std::sync::mpsc::channel();
    let forward = heard.clone();
    std::thread::spawn(move || {
        while let Ok(event) = receiver.recv() {
            if forward.send(Heard::Mdns(event)).is_err() {
                break;
            }
        }
    });

    let mut search = Search::new(deadline, until_named, std::time::Instant::now());
    while let Some(wake) = search.next_wake(std::time::Instant::now()) {
        let event = match hearing.recv_timeout(wake.saturating_duration_since(std::time::Instant::now())) {
            Ok(event) => event,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
        };
        let service = match event {
            Heard::Answered(fullname, address) => {
                search.answered(fullname, address);
                continue;
            }
            Heard::Mdns(ServiceEvent::ServiceResolved(service)) => service,
            Heard::Mdns(_) => continue,
        };
        let fingerprint = service.txt_properties.get_property_val_str(FP_KEY).map(str::to_string);
        if ignored(fingerprint.as_deref(), ignore) {
            continue;
        }
        let addresses = service.addresses.iter().map(mdns_sd::ScopedIp::to_ip_addr);
        let to_probe = search.resolved(&service.fullname, fingerprint.clone(), addresses, service.port, std::time::Instant::now());
        for address in to_probe {
            let (heard, fullname, fingerprint) = (heard.clone(), service.fullname.clone(), fingerprint.clone());
            std::thread::spawn(move || {
                if answers_as(address, fingerprint.as_deref()) {
                    let _ = heard.send(Heard::Answered(fullname, address));
                }
            });
        }
    }

    let _ = daemon.shutdown();
    Ok(search.finish())
}

pub fn answers_as(address: SocketAddr, fingerprint: Option<&str>) -> bool {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .is_ok_and(|runtime| runtime.block_on(who_is_at(address, fingerprint)))
}

pub fn literal(destination: &str, default_port: u16) -> Option<SocketAddr> {
    destination
        .parse::<SocketAddr>()
        .ok()
        .or_else(|| destination.parse::<std::net::IpAddr>().ok().map(|ip| SocketAddr::new(ip, default_port)))
}

pub fn resolver(destination: &str, default_port: u16, ignore: Option<&str>, family: &crate::family::Family) -> Result<SocketAddr> {
    Ok(find(destination, default_port, ignore, family)?.0)
}

pub fn find(
    destination: &str,
    default_port: u16,
    ignore: Option<&str>,
    family: &crate::family::Family,
) -> Result<(SocketAddr, Option<String>)> {
    if let Some(a) = literal(destination, default_port) {
        return Ok((a, None));
    }
    let found = browse(Duration::from_secs(3), ignore, Some(destination))?;
    pick(destination, &seen_by_the_family(found, members_of(family).as_ref(), ignore))
}

fn pick(destination: &str, found: &[Discovered]) -> Result<(SocketAddr, Option<String>)> {
    let equal: Vec<_> = found.iter().filter(|d| d.name.eq_ignore_ascii_case(destination)).collect();
    match equal.as_slice() {
        [one] => Ok((one.address, one.fingerprint.clone())),
        [] if found.is_empty() => {
            anyhow::bail!(
                "found neither \"{destination}\" nor any other device.\n\
                 Check that the other side has `pombo receive` running and that you are on the same network.\n\
                 Outside the local network (Tailscale, internet) type the address."
            )
        }
        [] => {
            let names: Vec<_> = found.iter().map(|d| crate::displayable(&d.name)).collect();
            anyhow::bail!(
                "did not find \"{destination}\". Waiting: {}",
                names.join(", ")
            )
        }
        several => {
            let detail: Vec<_> = several
                .iter()
                .map(|d| format!("{} ({})", d.address, crate::readable(d.fingerprint.as_deref().unwrap_or("?"))))
                .collect();
            anyhow::bail!(
                "there are {} devices called \"{destination}\": {}.\n\
                 Type the address of the one you want.",
                several.len(),
                detail.join(", ")
            )
        }
    }
}

async fn who_is_at(address: SocketAddr, fingerprint: Option<&str>) -> bool {
    let Ok(client) = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(1))
        .timeout(Duration::from_secs(3))
        .build()
    else {
        return false;
    };
    let Ok(reply) = client
        .get(format!("http://{address}{}", crate::protocol::ROUTE_IDENTITY))
        .send()
        .await
    else {
        return false;
    };
    let Ok(theirs) = crate::json_within::<PublicIdentity>(reply, crate::ANSWER_LIMIT).await else {
        return false;
    };
    match fingerprint {
        Some(expected) => short_fingerprint(&theirs) == expected,
        None => true,
    }
}

pub async fn resolve_with_hint(
    hint: Option<SocketAddr>,
    destination: &str,
    fingerprint: Option<&str>,
    default_port: u16,
    ignore: Option<&str>,
    family: std::sync::Arc<crate::family::Family>,
) -> Result<SocketAddr> {
    if let Some(d) = hint
        && who_is_at(d, fingerprint).await
    {
        return Ok(d);
    }

    let destination = destination.to_string();
    let ignore = ignore.map(str::to_string);
    tokio::task::spawn_blocking(move || resolver(&destination, default_port, ignore.as_deref(), &family))
        .await
        .context("the search for the destination did not finish")?
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::IpAddr;

    fn ips(l: &[&str]) -> Vec<IpAddr> {
        l.iter().map(|s| s.parse().unwrap()).collect()
    }

    #[test]
    fn a_hidden_device_is_named_only_to_its_family_and_marked_anew_each_time() {
        let (root, other) = ([9u8; 32], [8u8; 32]);
        let (ana, rui) = ([1u8; 32], [2u8; 32]);
        let members = vec![(rui, "Rui".to_string()), (ana, "Ana".to_string())];
        let mark = hidden_mark(&root, "0123456789abcdef", &ana);
        assert_ne!(mark, hidden_mark(&root, "0123456789abcdee", &ana));
        assert!(!mark.contains(&hex::encode(ana)[..16]));
        let found = || vec![Discovered { name: "0123456789abcdef".into(), address: "192.0.2.1:1".parse().unwrap(), fingerprint: Some(mark.clone()) }];
        let seen = seen_by_the_family(found(), Some(&(root, members.clone())), None);
        assert_eq!((seen[0].name.as_str(), seen[0].fingerprint.as_deref()), ("Ana", Some(&hex::encode(ana)[..16])));
        assert!(seen_by_the_family(found(), None, None).is_empty(), "a stranger sees it");
        assert!(seen_by_the_family(found(), Some(&(other, members.clone())), None).is_empty(), "another family sees it");
        assert!(seen_by_the_family(found(), Some(&(root, members)), Some(&hex::encode(ana)[..16])).is_empty(), "it lists itself");
        assert_eq!(member_behind("~short", &root, &[]), None);
        assert_eq!(new_salt().len(), SALT);
        assert_ne!(new_salt(), new_salt());
        let in_the_open = vec![Discovered { name: "Box".into(), address: "192.0.2.1:1".parse().unwrap(), fingerprint: Some("0123456789abcdef".into()) }];
        assert_eq!(seen_by_the_family(in_the_open, None, None).len(), 1, "a device that does not hide is not shown");
    }

    #[test]
    fn who_a_hidden_device_may_be_comes_from_the_family_list() {
        let dir = std::env::temp_dir().join(format!("pombo-members-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let me = pombo_correio_core::identity::Identity::generate("Box").public();
        let family = crate::family::Family::load(dir.join("family.json"));
        assert!(members_of(&family).is_none());
        family.create(crate::family::Founding::new(&me).unwrap(), &dir.join("admin-key")).unwrap();
        assert_eq!(members_of(&family), Some((family.list().unwrap().root(), vec![(me.fingerprint(), "Box".to_string())])));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_announcement_dropped_leaves_no_daemon_announcing() {
        let me = pombo_correio_core::identity::Identity::generate("Box");
        let announcement = announce(&me.public(), 9).unwrap();
        let daemon = announcement.daemon.clone();
        drop(announcement);
        let patience = std::time::Instant::now() + Duration::from_secs(120);
        let running = || match daemon.status() {
            Ok(answer) => !matches!(answer.recv_timeout(Duration::from_millis(100)), Ok(mdns_sd::DaemonStatus::Shutdown)),
            Err(e) => !matches!(e, mdns_sd::Error::DaemonShutdown),
        };
        while running() {
            assert!(std::time::Instant::now() < patience, "the daemon went on after its announcement");
        }
    }

    #[test]
    fn of_every_announced_address_the_one_with_the_wanted_identity_is_chosen() {
        let t0 = std::time::Instant::now();
        let ms = Duration::from_millis;
        let wanted = format!("Box.{SERVICE}");
        let mut search = Search::new(Duration::from_secs(3), Some("box"), t0);

        assert!(search.resolved(&format!("Other.{SERVICE}"), None, ips(&["192.168.1.9"]), 1, t0).is_empty(), "another name is probed");
        let first = search.resolved(&wanted, None, ips(&["2a01:11:a31::1"]), 7, t0);
        assert_eq!(first, vec!["[2a01:11:a31::1]:7".parse().unwrap()]);
        assert_eq!(search.next_wake(t0), Some(t0 + SAME_NAME_GRACE), "the grace for a second device of the same name");
        assert_eq!(
            search.next_wake(t0 + SAME_NAME_GRACE + ms(1)),
            Some(t0 + Duration::from_secs(3)),
            "ended with only an address that never answered"
        );

        let later = search.resolved(&wanted, None, ips(&["172.18.0.1", "192.168.1.17"]), 7, t0 + ms(400));
        assert_eq!(later.len(), 2, "the address already probed is probed again: {later:?}");
        search.answered(wanted.clone(), "192.168.1.17:7".parse().unwrap());
        assert_eq!(search.next_wake(t0 + ms(450)), None, "kept searching after the destination answered");

        let found = search.finish();
        let chosen = found.iter().find(|d| d.name == "Box").unwrap();
        assert_eq!(chosen.address, "192.168.1.17:7".parse().unwrap(), "a bridge or a silent address was taken");
    }

    #[test]
    fn the_list_listens_until_its_deadline_and_shows_the_address_that_answered() {
        let t0 = std::time::Instant::now();
        let fullname = format!("Box.{SERVICE}");
        let mut search = Search::new(Duration::from_secs(3), None, t0);
        let probed = search.resolved(&fullname, None, ips(&["172.18.0.1", "192.168.1.17"]), 7, t0);
        assert_eq!(probed.len(), 2, "every address of every device is asked");
        search.answered(fullname, "192.168.1.17:7".parse().unwrap());
        assert_eq!(search.next_wake(t0 + Duration::from_secs(1)), Some(t0 + Duration::from_secs(3)), "the list ended before its deadline");
        assert_eq!(search.next_wake(t0 + Duration::from_secs(3)), None);
        let found = search.finish();
        assert_eq!(found[0].address, "192.168.1.17:7".parse().unwrap(), "the list shows a bridge instead of the address that answered");
    }

    #[test]
    fn the_grace_for_a_second_device_ends_at_its_very_instant() {
        let t0 = std::time::Instant::now();
        let wanted = format!("Box.{SERVICE}");
        let mut search = Search::new(Duration::from_secs(3), Some("Box"), t0);
        search.resolved(&wanted, None, ips(&["192.168.1.17"]), 7, t0);
        search.answered(wanted, "192.168.1.17:7".parse().unwrap());
        assert_eq!(search.next_wake(t0 + SAME_NAME_GRACE), None);
    }

    #[test]
    fn only_our_own_fingerprint_is_left_out_of_a_search() {
        assert!(ignored(Some("ab"), Some("ab")));
        assert!(!ignored(Some("ab"), Some("cd")));
        assert!(!ignored(Some("ab"), None));
        assert!(!ignored(None, None), "a device without a fingerprint was left out when nothing was to be");
    }

    #[test]
    fn a_name_picks_its_one_device_or_says_what_was_found_instead() {
        let device = |name: &str, last: u8| Discovered {
            name: name.into(),
            address: SocketAddr::from(([192, 168, 1, last], 7)),
            fingerprint: Some(format!("fp{last}")),
        };
        let (one, other) = (device("Box", 1), device("Tablet", 2));
        assert_eq!(pick("box", &[device("Box", 1), device("Tablet", 2)]).unwrap(), (one.address, one.fingerprint.clone()));
        let nothing = pick("Box", &[]).unwrap_err().to_string();
        assert!(nothing.contains("nor any other device"), "{nothing}");
        let elsewhere = pick("Box", std::slice::from_ref(&other)).unwrap_err().to_string();
        assert!(elsewhere.contains("Waiting: Tablet"), "{elsewhere}");
        let twins = pick("Box", &[one, device("box", 3)]).unwrap_err().to_string();
        assert!(twins.contains("there are 2 devices"), "{twins}");
    }

    #[test]
    fn ipv4_beats_ipv6() {
        let chosen = choose_ip(ips(&["2a01:11:a31::1", "192.168.1.50"]).into_iter());
        assert_eq!(chosen, Some("192.168.1.50".parse().unwrap()));
    }

    #[test]
    fn ipv6_serves_when_it_is_the_only_one() {
        let chosen = choose_ip(ips(&["2a01:11:a31::1"]).into_iter());
        assert_eq!(chosen, Some("2a01:11:a31::1".parse().unwrap()));
    }

    #[test]
    fn loopback_is_discarded() {
        let chosen = choose_ip(ips(&["127.0.0.1", "192.168.1.50"]).into_iter());
        assert_eq!(chosen, Some("192.168.1.50".parse().unwrap()));
        assert_eq!(choose_ip(ips(&["127.0.0.1", "::1"]).into_iter()), None);
    }

    #[test]
    fn the_choice_does_not_depend_on_input_order() {
        let a = choose_ip(ips(&["192.168.1.50", "192.168.1.20", "10.0.0.5"]).into_iter());
        let b = choose_ip(ips(&["10.0.0.5", "192.168.1.50", "192.168.1.20"]).into_iter());
        assert_eq!(a, b);
    }

    #[test]
    fn lan_beats_tailscale() {
        for lan in ["192.168.1.50", "10.0.0.5", "172.16.3.4"] {
            let chosen = choose_ip(ips(&["100.100.20.30", lan]).into_iter());
            assert_eq!(chosen, Some(lan.parse().unwrap()), "did not pick the LAN over Tailscale");
        }
    }

    #[test]
    fn only_the_tailscale_range_is_deprioritized() {
        for (ip, penalized) in [
            ("100.63.255.255", false),
            ("100.64.0.0", true),
            ("100.127.255.255", true),
            ("100.128.0.0", false),
            ("192.100.0.1", false),
        ] {
            assert_eq!(preference(&ip.parse().unwrap()) == 1, penalized, "{ip}");
        }
    }

    #[test]
    fn tailscale_serves_when_it_is_the_only_one() {
        let chosen = choose_ip(ips(&["100.100.20.30"]).into_iter());
        assert_eq!(chosen, Some("100.100.20.30".parse().unwrap()));
    }

    #[test]
    fn no_addresses_no_choice() {
        assert_eq!(choose_ip(std::iter::empty()), None);
    }

    #[test]
    fn short_fingerprint_is_stable_and_derives_from_the_identity() {
        use pombo_correio_core::identity::Identity;
        let id = Identity::generate("x");
        let a = short_fingerprint(&id.public());
        assert_eq!(a, short_fingerprint(&id.public()));
        assert_eq!(a.len(), 16);
        assert_ne!(a, short_fingerprint(&Identity::generate("x").public()));
    }

    #[test]
    fn literal_address_skips_the_network() {
        assert_eq!(
            resolver("192.168.1.50:9999", 53318, None, &crate::family::Family::none()).unwrap(),
            "192.168.1.50:9999".parse().unwrap()
        );
        assert_eq!(
            resolver("192.168.1.50", 53318, None, &crate::family::Family::none()).unwrap(),
            "192.168.1.50:53318".parse().unwrap()
        );
        assert_eq!(
            resolver("100.64.0.1", 53318, None, &crate::family::Family::none()).unwrap(),
            "100.64.0.1:53318".parse().unwrap()
        );
    }
}
