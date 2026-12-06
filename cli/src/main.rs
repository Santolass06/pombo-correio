#![cfg_attr(test, allow(clippy::disallowed_methods, reason = "os testes releem os ficheiros que eles próprios escreveram"))]
mod family;
mod progress;

use std::sync::Arc;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use pombo_correio_core::identity::PublicIdentity;
use pombo_correio_net::{
    Event, Metrics, Listener, digits, discovery, send, readable, displayable, device_name, exchange,
    trusted::Trusted,
    data_dir::DataDir,
    family::Family,
    destinations::{Destinations, ToConfirm},
    send::{Outcome, NotYetAccepted},
    receive, no_cancellation,
};

use progress::Bars;

use pombo_correio_net::DEFAULT_PORT as PORT;

#[derive(Parser)]
#[command(name = "pombo", bin_name = "pombo", about = "Envia ficheiros entre os dispositivos de casa")]
struct Cli {
    #[arg(long = "data", value_name = "DATA", global = true, help = "Pasta com a identidade e os ficheiros recebidos")]
    data_dir: Option<std::path::PathBuf>,

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    #[command(name = "receive", about = "Fica à espera de ficheiros")]
    Receive {
        #[arg(long = "port", value_name = "PORT", default_value_t = PORT)]
        port: u16,
        #[arg(long = "accept", value_name = "NUMBER", help = "Aceita o aparelho com este número de segurança, depois de o comparar com o que ele mostra. Pode repetir-se")]
        accept: Vec<String>,
        #[arg(long = "join", value_name = "NUMBER", help = "Aceita o convite para a família do administrador com este número de segurança, depois de o comparar com o que ele mostra")]
        join: Option<String>,
    },
    #[command(name = "send", about = "Envia um ficheiro para outro dispositivo")]
    Send {
        #[arg(value_name = "FILE")]
        file: std::path::PathBuf,
        #[arg(value_name = "DESTINATION", help = "Nome do dispositivo na rede local, ou endereço como `192.168.1.50:53318` para fora dela")]
        destination: String,
        #[arg(long = "confirm", value_name = "NUMBER", help = "Número de segurança do destino, depois de o comparar com o que o outro aparelho mostra. Só é preciso da primeira vez")]
        confirm: Option<String>,
    },
    #[command(name = "devices", about = "Lista os dispositivos à espera na rede local")]
    Devices,
    #[command(name = "identity", about = "Mostra a identidade deste dispositivo")]
    Identity,
    #[command(name = "family", about = "A família: criar, usar a raiz, ver o estado")]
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
            println!("  Se for igual, arranca de novo com: --accept \"{number}\"");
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
            println!("  Se for igual, arranca de novo com --join \"{number}\" e pede-lhe que reenvie o convite.");
        }
    })
}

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
    println!("  Compara este número com o que o destino mostra (pombo identity, ou Definições na app):");
    println!("    {number}");
    println!("  Se for igual, repete com: --confirm \"{number}\"");
}

fn resolve_reporting(destination: &str, me: &str) -> Result<(std::net::SocketAddr, Option<String>)> {
    if let Some(a) = discovery::literal(destination, PORT) {
        return Ok((a, None));
    }
    println!("À procura de \"{}\" na rede local...", displayable(destination));
    let (address, fingerprint) = discovery::find(destination, PORT, Some(me))?;
    println!("Encontrado: {} em {address}", displayable(destination));
    Ok((address, fingerprint))
}

fn load_family(data_dir: &std::path::Path) -> Family {
    let family = Family::load(DataDir::new(data_dir).family());
    if let Some(problem) = family.problem() {
        eprintln!("Atenção: {problem}.");
    }
    family
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    let data_dir = data_folder(cli.data_dir)?;
    let dirs = DataDir::new(&data_dir);
    let mut notices = dirs.migrate();
    let (me, more) = dirs.open_identity(device_name::from_system())?;
    notices.extend(more);
    for notice in notices {
        eprintln!("Atenção: {notice}.");
    }
    let listener = terminal_listener();

    match cli.command {
        Command::Receive { port, accept, join } => {
            println!("Pombo-Correio — à espera");
            println!("  Este dispositivo: {}", me.label);
            println!("  Número de segurança: {}", me.public().safety_number());
            println!("  A guardar em {}", dirs.received().display());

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
            receive::serve_in_family(
                me,
                dirs.received(),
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
            let family = Arc::new(load_family(&data_dir));
            let destinations = Destinations::load(dirs.destinations()).with_family(family.clone());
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
            match outcome {
                Outcome::Sent => {
                    let who = seen.lock().unwrap().clone();
                    if let Some(who) = who {
                        match exchange::exchange(&me, &family, &dirs.admin_key(), address, &who).await {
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
                     Do outro lado tem de estar `pombo receive` a correr, na mesma rede."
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
