#![forbid(unsafe_code)]

use std::path::PathBuf;

use pombo_relay::announce::{self, Announcement};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let mut args = std::env::args().skip(1);
    let mut dir = None;
    let mut port = pombo_correio_net::relayed::DEFAULT_PORT;
    let mut listen = std::net::IpAddr::from([0, 0, 0, 0]);
    let mut families = Vec::new();
    let mut public = None;
    let mut announced = true;
    let mut guests = false;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--dir" => dir = args.next().map(PathBuf::from),
            "--port" => port = args.next().and_then(|p| p.parse().ok()).ok_or_else(|| anyhow::anyhow!("--port needs a number"))?,
            "--listen" => listen = args.next().and_then(|ip| ip.parse().ok()).ok_or_else(|| anyhow::anyhow!("--listen needs an address, like 192.168.1.5"))?,
            "--public" => public = Some(args.next().and_then(|a| a.parse().ok()).ok_or_else(|| anyhow::anyhow!("--public needs an address and a port, like 203.0.113.9:53912"))?),
            "--not-announced" => announced = false,
            "--guests" => guests = true,
            "--family" => {
                let root = args.next().and_then(|r| hex::decode(r.trim()).ok()).and_then(|r| <[u8; 32]>::try_from(r).ok());
                families.push(root.ok_or_else(|| anyhow::anyhow!("--family needs the family's code: 64 hexadecimal digits, shown on an admin's device"))?);
            }
            "--help" | "-h" => {
                println!("pombo-relay --dir <folder> [--port {port}] [--listen <address>] [--family <code>]... [--public <address:port>] [--not-announced] [--guests]\nKeeps sealed deposits for devices that are away. Listens on every network of this computer, or only on the address --listen gives.\n--family admits a family by the code an admin's device shows; it is remembered.\nSo that the family finds it away from home, it leaves its addresses, encrypted for the members, in BitTorrent's public list; the router still has to let the port in. --public says the address and port the router shows outside, if they are others. --not-announced, or a --listen of this computer alone, keeps it out of the list.\n--guests lets people outside the family receive a file by a link a member makes: it opens the same port on UDP, which the router has to let in too.");
                return Ok(());
            }
            other => anyhow::bail!("unknown argument {other}: see --help"),
        }
    }
    let dir = dir.ok_or_else(|| anyhow::anyhow!("--dir is needed: see --help"))?;
    for root in families {
        if pombo_relay::admit_family(&dir, root)? {
            println!("family {} admitted: an admin's device hands over its members the next time it reaches the relay", &hex::encode(root)[..16]);
        }
    }
    let (bound, for_guests, serving) = pombo_relay::open(dir.clone(), (listen, port).into(), pombo_relay::Limits::default()).await?;
    println!("relay listening on {bound}");
    if guests {
        for_guests.reached_at(public.into_iter().collect());
        match for_guests.by_hash((bound.ip(), port).into()).await {
            Ok((door, by_hash)) => {
                println!("  Guests: open on {} (UDP)", door.address);
                tokio::spawn(by_hash);
            }
            Err(e) => println!("  Guests: closed, the family is served all the same: {e:#}"),
        }
    }
    if let Ok((me, _)) = pombo_correio_core::identity::Identity::load_or_create_reporting(&dir.join("identity"), "relay") {
        println!("  Safety number: {}", me.public().safety_number());
    }
    if listen.is_unspecified()
        && let Some(here) = announce::address_on_the_network()
    {
        println!("  On this network: {here}:{}", bound.port());
    }
    if announce::wanted(announced, listen) {
        let announcement = Announcement { port: bound.port(), public, list: None };
        let mut news = announce::news();
        tokio::spawn(announcement.keep_published(announce::load_or_create(&dir)?, move |published| {
            if let (None, Ok(addresses)) = (public, published) {
                for_guests.reached_at(announce::from_outside(addresses));
            }
            if let Some(line) = news(published) {
                println!("  {line}");
            }
        }));
    }
    serving.await?;
    Ok(())
}
