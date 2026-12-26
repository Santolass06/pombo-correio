#![forbid(unsafe_code)]
#![cfg_attr(test, allow(clippy::disallowed_methods, reason = "tests read back the files they wrote themselves"))]
mod family;
mod link;
mod progress;

use std::sync::Arc;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use pombo_correio_core::identity::{Identity, PublicIdentity};
use pombo_correio_net::{
    Event, Metrics, Listener, digits, discovery, send, readable, displayable, device_name, exchange,
    trusted::Trusted,
    data_dir::DataDir,
    family::Family,
    destinations::{Destinations, ToConfirm, forget_device, older_numbers},
    send::{Outcome, NotYetAccepted},
    receive, no_cancellation,
};

use progress::Bars;

use pombo_correio_net::DEFAULT_PORT as PORT;

#[derive(Parser)]
#[command(name = "pombo", bin_name = "pombo", about = "Sends files between the devices at home")]
struct Cli {
    #[arg(long = "data", value_name = "DATA", global = true, help = "Folder with the identity and the received files")]
    data_dir: Option<std::path::PathBuf>,

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    #[command(name = "receive", about = "Waits for files")]
    Receive {
        #[arg(long = "port", value_name = "PORT", default_value_t = PORT)]
        port: u16,
        #[arg(long = "accept", value_name = "NUMBER", help = "Accepts the device with this safety number, after comparing it with the one it shows. Can be repeated")]
        accept: Vec<String>,
        #[arg(long = "join", value_name = "NUMBER", help = "Accepts the invitation to the family of the admin with this safety number, after comparing it with the one it shows")]
        join: Option<String>,
        #[arg(long = "relay", value_name = "ADDRESS", help = "Also collects what waits for this device at the family's relay, like `192.168.1.5:53912`")]
        relay: Option<std::net::SocketAddr>,
        #[arg(long = "relay-confirm", value_name = "NUMBER", help = "The relay's safety number, after comparing it with the one `pombo-relay` shows. Only needed the first time")]
        relay_confirm: Option<String>,
    },
    #[command(name = "send", about = "Sends a file to another device")]
    Send {
        #[arg(value_name = "FILE")]
        file: std::path::PathBuf,
        #[arg(value_name = "DESTINATION", help = "Name of the device on the local network, or an address like `192.168.1.50:53318` outside it; with --relay, also its safety number")]
        destination: String,
        #[arg(long = "confirm", value_name = "NUMBER", help = "The destination's safety number, after comparing it with the one the other device shows. Only needed the first time")]
        confirm: Option<String>,
        #[arg(long = "replaces", value_name = "NUMBER", requires = "confirm", help = "The destination is a device already known here, reinstalled: its old safety number stops counting, to send and to receive")]
        replaces: Option<String>,
        #[arg(long = "relay", value_name = "ADDRESS", help = "When the destination does not answer, leaves the file at the family's relay, like `192.168.1.5:53912`. Only for a device already confirmed here")]
        relay: Option<std::net::SocketAddr>,
        #[arg(long = "relay-confirm", value_name = "NUMBER", help = "The relay's safety number, after comparing it with the one `pombo-relay` shows. Only needed the first time")]
        relay_confirm: Option<String>,
    },
    #[command(name = "link", about = "Links with which a person outside the family receives a file in a browser")]
    Link {
        #[command(subcommand)]
        action: link::LinkAction,
    },
    #[command(name = "devices", about = "Lists the devices waiting on the local network")]
    Devices,
    #[command(name = "identity", about = "Shows this device's identity")]
    Identity,
    #[command(name = "family", about = "The family: create it, use the root, see its status")]
    Family {
        #[command(subcommand)]
        action: family::FamilyAction,
    },
}

fn data_folder(chosen: Option<std::path::PathBuf>) -> Result<std::path::PathBuf> {
    if let Some(d) = chosen {
        return Ok(d);
    }

    #[cfg(windows)]
    let base = std::env::var_os("APPDATA")
        .map(std::path::PathBuf::from)
        .context("APPDATA is not set")?;

    #[cfg(not(windows))]
    let base = std::env::var_os("XDG_DATA_HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".local/share"))
        })
        .context("neither XDG_DATA_HOME nor HOME is set")?;

    Ok(base.join("pombo"))
}

