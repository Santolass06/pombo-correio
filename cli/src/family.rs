//! `pombo family …`: create the family, use the root and see the state.
//!
//! The root and passwords are read from input, never from arguments (they
//! would stay in the shell history and in the process list).

use std::{
    io::{BufRead, IsTerminal, Write},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail};
use clap::Subcommand;
use pombo_correio_core::{
    family::{FamilyKey, VALIDITIES},
    identity::Identity,
    root,
};
use pombo_correio_net::{
    digits,
    data_dir::DataDir,
    family::{Family, Founding, save_encrypted_root},
    displayable,
    panel::{LogAction, LogLine, Panel, read_root_file},
    exchange::{self, InviteOutcome},
};
use zeroize::Zeroizing;


#[derive(Subcommand)]
pub enum FamilyAction {
    /// Cria uma família com este aparelho como administrador. Mostra o código
    /// da raiz para passar a papel.
    #[command(name = "create")]
    Create {
        /// Grava também a raiz num ficheiro cifrado com uma palavra-passe.
        #[arg(long = "file", value_name = "FILE")]
        file: Option<PathBuf>,
    },
    /// Confere a raiz, do papel (escrita na entrada) ou de um ficheiro, e pode
    /// gravá-la noutro ficheiro cifrado.
    #[command(name = "root")]
    Root {
        /// Lê a raiz deste ficheiro cifrado em vez do código em papel.
        #[arg(long = "file", value_name = "FILE")]
        file: Option<PathBuf>,
        /// Grava a raiz neste ficheiro novo, cifrado com uma palavra-passe.
        #[arg(long = "export", value_name = "FILE")]
        export: Option<PathBuf>,
    },
    /// Nomeia este aparelho administrador, com a raiz (do papel, escrita na
    /// entrada, ou de um ficheiro). Serve para substituir um aparelho de
    /// administração perdido.
    #[command(name = "appoint")]
    Appoint {
        /// Lê a raiz deste ficheiro cifrado em vez do código em papel.
        #[arg(long = "file", value_name = "FILE")]
        file: Option<PathBuf>,
    },
    /// Retira um administrador. Com a chave deste aparelho é um pedido, que
    /// vale 48 h depois de cada aparelho o ver se o visado não o cancelar; com
    /// a raiz vale na hora.
    #[command(name = "remove")]
    Remove {
        /// O nome do administrador, ou o início da chave que o `estado` mostra.
        #[arg(value_name = "NAME")]
        name: String,
        /// Assina com a raiz (do papel, escrita na entrada).
        #[arg(long = "root", value_name = "FILE")]
        root: bool,
        /// Assina com a raiz, lida deste ficheiro cifrado.
        #[arg(long = "file", value_name = "FILE")]
        file: Option<PathBuf>,
    },
    /// Cancela os pedidos para retirar este aparelho de administrador. Com a
    /// raiz, os pedidos contra NOME.
    #[command(name = "cancel")]
    Cancel {
        #[arg(value_name = "NAME")]
        name: Option<String>,
        #[arg(long = "root", value_name = "FILE")]
        root: bool,
        #[arg(long = "file", value_name = "FILE")]
        file: Option<PathBuf>,
    },
    /// Revoga um membro, para sempre (um aparelho perdido ou de quem saiu).
    #[command(name = "revoke")]
    Revoke {
        /// O nome do membro, ou o início da impressão digital.
        #[arg(value_name = "NAME")]
        name: String,
    },
    /// Muda a validade da lista: 30, 90, 365 dias, ou «never» (sem fim).
    #[command(name = "validity")]
    Validity { #[arg(value_name = "DAYS")] days: String },
    /// Inscreve um aparelho na família e manda-lhe o convite. Do outro lado
    /// tem de estar `pombo receive --join "<número deste aparelho>"`.
    #[command(name = "enroll")]
    Enroll {
        /// Nome do dispositivo na rede local, ou endereço (`192.168.1.50:53318`).
        #[arg(value_name = "DESTINATION")]
        destination: String,
        /// Número de segurança do aparelho, depois de o comparar com o que ele
        /// mostra.
        #[arg(long = "confirm", value_name = "NUMBER")]
        confirm: Option<String>,
    },
    /// Mostra a família que este aparelho segue.
    #[command(name = "status")]
    State,
    /// Mostra o registo de ações da família, do mais recente.
    #[command(name = "log")]
    Log,
    /// Repara um family.json com atos que não valem: guarda-o ao lado, tal
    /// como está, e grava só o que vale.
    #[command(name = "repair")]
    Repair,
    /// Sai da família (por exemplo, uma em que nenhum membro reconhece este
    /// aparelho). O family.json fica guardado ao lado; não se apaga nada.
    /// Um aparelho de administração não sai.
    #[command(name = "leave")]
    Leave,
}

/// `resolver` finds a destination's address (only `inscrever` uses it).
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
            remove(me, data_dir, family, &name, (root || file.is_some()).then_some(file.as_deref()))
        }
        FamilyAction::Cancel { name, root, file } => {
            cancel(me, data_dir, family, name.as_deref(), (root || file.is_some()).then_some(file.as_deref()))
        }
        FamilyAction::Revoke { name } => revoke(me, data_dir, family, &name),
        FamilyAction::Validity { days } => validity(data_dir, family, &days),
        FamilyAction::State => state(me, data_dir, family),
        FamilyAction::Log => log(me, data_dir, family),
        FamilyAction::Leave => {
            family.leave(&DataDir::new(data_dir).admin_key())?;
            println!("Saiu da família. O family.json ficou guardado ao lado (family.json.left-…).");
            Ok(())
        }
        FamilyAction::Repair => {
            let copy = family.repair()?;
            println!("Reparado. O ficheiro como estava ficou em {}.", copy.display());
            println!("Os atos estragados não contavam; os outros aparelhos voltam a trazê-los na troca de listas.");
            Ok(())
        }
    }
}

