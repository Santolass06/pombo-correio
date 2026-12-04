mod family;
mod progress;

use std::sync::Arc;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use pombo_correio_core::identity::{Identity, PublicIdentity};
use pombo_correio_net::{
    Event, Metrics, Listener, digits, discovery, send, readable, displayable, device_name, exchange,
    trusted::Trusted,
    family::Family,
    destinations::{Destinations, ToConfirm},
    send::{Outcome, NotYetAccepted},
    receive, no_cancellation,
};

use progress::Bars;

use pombo_correio_net::DEFAULT_PORT as PORT;

#[derive(Parser)]
#[command(name = "pombo", about = "Envia ficheiros entre os dispositivos de casa")]
struct Cli {
    /// Pasta com a identidade e os ficheiros recebidos.
    #[arg(long = "dados", value_name = "DADOS", global = true)]
    data_dir: Option<std::path::PathBuf>,

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Fica à espera de ficheiros.
    #[command(name = "receber")]
    Receive {
        #[arg(long = "porta", value_name = "PORTA", default_value_t = PORT)]
        port: u16,
        /// Aceita o aparelho com este número de segurança, depois de o comparar
        /// com o que ele mostra. Pode repetir-se.
        #[arg(long = "aceitar", value_name = "ACEITAR")]
        accept: Vec<String>,
        /// Aceita o convite para a família do administrador com este número de
        /// segurança, depois de o comparar com o que ele mostra.
        #[arg(long = "entrar", value_name = "ENTRAR")]
        join: Option<String>,
    },
    /// Envia um ficheiro para outro dispositivo.
    #[command(name = "enviar")]
    Send {
        #[arg(value_name = "FICHEIRO")]
        file: std::path::PathBuf,
        /// Nome do dispositivo na rede local, ou endereço como
        /// `192.168.1.50:53318` para fora dela.
        #[arg(value_name = "DESTINO")]
        destination: String,
        /// Número de segurança do destino, depois de o comparar com o que o
        /// outro aparelho mostra. Só é preciso da primeira vez.
        #[arg(long = "confirmar", value_name = "CONFIRMAR")]
        confirm: Option<String>,
    },
    /// Lista os dispositivos à espera na rede local.
    #[command(name = "dispositivos")]
    Devices,
    /// Mostra a identidade deste dispositivo.
    #[command(name = "identidade")]
    Identity,
    /// A família: criar, usar a raiz, ver o estado.
    #[command(name = "familia")]
    Family {
        #[command(subcommand)]
        action: family::FamilyAction,
    },
}

/// Onde ficam a identidade e os ficheiros recebidos.
///
/// Cada sistema tem a sua convenção e nenhuma delas é adivinhável a partir das
/// outras: o Windows não define `HOME`, e o Unix não tem `APPDATA`.
fn data_folder(chosen: Option<std::path::PathBuf>) -> Result<std::path::PathBuf> {
    if let Some(d) = chosen {
        return Ok(d);
    }

    #[cfg(windows)]
    let base = std::env::var_os("APPDATA")
        .map(std::path::PathBuf::from)
        .context("APPDATA não está definido")?;

    #[cfg(not(windows))]
    let base = std::env::var_os("XDG_DATA_HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".local/share"))
        })
        .context("nem XDG_DATA_HOME nem HOME estão definidos")?;

    Ok(base.join("pombo"))
}

