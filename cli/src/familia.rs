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
use pombo_correio_core::{familia::ChaveDeFamilia, identity::Identity, raiz};
use pombo_correio_rede::{
    familia::{Familia, Fundacao, gravar_raiz_cifrada},
    mostravel,
};
use zeroize::Zeroizing;

/// Maior ficheiro da raiz que se lê: o verdadeiro tem umas centenas de bytes.
const MAIOR_FICHEIRO: u64 = 64 * 1024;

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
    /// Mostra a família que este aparelho segue.
    Estado,
}

pub fn correr(acao: AcaoFamilia, eu: &Identity, dados: &Path, familia: &Familia) -> Result<()> {
    match acao {
        AcaoFamilia::Criar { ficheiro } => criar(eu, dados, familia, ficheiro.as_deref()),
        AcaoFamilia::Raiz { ficheiro, exportar } => usar_raiz(familia, ficheiro.as_deref(), exportar.as_deref()),
        AcaoFamilia::Estado => estado(familia),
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
    if let Some(f) = ficheiro {
        let palavra_passe = escolher_palavra_passe()?;
        gravar_raiz_cifrada(f, fundacao.raiz(), &palavra_passe)?;
        println!("Raiz cifrada gravada em {}.", f.display());
    }
    familia.criar(fundacao, &dados.join("administracao"))?;
    println!("Família criada. Este aparelho é o primeiro membro e administrador.");
    Ok(())
}

fn ler_raiz_do_ficheiro(familia: &Familia, ficheiro: &Path) -> Result<ChaveDeFamilia> {
    let tamanho = std::fs::metadata(ficheiro).with_context(|| format!("não consegui abrir {}", ficheiro.display()))?;
    if tamanho.len() > MAIOR_FICHEIRO {
        bail!("{} não é um ficheiro da raiz (grande demais)", ficheiro.display());
    }
    let bytes = std::fs::read(ficheiro).with_context(|| format!("não consegui ler {}", ficheiro.display()))?;
    // A família vê-se sem palavra-passe: não se pede uma para nada.
    if !familia.e_a_raiz(&raiz::raiz_do_ficheiro(&bytes)?) {
        bail!("esse ficheiro é a raiz de outra família");
    }
    let palavra_passe = ler_palavra_passe("Palavra-passe do ficheiro: ")?;
    println!("A abrir (demora um pouco, de propósito)...");
    Ok(raiz::decifrar(&bytes, &palavra_passe)?)
}

fn usar_raiz(familia: &Familia, ficheiro: Option<&Path>, exportar: Option<&Path>) -> Result<()> {
    if familia.lista().is_none() {
        bail!("este aparelho não está em nenhuma família");
    }
    if let Some(f) = exportar
        && std::fs::symlink_metadata(f).is_ok()
    {
        bail!("{} já existe; escolhe outro nome", f.display());
    }
    let chave = match ficheiro {
        Some(f) => ler_raiz_do_ficheiro(familia, f)?,
        None => {
            println!("Escreve o código da raiz, os 14 grupos (espaços e hífenes à vontade):");
            let codigo = ler_linha("> ")?.context("a entrada acabou")?;
            raiz::de_papel(&codigo)?
        }
    };
    if !familia.e_a_raiz(&chave.publica()) {
        bail!("é uma raiz válida, mas de outra família");
    }
    println!("Confere: é a raiz da família deste aparelho.");
    if let Some(f) = exportar {
        let palavra_passe = escolher_palavra_passe()?;
        gravar_raiz_cifrada(f, &chave, &palavra_passe)?;
        println!("Raiz cifrada gravada em {}.", f.display());
    }
    Ok(())
}

fn estado(familia: &Familia) -> Result<()> {
    let Some(lista) = familia.lista() else {
        println!("Este aparelho não está em nenhuma família.");
        return Ok(());
    };
    let curta: String = lista.raiz()[..8].iter().map(|b| format!("{b:02x}")).collect();
    println!("Família {curta}");
    match familia.resta() {
        None => println!("  A lista não expira."),
        Some(resta) => println!("  A lista vale mais {} dias.", resta.as_secs() / (24 * 60 * 60)),
    }
    println!("  Administradores:");
    for nome in lista.administradores().values() {
        println!("    {}", mostravel(nome));
    }
    println!("  Membros:");
    for nome in lista.membros().values() {
        println!("    {}", mostravel(nome));
    }
    let revogados = lista.revogados().len();
    if revogados > 0 {
        println!("  Revogados: {revogados}");
    }
    Ok(())
}