fn terminal_listener() -> Listener {
    let bars = Arc::new(Bars::default());

    Arc::new(move |e| match e {
        Event::Listening { port, announced } => {
            println!("  Listening on port {port}");
            if !announced {
                println!("  No announcement on the local network: use the address directly");
            }
        }

        Event::NotYetAccepted { from, file, size } => {
            let number = from.safety_number();
            println!(
                "\n  Refused: \"{}\" tried to send {} ({:.1} MB), but it is not accepted yet.",
                displayable(&from.label),
                displayable(&file),
                size as f64 / 1e6
            );
            println!("  Compare this number with the one that device shows:");
            println!("    {number}");
            println!("  If it is the same, start again with: --accept \"{number}\"");
        }

        Event::Destination { who } => {
            if who.label.is_empty() {
                println!("Destination: {}", who.safety_number());
            } else {
                println!("Destination: {} — {}", displayable(&who.label), who.safety_number());
            }
        }

        Event::Offer {
            id,
            session: _,
            from: _,
            file,
            size,
            previous_name,
            resume,
            total,
        } => {
            println!("\n  {} ({:.1} MB)", displayable(&file), size as f64 / 1e6);
            if let Some(before) = previous_name {
                println!("  (this device used to be called \"{}\")", displayable(&before));
            }
            if resume > 0 {
                println!("  Resuming: {resume} of {total} chunks already done");
            }
            bars.open(id, total);
        }

        Event::Progress {
            id,
            done,
            total,
            bytes,
            bytes_per_sec: _,
        } => {
            bars.step(id, done, total, bytes);
        }

        Event::Received { id, path } => {
            bars.finish(&id);
            println!("  Received: {}", readable(&path.display().to_string()));
        }

        Event::Sent { id } => {
            bars.finish(&id);
            println!("Sent.");
        }

        Event::Deposited { .. } => {}
        Event::ThroughRelay => println!("It does not answer here. Leaving it at the relay..."),

        Event::Waiting { .. } => println!("  The network dropped: waiting for it, to go on from here."),

        Event::AwaitingAnswer { .. } => println!("  Waiting for the other device to say whether it wants it."),
        Event::Asked(_) | Event::AskEnded { .. } => {}

        Event::Kept { id } => {
            bars.finish(&id);
            println!("{}.", pombo_correio_net::texts::KEPT_AT_THE_RELAY);
        }

        Event::PartKept { part, parts, .. } => {
            println!("Part {part} of {parts} {}.", pombo_correio_net::texts::PART_KEPT);
        }

        Event::Cancelled { id } => {
            bars.release(&id);
            println!("  Cancelled. What already arrived is kept: resuming still works.");
        }

        Event::Failed { id, error } => {
            bars.release(&id);
            println!("  Failed: {}", readable(&error));
        }

        Event::Invitation(c) => {
            let number = c.from.safety_number();
            println!(
                "\n  \"{}\" invited this device to family {} ({}, list of {}).",
                displayable(&c.from.label),
                c.family(),
                invited_as(c.admin.as_deref()),
                family::data(c.updated())
            );
            println!("  Compare this number with the one that device shows:");
            println!("    {number}");
            println!("  If it is the same, start again with --join \"{number}\" and ask it to send the invitation again.");
        }
    })
}

fn invited_as(admin: Option<&str>) -> String {
    admin.map_or_else(|| "a member, with limits until an admin approves or 48 h pass".into(), |name| format!("admin \"{name}\""))
}

fn join_by_invitation(base: Listener, join: Option<String>, family: Arc<Family>) -> Listener {
    let Some(number) = join.map(|n| digits(&n)) else { return base };
    Arc::new(move |e| match &e {
        Event::Invitation(c) if digits(&c.from.safety_number()) == number => {
            match exchange::accept(&family, c.clone()) {
                Ok(()) => println!(
                    "\n  Joined family {} (invitation from \"{}\", {}).",
                    c.family(),
                    displayable(&c.from.label),
                    invited_as(c.admin.as_deref())
                ),
                Err(err) => println!(
                    "\n  Did not join the family: {}",
                    readable(&format!("{err:#}"))
                ),
            }
        }
        _ => base(e),
    })
}

fn explain_confirmation(p: &ToConfirm, tried: bool, older: &[String]) {
    let name = displayable(&p.who.label);
    let number = p.who.safety_number();
    if !older.is_empty() {
        println!("WARNING: \"{name}\" was already confirmed, but with another key.");
        println!("  Either the app was reinstalled on that device, or another device is pretending to be it.");
    } else if tried {
        println!("The number given is not this destination's.");
    } else {
        println!("You have not confirmed \"{name}\" yet. Nothing was sent.");
    }
    println!("  Compare this number with the one the destination shows (pombo identity, or Settings in the app):");
    println!("    {number}");
    println!("  If it is the same, repeat with: --confirm \"{number}\"");
    for old in older {
        println!("  and if this is the device that had the number {old}, reinstalled, also: --replaces \"{old}\"");
    }
}

