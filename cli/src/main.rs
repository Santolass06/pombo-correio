mod familia;
mod progresso;

use std::sync::Arc;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use pombo_correio_core::identity::{Identity, PublicIdentity};
use pombo_correio_rede::{
    Evento, Metricas, Ouvinte, algarismos, descoberta, enviar, legivel, mostravel, nome, troca,
    aceites::Aceites,
    familia::Familia,
    destinos::{Destinos, PorConfirmar},
    enviar::{Desfecho, PorAceitar},
    receber, sem_cancelamento,
};

use progresso::Barras;

use pombo_correio_rede::PORTA_PADRAO as PORTA;

#[derive(Parser)]
#[command(name = "pombo", about = "Envia ficheiros entre os dispositivos de casa")]
struct Cli {
    /// Pasta com a identidade e os ficheiros recebidos.
    #[arg(long, global = true)]
    dados: Option<std::path::PathBuf>,

    #[command(subcommand)]
    comando: Comando,
}

#[derive(Subcommand)]
enum Comando {
    /// Fica à espera de ficheiros.
    Receber {
        #[arg(long, default_value_t = PORTA)]
        porta: u16,
        /// Aceita o aparelho com este número de segurança, depois de o comparar
        /// com o que ele mostra. Pode repetir-se.
        #[arg(long)]
        aceitar: Vec<String>,
        /// Aceita o convite para a família do administrador com este número de
        /// segurança, depois de o comparar com o que ele mostra.
        #[arg(long)]
        entrar: Option<String>,
    },
    /// Envia um ficheiro para outro dispositivo.
    Enviar {
        ficheiro: std::path::PathBuf,
        /// Nome do dispositivo na rede local, ou endereço como
        /// `192.168.1.50:53318` para fora dela.
        destino: String,
        /// Número de segurança do destino, depois de o comparar com o que o
        /// outro aparelho mostra. Só é preciso da primeira vez.
        #[arg(long)]
        confirmar: Option<String>,
    },
    /// Lista os dispositivos à espera na rede local.
    Dispositivos,
    /// Mostra a identidade deste dispositivo.
    Identidade,
    /// A família: criar, usar a raiz, ver o estado.
    Familia {
        #[command(subcommand)]
        acao: familia::AcaoFamilia,
    },
}

