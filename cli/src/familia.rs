//! `pombo familia …`: criar a família, usar a raiz e ver o estado.
//!
//! A raiz e as palavras-passe leem-se da entrada, nunca de argumentos (ficavam
//! no histórico da shell e na lista de processos).

use std::{
    io::{BufRead, IsTerminal, Write},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail};
use clap::Subcommand;
use pombo_correio_core::{
    familia::{ChaveDeFamilia, VALIDADES},
    identity::Identity,
    raiz,
};
use pombo_correio_rede::{
    algarismos,
    familia::{Familia, Fundacao, gravar_raiz_cifrada},
    mostravel,
    painel::{Linha, Painel, ler_ficheiro_da_raiz},
    troca::{self, Convidado},
};
use zeroize::Zeroizing;


#[derive(Subcommand)]
pub enum AcaoFamilia {
    /// Cria uma família com este aparelho como administrador. Mostra o código
    /// da raiz para passar a papel.
    Criar {
        /// Grava também a raiz num ficheiro cifrado com uma palavra-passe.
        #[arg(long)]
        ficheiro: Option<PathBuf>,
    },
    /// Confere a raiz, do papel (escrita na entrada) ou de um ficheiro, e pode
    /// gravá-la noutro ficheiro cifrado.
    Raiz {
        /// Lê a raiz deste ficheiro cifrado em vez do código em papel.
        #[arg(long)]
        ficheiro: Option<PathBuf>,
        /// Grava a raiz neste ficheiro novo, cifrado com uma palavra-passe.
        #[arg(long)]
        exportar: Option<PathBuf>,
    },
    /// Nomeia este aparelho administrador, com a raiz (do papel, escrita na
    /// entrada, ou de um ficheiro). Serve para substituir um aparelho de
    /// administração perdido.
    Nomear {
        /// Lê a raiz deste ficheiro cifrado em vez do código em papel.
        #[arg(long)]
        ficheiro: Option<PathBuf>,
    },
    /// Retira um administrador. Com a chave deste aparelho é um pedido, que
    /// vale 48 h depois de cada aparelho o ver se o visado não o cancelar; com
    /// a raiz vale na hora.
    Retirar {
        /// O nome do administrador, ou o início da chave que o `estado` mostra.
        nome: String,
        /// Assina com a raiz (do papel, escrita na entrada).
        #[arg(long)]
        raiz: bool,
        /// Assina com a raiz, lida deste ficheiro cifrado.
        #[arg(long)]
        ficheiro: Option<PathBuf>,
    },
    /// Cancela os pedidos para retirar este aparelho de administrador. Com a
    /// raiz, os pedidos contra NOME.
    Cancelar {
        nome: Option<String>,
        #[arg(long)]
        raiz: bool,
        #[arg(long)]
        ficheiro: Option<PathBuf>,
    },
    /// Revoga um membro, para sempre (um aparelho perdido ou de quem saiu).
    Revogar {
        /// O nome do membro, ou o início da impressão digital.
        nome: String,
    },
    /// Muda a validade da lista: 30, 90, 365 dias, ou «nunca».
    Validade { dias: String },
    /// Inscreve um aparelho na família e manda-lhe o convite. Do outro lado
    /// tem de estar `pombo receber --entrar "<número deste aparelho>"`.
    Inscrever {
        /// Nome do dispositivo na rede local, ou endereço (`192.168.1.50:53318`).
        destino: String,
        /// Número de segurança do aparelho, depois de o comparar com o que ele
        /// mostra.
        #[arg(long)]
        confirmar: Option<String>,
    },
    /// Mostra a família que este aparelho segue.
    Estado,
    /// Mostra o registo de ações da família, do mais recente.
    Registo,
    /// Repara um familia.json com atos que não valem: guarda-o ao lado, tal
    /// como está, e grava só o que vale.
    Reparar,
}