fn resolve_reporting(destination: &str, me: &str, family: &pombo_correio_net::family::Family) -> Result<(std::net::SocketAddr, Option<String>)> {
    if let Some(a) = discovery::literal(destination, PORT) {
        return Ok((a, None));
    }
    println!("Looking for \"{}\" on the local network...", displayable(destination));
    let (address, fingerprint) = discovery::find(destination, PORT, Some(me), family)?;
    println!("Found: {} at {address}", displayable(destination));
    Ok((address, fingerprint))
}

async fn pinned_relay(
    dirs: &DataDir,
    address: std::net::SocketAddr,
    confirm: Option<&str>,
) -> Result<pombo_correio_net::relayed::RelayAt> {
    let who = send::relay_identity_at(address).await?;
    match Destinations::load(dirs.relays()).verify(&who, confirm) {
        Ok(()) => Ok(pombo_correio_net::relayed::RelayAt { address, fingerprint: who.fingerprint() }),
        Err(e) if e.downcast_ref::<ToConfirm>().is_some() => {
            let number = who.safety_number();
            println!("The relay at {address} is not confirmed on this device yet, or it changed key.");
            println!("  Its safety number is {number}: compare it with the one `pombo-relay` showed,");
            println!("  then repeat with --relay-confirm \"{number}\"");
            std::process::exit(3);
        }
        Err(e) => Err(e),
    }
}

fn known(name: &str, destinations: &Destinations) -> Result<[u8; 32]> {
    match destinations.named(name).as_slice() {
        [one] => Ok(*one),
        [] => anyhow::bail!("«{}» is not in the family nor a device confirmed here: send to it once on the local network first", displayable(name)),
        _ => anyhow::bail!("more than one confirmed device is called «{}»: use its safety number", displayable(name)),
    }
}

fn load_family(data_dir: &std::path::Path) -> Family {
    let family = Family::load(DataDir::new(data_dir).family());
    if let Some(problem) = family.problem() {
        eprintln!("Warning: {problem}.");
    }
    family
}

struct Sending {
    file: std::path::PathBuf,
    destination: String,
    confirm: Option<String>,
    replaces: Option<String>,
    relay: Option<std::net::SocketAddr>,
    relay_confirm: Option<String>,
}

type OffTheStack = std::pin::Pin<Box<dyn Future<Output = Result<()>>>>;