/// Traduz os acontecimentos da rede em linhas de terminal.
///
/// É só isto que distingue o CLI da interface gráfica — a lógica de
/// transferência é a mesma nos dois.
fn terminal_listener() -> Listener {
    let bars = Arc::new(Bars::default());

    Arc::new(move |e| match e {
        Event::Listening { port, announced } => {
            println!("  A escutar na porta {port}");
            if !announced {
                println!("  Sem anúncio na rede local — usa o endereço directamente");
            }
        }

        Event::NotYetAccepted { from, file, size } => {
            let number = from.safety_number();
            println!(
                "\n  Recusado: \"{}\" quis enviar {} ({:.1} MB), mas ainda não foi aceite.",
                displayable(&from.label),
                displayable(&file),
                size as f64 / 1e6
            );
            println!("  Compara este número com o que esse aparelho mostra:");
            println!("    {number}");
            println!("  Se for igual, arranca de novo com: --aceitar \"{number}\"");
        }

        Event::Destination { who } => {
            println!("Destino: {} — {}", displayable(&who.label), who.safety_number());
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
                println!("  (este dispositivo chamava-se \"{}\")", displayable(&before));
            }
            if resume > 0 {
                println!("  A retomar: {resume} de {total} blocos já feitos");
            }
            bars.open(id, total);
        }

        Event::Progress {
            id,
            done,
            total,
            bytes,
            // O CLI corre síncrono, sem IPC pelo meio, por isso mede a sua
            // própria velocidade de forma fiável a partir dos bytes.
            bytes_per_sec: _,
        } => {
            bars.step(id, done, total, bytes);
        }

        Event::Received { id, path } => {
            bars.finish(&id);
            println!("  Recebido: {}", readable(&path.display().to_string()));
        }

        Event::Sent { id } => {
            bars.finish(&id);
            println!("Enviado.");
        }

        Event::Cancelled { id } => {
            bars.release(&id);
            println!("  Cancelado. O que já passou fica guardado — retomar continua a valer.");
        }

        Event::Failed { id, error } => {
            bars.release(&id);
            println!("  Falhou: {}", readable(&error));
        }

        Event::Invitation(c) => {
            let number = c.from.safety_number();
            println!(
                "\n  \"{}\" convidou este aparelho para a família {} (administrador \"{}\", lista de {}).",
                displayable(&c.from.label),
                c.family(),
                c.admin,
                family::data(c.updated())
            );
            println!("  Compara este número com o que esse aparelho mostra:");
            println!("    {number}");
            println!("  Se for igual, arranca de novo com --entrar \"{number}\" e pede-lhe que reenvie o convite.");
        }
    })
}

/// Com `--entrar`, aceita o convite de quem tem esse número; os outros eventos
/// seguem para `base`.
fn join_by_invitation(base: Listener, join: Option<String>, family: Arc<Family>) -> Listener {
    let Some(number) = join.map(|n| digits(&n)) else { return base };
    Arc::new(move |e| match &e {
        Event::Invitation(c) if digits(&c.from.safety_number()) == number => {
            match exchange::accept(&family, c.clone()) {
                Ok(()) => println!(
                    "\n  Entrou na família {} (convite de \"{}\", administrador \"{}\").",
                    c.family(),
                    displayable(&c.from.label),
                    c.admin
                ),
                Err(err) => println!(
                    "\n  Não entrou na família: {}",
                    readable(&format!("{err:#}"))
                ),
            }
        }
        _ => base(e),
    })
}

/// Nada saiu: diz que número comparar e como repetir.
fn explain_confirmation(p: &ToConfirm, tried: bool) {
    let name = displayable(&p.who.label);
    let number = p.who.safety_number();
    if p.changed {
        println!("ATENÇÃO: \"{name}\" já foi confirmado, mas com outra chave.");
        println!("  Ou a app foi reinstalada nesse aparelho, ou outro aparelho se faz passar por ele.");
    } else if tried {
        println!("O número indicado não é o deste destino.");
    } else {
        println!("Ainda não confirmaste \"{name}\". Nada foi enviado.");
    }
    println!("  Compara este número com o que o destino mostra (pombo identidade, ou Definições na app):");
    println!("    {number}");
    println!("  Se for igual, repete com: --confirmar \"{number}\"");
}

/// Resolve o destino e diz o que faz: a `rede` não escreve no terminal.
/// Devolve também a impressão curta anunciada (nenhuma num endereço literal).
fn resolve_reporting(destination: &str, me: &str) -> Result<(std::net::SocketAddr, Option<String>)> {
    if let Some(a) = discovery::literal(destination, PORT) {
        return Ok((a, None));
    }
    println!("À procura de \"{}\" na rede local...", displayable(destination));
    let (address, fingerprint) = discovery::find(destination, PORT, Some(me))?;
    println!("Encontrado: {} em {address}", displayable(destination));
    Ok((address, fingerprint))
}

