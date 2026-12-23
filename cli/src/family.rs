use std::{
    io::{BufRead, IsTerminal, Write},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail};
use clap::Subcommand;
use pombo_correio_core::{
    family::{DAYS_BY_DEFAULT, FamilyKey, VALIDITIES},
    identity::Identity,
    root,
};
use pombo_correio_net::{
    digits,
    data_dir::DataDir,
    family::{Family, Founding, save_encrypted_root},
    displayable,
    panel::{AskedView, LogAction, LogLine, Panel, read_root_file},
    exchange::{self, InviteOutcome},
};
use zeroize::Zeroizing;

#[derive(Subcommand)]
pub enum FamilyAction {
    #[command(name = "create", about = "Creates a family with this device as admin. Shows the root code to copy onto paper")]
    Create {
        #[arg(long = "file", value_name = "FILE", help = "Also saves the root in a file encrypted with a password")]
        file: Option<PathBuf>,
    },
    #[command(name = "root", about = "Checks the root, from paper (typed in) or from a file, and can save it in another encrypted file")]
    Root {
        #[arg(long = "file", value_name = "FILE", help = "Reads the root from this encrypted file instead of the paper code")]
        file: Option<PathBuf>,
        #[arg(long = "export", value_name = "FILE", help = "Saves the root in this new file, encrypted with a password")]
        export: Option<PathBuf>,
    },
    #[command(name = "appoint", about = "Appoints this device as admin, with the root (from paper, typed in, or from a file). Used to replace a lost admin device")]
    Appoint {
        #[arg(long = "file", value_name = "FILE", help = "Reads the root from this encrypted file instead of the paper code")]
        file: Option<PathBuf>,
    },
    #[command(name = "remove", about = "Removes an admin. With this device's key it is a request, which applies 48 h after each device sees it unless the admin named cancels it; with the root it applies at once")]
    Remove {
        #[arg(value_name = "NAME", help = "The admin's name, or the start of the key that `status` shows")]
        name: String,
        #[arg(long = "root", value_name = "FILE", help = "Signs with the root (from paper, typed in)")]
        root: bool,
        #[arg(long = "file", value_name = "FILE", help = "Signs with the root, read from this encrypted file")]
        file: Option<PathBuf>,
    },
    #[command(name = "cancel", about = "Cancels the requests to remove this device as admin. With NAME, stops NAME from becoming an admin or the substitute. With the root, the requests to remove NAME")]
    Cancel {
        #[arg(value_name = "NAME")]
        name: Option<String>,
        #[arg(long = "root", value_name = "FILE")]
        root: bool,
        #[arg(long = "file", value_name = "FILE")]
        file: Option<PathBuf>,
    },
    #[command(name = "revoke", about = "Revokes a member, for good (a lost device, or one of someone who left)")]
    Revoke {
        #[arg(value_name = "NAME", help = "The member's name, or the start of the fingerprint")]
        name: String,
    },
    #[command(name = "approve", about = "Approves a device that a member let in: it stays even if that member is revoked, and its first 48 h have no limits")]
    Approve {
        #[arg(value_name = "NAME", help = "The member's name, or the start of the fingerprint")]
        name: String,
    },
    #[command(name = "ask", about = "Asks for this device to be an admin, or the substitute. An admin answers with `promote` or `substitute`")]
    Ask,
    #[command(name = "promote", about = "Makes a device that asked an admin, 48 h after each device sees it. Any admin can stop it with `cancel NAME`")]
    Promote {
        #[arg(value_name = "NAME", help = "The member's name, or the start of the fingerprint")]
        name: String,
    },
    #[command(name = "substitute", about = "Names who becomes admin if every admin is gone: a device that asked with `ask`, or «none»")]
    Substitute {
        #[arg(value_name = "NAME", help = "The member's name, or the start of the fingerprint, or «none»")]
        name: String,
        #[arg(long = "days", value_name = "DAYS", default_value_t = DAYS_BY_DEFAULT, help = "How long everyone has to object once it asks to take over: 2 to 30")]
        days: u32,
    },
    #[command(name = "take-over", about = "On the substitute's device: asks to become admin because the admins are gone. It applies after the days they chose, unless an admin stops it")]
    TakeOver,
    #[command(name = "hand-over", about = "Makes the substitute an admin at once, from another admin's device or with the root")]
    HandOver {
        #[arg(long = "root", help = "Signs with the root (from paper, typed in)")]
        root: bool,
        #[arg(long = "file", value_name = "FILE", help = "Signs with the root, read from this encrypted file")]
        file: Option<PathBuf>,
    },
    #[command(name = "suspend", about = "Suspends a member until someone lifts it (a device that is lost, or behaving oddly). Any member may, 48 h after entering, unless an admin turned that off")]
    Suspend {
        #[arg(value_name = "NAME", help = "The member's name, or the start of the fingerprint")]
        name: String,
    },
    #[command(name = "lift", about = "Lifts a suspension: this device's own, or any from an admin's device or with the root")]
    Lift {
        #[arg(value_name = "NAME", help = "The member's name, or the start of the fingerprint")]
        name: String,
        #[arg(long = "root", help = "Signs with the root (from paper, typed in)")]
        root: bool,
        #[arg(long = "file", value_name = "FILE", help = "Signs with the root, read from this encrypted file")]
        file: Option<PathBuf>,
    },
    #[command(name = "members-suspend", about = "Lets members suspend devices, or leaves that to admins only")]
    MembersSuspend { #[arg(value_name = "on|off")] on: String },
    #[command(name = "validity", about = "Changes the list's validity: 30, 90, 365 days, or «never» (no end)")]
    Validity { #[arg(value_name = "DAYS")] days: String },
    #[command(name = "relay", about = "Chooses the relay the whole family uses: every member collects from it and leaves there what a device that is off should receive")]
    Relay {
        #[arg(value_name = "ADDRESS", help = "The relay's address, like `192.168.1.5:53912`, or «none» to stop using one")]
        address: String,
        #[arg(long = "confirm", value_name = "NUMBER", help = "The relay's safety number, after comparing it with the one `pombo-relay` shows")]
        confirm: Option<String>,
    },
    #[command(name = "enroll", about = "Enrolls a device in the family and sends it the invitation. A member may too, with no admin near: the device then has limits for 48 h. The other side must be running `pombo receive --join \"<this device's number>\"`")]
    Enroll {
        #[arg(value_name = "DESTINATION", help = "Name of the device on the local network, or an address (`192.168.1.50:53318`)")]
        destination: String,
        #[arg(long = "confirm", value_name = "NUMBER", help = "The device's safety number, after comparing it with the one it shows")]
        confirm: Option<String>,
    },
    #[command(name = "status", about = "Shows the family this device follows")]
    State,
    #[command(name = "log", about = "Shows the family's log of actions, most recent first")]
    Log,
    #[command(name = "repair", about = "Repairs a family.json with acts that do not apply: keeps it beside, as it is, and saves only what applies")]
    Repair,
    #[command(name = "leave", about = "Leaves the family (for example, one in which no member recognises this device). The family.json is kept beside; nothing is deleted. An admin device does not leave")]
    Leave,
}

pub async fn run(
    action: FamilyAction,
    me: &Identity,
    data_dir: &Path,
    family: &std::sync::Arc<Family>,
    resolver: impl Fn(&str) -> Result<(std::net::SocketAddr, Option<String>)>,
) -> Result<()> {
    match action {
        FamilyAction::Enroll { destination, confirm } => {
            let (address, announced) = resolver(&destination)?;
            enroll(
                me,
                data_dir,
                family,
                address,
                announced.as_deref(),
                confirm.as_deref(),
            )
            .await
        }
        FamilyAction::Create { file } => create(me, data_dir, family, file.as_deref()),
        FamilyAction::Root { file, export } => use_root(family, file.as_deref(), export.as_deref()),
        FamilyAction::Appoint { file } => appoint(me, data_dir, family, file.as_deref()),
        FamilyAction::Remove { name, root, file } => {
            remove(me, data_dir, family, &name, (root || file.is_some()).then_some(WithRoot(file.as_deref())))
        }
        FamilyAction::Cancel { name, root, file } => {
            cancel(me, data_dir, family, name.as_deref(), (root || file.is_some()).then_some(WithRoot(file.as_deref())))
        }
        FamilyAction::Revoke { name } => revoke(me, data_dir, family, &name),
        FamilyAction::Approve { name } => {
            family.approve(family.member_named(&name)?, &DataDir::new(data_dir).admin_key())?;
            println!("Approved. The others learn it when they receive the list.");
            Ok(())
        }
        FamilyAction::Ask => {
            family.ask_to_be_admin(me, &DataDir::new(data_dir).admin_key())?;
            println!("Asked. An admin sees it when they receive the list, and answers: pombo family promote, or substitute.");
            Ok(())
        }
        FamilyAction::Promote { name } => {
            family.promote(&family.member_named(&name)?, &DataDir::new(data_dir).admin_key())?;
            println!("It becomes an admin 48 h after each device sees this, unless an admin stops it.");
            Ok(())
        }
        FamilyAction::Substitute { name, days } => substitute(data_dir, family, &name, days),
        FamilyAction::TakeOver => {
            family.take_over(&DataDir::new(data_dir).admin_key())?;
            println!("Asked. Everyone is told, and an admin who is around can stop it.");
            Ok(())
        }
        FamilyAction::HandOver { root, file } => {
            let root = (root || file.is_some()).then(|| read_root(family, file.as_deref())).transpose()?;
            family.hand_over(root.as_ref(), &DataDir::new(data_dir).admin_key())?;
            println!("The substitute is now an admin. The others learn it when they receive the list.");
            Ok(())
        }
        FamilyAction::Suspend { name } => suspend(me, family, &name),
        FamilyAction::Lift { name, root, file } => lift(me, family, &name, (root || file.is_some()).then_some(WithRoot(file.as_deref()))),
        FamilyAction::MembersSuspend { on } => members_suspend(data_dir, family, &on),
        FamilyAction::Validity { days } => validity(data_dir, family, &days),
        FamilyAction::Relay { address, confirm } => relay(data_dir, family, &address, confirm.as_deref()).await,
        FamilyAction::State => state(me, data_dir, family),
        FamilyAction::Log => log(me, data_dir, family),
        FamilyAction::Leave => {
            family.leave(&DataDir::new(data_dir).admin_key())?;
            println!("Left the family. The family.json was kept beside (family.json.left-…).");
            Ok(())
        }
        FamilyAction::Repair => {
            let copy = family.repair()?;
            println!("Repaired. The file as it was is in {}.", copy.display());
            println!("The damaged acts did not count; the other devices bring them back in the list exchange.");
            Ok(())
        }
    }
}

async fn enroll(
    me: &Identity,
    data_dir: &Path,
    family: &std::sync::Arc<Family>,
    address: std::net::SocketAddr,
    announced: Option<&str>,
    confirm: Option<&str>,
) -> Result<()> {
    let who = exchange::identity_at(address).await?;
    if announced.is_some_and(|a| a != pombo_correio_net::discovery::short_fingerprint(&who)) {
        bail!(
            "whoever answered at that address is not the device that announced itself; try again, or type the address"
        );
    }
    let name = displayable(&who.label);
    let number = who.safety_number();
    if !confirm.is_some_and(|n| digits(n) == digits(&number)) {
        if confirm.is_some() {
            println!("The number given is not this device's.");
        } else {
            println!("\"{name}\" was not enrolled yet. Nothing changed.");
        }
        println!("  Compare this number with the one that device shows (pombo identity):");
        println!("    {number}");
        println!("  If it is the same, repeat with: --confirm \"{number}\"");
        println!("  On the other side, to accept the invitation: pombo receive --join \"{}\"", me.public().safety_number());
        std::process::exit(3);
    }
    match exchange::invite(me, family, &DataDir::new(data_dir).admin_key(), address, &who).await? {
        InviteOutcome::Delivered => {
            println!("\"{name}\" was enrolled and the invitation was delivered.");
            println!("  It joins the family if `pombo receive --join` is running there with this device's number.");
            Ok(())
        }
        InviteOutcome::AlreadyInFamily => {
            println!(
                "\"{name}\" is already in a family (this one or another): it did not join, and nothing changed here."
            );
            std::process::exit(5);
        }
    }
}

fn read_line_from(question: &str) -> Result<Option<Zeroizing<String>>> {
    print!("{question}");
    std::io::stdout().flush()?;
    let mut line = Zeroizing::new(String::new());
    if std::io::stdin().lock().read_line(&mut line)? == 0 {
        return Ok(None);
    }
    let end = line.trim_end_matches(['\n', '\r']).len();
    line.truncate(end);
    Ok(Some(line))
}

struct Echo;

impl Drop for Echo {
    fn drop(&mut self) {
        let _ = std::process::Command::new("stty").arg("echo").status();
        println!();
    }
}

fn read_password(question: &str) -> Result<Zeroizing<String>> {
    let terminal = std::io::stdin().is_terminal();
    #[cfg(unix)]
    if terminal
        && let Ok(mut interrupt) = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::interrupt())
    {
        tokio::spawn(async move {
            if interrupt.recv().await.is_some() {
                let _ = std::process::Command::new("stty").arg("echo").status();
                std::process::exit(130);
            }
        });
    }
    let hidden = terminal
        && cfg!(unix)
        && std::process::Command::new("stty").arg("-echo").status().is_ok_and(|s| s.success());
    let echo = if hidden { Some(Echo) } else { None };
    if terminal && echo.is_none() {
        println!("(Warning: this terminal shows what you type.)");
    }
    let line = read_line_from(question)?;
    drop(echo);
    line.context("the input ended")
}

fn choose_password() -> Result<Zeroizing<String>> {
    let suggested = root::suggest();
    println!("Password for the file. Suggestion (write it down, away from the file):");
    println!("    {}", *suggested);
    loop {
        let written = read_password("Password (Enter to use the suggested one): ")?;
        let chosen = if written.is_empty() {
            suggested.clone()
        } else if let Err(why) = root::acceptable(&written) {
            println!("That one will not do: {why}.");
            continue;
        } else {
            written
        };
        if *read_password("Type it again: ")? == *chosen {
            return Ok(chosen);
        }
        println!("They are not the same. Again.");
    }
}

fn show_code(groups: &[String]) {
    for (line, seven) in groups.chunks(7).enumerate() {
        let parts: Vec<String> =
            seven.iter().enumerate().map(|(i, g)| format!("{:>2} {g}", line * 7 + i + 1)).collect();
        println!("    {}", parts.join("   "));
    }
}

fn create(me: &Identity, data_dir: &Path, family: &Family, file: Option<&Path>) -> Result<()> {
    if let Some(problem) = family.problem() {
        bail!("{problem}");
    }
    if family.list().is_some() {
        bail!("this device is already in a family");
    }
    if let Some(f) = file
        && std::fs::symlink_metadata(f).is_ok()
    {
        bail!("{} already exists; choose another name", f.display());
    }
    let founding = Founding::new(&me.public())?;
    let groups = root::to_paper(founding.root());
    println!("The family root. Whoever has it controls the family: keep it away from the devices.");
    println!("Copy it onto paper, with the group numbers:");
    println!();
    show_code(&groups);
    println!();
    println!("It is not saved anywhere: without this paper (or the file), there is no");
    println!("way to appoint new admins.");
    for index in root::groups_to_confirm() {
        loop {
            let Some(written) = read_line_from(&format!("To confirm, type group {index} (empty gives up): "))?
            else {
                bail!("you gave up: no family was created");
            };
            if written.trim().is_empty() {
                bail!("you gave up: no family was created");
            }
            if root::group_matches(&groups, index, &written) {
                break;
            }
            println!("It does not match group {index}. Check what you wrote on the paper.");
        }
    }
    let password = file.map(|_| choose_password()).transpose()?;
    let root = FamilyKey::from_bytes(founding.root().bytes());
    family.create(founding, &DataDir::new(data_dir).admin_key())?;
    println!("Family created. This device is the first member and admin.");
    if let (Some(f), Some(password)) = (file, password) {
        save_encrypted_root(f, &root, &password)
            .context("the family was created, but the file was not; the paper still works")?;
        println!("Encrypted root saved in {}.", f.display());
    }
    Ok(())
}

fn read_root(family: &Family, file: Option<&Path>) -> Result<FamilyKey> {
    if family.list().is_none() {
        bail!("this device is not in any family");
    }
    match file {
        Some(f) => {
            let bytes = read_root_file(f)?;
            family.verify_root_file(&bytes)?;
            let password = read_password("File password: ")?;
            println!("Opening (it takes a while, on purpose)...");
            family.root_from_file(&bytes, &password)
        }
        None => {
            println!("Type the root code, the 14 groups (spaces and hyphens as you like):");
            let code = read_line_from("> ")?.context("the input ended")?;
            family.root_from_paper(&code)
        }
    }
}

fn use_root(family: &Family, file: Option<&Path>, export: Option<&Path>) -> Result<()> {
    if let Some(f) = export
        && std::fs::symlink_metadata(f).is_ok()
    {
        bail!("{} already exists; choose another name", f.display());
    }
    let key = read_root(family, file)?;
    println!("It matches: it is the root of this device's family.");
    if let Some(f) = export {
        let password = choose_password()?;
        save_encrypted_root(f, &key, &password)?;
        println!("Encrypted root saved in {}.", f.display());
    }
    Ok(())
}

fn panel(me: &Identity, data_dir: &Path, family: &Family) -> Result<Panel> {
    family.panel(&DataDir::new(data_dir).admin_key(), &me.public()).context("this device is not in any family")
}

fn choose<'a>(candidates: impl Iterator<Item = (&'a str, &'a str)>, name: &str, what: &str) -> Result<String> {
    pombo_correio_net::panel::choose(candidates, name, what).map_err(|e| anyhow::anyhow!("{e}; see `pombo family status`"))
}