fn sending(me: Identity, data_dir: std::path::PathBuf, listener: Listener, asked: Sending) -> OffTheStack {
    let Sending { file, destination, confirm, replaces, relay, relay_confirm } = asked;
    Box::pin(async move {
        let dirs = DataDir::new(&data_dir);
        let family = Arc::new(load_family(&data_dir));
        let relay = match relay {
            Some(relay) => Some(pinned_relay(&dirs, relay, relay_confirm.as_deref()).await?),
            None => family.relay(),
        };
        let fp = discovery::short_fingerprint(&me.public());
        let address = match resolve_reporting(&destination, &fp, &family) {
            Ok((address, _)) => Some(address),
            Err(e) if relay.is_some() => {
                println!("{}", readable(&format!("{e:#}")));
                None
            }
            Err(e) => return Err(e),
        };
        println!("Preparing {}...", file.display());
        let metrics = Metrics::in_dir(&data_dir);
        let destinations = Destinations::load(dirs.destinations()).with_family(family.clone());
        let trusted = Trusted::load(dirs.trusted());
        if let Some(old) = &replaces
            && !forget_device(&destinations, &trusted, old)?
        {
            anyhow::bail!("no device confirmed or accepted here has the number {}", displayable(old));
        }
        let seen: std::sync::Mutex<Option<PublicIdentity>> = Default::default();
        let gatekeeper = |who: &PublicIdentity| {
            *seen.lock().unwrap() = Some(who.clone());
            destinations.verify(who, confirm.as_deref())
        };
        let relay = match relay.map(|relay| known(&destination, &destinations).map(|to| (relay, to))) {
            Some(Err(e)) if address.is_none() => return Err(e),
            at_the_relay => at_the_relay.and_then(Result::ok),
        };
        let route = send::Route { address, relay };
        let source = pombo_correio_net::PathSource(file);
        let outgoing = send::send_or_leave(&me, &source, route, listener, no_cancellation(), &metrics, 0, &gatekeeper).await;
        if let Err(e) = &outgoing
            && let Some(p) = e.downcast_ref::<ToConfirm>()
        {
            explain_confirmation(p, confirm.is_some(), &older_numbers(&destinations, &trusted, &p.who.label, &p.who.safety_number()));
            std::process::exit(3);
        }
        if let Err(e) = &outgoing
            && let Some(p) = e.downcast_ref::<NotYetAccepted>()
        {
            println!("{p}. Nothing was sent.");
            println!("  The other side shows the request with this device's number:");
            println!("    {}", me.public().safety_number());
            println!("  Once they accept it, send again.");
            std::process::exit(4);
        }
        let outcome = outgoing?;
        match outcome {
            Outcome::Sent => {
                let who = seen.lock().unwrap().clone();
                if let (Some(who), Some(address)) = (who, address) {
                    match exchange::exchange(&me, &family, &dirs.admin_key(), address, &who).await {
                        Ok(0) => {}
                        Ok(n) => println!("Family list: {n} new acts."),
                        Err(e) => eprintln!("The family list exchange failed: {}", readable(&format!("{e:#}"))),
                    }
                }
                Ok(())
            }
            Outcome::Kept => Ok(()),
            Outcome::Failed => std::process::exit(1),
            Outcome::Cancelled => std::process::exit(2),
        }
    })
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    let data_dir = data_folder(cli.data_dir)?;
    let dirs = DataDir::new(&data_dir);
    let (me, notices) = dirs.open(device_name::from_system())?;
    for notice in notices {
        eprintln!("Warning: {notice}.");
    }
    let listener = terminal_listener();

    match cli.command {
        Command::Receive { port, accept, join, relay, relay_confirm } => {
            println!("Pombo-Correio: waiting");
            println!("  This device: {}", me.label());
            println!("  Safety number: {}", me.public().safety_number());
            println!("  Saving to {}", dirs.received().display());

            let family = Arc::new(load_family(&data_dir));
            let _ = family.presence(&dirs.admin_key());
            let trusted = Arc::new(Trusted::load(dirs.trusted()).with_family(family.clone()));
            for number in &accept {
                trusted.accept_number(number);
            }
            let listener = join_by_invitation(listener, join, family.clone());
            tokio::spawn(exchange::exchange_periodically(
                me.clone(),
                family.clone(),
                dirs.admin_key(),
            ));
            let mut destination = receive::Destination::from(dirs.received()).handing_the_family_with(dirs.admin_key());
            if let Some(relay) = relay {
                let pinned = pinned_relay(&dirs, relay, relay_confirm.as_deref()).await?;
                println!("  Also collecting at the relay {relay}");
                destination = destination.collecting_from(pinned);
            }
            receive::serve_in_family(
                me,
                destination,
                Arc::new(move |who| trusted.item(who)),
                port,
                listener,
                Default::default(),
                Metrics::in_dir(&data_dir),
                family,
            )
            .await
        }

        Command::Send { file, destination, confirm, replaces, relay, relay_confirm } => {
            sending(me, data_dir, listener, Sending { file, destination, confirm, replaces, relay, relay_confirm }).await
        }

        Command::Link { action } => {
            let family = load_family(&data_dir);
            Box::pin(link::run(action, &me, &dirs, &family, listener)).await
        }

        Command::Devices => {
            println!("Looking on the local network...");
            let fp = discovery::short_fingerprint(&me.public());
            let found = discovery::search_with(std::time::Duration::from_secs(3), Some(&fp), &load_family(&data_dir))?;

            if found.is_empty() {
                println!(
                    "No device waiting.\n\
                     The other side must be running `pombo receive`, on the same network."
                );
                return Ok(());
            }

            for d in &found {
                println!("  {}  —  {}", displayable(&d.name), d.address);
            }
            Ok(())
        }

        Command::Family { action } => {
            let fp = discovery::short_fingerprint(&me.public());
            let family = Arc::new(load_family(&data_dir));
            let resolver = |destination: &str| resolve_reporting(destination, &fp, &family);
            family::run(action, &me, &data_dir, &family, resolver).await
        }

        Command::Identity => {
            println!("{}", me.label());
            println!("Safety number: {}", me.public().safety_number());
            Ok(())
        }
    }
}