/// `resolver` encontra o endereço de um destino (só o `inscrever` o usa).
pub async fn correr(
    acao: AcaoFamilia,
    eu: &Identity,
    dados: &Path,
    familia: &Familia,
    resolver: impl Fn(&str) -> Result<(std::net::SocketAddr, Option<String>)>,
) -> Result<()> {
    match acao {
        AcaoFamilia::Inscrever { destino, confirmar } => {
            let (endereco, anunciada) = resolver(&destino)?;
            inscrever(
                eu,
                dados,
                familia,
                endereco,
                anunciada.as_deref(),
                confirmar.as_deref(),
            )
            .await
        }
        AcaoFamilia::Criar { ficheiro } => criar(eu, dados, familia, ficheiro.as_deref()),
        AcaoFamilia::Raiz { ficheiro, exportar } => usar_raiz(familia, ficheiro.as_deref(), exportar.as_deref()),
        AcaoFamilia::Nomear { ficheiro } => nomear(eu, dados, familia, ficheiro.as_deref()),
        AcaoFamilia::Retirar { nome, raiz, ficheiro } => {
            retirar(eu, dados, familia, &nome, (raiz || ficheiro.is_some()).then_some(ficheiro.as_deref()))
        }
        AcaoFamilia::Cancelar { nome, raiz, ficheiro } => {
            cancelar(eu, dados, familia, nome.as_deref(), (raiz || ficheiro.is_some()).then_some(ficheiro.as_deref()))
        }
        AcaoFamilia::Revogar { nome } => revogar(eu, dados, familia, &nome),
        AcaoFamilia::Validade { dias } => validade(dados, familia, &dias),
        AcaoFamilia::Estado => estado(eu, dados, familia),
        AcaoFamilia::Registo => registo(eu, dados, familia),
        AcaoFamilia::Reparar => {
            let copia = familia.reparar()?;
            println!("Reparado. O ficheiro como estava ficou em {}.", copia.display());
            println!("Os atos estragados não contavam; os outros aparelhos voltam a trazê-los na troca de listas.");
            Ok(())
        }
    }
}

/// Inscreve quem está em `endereco`, se o número confirmado for o dele, e
/// manda-lhe o convite.
async fn inscrever(
    eu: &Identity,
    dados: &Path,
    familia: &Familia,
    endereco: std::net::SocketAddr,
    anunciada: Option<&str>,
    confirmar: Option<&str>,
) -> Result<()> {
    let quem = troca::identidade_em(endereco).await?;
    // Quem responde tem de ser quem se anunciou: senão, o número mostrado
    // seria o de outro aparelho com o mesmo nome (como na app).
    if anunciada.is_some_and(|a| a != pombo_correio_rede::descoberta::impressao_curta(&quem)) {
        bail!(
            "quem respondeu nesse endereço não é o aparelho que se anunciou; tenta outra vez, ou escreve o endereço"
        );
    }
    let nome = mostravel(&quem.label);
    let numero = quem.safety_number();
    if !confirmar.is_some_and(|n| algarismos(n) == algarismos(&numero)) {
        if confirmar.is_some() {
            println!("O número indicado não é o deste aparelho.");
        } else {
            println!("\"{nome}\" ainda não foi inscrito. Nada mudou.");
        }
        println!("  Compara este número com o que esse aparelho mostra (pombo identidade):");
        println!("    {numero}");
        println!("  Se for igual, repete com: --confirmar \"{numero}\"");
        println!("  Do outro lado, para aceitar o convite: pombo receber --entrar \"{}\"", eu.public().safety_number());
        std::process::exit(3);
    }
    match troca::convidar(eu, familia, &dados.join("administracao"), endereco, &quem).await? {
        Convidado::Entregue => {
            println!("\"{nome}\" ficou inscrito e o convite foi entregue.");
            println!("  Entra na família se lá estiver `pombo receber --entrar` com o número deste aparelho.");
            Ok(())
        }
        Convidado::JaEmFamilia => {
            println!(
                "\"{nome}\" já está numa família (esta ou outra): não entrou, e nada mudou aqui."
            );
            std::process::exit(5);
        }
    }
}

/// Uma linha da entrada, sem o fim de linha. `None` no fim da entrada.
fn ler_linha(pergunta: &str) -> Result<Option<Zeroizing<String>>> {
    print!("{pergunta}");
    std::io::stdout().flush()?;
    let mut linha = Zeroizing::new(String::new());
    if std::io::stdin().lock().read_line(&mut linha)? == 0 {
        return Ok(None);
    }
    let fim = linha.trim_end_matches(['\n', '\r']).len();
    linha.truncate(fim);
    Ok(Some(linha))
}

/// Volta a ligar o eco do terminal ao sair, mesmo por erro.
struct Eco;

impl Drop for Eco {
    fn drop(&mut self) {
        let _ = std::process::Command::new("stty").arg("echo").status();
        println!();
    }
}