fn from_hex<const N: usize>(hex: &str) -> [u8; N] {
    hex::decode(hex).ok().and_then(|v| v.try_into().ok()).expect("the panel gives valid hexadecimal")
}

fn appoint(me: &Identity, data_dir: &Path, family: &Family, file: Option<&Path>) -> Result<()> {
    if panel(me, data_dir, family)?.i_administer {
        bail!("this device is already an admin");
    }
    let root = read_root(family, file)?;
    family.appoint_this(&root, &me.public(), &DataDir::new(data_dir).admin_key())?;
    println!("This device is an admin. The others learn it when they receive the list.");
    Ok(())
}

#[derive(Clone, Copy)]
struct WithRoot<'a>(Option<&'a Path>);

fn remove(me: &Identity, data_dir: &Path, family: &Family, name: &str, root: Option<WithRoot<'_>>) -> Result<()> {
    let p = panel(me, data_dir, family)?;
    let candidates: Vec<_> = p.admins.iter().chain(p.standby.iter().filter(|_| root.is_some())).collect();
    let key = choose(candidates.iter().map(|a| (a.key.as_str(), a.name.as_str())), name, "admin")?;
    let name = &candidates.iter().find(|a| a.key == key).expect("picked from the list").name;
    let root = root.map(|WithRoot(f)| read_root(family, f)).transpose()?;
    family.remove(&from_hex(&key), root.as_ref(), &DataDir::new(data_dir).admin_key())?;
    if root.is_some() {
        println!("«{name}» is no longer an admin.");
    } else {
        println!("Request to remove «{name}».");
        println!("It applies on each device 48 h after it sees it, unless «{name}» cancels it (which it can do at any time).");
        println!("Against its will, or at once (a stolen device), only with the root: --root.");
    }
    Ok(())
}

