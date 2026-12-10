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

pub fn announce(me: &PublicIdentity, port: u16) -> Result<Announcement> {
    let daemon = ServiceDaemon::new().context("could not start mDNS")?;

    let fp = short_fingerprint(me);
    let host = format!("pombo-{fp}.local.");

    let properties: HashMap<String, String> =
        HashMap::from([(FP_KEY.to_string(), fp)]);

    let info = ServiceInfo::new(SERVICE, &crate::device_name::limit_to(&me.label), &host, "", port, properties)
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
            if o[0] == 100 && (64..=127).contains(&o[1]) {
                1
            } else {
                0
            }
        }
        std::net::IpAddr::V6(_) => 2,
    }
}

fn choose_ip(addresses: impl Iterator<Item = std::net::IpAddr>) -> Option<std::net::IpAddr> {
    let mut ips: Vec<_> = addresses.filter(|i| !i.is_loopback()).collect();
    ips.sort_by_key(|i| (preference(i), i.to_string()));
    ips.into_iter().next()
}

pub fn search(deadline: Duration, ignore: Option<&str>) -> Result<Vec<Discovered>> {
    let daemon = ServiceDaemon::new().context("could not start mDNS")?;
    let receiver = daemon.browse(SERVICE).context("could not browse")?;

    let end = std::time::Instant::now() + deadline;
    let mut found: HashMap<String, Discovered> = HashMap::new();

    while let Some(remaining) = end.checked_duration_since(std::time::Instant::now()) {
        let Ok(event) = receiver.recv_timeout(remaining) else {
            break;
        };

        if let ServiceEvent::ServiceResolved(service) = event {
            let fingerprint = service
                .txt_properties
                .get_property_val_str(FP_KEY)
                .map(str::to_string);

            if ignore.is_some() && fingerprint.as_deref() == ignore {
                continue;
            }

            let Some(ip) = choose_ip(service.addresses.iter().map(|s| s.to_ip_addr())) else {
                continue;
            };

            let name = service
                .fullname
                .strip_suffix(&format!(".{SERVICE}"))
                .unwrap_or(&service.fullname)
                .to_string();

            found.insert(
                service.fullname.clone(),
                Discovered { name, address: SocketAddr::new(ip, service.port), fingerprint },
            );
        }
    }

    let _ = daemon.shutdown();

    let mut list: Vec<_> = found.into_values().collect();
    list.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(list)
}

pub fn literal(destination: &str, default_port: u16) -> Option<SocketAddr> {
    destination
        .parse::<SocketAddr>()
        .ok()
        .or_else(|| destination.parse::<std::net::IpAddr>().ok().map(|ip| SocketAddr::new(ip, default_port)))
}

pub fn resolver(destination: &str, default_port: u16, ignore: Option<&str>) -> Result<SocketAddr> {
    Ok(find(destination, default_port, ignore)?.0)
}

pub fn find(
    destination: &str,
    default_port: u16,
    ignore: Option<&str>,
) -> Result<(SocketAddr, Option<String>)> {
    if let Some(a) = literal(destination, default_port) {
        return Ok((a, None));
    }
    let found = search(Duration::from_secs(3), ignore)?;

    let equal: Vec<_> = found
        .iter()
        .filter(|d| d.name.eq_ignore_ascii_case(destination))
        .collect();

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
) -> Result<SocketAddr> {
    if let Some(d) = hint
        && who_is_at(d, fingerprint).await
    {
        return Ok(d);
    }

    let destination = destination.to_string();
    let ignore = ignore.map(str::to_string);
    tokio::task::spawn_blocking(move || resolver(&destination, default_port, ignore.as_deref()))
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
            resolver("192.168.1.50:9999", 53318, None).unwrap(),
            "192.168.1.50:9999".parse().unwrap()
        );
        assert_eq!(
            resolver("192.168.1.50", 53318, None).unwrap(),
            "192.168.1.50:53318".parse().unwrap()
        );
        assert_eq!(
            resolver("100.64.0.1", 53318, None).unwrap(),
            "100.64.0.1:53318".parse().unwrap()
        );
    }
}