/// Uma palavra-passe, sem eco quando se consegue. Onde não se consegue
/// desligar o eco, diz-se antes de a pedir.
fn ler_palavra_passe(pergunta: &str) -> Result<Zeroizing<String>> {
    let terminal = std::io::stdin().is_terminal();
    // Com `if`, não `then_some(Eco)`: esse constrói o `Eco` sempre, e largá-lo
    // corria o `stty echo` mesmo sem terminal.
    let escondido = terminal
        && cfg!(unix)
        && std::process::Command::new("stty").arg("-echo").status().is_ok_and(|s| s.success());
    let eco = if escondido { Some(Eco) } else { None };
    if terminal && eco.is_none() {
        println!("(Atenção: este terminal mostra o que escreveres.)");
    }
    if eco.is_some() {
        // Um Ctrl+C a meio não pode deixar o terminal sem eco.
        tokio::spawn(async {
            if tokio::signal::ctrl_c().await.is_ok() {
                let _ = std::process::Command::new("stty").arg("echo").status();
                std::process::exit(130);
            }
        });
    }
    let linha = ler_linha(pergunta)?;
    drop(eco);
    linha.context("a entrada acabou")
}

/// A palavra-passe para um ficheiro novo: a sugerida (Enter) ou outra que
/// passe em [`raiz::aceitavel`]; em qualquer caso escrita duas vezes, o que
/// prova que ficou anotada.
fn escolher_palavra_passe() -> Result<Zeroizing<String>> {
    let sugerida = raiz::sugerir();
    println!("Palavra-passe para o ficheiro. Sugestão (anota-a, longe do ficheiro):");
    println!("    {}", *sugerida);
    loop {
        let escrita = ler_palavra_passe("Palavra-passe (Enter para usar a sugerida): ")?;
        let escolhida = if escrita.is_empty() {
            sugerida.clone()
        } else if let Err(porque) = raiz::aceitavel(&escrita) {
            println!("Essa não serve: {porque}.");
            continue;
        } else {
            escrita
        };
        if *ler_palavra_passe("Escreve-a outra vez: ")? == *escolhida {
            return Ok(escolhida);
        }
        println!("Não são iguais. De novo.");
    }
}

fn mostrar_codigo(grupos: &[String]) {
    for (linha, sete) in grupos.chunks(7).enumerate() {
        let partes: Vec<String> =
            sete.iter().enumerate().map(|(i, g)| format!("{:>2} {g}", linha * 7 + i + 1)).collect();
        println!("    {}", partes.join("   "));
    }
}

fn criar(eu: &Identity, dados: &Path, familia: &Familia, ficheiro: Option<&Path>) -> Result<()> {
    // Antes de mostrar o código: uma raiz de uma família que não chega a
    // existir é pior do que nenhuma.
    if let Some(problema) = familia.problema() {
        bail!("{problema}");
    }
    if familia.lista().is_some() {
        bail!("este aparelho já está numa família");
    }
    if let Some(f) = ficheiro
        && std::fs::symlink_metadata(f).is_ok()
    {
        bail!("{} já existe; escolhe outro nome", f.display());
    }
    let fundacao = Fundacao::nova(&eu.public())?;
    let grupos = raiz::para_papel(fundacao.raiz());
    println!("A raiz da família. Quem a tiver manda na família: guarda-a longe dos aparelhos.");
    println!("Passa-a a papel, com os números dos grupos:");
    println!();
    mostrar_codigo(&grupos);
    println!();
    println!("Não fica gravada em lado nenhum: sem este papel (ou o ficheiro), não há");
    println!("forma de nomear administradores novos.");
    for indice in raiz::grupos_para_confirmar() {
        loop {
            let Some(escrito) = ler_linha(&format!("Para confirmar, escreve o grupo {indice} (vazio desiste): "))?
            else {
                bail!("desististe: não foi criada nenhuma família");
            };
            if escrito.trim().is_empty() {
                bail!("desististe: não foi criada nenhuma família");
            }
            if raiz::grupo_confere(&grupos, indice, &escrito) {
                break;
            }
            println!("Não confere com o grupo {indice}. Confirma o que escreveste no papel.");
        }
    }
    // A palavra-passe antes de criar (desistir aqui ainda não deixa nada); o
    // ficheiro só depois, para nunca ficar a raiz de uma família que falhou.
    let palavra_passe = ficheiro.map(|_| escolher_palavra_passe()).transpose()?;
    let raiz = ChaveDeFamilia::de_bytes(fundacao.raiz().bytes());
    familia.criar(fundacao, &dados.join("administracao"))?;
    println!("Família criada. Este aparelho é o primeiro membro e administrador.");
    if let (Some(f), Some(palavra_passe)) = (ficheiro, palavra_passe) {
        gravar_raiz_cifrada(f, &raiz, &palavra_passe)
            .context("a família foi criada, mas o ficheiro não; o papel vale na mesma")?;
        println!("Raiz cifrada gravada em {}.", f.display());
    }
    Ok(())
}