/// Lê a lista da família; se o ficheiro existir e não se ler, diz-se, porque as
/// revogações que lá estão deixam de valer.
fn load_family(data_dir: &std::path::Path) -> Family {
    let family = Family::load(data_dir.join("familia.json"));
    if let Some(problem) = family.problem() {
        eprintln!("Atenção: {problem}.");
    }
    family
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    let data_dir = data_folder(cli.data_dir)?;
    let me = Identity::load_or_create(&data_dir.join("identidade"), device_name::from_system())?;
    let listener = terminal_listener();

    match cli.command {
        Command::Receive { port, accept, join } => {
            println!("Pombo-Correio — à espera");
            println!("  Este dispositivo: {}", me.label);
            println!("  Número de segurança: {}", me.public().safety_number());
            println!("  A guardar em {}", data_dir.join("recebidos").display());

            let family = Arc::new(load_family(&data_dir));
            // Um aparelho de administração diz que está cá ao arrancar.
            let _ = family.presence(&data_dir.join("administracao"));
            let trusted = Arc::new(Trusted::load(data_dir.join("aceites.json")).with_family(family.clone()));
            for number in &accept {
                trusted.accept_number(number);
            }
            let listener = join_by_invitation(listener, join, family.clone());
            // As revogações chegam a quem está ligado sem esperar por uma
            // transferência.
            tokio::spawn(exchange::exchange_periodically(
                me.clone(),
                family.clone(),
                data_dir.join("administracao"),
            ));
            receive::serve_in_family(
                me,
                data_dir.join("recebidos"),
                Arc::new(move |who| trusted.item(who)),
                port,
                listener,
                Default::default(),
                Metrics::in_dir(&data_dir),
                family,
            )
            .await
        }

        Command::Send { file, destination, confirm } => {
            let fp = discovery::short_fingerprint(&me.public());
            let (address, _) = resolve_reporting(&destination, &fp)?;
            println!("A preparar {}...", file.display());
            let metrics = Metrics::in_dir(&data_dir);
            // Porta 0: o CLI a enviar não corre servidor, por isso quem recebe
            // não o pode avisar de um cancelamento — mas o Ctrl+C basta.
            let family = Arc::new(load_family(&data_dir));
            let destinations = Destinations::load(data_dir.join("destinos.json")).with_family(family.clone());
            let seen: std::sync::Mutex<Option<PublicIdentity>> = Default::default();
            let gatekeeper = |who: &PublicIdentity| {
                *seen.lock().unwrap() = Some(who.clone());
                destinations.verify(who, confirm.as_deref())
            };
            let outgoing =
                send::send(&me, &file, address, listener, no_cancellation(), &metrics, 0, &gatekeeper)
                    .await;
            if let Err(e) = &outgoing
                && let Some(p) = e.downcast_ref::<ToConfirm>()
            {
                explain_confirmation(p, confirm.is_some());
                std::process::exit(3);
            }
            if let Err(e) = &outgoing
                && let Some(p) = e.downcast_ref::<NotYetAccepted>()
            {
                println!("{p}. Nada foi enviado.");
                println!("  Do outro lado aparece o pedido com o número deste aparelho:");
                println!("    {}", me.public().safety_number());
                println!("  Depois de o aceitarem, envia de novo.");
                std::process::exit(4);
            }
            let outcome = outgoing?;
            // A mensagem já saiu pelo evento; falta o código, para os scripts.
            match outcome {
                Outcome::Sent => {
                    // Depois de cada envio, troca-se a lista da família.
                    let who = seen.lock().unwrap().clone();
                    if let Some(who) = who {
                        match exchange::exchange(&me, &family, &data_dir.join("administracao"), address, &who).await {
                            Ok(0) => {}
                            Ok(n) => println!("Lista da família: {n} atos novos."),
                            Err(e) => eprintln!("A troca da lista da família falhou: {}", readable(&format!("{e:#}"))),
                        }
                    }
                    Ok(())
                }
                Outcome::Failed => std::process::exit(1),
                Outcome::Cancelled => std::process::exit(2),
            }
        }

        Command::Devices => {
            println!("À procura na rede local...");
            let fp = discovery::short_fingerprint(&me.public());
            let found = discovery::search(std::time::Duration::from_secs(3), Some(&fp))?;

            if found.is_empty() {
                println!(
                    "Nenhum dispositivo à espera.\n\
                     Do outro lado tem de estar `pombo receber` a correr, na mesma rede."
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
            let resolver = |destination: &str| resolve_reporting(destination, &fp);
            family::run(action, &me, &data_dir, &Arc::new(load_family(&data_dir)), resolver).await
        }

        Command::Identity => {
            println!("{}", me.label);
            println!("Número de segurança: {}", me.public().safety_number());
            Ok(())
        }
    }
}