/// Onde ficam a identidade e os ficheiros recebidos.
///
/// Cada sistema tem a sua convenção e nenhuma delas é adivinhável a partir das
/// outras: o Windows não define `HOME`, e o Unix não tem `APPDATA`.
fn pasta_dados(escolhida: Option<std::path::PathBuf>) -> Result<std::path::PathBuf> {
    if let Some(d) = escolhida {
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
fn ouvinte_terminal() -> Ouvinte {
    let barras = Arc::new(Barras::default());

    Arc::new(move |e| match e {
        Evento::AEscutar { porta, anunciado } => {
            println!("  A escutar na porta {porta}");
            if !anunciado {
                println!("  Sem anúncio na rede local — usa o endereço directamente");
            }
        }

        Evento::PorAceitar { de, ficheiro, tamanho } => {
            let numero = de.safety_number();
            println!(
                "\n  Recusado: \"{}\" quis enviar {} ({:.1} MB), mas ainda não foi aceite.",
                mostravel(&de.label),
                mostravel(&ficheiro),
                tamanho as f64 / 1e6
            );
            println!("  Compara este número com o que esse aparelho mostra:");
            println!("    {numero}");
            println!("  Se for igual, arranca de novo com: --aceitar \"{numero}\"");
        }

        Evento::Destino { quem } => {
            println!("Destino: {} — {}", mostravel(&quem.label), quem.safety_number());
        }

        Evento::Oferta {
            id,
            sessao: _,
            de: _,
            ficheiro,
            tamanho,
            nome_anterior,
            retoma,
            total,
        } => {
            println!("\n  {} ({:.1} MB)", mostravel(&ficheiro), tamanho as f64 / 1e6);
            if let Some(antes) = nome_anterior {
                println!("  (este dispositivo chamava-se \"{}\")", mostravel(&antes));
            }
            if retoma > 0 {
                println!("  A retomar: {retoma} de {total} blocos já feitos");
            }
            barras.abrir(id, total);
        }

        Evento::Progresso {
            id,
            feitos,
            total,
            bytes,
            // O CLI corre síncrono, sem IPC pelo meio, por isso mede a sua
            // própria velocidade de forma fiável a partir dos bytes.
            bytes_por_seg: _,
        } => {
            barras.passo(id, feitos, total, bytes);
        }

        Evento::Recebido { id, caminho } => {
            barras.concluir(&id);
            println!("  Recebido: {}", legivel(&caminho.display().to_string()));
        }

        Evento::Enviado { id } => {
            barras.concluir(&id);
            println!("Enviado.");
        }

        Evento::Cancelado { id } => {
            barras.largar(&id);
            println!("  Cancelado. O que já passou fica guardado — retomar continua a valer.");
        }

        Evento::Falhou { id, erro } => {
            barras.largar(&id);
            println!("  Falhou: {}", legivel(&erro));
        }

        Evento::Convite(c) => {
            let numero = c.de.safety_number();
            println!(
                "\n  \"{}\" convidou este aparelho para a família {} (administrador \"{}\").",
                mostravel(&c.de.label),
                c.familia(),
                c.administrador
            );
            println!("  Compara este número com o que esse aparelho mostra:");
            println!("    {numero}");
            println!("  Se for igual, arranca de novo com --entrar \"{numero}\" e pede-lhe que reenvie o convite.");
        }
    })
}

/// Com `--entrar`, aceita o convite de quem tem esse número; os outros eventos
/// seguem para `base`.
fn entrar_por_convite(base: Ouvinte, entrar: Option<String>, familia: Arc<Familia>) -> Ouvinte {
    let Some(numero) = entrar.map(|n| algarismos(&n)) else { return base };
    Arc::new(move |e| match &e {
        Evento::Convite(c) if algarismos(&c.de.safety_number()) == numero => {
            match troca::aceitar(&familia, c.clone()) {
                Ok(()) => println!(
                    "\n  Entrou na família {} (convite de \"{}\", administrador \"{}\").",
                    c.familia(),
                    mostravel(&c.de.label),
                    c.administrador
                ),
                Err(err) => println!(
                    "\n  Não entrou na família: {}",
                    legivel(&format!("{err:#}"))
                ),
            }
        }
        _ => base(e),
    })
}

/// Nada saiu: diz que número comparar e como repetir.
fn explicar_confirmacao(p: &PorConfirmar, tentou: bool) {
    let nome = mostravel(&p.quem.label);
    let numero = p.quem.safety_number();
    if p.mudou {
        println!("ATENÇÃO: \"{nome}\" já foi confirmado, mas com outra chave.");
        println!("  Ou a app foi reinstalada nesse aparelho, ou outro aparelho se faz passar por ele.");
    } else if tentou {
        println!("O número indicado não é o deste destino.");
    } else {
        println!("Ainda não confirmaste \"{nome}\". Nada foi enviado.");
    }
    println!("  Compara este número com o que o destino mostra (pombo identidade, ou Definições na app):");
    println!("    {numero}");
    println!("  Se for igual, repete com: --confirmar \"{numero}\"");
}

/// Resolve o destino e diz o que faz: a `rede` não escreve no terminal.
/// Devolve também a impressão curta anunciada (nenhuma num endereço literal).
fn resolver_dizendo(destino: &str, eu: &str) -> Result<(std::net::SocketAddr, Option<String>)> {
    if let Some(a) = descoberta::literal(destino, PORTA) {
        return Ok((a, None));
    }
    println!("À procura de \"{}\" na rede local...", mostravel(destino));
    let (endereco, impressao) = descoberta::encontrar(destino, PORTA, Some(eu))?;
    println!("Encontrado: {} em {endereco}", mostravel(destino));
    Ok((endereco, impressao))
}

/// Lê a lista da família; se o ficheiro existir e não se ler, diz-se, porque as
/// revogações que lá estão deixam de valer.
fn carregar_familia(dados: &std::path::Path) -> Familia {
    let familia = Familia::carregar(dados.join("familia.json"));
    if let Some(problema) = familia.problema() {
        eprintln!("Atenção: {problema}.");
    }
    familia
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    let dados = pasta_dados(cli.dados)?;
    let eu = Identity::load_or_create(&dados.join("identidade"), nome::do_sistema())?;
    let ouvinte = ouvinte_terminal();

    match cli.comando {
        Comando::Receber { porta, aceitar, entrar } => {
            println!("Pombo-Correio — à espera");
            println!("  Este dispositivo: {}", eu.label);
            println!("  Número de segurança: {}", eu.public().safety_number());
            println!("  A guardar em {}", dados.join("recebidos").display());

            let familia = Arc::new(carregar_familia(&dados));
            // Um aparelho de administração diz que está cá ao arrancar.
            let _ = familia.presenca(&dados.join("administracao"));
            let aceites = Arc::new(Aceites::carregar(dados.join("aceites.json")).com_familia(familia.clone()));
            for numero in &aceitar {
                aceites.aceitar_numero(numero);
            }
            let ouvinte = entrar_por_convite(ouvinte, entrar, familia.clone());
            // As revogações chegam a quem está ligado sem esperar por uma
            // transferência.
            let (segredo, publica) = eu.secret_bytes();
            tokio::spawn(troca::trocar_periodicamente(
                Identity::from_secret_bytes(segredo, publica, eu.label.clone()),
                familia.clone(),
                dados.join("administracao"),
            ));
            receber::servir_em_familia(
                eu,
                dados.join("recebidos"),
                Arc::new(move |quem| aceites.entrada(quem)),
                porta,
                ouvinte,
                Default::default(),
                Metricas::no_diretorio(&dados),
                familia,
            )
            .await
        }

        Comando::Enviar { ficheiro, destino, confirmar } => {
            let fp = descoberta::impressao_curta(&eu.public());
            let (endereco, _) = resolver_dizendo(&destino, &fp)?;
            println!("A preparar {}...", ficheiro.display());
            let metricas = Metricas::no_diretorio(&dados);
            // Porta 0: o CLI a enviar não corre servidor, por isso quem recebe
            // não o pode avisar de um cancelamento — mas o Ctrl+C basta.
            let familia = Arc::new(carregar_familia(&dados));
            let destinos = Destinos::carregar(dados.join("destinos.json")).com_familia(familia.clone());
            let visto: std::sync::Mutex<Option<PublicIdentity>> = Default::default();
            let porteiro = |quem: &PublicIdentity| {
                *visto.lock().unwrap() = Some(quem.clone());
                destinos.conferir(quem, confirmar.as_deref())
            };
            let envio =
                enviar::enviar(&eu, &ficheiro, endereco, ouvinte, sem_cancelamento(), &metricas, 0, &porteiro)
                    .await;
            if let Err(e) = &envio
                && let Some(p) = e.downcast_ref::<PorConfirmar>()
            {
                explicar_confirmacao(p, confirmar.is_some());
                std::process::exit(3);
            }
            if let Err(e) = &envio
                && let Some(p) = e.downcast_ref::<PorAceitar>()
            {
                println!("{p}. Nada foi enviado.");
                println!("  Do outro lado aparece o pedido com o número deste aparelho:");
                println!("    {}", eu.public().safety_number());
                println!("  Depois de o aceitarem, envia de novo.");
                std::process::exit(4);
            }
            let desfecho = envio?;
            // A mensagem já saiu pelo evento; falta o código, para os scripts.
            match desfecho {
                Desfecho::Enviado => {
                    // Depois de cada envio, troca-se a lista da família.
                    let quem = visto.lock().unwrap().clone();
                    if let Some(quem) = quem {
                        match troca::trocar(&eu, &familia, &dados.join("administracao"), endereco, &quem).await {
                            Ok(0) => {}
                            Ok(n) => println!("Lista da família: {n} atos novos."),
                            Err(e) => eprintln!("A troca da lista da família falhou: {}", legivel(&format!("{e:#}"))),
                        }
                    }
                    Ok(())
                }
                Desfecho::Falhou => std::process::exit(1),
                Desfecho::Cancelado => std::process::exit(2),
            }
        }

        Comando::Dispositivos => {
            println!("À procura na rede local...");
            let fp = descoberta::impressao_curta(&eu.public());
            let achados = descoberta::procurar(std::time::Duration::from_secs(3), Some(&fp))?;

            if achados.is_empty() {
                println!(
                    "Nenhum dispositivo à espera.\n\
                     Do outro lado tem de estar `pombo receber` a correr, na mesma rede."
                );
                return Ok(());
            }

            for d in &achados {
                println!("  {}  —  {}", mostravel(&d.nome), d.endereco);
            }
            Ok(())
        }

        Comando::Familia { acao } => {
            let fp = descoberta::impressao_curta(&eu.public());
            let resolver = |destino: &str| resolver_dizendo(destino, &fp);
            familia::correr(acao, &eu, &dados, &carregar_familia(&dados), resolver).await
        }

        Comando::Identidade => {
            println!("{}", eu.label);
            println!("Número de segurança: {}", eu.public().safety_number());
            Ok(())
        }
    }
}