/// Enrolls whoever is at `address`, if the confirmed number is theirs, and
/// sends them the invitation.
async fn enroll(
    me: &Identity,
    data_dir: &Path,
    family: &std::sync::Arc<Family>,
    address: std::net::SocketAddr,
    announced: Option<&str>,
    confirm: Option<&str>,
) -> Result<()> {
    let who = exchange::identity_at(address).await?;
    // Whoever answers must be who announced itself: otherwise, the number shown
    // would be another device's with the same name (as in the app).
    if announced.is_some_and(|a| a != pombo_correio_net::discovery::short_fingerprint(&who)) {
        bail!(
            "quem respondeu nesse endereço não é o aparelho que se anunciou; tenta outra vez, ou escreve o endereço"
        );
    }
    let name = displayable(&who.label);
    let number = who.safety_number();
    if !confirm.is_some_and(|n| digits(n) == digits(&number)) {
        if confirm.is_some() {
            println!("O número indicado não é o deste aparelho.");
        } else {
            println!("\"{name}\" ainda não foi inscrito. Nada mudou.");
        }
        println!("  Compara este número com o que esse aparelho mostra (pombo identity):");
        println!("    {number}");
        println!("  Se for igual, repete com: --confirm \"{number}\"");
        println!("  Do outro lado, para aceitar o convite: pombo receive --join \"{}\"", me.public().safety_number());
        std::process::exit(3);
    }
    match exchange::invite(me, family, &DataDir::new(data_dir).admin_key(), address, &who).await? {
        InviteOutcome::Delivered => {
            println!("\"{name}\" ficou inscrito e o convite foi entregue.");
            println!("  Entra na família se lá estiver `pombo receive --join` com o número deste aparelho.");
            Ok(())
        }
        InviteOutcome::AlreadyInFamily => {
            println!(
                "\"{name}\" já está numa família (esta ou outra): não entrou, e nada mudou aqui."
            );
            std::process::exit(5);
        }
    }
}

/// A line of input, without the line ending. `None` at the end of input.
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

/// Turns the terminal echo back on when leaving, even on error.
struct Echo;

impl Drop for Echo {
    fn drop(&mut self) {
        let _ = std::process::Command::new("stty").arg("echo").status();
        println!();
    }
}

/// A password, without echo when possible. Where echo cannot be turned off,
/// it says so before asking.
fn read_password(question: &str) -> Result<Zeroizing<String>> {
    let terminal = std::io::stdin().is_terminal();
    // A Ctrl+C midway must not leave the terminal without echo. The handler is
    // in place before echo goes off: registered inside the spawned task (on
    // its first poll), a Ctrl+C in between killed the program with echo off.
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
    // With `if`, not `then_some(Echo)`: that one always builds the `Echo`, and
    // dropping it ran `stty echo` even without a terminal.
    let hidden = terminal
        && cfg!(unix)
        && std::process::Command::new("stty").arg("-echo").status().is_ok_and(|s| s.success());
    let echo = if hidden { Some(Echo) } else { None };
    if terminal && echo.is_none() {
        println!("(Atenção: este terminal mostra o que escreveres.)");
    }
    let line = read_line_from(question)?;
    drop(echo);
    line.context("a entrada acabou")
}