/// A raiz da família deste aparelho, do papel (pela entrada) ou de um ficheiro.
fn ler_raiz(familia: &Familia, ficheiro: Option<&Path>) -> Result<ChaveDeFamilia> {
    if familia.lista().is_none() {
        bail!("este aparelho não está em nenhuma família");
    }
    match ficheiro {
        Some(f) => {
            let bytes = ler_ficheiro_da_raiz(f)?;
            // A família vê-se sem palavra-passe: não se pede uma para nada.
            familia.conferir_ficheiro_da_raiz(&bytes)?;
            let palavra_passe = ler_palavra_passe("Palavra-passe do ficheiro: ")?;
            println!("A abrir (demora um pouco, de propósito)...");
            familia.raiz_do_ficheiro(&bytes, &palavra_passe)
        }
        None => {
            println!("Escreve o código da raiz, os 14 grupos (espaços e hífenes à vontade):");
            let codigo = ler_linha("> ")?.context("a entrada acabou")?;
            familia.raiz_do_papel(&codigo)
        }
    }
}

fn usar_raiz(familia: &Familia, ficheiro: Option<&Path>, exportar: Option<&Path>) -> Result<()> {
    if let Some(f) = exportar
        && std::fs::symlink_metadata(f).is_ok()
    {
        bail!("{} já existe; escolhe outro nome", f.display());
    }
    let chave = ler_raiz(familia, ficheiro)?;
    println!("Confere: é a raiz da família deste aparelho.");
    if let Some(f) = exportar {
        let palavra_passe = escolher_palavra_passe()?;
        gravar_raiz_cifrada(f, &chave, &palavra_passe)?;
        println!("Raiz cifrada gravada em {}.", f.display());
    }
    Ok(())
}

fn painel(eu: &Identity, dados: &Path, familia: &Familia) -> Result<Painel> {
    familia.painel(&dados.join("administracao"), &eu.public()).context("este aparelho não está em nenhuma família")
}

/// O único com este nome, ou cuja chave começa por `nome`; devolve a chave.
fn escolher<'a>(candidatos: impl Iterator<Item = (&'a str, &'a str)>, nome: &str, o_que: &str) -> Result<String> {
    let nome_hex = nome.to_ascii_lowercase();
    // Por chave, não por vizinhos: o mesmo visado pode ter vários pedidos.
    let achados: Vec<&str> = candidatos
        .filter(|(chave, n)| *n == nome || (nome.len() >= 4 && chave.starts_with(&nome_hex)))
        .map(|(chave, _)| chave)
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
    match achados.as_slice() {
        [um] => Ok((*um).to_string()),
        [] => bail!("não há {o_que} «{}»; vê `pombo familia estado`", mostravel(nome)),
        _ => bail!("há mais de um «{}»: usa o início da chave, que o `estado` mostra", mostravel(nome)),
    }
}

fn de_hex<const N: usize>(hex: &str) -> [u8; N] {
    hex::decode(hex).ok().and_then(|v| v.try_into().ok()).expect("o painel dá hexadecimal válido")
}

fn nomear(eu: &Identity, dados: &Path, familia: &Familia, ficheiro: Option<&Path>) -> Result<()> {
    if painel(eu, dados, familia)?.administro {
        bail!("este aparelho já é administrador");
    }
    let raiz = ler_raiz(familia, ficheiro)?;
    familia.nomear_este(&raiz, &eu.public(), &dados.join("administracao"))?;
    println!("Este aparelho é administrador. Os outros sabem-no quando receberem a lista.");
    Ok(())
}