fn cancel(me: &Identity, data_dir: &Path, family: &Family, name: Option<&str>, root: Option<WithRoot<'_>>) -> Result<()> {
    let p = panel(me, data_dir, family)?;
    let open_ones = || p.requests.iter().filter(|x| !x.cancelled);
    let (target_admin, root) = match root {
        Some(WithRoot(file)) => {
            let name = name.context("with the root, say against whom: pombo family cancel NAME --root")?;
            let target_admin = choose(open_ones().map(|x| (x.target_admin.as_str(), x.name.as_str())), name, "request against")?;
            (from_hex(&target_admin), Some(read_root(family, file)?))
        }
        None if name.is_some() => {
            family.stop_by_name(name.unwrap_or_default(), &DataDir::new(data_dir).admin_key())?;
            println!("Stopped. The others learn it when they receive the list.");
            return Ok(());
        }
        None => ([0; 32], None),
    };
    match family.cancel_requests(&target_admin, root.as_ref(), &DataDir::new(data_dir).admin_key())? {
        0 => println!("There are no requests to cancel."),
        n => println!("Cancelled {n} request{}.", if n == 1 { "" } else { "s" }),
    }
    Ok(())
}

fn revoke(me: &Identity, data_dir: &Path, family: &Family, name: &str) -> Result<()> {
    panel(me, data_dir, family)?;
    family.revoke_by_name(name, &DataDir::new(data_dir).admin_key())?;
    println!("Revoked, for good. The others learn it when they receive the list.");
    Ok(())
}

