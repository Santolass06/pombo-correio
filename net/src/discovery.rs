//! Discovery on the local network, through mDNS.
//!
//! Does away with hand-typed addresses. Each waiting device announces itself,
//! and the sender looks it up by name (`pombo enviar foto.jpg "Portátil"`
//! instead of memorizing `192.168.1.50:53318`).
//!
//! It only covers the local network, by design: mDNS is multicast and does
//! not cross routers. Over Tailscale or the internet the address is still
//! typed, until the S7 relay brings its own registry.

use std::{collections::HashMap, net::SocketAddr, time::Duration};

use anyhow::{Context, Result};
use mdns_sd::{ServiceDaemon, ServiceEvent, ServiceInfo};
use pombo_correio_core::identity::PublicIdentity;

/// Service type. The `._tcp.local.` suffix is what mDNS requires.
const SERVICE: &str = "_pombo._tcp.local.";

/// TXT key with the fingerprint, to tell apart two devices with the same name
/// (two "Android" phones in the same home are not unlikely).
const FP_KEY: &str = "fp";

/// A device found on the network.
pub struct Discovered {
    pub name: String,
    pub address: SocketAddr,
    /// Announced fingerprint. **Not to be trusted**: anyone can announce whatever
    /// they want. It is for telling apart and displaying, never for
    /// authenticating; what authenticates is the envelope, which only the key's
    /// owner can open.
    pub fingerprint: Option<String>,
}

/// Keeps the announcement alive while it exists.
pub struct Announcement {
    daemon: ServiceDaemon,
    full_name: String,
}

impl Drop for Announcement {
    fn drop(&mut self) {
        // Without this the device would keep showing up in the others' lists for
        // minutes after switching off, and senders would fail without understanding
        // why.
        let _ = self.daemon.unregister(&self.full_name);
        let _ = self.daemon.shutdown();
    }
}

/// Short fingerprint, as it goes in the announcement.
///
/// One place decides the format, so the announcement and the device's own
/// filter compare exactly the same thing.
pub fn short_fingerprint(me: &PublicIdentity) -> String {
    hex::encode(me.fingerprint())[..16].to_string()
}

/// Announces this device on the local network.
pub fn announce(me: &PublicIdentity, port: u16) -> Result<Announcement> {
    let daemon = ServiceDaemon::new().context("não consegui arrancar o mDNS")?;

    // The host name must be unique on the network; the readable name will not
    // do, because it can repeat. The fingerprint solves it, and since it only
    // holds hexadecimal digits there are no characters to escape.
    let fp = short_fingerprint(me);
    let host = format!("pombo-{fp}.local.");

    let properties: HashMap<String, String> =
        HashMap::from([(FP_KEY.to_string(), fp)]);

    // Empty address: the library detects those of the active interfaces on its
    // own. Pinning an IP here would break on any machine with Wi-Fi and cable,
    // or with Tailscale adding one more interface.
    // An identity from before the limit may have a long name.
    let info = ServiceInfo::new(SERVICE, &crate::device_name::limit_to(&me.label), &host, "", port, properties)
        .context("dados de anúncio inválidos")?
        .enable_addr_auto();

    let full_name = info.get_fullname().to_string();
    daemon.register(info).context("não consegui anunciar")?;

    Ok(Announcement { daemon, full_name })
}

/// Preference of an address: lower is better.
///
/// The order matters far more than it seems. A device in the same home
/// announces its LAN IP (`192.168.x`, `10.x`) **and** its Tailscale one
/// (`100.x`). If the Tailscale one is picked while both are on the LAN, the
/// traffic leaves home and comes back through the Tailscale relay (a paltry
/// ~2 MB/s) instead of the local network's ~100 MB/s. So the Tailscale range
/// (CGNAT, 100.64.0.0/10) goes **below** any other IPv4. IPv6 goes last: on a
/// home network it depends on what the router and the firewall let through.
fn preference(ip: &std::net::IpAddr) -> u8 {
    match ip {
        std::net::IpAddr::V4(a) => {
            let o = a.octets();
            // 100.64.0.0/10: the range Tailscale uses.
            if o[0] == 100 && (64..=127).contains(&o[1]) {
                1
            } else {
                0
            }
        }
        std::net::IpAddr::V6(_) => 2,
    }
}