/// `raiz`: `None` assina com a chave deste aparelho; `Some(ficheiro)` com a
/// raiz, do papel (`None`) ou do ficheiro.
fn retirar(eu: &Identity, dados: &Path, familia: &Familia, nome: &str, raiz: Option<Option<&Path>>) -> Result<()> {
    let p = painel(eu, dados, familia)?;
    // Com a raiz, também quem está na reserva.
    let candidatos: Vec<_> = p.administradores.iter().chain(p.reserva.iter().filter(|_| raiz.is_some())).collect();
    let chave = escolher(candidatos.iter().map(|a| (a.chave.as_str(), a.nome.as_str())), nome, "nenhum administrador")?;
    let nome = &candidatos.iter().find(|a| a.chave == chave).expect("escolhido da lista").nome;
    let raiz = raiz.map(|f| ler_raiz(familia, f)).transpose()?;
    familia.retirar(&de_hex(&chave), raiz.as_ref(), &dados.join("administracao"))?;
    if raiz.is_some() {
        println!("«{nome}» deixou de ser administrador.");
    } else {
        println!("Pedido para retirar «{nome}».");
        println!("Vale em cada aparelho 48 h depois de o ver, se «{nome}» não o cancelar (pode fazê-lo em qualquer altura).");
        println!("Contra a vontade dele, ou na hora (um aparelho roubado), só com a raiz: --raiz.");
    }
    Ok(())
}

fn cancelar(eu: &Identity, dados: &Path, familia: &Familia, nome: Option<&str>, raiz: Option<Option<&Path>>) -> Result<()> {
    let p = painel(eu, dados, familia)?;
    let abertos = || p.pedidos.iter().filter(|x| !x.cancelado);
    let (visado, raiz) = match raiz {
        Some(ficheiro) => {
            let nome = nome.context("com a raiz, diz contra quem: pombo familia cancelar NOME --raiz")?;
            let visado = escolher(abertos().map(|x| (x.visado.as_str(), x.nome.as_str())), nome, "nenhum pedido contra")?;
            (de_hex(&visado), Some(ler_raiz(familia, ficheiro)?))
        }
        None if nome.is_some() => bail!("só se cancelam os pedidos contra este aparelho; para outro, usa --raiz"),
        None => ([0; 32], None),
    };
    match familia.cancelar_pedidos(&visado, raiz.as_ref(), &dados.join("administracao"))? {
        0 => println!("Não há pedidos por cancelar."),
        n => println!("Cancelado{}: {n}.", if n == 1 { " o pedido" } else { "s os pedidos" }),
    }
    Ok(())
}

fn revogar(eu: &Identity, dados: &Path, familia: &Familia, nome: &str) -> Result<()> {
    painel(eu, dados, familia)?;
    // A lista inteira, não o painel (que mostra só os primeiros 500).
    let lista = familia
        .lista()
        .context("este aparelho não está em nenhuma família")?;
    let membros: Vec<(String, String)> = lista
        .membros(&familia.cumpridos())
        .into_iter()
        .map(|(i, n)| (hex::encode(i), mostravel(&n)))
        .collect();
    let impressao = escolher(
        membros.iter().map(|(i, n)| (i.as_str(), n.as_str())),
        nome,
        "nenhum membro",
    )?;
    familia.revogar(&de_hex(&impressao), &dados.join("administracao"))?;
    println!("Revogado, para sempre. Os outros sabem-no quando receberem a lista.");
    Ok(())
}

fn validade(dados: &Path, familia: &Familia, dias: &str) -> Result<()> {
    let dias = match dias {
        "nunca" => None,
        d => match d.parse::<u32>() {
            Ok(d) if VALIDADES.contains(&d) => Some(d),
            _ => bail!("a validade é {} ou «nunca»", VALIDADES.map(|d| d.to_string()).join(", ")),
        },
    };
    familia.mudar_validade(dias, &dados.join("administracao"))?;
    println!("Validade mudada.");
    if dias.is_none() {
        println!("Atenção: sem validade, um aparelho que nunca receba uma revogação continua a aceitar o revogado.");
        println!("  A revogação passa a depender de os aparelhos trocarem listas.");
    }
    Ok(())
}

/// A data (UTC) de um instante em segundos desde 1970, sem dependência:
/// o algoritmo dos dias civis de Howard Hinnant.
fn data(segundos: u64) -> String {
    let dias = (segundos / 86_400) as i64 + 719_468;
    let era = dias.div_euclid(146_097);
    let doe = dias - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let dia = doy - (153 * mp + 2) / 5 + 1;
    let mes = if mp < 10 { mp + 3 } else { mp - 9 };
    let ano = yoe + era * 400 + i64::from(mes <= 2);
    format!("{ano:04}-{mes:02}-{dia:02}")
}