fn substitute(data_dir: &Path, family: &Family, name: &str, days: u32) -> Result<()> {
    let chosen = if name == "none" { None } else { Some((family.member_named(name)?, days)) };
    family.name_substitute(chosen, &DataDir::new(data_dir).admin_key())?;
    println!("{}", if chosen.is_some() { "Named. It counts 48 h after each device sees this, unless an admin stops it." } else { "The family has no substitute." });
    Ok(())
}

fn suspend(me: &Identity, family: &Family, name: &str) -> Result<()> {
    family.suspend(me, family.member_named(name)?)?;
    println!("Suspended, until someone lifts it: pombo family lift. The others learn it when they receive the list.");
    Ok(())
}

fn lift(me: &Identity, family: &Family, name: &str, root: Option<WithRoot>) -> Result<()> {
    let device = family.member_named(name)?;
    match root {
        Some(WithRoot(file)) => family.lift_with_root(&read_root(family, file)?, device)?,
        None => family.lift(me, device)?,
    }
    println!("Lifted. The others learn it when they receive the list.");
    Ok(())
}

fn members_suspend(data_dir: &Path, family: &Family, on: &str) -> Result<()> {
    let on = match on {
        "on" => true,
        "off" => false,
        _ => bail!("say «on» or «off»"),
    };
    family.let_members_suspend(on, &DataDir::new(data_dir).admin_key())?;
    println!("{}", if on { "Members may suspend devices." } else { "Only admins suspend devices. What members had suspended is lifted." });
    Ok(())
}