/// The password for a new file: the suggested one (Enter) or another that
/// passes [`root::acceptable`]; either way typed twice, which proves it was
/// written down.
fn choose_password() -> Result<Zeroizing<String>> {
    let suggested = root::suggest();
    println!("Palavra-passe para o ficheiro. Sugestão (anota-a, longe do ficheiro):");
    println!("    {}", *suggested);
    loop {
        let written = read_password("Palavra-passe (Enter para usar a sugerida): ")?;
        let chosen = if written.is_empty() {
            suggested.clone()
        } else if let Err(why) = root::acceptable(&written) {
            println!("Essa não serve: {why}.");
            continue;
        } else {
            written
        };
        if *read_password("Escreve-a outra vez: ")? == *chosen {
            return Ok(chosen);
        }
        println!("Não são iguais. De novo.");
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
    // Before showing the code: a root of a family that never comes to exist is
    // worse than none.
    if let Some(problem) = family.problem() {
        bail!("{problem}");
    }
    if family.list().is_some() {
        bail!("este aparelho já está numa família");
    }
    if let Some(f) = file
        && std::fs::symlink_metadata(f).is_ok()
    {
        bail!("{} já existe; escolhe outro nome", f.display());
    }
    let founding = Founding::new(&me.public())?;
    let groups = root::to_paper(founding.root());
    println!("A raiz da família. Quem a tiver manda na família: guarda-a longe dos aparelhos.");
    println!("Passa-a a papel, com os números dos grupos:");
    println!();
    show_code(&groups);
    println!();
    println!("Não fica gravada em lado nenhum: sem este papel (ou o ficheiro), não há");
    println!("forma de nomear administradores novos.");
    for index in root::groups_to_confirm() {
        loop {
            let Some(written) = read_line_from(&format!("Para confirmar, escreve o grupo {index} (vazio desiste): "))?
            else {
                bail!("desististe: não foi criada nenhuma família");
            };
            if written.trim().is_empty() {
                bail!("desististe: não foi criada nenhuma família");
            }
            if root::group_matches(&groups, index, &written) {
                break;
            }
            println!("Não confere com o grupo {index}. Confirma o que escreveste no papel.");
        }
    }
    // The password before creating (giving up here still leaves nothing); the
    // file only afterwards, so the root of a failed family is never left behind.
    let password = file.map(|_| choose_password()).transpose()?;
    let root = FamilyKey::from_bytes(founding.root().bytes());
    family.create(founding, &DataDir::new(data_dir).admin_key())?;
    println!("Família criada. Este aparelho é o primeiro membro e administrador.");
    if let (Some(f), Some(password)) = (file, password) {
        save_encrypted_root(f, &root, &password)
            .context("a família foi criada, mas o ficheiro não; o papel vale na mesma")?;
        println!("Raiz cifrada gravada em {}.", f.display());
    }
    Ok(())
}

/// The root of this device's family, from paper (through input) or from a
/// file.
fn read_root(family: &Family, file: Option<&Path>) -> Result<FamilyKey> {
    if family.list().is_none() {
        bail!("este aparelho não está em nenhuma família");
    }
    match file {
        Some(f) => {
            let bytes = read_root_file(f)?;
            // The family is visible without a password: none is asked for anything.
            family.verify_root_file(&bytes)?;
            let password = read_password("Palavra-passe do ficheiro: ")?;
            println!("A abrir (demora um pouco, de propósito)...");
            family.root_from_file(&bytes, &password)
        }
        None => {
            println!("Escreve o código da raiz, os 14 grupos (espaços e hífenes à vontade):");
            let code = read_line_from("> ")?.context("a entrada acabou")?;
            family.root_from_paper(&code)
        }
    }
}

fn use_root(family: &Family, file: Option<&Path>, export: Option<&Path>) -> Result<()> {
    if let Some(f) = export
        && std::fs::symlink_metadata(f).is_ok()
    {
        bail!("{} já existe; escolhe outro nome", f.display());
    }
    let key = read_root(family, file)?;
    println!("Confere: é a raiz da família deste aparelho.");
    if let Some(f) = export {
        let password = choose_password()?;
        save_encrypted_root(f, &key, &password)?;
        println!("Raiz cifrada gravada em {}.", f.display());
    }
    Ok(())
}

fn panel(me: &Identity, data_dir: &Path, family: &Family) -> Result<Panel> {
    family.panel(&DataDir::new(data_dir).admin_key(), &me.public()).context("este aparelho não está em nenhuma família")
}

/// [`pombo_correio_net::panel::choose`], with the hint of the command that
/// shows the keys.
fn choose<'a>(candidates: impl Iterator<Item = (&'a str, &'a str)>, name: &str, what: &str) -> Result<String> {
    pombo_correio_net::panel::choose(candidates, name, what).map_err(|e| anyhow::anyhow!("{e}; vê `pombo family status`"))
}