/// A frase de uma linha do registo.
fn frase(l: &Linha) -> String {
    let quem = l.autor.as_deref().unwrap_or("a raiz");
    let alvo = &l.alvo;
    match l.acao {
        "nomear" => format!("{quem} nomeou {alvo} administrador"),
        "inscrever" => format!("{quem} inscreveu {alvo}"),
        "revogar" => format!("{quem} revogou {alvo}"),
        "validade" if alvo == "nunca" => format!("{quem} pôs a lista a não expirar"),
        "validade" => format!("{quem} mudou a validade para {alvo} dias"),
        "retirar" => format!("{quem} retirou {alvo} de administrador"),
        "pedir_retirada" => format!("{quem} pediu para retirar {alvo}"),
        "cancelar_retirada" => format!("{quem} cancelou o pedido contra {alvo}"),
        _ => format!("{quem} assinou um ato que esta versão não conhece"),
    }
}

fn registo(eu: &Identity, dados: &Path, familia: &Familia) -> Result<()> {
    let p = painel(eu, dados, familia)?;
    for l in &p.registo {
        println!("{}  {}", data(l.quando), frase(l));
    }
    if p.registo_total > p.registo.len() {
        println!("(as {} mais recentes de {})", p.registo.len(), p.registo_total);
    }
    Ok(())
}

fn estado(eu: &Identity, dados: &Path, familia: &Familia) -> Result<()> {
    let Some(p) = familia.painel(&dados.join("administracao"), &eu.public()) else {
        println!("Este aparelho não está em nenhuma família.");
        return Ok(());
    };
    println!("Família {}", p.familia);
    match p.resta_dias {
        _ if p.expirada => {
            println!("  A lista EXPIROU neste aparelho: os membros já não são aceites (as revogações continuam).");
            println!("  Volta a valer quando chegar um ato novo de um administrador (troca de listas).");
        }
        None => println!("  A lista não expira."),
        Some(1) => println!("  A lista vale mais 1 dia."),
        Some(d) => println!("  A lista vale mais {d} dias."),
    }
    println!("  Administradores:");
    for a in &p.administradores {
        let este = if a.este { "  (este aparelho)" } else { "" };
        println!("    {}  {}{este}", a.nome, &a.chave[..8]);
    }
    if !p.reserva.is_empty() {
        println!("  Na reserva (entra quando um dos três sair; a raiz pode retirá-lo):");
        for a in &p.reserva {
            println!("    {}  {}", a.nome, &a.chave[..8]);
        }
    }
    for x in &p.pedidos {
        let situacao = match (x.cancelado, x.nao_se_aplica, x.falta_horas) {
            (true, _, _) => "cancelado".to_string(),
            (_, true, _) => "já não se aplica (quem pediu ou o visado saiu entretanto)".into(),
            (_, _, Some(h)) => format!("vale daqui a {h} h, se ninguém cancelar"),
            (_, _, None) => "já vale neste aparelho".into(),
        };
        println!("  Pedido de {} para retirar {}: {situacao}.", x.autor, x.nome);
        if x.contra_mim {
            println!("    É contra este aparelho. Para o cancelar: pombo familia cancelar");
        }
    }
    println!("  Membros:");
    for m in &p.membros {
        let este = if m.este { "  (este aparelho)" } else { "" };
        let administra = m
            .administra
            .as_ref()
            .map(|a| format!("  (administra \"{a}\")"))
            .unwrap_or_default();
        println!("    {}{este}{administra}", m.nome);
    }
    if p.membros_total > p.membros.len() {
        println!(
            "    ... mostram-se {} de {} membros.",
            p.membros.len(),
            p.membros_total
        );
    }
    if !p.revogados.is_empty() {
        println!("  Revogados: {}", p.revogados.iter().map(|r| r.nome.as_str()).collect::<Vec<_>>().join(", "));
    }
    for r in p.revogados.iter().filter(|r| r.administra.is_some()) {
        println!(
            "  Atenção: {} foi revogado mas guarda a chave de \"{}\": retira-a com pombo familia retirar.",
            r.nome,
            r.administra.as_deref().unwrap_or_default()
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn o_mesmo_visado_em_pedidos_afastados_e_um_so() {
        let candidatos = [("aaaa1111", "Tablet"), ("bbbb2222", "Telefone"), ("aaaa1111", "Tablet")];
        assert_eq!(super::escolher(candidatos.into_iter(), "Tablet", "nada").unwrap(), "aaaa1111");
    }

    #[test]
    fn datas() {
        assert_eq!(super::data(0), "1970-01-01");
        assert_eq!(super::data(951_782_400), "2000-02-29");
        assert_eq!(super::data(1_798_761_599), "2026-12-31");
    }
}