fn validity(data_dir: &Path, family: &Family, days: &str) -> Result<()> {
    let days = match days {
        "never" => None,
        d => match d.parse::<u32>() {
            Ok(d) if VALIDITIES.contains(&d) => Some(d),
            _ => bail!("the validity is {} or «never»", VALIDITIES.map(|d| d.to_string()).join(", ")),
        },
    };
    family.change_validity(days, &DataDir::new(data_dir).admin_key())?;
    println!("Validity changed.");
    if days.is_none() {
        println!("Warning: without a validity, a device that never receives a revocation keeps accepting the revoked one.");
        println!("  Revocation then depends on the devices exchanging lists.");
    }
    Ok(())
}

async fn relay(data_dir: &Path, family: &Family, address: &str, confirm: Option<&str>) -> Result<()> {
    let admin = DataDir::new(data_dir).admin_key();
    if address == "none" {
        family.use_relay(None, &admin)?;
        println!("The family stopped using a relay.");
        return Ok(());
    }
    let root = family.list().context("this device is not in any family")?.root();
    let found = pombo_correio_net::relay_link::who_is_at(address).await?;
    let number = found.identity.safety_number();
    if confirm.map(digits) != Some(digits(&number)) {
        println!("The relay at {address} has the safety number {number}.");
        println!("  Compare it with the one `pombo-relay` showed, then repeat with --confirm \"{number}\"");
        std::process::exit(3);
    }
    family.use_relay(Some(&found), &admin)?;
    println!("The family uses the relay at {address}. The others learn it when they receive the list.");
    println!("  The relay must admit this family, once: pombo-relay --family {}", hex::encode(root));
    Ok(())
}