fn from_hex<const N: usize>(hex: &str) -> [u8; N] {
    hex::decode(hex).ok().and_then(|v| v.try_into().ok()).expect("the panel gives valid hexadecimal")
}

fn appoint(me: &Identity, data_dir: &Path, family: &Family, file: Option<&Path>) -> Result<()> {
    if panel(me, data_dir, family)?.i_administer {
        bail!("este aparelho já é administrador");
    }
    let root = read_root(family, file)?;
    family.appoint_this(&root, &me.public(), &DataDir::new(data_dir).admin_key())?;
    println!("Este aparelho é administrador. Os outros sabem-no quando receberem a lista.");
    Ok(())
}

/// `root`: `None` signs with this device's key; `Some(file)` with the root,
/// from paper (`None`) or from the file.
fn remove(me: &Identity, data_dir: &Path, family: &Family, name: &str, root: Option<Option<&Path>>) -> Result<()> {
    let p = panel(me, data_dir, family)?;
    // With the root, also whoever is on standby.
    let candidates: Vec<_> = p.admins.iter().chain(p.standby.iter().filter(|_| root.is_some())).collect();
    let key = choose(candidates.iter().map(|a| (a.key.as_str(), a.name.as_str())), name, "nenhum administrador")?;
    let name = &candidates.iter().find(|a| a.key == key).expect("picked from the list").name;
    let root = root.map(|f| read_root(family, f)).transpose()?;
    family.remove(&from_hex(&key), root.as_ref(), &DataDir::new(data_dir).admin_key())?;
    if root.is_some() {
        println!("«{name}» deixou de ser administrador.");
    } else {
        println!("Pedido para retirar «{name}».");
        println!("Vale em cada aparelho 48 h depois de o ver, se «{name}» não o cancelar (pode fazê-lo em qualquer altura).");
        println!("Contra a vontade dele, ou na hora (um aparelho roubado), só com a raiz: --root.");
    }
    Ok(())
}

fn cancel(me: &Identity, data_dir: &Path, family: &Family, name: Option<&str>, root: Option<Option<&Path>>) -> Result<()> {
    let p = panel(me, data_dir, family)?;
    let open_ones = || p.requests.iter().filter(|x| !x.cancelled);
    let (target_admin, root) = match root {
        Some(file) => {
            let name = name.context("com a raiz, diz contra quem: pombo family cancel NOME --root")?;
            let target_admin = choose(open_ones().map(|x| (x.target_admin.as_str(), x.name.as_str())), name, "nenhum pedido contra")?;
            (from_hex(&target_admin), Some(read_root(family, file)?))
        }
        None if name.is_some() => bail!("só se cancelam os pedidos contra este aparelho; para outro, usa --root"),
        None => ([0; 32], None),
    };
    match family.cancel_requests(&target_admin, root.as_ref(), &DataDir::new(data_dir).admin_key())? {
        0 => println!("Não há pedidos por cancelar."),
        n => println!("Cancelado{}: {n}.", if n == 1 { " o pedido" } else { "s os pedidos" }),
    }
    Ok(())
}

fn revoke(me: &Identity, data_dir: &Path, family: &Family, name: &str) -> Result<()> {
    panel(me, data_dir, family)?;
    family.revoke_by_name(name, &DataDir::new(data_dir).admin_key())?;
    println!("Revogado, para sempre. Os outros sabem-no quando receberem a lista.");
    Ok(())
}

fn validity(data_dir: &Path, family: &Family, days: &str) -> Result<()> {
    let days = match days {
        "never" => None,
        d => match d.parse::<u32>() {
            Ok(d) if VALIDITIES.contains(&d) => Some(d),
            _ => bail!("a validade é {} ou «never»", VALIDITIES.map(|d| d.to_string()).join(", ")),
        },
    };
    family.change_validity(days, &DataDir::new(data_dir).admin_key())?;
    println!("Validade mudada.");
    if days.is_none() {
        println!("Atenção: sem validade, um aparelho que nunca receba uma revogação continua a aceitar o revogado.");
        println!("  A revogação passa a depender de os aparelhos trocarem listas.");
    }
    Ok(())
}