/// Picks which address to talk to, among those a device announces.
///
/// The library hands them over in an unordered set; without a stable order,
/// taking the first would give different addresses on each run, felt as
/// random failures. Sorted by the preference above and, within it, by text,
/// just so the result is reproducible.
///
/// `loopback` is dropped: a device announcing `127.0.0.1` is talking about
/// itself, and sending there would never leave the source machine.
fn choose_ip(addresses: impl Iterator<Item = std::net::IpAddr>) -> Option<std::net::IpAddr> {
    let mut ips: Vec<_> = addresses.filter(|i| !i.is_loopback()).collect();
    ips.sort_by_key(|i| (preference(i), i.to_string()));
    ips.into_iter().next()
}

/// Looks for devices during `deadline`, not counting itself.
///
/// A deadline is needed because mDNS has no end: answers keep arriving and
/// nothing says they have all arrived. It waits a while and shows what there
/// is.
///
/// `ignore` is this device's fingerprint: since each device also sees itself
/// on the network, it filters by fingerprint, never by IP, which is multiple
/// (Wi-Fi, cable, Tailscale) and changes, nor by name, which can repeat
/// across distinct devices. The fingerprint derives from the keys and is
/// unique.
pub fn search(deadline: Duration, ignore: Option<&str>) -> Result<Vec<Discovered>> {
    let daemon = ServiceDaemon::new().context("não consegui arrancar o mDNS")?;
    let receiver = daemon.browse(SERVICE).context("não consegui procurar")?;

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

            // That is me: I do not show myself. The `is_some` keeps an `ignore` set to
            // `None` from matching an announcement without a fingerprint and hiding it
            // by mistake.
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

/// The address, if what was typed already is one (with or without a port):
/// then there is no network search.
pub fn literal(destination: &str, default_port: u16) -> Option<SocketAddr> {
    destination
        .parse::<SocketAddr>()
        .ok()
        .or_else(|| destination.parse::<std::net::IpAddr>().ok().map(|ip| SocketAddr::new(ip, default_port)))
}

/// Turns what the user typed into an address.
///
/// A literal address is used as is: that is what serves Tailscale and
/// anything outside the local network. mDNS is only used when the input does
/// not look like an address, which avoids waiting on the network for nothing.
///
/// Does not write to the terminal (this layer never writes): whoever wants to
/// say "searching…" asks [`literal`] first.
pub fn resolver(destination: &str, default_port: u16, ignore: Option<&str>) -> Result<SocketAddr> {
    Ok(find(destination, default_port, ignore)?.0)
}

/// Like [`resolver`], plus the short fingerprint announced (none for a
/// hand-typed address), to check against the identity that answers there.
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
                "não encontrei \"{destination}\" nem nenhum outro dispositivo.\n\
                 Confirma que o outro lado tem `pombo receber` a correr e que estão na mesma rede.\n\
                 Fora da rede local (Tailscale, internet) escreve o endereço."
            )
        }
        [] => {
            let names: Vec<_> = found.iter().map(|d| crate::displayable(&d.name)).collect();
            anyhow::bail!(
                "não encontrei \"{destination}\". Estão à espera: {}",
                names.join(", ")
            )
        }
        several => {
            // No picking by guesswork: sending a file to the wrong device is worse than
            // failing with a question.
            let detail: Vec<_> = several
                .iter()
                .map(|d| format!("{} ({})", d.address, crate::readable(d.fingerprint.as_deref().unwrap_or("?"))))
                .collect();
            anyhow::bail!(
                "há {} dispositivos chamados \"{destination}\": {}.\n\
                 Escreve o endereço de qual queres.",
                several.len(),
                detail.join(", ")
            )
        }
    }
}

