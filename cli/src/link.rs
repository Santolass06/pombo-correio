use anyhow::{Context, Result};
use clap::Subcommand;
use pombo_correio_core::{guest::Pin, identity::Identity};
use pombo_correio_net::{
    Listener, PathSource,
    data_dir::DataDir,
    displayable,
    family::Family,
    guests::{LASTS, Links, Made, make},
    keys, no_cancellation,
    relayed::GuestState,
};

#[derive(Subcommand)]
pub enum LinkAction {
    #[command(name = "make", about = "Leaves the file at the family's relay and shows the link: one download, within 24 hours, up to 2 GB")]
    Make {
        #[arg(value_name = "FILE")]
        file: std::path::PathBuf,
        #[arg(long = "pin", help = "Also asks the guest for a PIN, shown here: tell it by another way than the link")]
        pin: bool,
    },
    #[command(name = "list", about = "The links made on this device and what became of each")]
    List,
    #[command(name = "cancel", about = "Ends a link and deletes its file from the relay")]
    Cancel {
        #[arg(value_name = "NUMBER", help = "The number `pombo link list` shows")]
        number: String,
    },
}

fn hours_and_minutes(seconds: u64) -> String {
    format!("{} h {:02} min", seconds / 3600, seconds % 3600 / 60)
}

fn what_became(made: &Made, now: u64) -> String {
    let ago = |at: u64| format!("{} ago", hours_and_minutes(now.saturating_sub(at)));
    match made.state {
        GuestState::Open if !made.kept => "the file did not reach the relay whole: cancel it and make another".into(),
        GuestState::Open => {
            let left = hours_and_minutes((made.at + LASTS).saturating_sub(now));
            let opened = made.opened.map_or_else(|| "not opened yet".into(), |at| format!("opened {}", ago(at)));
            format!("waiting, {left} left, {opened}")
        }
        GuestState::Collected => format!("collected {}: if it was not who you gave it to, the link leaked", ago(made.changed)),
        GuestState::Expired => "ended without being collected".into(),
        GuestState::TooManyTries => "ended: too many wrong PINs".into(),
        GuestState::ServedTooMuch => "ended: the file was asked for too many times without being confirmed".into(),
    }
}

pub async fn run(action: LinkAction, me: &Identity, dirs: &DataDir, family: &Family, listener: Listener) -> Result<()> {
    let links = Links::load(dirs.guests());
    match action {
        LinkAction::Make { file, pin } => {
            let relay = family.relay().context("a link needs the family's relay: an admin sets it with `pombo family relay`")?;
            let pin = pin.then(Pin::generate);
            println!("Preparing {}...", file.display());
            let made = make(me, &PathSource(file), &relay, pin.as_ref(), &links, listener, no_cancellation()).await?;
            let link = made.and_then(|m| m.link()).context("the link was not made")?;
            println!("\nWhoever has this link receives the file, once, within 24 hours:\n\n{link}\n");
            if let Some(pin) = pin {
                println!("PIN: {}", *pin.shown());
                println!("  Tell it by another way than the link.");
            }
            Ok(())
        }
        LinkAction::List => {
            let now = keys::now();
            let made = links.look(now).await;
            if made.is_empty() {
                println!("No link was made on this device in the last days.");
            }
            for m in &made {
                println!("{}  {} ({:.1} MB){}", m.number, displayable(&m.file), m.size as f64 / 1e6, if m.has_pin { ", with a PIN" } else { "" });
                println!("  {}", what_became(m, now));
                if let Some(link) = m.link() {
                    println!("  {link}");
                }
            }
            Ok(())
        }
        LinkAction::Cancel { number } => {
            links.cancel(&number).await?;
            println!("The link no longer opens anything.");
            Ok(())
        }
    }
}