/// The date (UTC) of an instant in seconds since 1970, without a dependency:
/// Howard Hinnant's civil-days algorithm.
pub(crate) fn data(seconds: u64) -> String {
    let days = (seconds / 86_400) as i64 + 719_468;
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

/// The sentence of a log line.
fn sentence(l: &LogLine) -> String {
    let who = l.author.as_deref().unwrap_or("a raiz");
    let target = &l.target;
    match l.action {
        LogAction::Appoint => format!("{who} nomeou {target} administrador"),
        LogAction::Enroll => format!("{who} inscreveu {target}"),
        LogAction::Revoke => format!("{who} revogou {target}"),
        LogAction::Validity if target == "never" => format!("{who} pôs a lista a não expirar"),
        LogAction::Validity => format!("{who} mudou a validade para {target} dias"),
        LogAction::Remove => format!("{who} retirou {target} de administrador"),
        LogAction::RequestRemoval => format!("{who} pediu para retirar {target}"),
        LogAction::CancelRemoval => format!("{who} cancelou o pedido contra {target}"),
        LogAction::Presence | LogAction::Unknown => format!("{who} assinou um ato que esta versão não conhece"),
    }
}

fn log(me: &Identity, data_dir: &Path, family: &Family) -> Result<()> {
    let p = panel(me, data_dir, family)?;
    for l in &p.log {
        println!("{}  {}", data(l.when), sentence(l));
    }
    if p.log_total > p.log.len() {
        println!("(as {} mais recentes de {})", p.log.len(), p.log_total);
    }
    Ok(())
}

fn state(me: &Identity, data_dir: &Path, family: &Family) -> Result<()> {
    let Some(p) = family.panel(&DataDir::new(data_dir).admin_key(), &me.public()) else {
        println!("Este aparelho não está em nenhuma família.");
        return Ok(());
    };
    println!("Família {}", p.family);
    match p.days_left {
        _ if p.expired => {
            println!("  A lista EXPIROU neste aparelho: os membros já não são aceites (as revogações continuam).");
            println!("  Volta a valer quando chegar um ato novo de um administrador (troca de listas).");
        }
        None => println!("  A lista não expira."),
        Some(1) => println!("  A lista vale mais 1 dia."),
        Some(d) => println!("  A lista vale mais {d} dias."),
    }
    println!("  Administradores:");
    for a in &p.admins {
        let this_one = if a.this_one { "  (este aparelho)" } else { "" };
        println!("    {}  {}{this_one}", a.name, &a.key[..8]);
    }
    if !p.standby.is_empty() {
        println!("  Na reserva (entra quando um dos três sair; a raiz pode retirá-lo):");
        for a in &p.standby {
            println!("    {}  {}", a.name, &a.key[..8]);
        }
    }
    for x in &p.requests {
        let status = match (x.cancelled, x.not_applicable, x.hours_left) {
            (true, _, _) => "cancelado".to_string(),
            (_, true, _) => "já não se aplica (quem pediu ou o visado saiu entretanto)".into(),
            (_, _, Some(h)) => format!("vale daqui a {h} h, se ninguém cancelar"),
            (_, _, None) => "já vale neste aparelho".into(),
        };
        println!("  Pedido de {} para retirar {}: {status}.", x.author, x.name);
        if x.against_me {
            println!("    É contra este aparelho. Para o cancelar: pombo family cancel");
        }
    }
    println!("  Membros:");
    for m in &p.members {
        let this_one = if m.this_one { "  (este aparelho)" } else { "" };
        let admin_of = m
            .admin_of
            .as_ref()
            .map(|a| format!("  (administra \"{a}\")"))
            .unwrap_or_default();
        println!("    {}{this_one}{admin_of}", m.name);
    }
    if p.members_total > p.members.len() {
        println!(
            "    ... mostram-se {} de {} membros.",
            p.members.len(),
            p.members_total
        );
    }
    if !p.revoked.is_empty() {
        println!("  Revogados: {}", p.revoked.iter().map(|r| r.name.as_str()).collect::<Vec<_>>().join(", "));
    }
    if p.revoked_total > p.revoked.len() {
        println!("    … e mais {} revogados.", p.revoked_total - p.revoked.len());
    }
    if p.unknown {
        println!("  Atenção: nenhum membro reconhece este aparelho. Pode ser um convite de uma cópia velha da lista.");
        println!("  Pede um convite novo a um administrador, ou sai com: pombo family leave");
    }
    for r in p.revoked.iter().filter(|r| r.admin_of.is_some()) {
        println!(
            "  Atenção: {} foi revogado mas guarda a chave de \"{}\": retira-a com pombo family remove.",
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