/// Says whether the expected device really is at `address`.
///
/// Returns `false` on any failure. There is no point telling "did not answer"
/// from "answered something else": in both cases the right path is the same,
/// drop the hint and search.
///
/// The connection timeout is short on purpose. An IP with nobody behind it no
/// longer refuses the connection, it stays silent, and the system only gives
/// up after minutes; waiting for that would be far worse than the search
/// being avoided.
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
    let Ok(theirs) = reply.json::<PublicIdentity>().await else {
        return false;
    };
    match fingerprint {
        Some(expected) => short_fingerprint(&theirs) == expected,
        // With no fingerprint to compare, having answered is as much as can be asked.
        None => true,
    }
}

/// Resolves a destination using the address the list already knows.
///
/// The device list comes from discovery and already carries each one's
/// address; having [`resolver`] look for it again cost the full 3 seconds of
/// the mDNS window **before** the send even started (on Android, before the
/// file picker opened, which is where it was most noticeable).
///
/// Here that address goes in as a hint and is confirmed with a short request.
/// Only if the hint does not work (the machine changed IP, or the IP moved to
/// another device in the meantime) is the search paid for.
///
/// The fingerprint compared here **does not authenticate** anyone (see
/// [`Discovered`]): it is there so the file is not handed to the wrong device
/// because the address was stale. What authenticates is still the envelope,
/// which only the key's owner can open.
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

    // The search blocks (it waits the whole window), so it leaves the runtime
    // thread.
    let destination = destination.to_string();
    let ignore = ignore.map(str::to_string);
    tokio::task::spawn_blocking(move || resolver(&destination, default_port, ignore.as_deref()))
        .await
        .context("a busca pelo destino não chegou ao fim")?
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
        // Announcing 127.0.0.1 is talking about itself; sending there would never
        // leave the source machine.
        let chosen = choose_ip(ips(&["127.0.0.1", "192.168.1.50"]).into_iter());
        assert_eq!(chosen, Some("192.168.1.50".parse().unwrap()));
        assert_eq!(choose_ip(ips(&["127.0.0.1", "::1"]).into_iter()), None);
    }

    #[test]
    fn the_choice_does_not_depend_on_input_order() {
        // The set the library hands over has no defined order; without this
        // guarantee the same device would give different addresses on each run.
        let a = choose_ip(ips(&["192.168.1.50", "192.168.1.20", "10.0.0.5"]).into_iter());
        let b = choose_ip(ips(&["10.0.0.5", "192.168.1.50", "192.168.1.20"]).into_iter());
        assert_eq!(a, b);
    }

    #[test]
    fn lan_beats_tailscale() {
        // The ~2 MB/s bug: with both in the same home, picking Tailscale's 100.x
        // sent traffic through the relay instead of the local network. The LAN IP
        // must win, even though "100..." comes before "192..." as text.
        for lan in ["192.168.1.50", "10.0.0.5", "172.16.3.4"] {
            let chosen = choose_ip(ips(&["100.100.20.30", lan]).into_iter());
            assert_eq!(chosen, Some(lan.parse().unwrap()), "did not pick the LAN over Tailscale");
        }
    }

    #[test]
    fn only_the_tailscale_range_is_deprioritized() {
        // 100.64.0.0/10, and nothing around it.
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
        // Away from home, Tailscale is the only path, and then it must be used.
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
        // Stable across calls...
        assert_eq!(a, short_fingerprint(&id.public()));
        assert_eq!(a.len(), 16);
        // ...and different for another identity: this is what guarantees the
        // device's own filter never hides a different device.
        assert_ne!(a, short_fingerprint(&Identity::generate("x").public()));
    }

    #[test]
    fn literal_address_skips_the_network() {
        // Typing the address must keep working: it is the path for Tailscale and
        // for anything outside the local network.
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