pub(crate) fn data(seconds: u64) -> String {
    let days = i64::try_from(seconds / 86_400).expect("days since 1970 fit an i64") + 719_468;
    let era = days.div_euclid(146_097);
    let doe = days - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

fn sentence(l: &LogLine) -> String {
    let who = l.author.as_deref().unwrap_or("the root");
    let target = &l.target;
    match l.action {
        LogAction::Appoint => format!("{who} appointed {target} as admin"),
        LogAction::Enroll => format!("{who} enrolled {target}"),
        LogAction::Revoke => format!("{who} revoked {target}"),
        LogAction::Validity if target == "never" => format!("{who} made the list never expire"),
        LogAction::Validity => format!("{who} changed the validity to {target} days"),
        LogAction::Relay if target == "none" => format!("{who} stopped using a relay"),
        LogAction::Relay => format!("{who} chose the relay at {target}"),
        LogAction::Remove => format!("{who} removed {target} as admin"),
        LogAction::RequestRemoval => format!("{who} asked to remove {target}"),
        LogAction::CancelRemoval => format!("{who} cancelled the request against {target}"),
        LogAction::Promote => format!("{who} is making {target} an admin"),
        LogAction::Substitute if target == "none" => format!("{who} left the family without a substitute"),
        LogAction::Substitute => format!("{who} named {target} the substitute"),
        LogAction::TakeOver => format!("{target}, the substitute, asked to take over"),
        LogAction::HandOver => format!("{who} handed over to {target}, the substitute"),
        LogAction::MembersSuspend if target == "on" => format!("{who} let members suspend devices"),
        LogAction::MembersSuspend => format!("{who} left suspending devices to admins"),
        LogAction::Presence | LogAction::Standing | LogAction::Unknown => format!("{who} signed an act this version does not know"),
    }
}

fn log(me: &Identity, data_dir: &Path, family: &Family) -> Result<()> {
    let p = panel(me, data_dir, family)?;
    for l in &p.log {
        println!("{}  {}", data(l.when), sentence(l));
    }
    if p.log_total > p.log.len() {
        println!("(the {} most recent of {})", p.log.len(), p.log_total);
    }
    Ok(())
}

fn state(me: &Identity, data_dir: &Path, family: &Family) -> Result<()> {
    let Some(p) = family.panel(&DataDir::new(data_dir).admin_key(), &me.public()) else {
        println!("This device is not in any family.");
        return Ok(());
    };
    println!("Family {}", p.family);
    if let Some(list) = family.list() {
        println!("  For a relay: pombo-relay --family {}", hex::encode(list.root()));
    }
    if let Some(relay) = &p.relay {
        println!("  Relay: {}  ({})", relay.address, relay.safety_number);
    }
    match p.days_left {
        _ if p.expired => {
            println!("  The list EXPIRED on this device: members are no longer accepted (revocations still apply).");
            println!("  It applies again when a new act from an admin arrives (list exchange).");
        }
        None => println!("  The list does not expire."),
        Some(1) => println!("  The list is valid for 1 more day."),
        Some(d) => println!("  The list is valid for {d} more days."),
    }
    if p.expires_soon {
        println!("  Warning: no admin device has been seen for a while. If this goes on, the family stops working: open the app on an admin's device, or use the substitute or the root.");
    }
    println!("  Admins:");
    for a in &p.admins {
        let this_one = if a.this_one { "  (this device)" } else { "" };
        println!("    {}  {}{this_one}", a.name, &a.key[..8]);
    }
    if !p.standby.is_empty() {
        println!("  In reserve (joins when one of the three leaves; the root can remove it):");
        for a in &p.standby {
            println!("    {}  {}", a.name, &a.key[..8]);
        }
    }
    for x in &p.requests {
        let status = match (x.cancelled, x.not_applicable, x.hours_left) {
            (true, _, _) => "cancelled".to_string(),
            (_, true, _) => "no longer applies (the one who asked or the admin named left in the meantime)".into(),
            (_, _, Some(h)) => format!("applies in {h} h, unless someone cancels"),
            (_, _, None) => "already applies on this device".into(),
        };
        match x.asked {
            AskedView::Removal => println!("  Request by {} to remove {}: {status}.", x.author, x.name),
            AskedView::Promotion => println!("  {} is making {} an admin: {status}.", x.author, x.name),
            AskedView::Naming => println!("  {} named {} the substitute, with {} days to wait: {status}.", x.author, x.name, x.days.unwrap_or_default()),
            AskedView::TakingOver => println!("  {}, the substitute, asked to take over because the admins are gone: {status}.", x.name),
        }
        if x.can_stop {
            println!("    To stop it: pombo family cancel {:?}", x.name);
        }
        if x.against_me {
            println!("    It is against this device. To cancel it: pombo family cancel");
        }
    }
    if let Some(s) = &p.substitute {
        println!("  Substitute: {}{}. If it asks to take over, the admins have {} days to stop it.", s.name, if s.this_one { " (this device)" } else { "" }, s.days);
    }
    for a in &p.asks {
        println!("  {} asks to be an admin: pombo family promote, or substitute.", a.name);
    }
    println!("  Members:");
    for m in &p.members {
        let this_one = if m.this_one { "  (this device)" } else { "" };
        let admin_of = m
            .admin_of
            .as_ref()
            .map_or_default(|a| format!("  (administers \"{a}\")"));
        println!("    {}{this_one}{admin_of}", m.name);
        if let Some(by) = &m.let_in_by {
            println!("      Let in by {by}. An admin has not approved it yet: pombo family approve.");
        }
        if let Some(s) = &m.suspended {
            let by: Vec<&str> = s.by.iter().map(|b| b.as_deref().unwrap_or("the root")).collect();
            println!("      Suspended since {} by {}.", data(s.since), by.join(", "));
        }
    }
    if p.members_total > p.members.len() {
        println!(
            "    ... showing {} of {} members.",
            p.members.len(),
            p.members_total
        );
    }
    if !p.revoked.is_empty() {
        println!("  Revoked: {}", p.revoked.iter().map(|r| r.name.as_str()).collect::<Vec<_>>().join(", "));
    }
    if p.revoked_total > p.revoked.len() {
        println!("    … and {} more revoked.", p.revoked_total - p.revoked.len());
    }
    if p.unknown {
        println!("  Warning: no member recognises this device. It may be an invitation from an old copy of the list.");
        println!("  Ask an admin for a new invitation, or leave with: pombo family leave");
    }
    for r in p.revoked.iter().filter(|r| r.admin_of.is_some()) {
        println!(
            "  Warning: {} was revoked but keeps the key of \"{}\": remove it with pombo family remove.",
            r.name,
            r.admin_of.as_deref().unwrap_or_default()
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn dates() {
        assert_eq!(super::data(0), "1970-01-01");
        assert_eq!(super::data(951_782_400), "2000-02-29");
        assert_eq!(super::data(1_798_761_599), "2026-12-31");
    }
}
