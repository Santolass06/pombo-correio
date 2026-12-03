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
    familia::{Acao, Chave, ChaveDeFamilia, Lista},
    identity::Identity,
    raiz,
};
use pombo_correio_rede::{
    familia::{Familia, Fundacao, carregar_administracao, gravar_administracao, gravar_raiz_cifrada},
    mostravel,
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
    /// Mostra a família que este aparelho segue.
    Estado,
}

pub fn correr(acao: AcaoFamilia, eu: &Identity, dados: &Path, familia: &Familia) -> Result<()> {
    match acao {
        AcaoFamilia::Criar { ficheiro } => criar(eu, dados, familia, ficheiro.as_deref()),
        AcaoFamilia::Raiz { ficheiro, exportar } => usar_raiz(familia, ficheiro.as_deref(), exportar.as_deref()),
        AcaoFamilia::Nomear { ficheiro } => nomear(eu, dados, familia, ficheiro.as_deref()),
        AcaoFamilia::Retirar { nome, raiz, ficheiro } => {
            retirar(dados, familia, &nome, (raiz || ficheiro.is_some()).then_some(ficheiro.as_deref()))
        }
        AcaoFamilia::Cancelar { nome, raiz, ficheiro } => {
            cancelar(dados, familia, nome.as_deref(), (raiz || ficheiro.is_some()).then_some(ficheiro.as_deref()))
        }
        AcaoFamilia::Estado => estado(dados, familia),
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

fn ler_raiz_do_ficheiro(familia: &Familia, ficheiro: &Path) -> Result<ChaveDeFamilia> {
    use std::io::Read;
    let nao_e = || anyhow::anyhow!("{} não é um ficheiro da raiz", ficheiro.display());
    // Só um ficheiro normal: abrir um FIFO prendia o programa antes de tudo.
    let tipo = std::fs::metadata(ficheiro).with_context(|| format!("não consegui abrir {}", ficheiro.display()))?;
    if !tipo.is_file() || tipo.len() > raiz::MAIOR_FICHEIRO as u64 {
        return Err(nao_e());
    }
    let mut bytes = Vec::new();
    std::fs::File::open(ficheiro)
        .and_then(|f| f.take(raiz::MAIOR_FICHEIRO as u64 + 1).read_to_end(&mut bytes))
        .with_context(|| format!("não consegui ler {}", ficheiro.display()))?;
    // A família vê-se sem palavra-passe: não se pede uma para nada.
    if !familia.e_a_raiz(&raiz::raiz_do_ficheiro(&bytes)?) {
        bail!("esse ficheiro é a raiz de outra família");
    }
    let palavra_passe = ler_palavra_passe("Palavra-passe do ficheiro: ")?;
    println!("A abrir (demora um pouco, de propósito)...");
    Ok(raiz::decifrar(&bytes, &palavra_passe)?)
}

/// A raiz da família deste aparelho, do papel (pela entrada) ou de um ficheiro.
fn ler_raiz(familia: &Familia, ficheiro: Option<&Path>) -> Result<ChaveDeFamilia> {
    if familia.lista().is_none() {
        bail!("este aparelho não está em nenhuma família");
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
    Ok(chave)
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

/// A lista, ou o erro de não haver família.
fn a_lista(familia: &Familia) -> Result<Lista> {
    familia.lista().context("este aparelho não está em nenhuma família")
}

/// A chave de administração deste aparelho, se for desta família.
fn minha_chave(dados: &Path, lista: &Lista) -> Option<ChaveDeFamilia> {
    carregar_administracao(&dados.join("administracao"), &lista.raiz())
}

fn curta(chave: &Chave) -> String {
    chave[..4].iter().map(|b| format!("{b:02x}")).collect()
}

/// O nome com que a raiz nomeou cada administrador, também os que já saíram.
fn nomes(lista: &Lista) -> std::collections::BTreeMap<Chave, String> {
    lista
        .registo()
        .into_iter()
        .filter_map(|e| match &e.acao {
            Acao::Nomear { admin, nome } if e.autor == lista.raiz() => Some((*admin, nome.clone())),
            _ => None,
        })
        .collect()
}

/// O único de `candidatos` com este nome, ou cuja chave começa por `nome`.
fn escolher(candidatos: &[(Chave, String)], nome: &str) -> Result<(Chave, String)> {
    let nome_hex = nome.to_ascii_lowercase();
    let achados: Vec<&(Chave, String)> = candidatos
        .iter()
        .filter(|(k, n)| mostravel(n) == nome || (nome.len() >= 4 && hex::encode(k).starts_with(&nome_hex)))
        .collect();
    match achados.as_slice() {
        [um] => Ok((*um).clone()),
        [] => bail!("não há nenhum administrador «{}»; vê `pombo familia estado`", mostravel(nome)),
        _ => bail!("há mais de um «{}»: usa o início da chave, que o `estado` mostra", mostravel(nome)),
    }
}

fn nomear(eu: &Identity, dados: &Path, familia: &Familia, ficheiro: Option<&Path>) -> Result<()> {
    let lista = a_lista(familia)?;
    let cumpridos = familia.cumpridos();
    if minha_chave(dados, &lista).is_some_and(|k| lista.administradores(&cumpridos).contains_key(&k.publica())) {
        bail!("este aparelho já é administrador");
    }
    let raiz = ler_raiz(familia, ficheiro)?;
    let nova = ChaveDeFamilia::gerar();
    let acao = Acao::Nomear { admin: nova.publica(), nome: mostravel(&eu.label) };
    // Antes de gravar a chave: se não fizer nada, não fica nada em disco.
    if let Some(porque) = lista.porque_nao(&raiz.publica(), &acao, &cumpridos) {
        bail!("{porque}");
    }
    gravar_administracao(&dados.join("administracao"), &lista.raiz(), &nova)?;
    familia.assinar(&raiz, acao)?;
    println!("Este aparelho é administrador. Os outros sabem-no quando receberem a lista.");
    Ok(())
}

/// `raiz`: `None` assina com a chave deste aparelho; `Some(ficheiro)` com a
/// raiz, do papel (`None`) ou do ficheiro.
fn retirar(dados: &Path, familia: &Familia, nome: &str, raiz: Option<Option<&Path>>) -> Result<()> {
    let lista = a_lista(familia)?;
    let admins: Vec<(Chave, String)> = lista.administradores(&familia.cumpridos()).into_iter().collect();
    let (admin, nome) = escolher(&admins, nome)?;
    let mantem = lista.atos_de(&admin);
    match raiz {
        Some(ficheiro) => {
            let raiz = ler_raiz(familia, ficheiro)?;
            familia.assinar(&raiz, Acao::Retirar { admin, nome: nome.clone(), mantem })?;
            println!("«{}» deixou de ser administrador.", mostravel(&nome));
        }
        None => {
            let eu = minha_chave(dados, &lista).context("este aparelho não tem chave de administração desta família")?;
            familia.assinar(&eu, Acao::PedirRetirada { admin, nome: nome.clone(), mantem })?;
            println!("Pedido para retirar «{}».", mostravel(&nome));
            println!("Vale em cada aparelho 48 h depois de o ver, se «{}» não o cancelar.", mostravel(&nome));
            println!("Para tirar alguém na hora (um aparelho roubado), usa a raiz: --raiz.");
        }
    }
    Ok(())
}

fn cancelar(dados: &Path, familia: &Familia, nome: Option<&str>, raiz: Option<Option<&Path>>) -> Result<()> {
    let lista = a_lista(familia)?;
    let abertos: Vec<_> = lista.pedidos().into_iter().filter(|p| !p.cancelado).collect();
    let (chave, visado) = match raiz {
        Some(ficheiro) => {
            let nome = nome.context("com a raiz, diz contra quem: pombo familia cancelar NOME --raiz")?;
            let visados: Vec<(Chave, String)> = abertos.iter().map(|p| (p.admin, p.nome.clone())).collect();
            let (visado, _) = escolher(&visados, nome)?;
            (ler_raiz(familia, ficheiro)?, visado)
        }
        None => {
            if nome.is_some() {
                bail!("só se cancelam os pedidos contra este aparelho; para outro, usa --raiz");
            }
            let eu = minha_chave(dados, &lista).context("este aparelho não tem chave de administração desta família")?;
            let visado = eu.publica();
            (eu, visado)
        }
    };
    let contra: Vec<_> = abertos.iter().filter(|p| p.admin == visado).collect();
    if contra.is_empty() {
        println!("Não há pedidos por cancelar.");
    }
    for p in contra {
        familia.assinar(&chave, Acao::CancelarRetirada { pedido: p.id })?;
        println!("Cancelado o pedido para retirar «{}».", mostravel(&p.nome));
    }
    Ok(())
}

fn estado(dados: &Path, familia: &Familia) -> Result<()> {
    let Some(lista) = familia.lista() else {
        println!("Este aparelho não está em nenhuma família.");
        return Ok(());
    };
    let familia_curta: String = lista.raiz()[..8].iter().map(|b| format!("{b:02x}")).collect();
    println!("Família {familia_curta}");
    match familia.resta() {
        None => println!("  A lista não expira."),
        Some(resta) => println!("  A lista vale mais {} dias.", resta.as_secs().div_ceil(24 * 60 * 60)),
    }
    let cumpridos = familia.cumpridos();
    let minha = minha_chave(dados, &lista).map(|k| k.publica());
    println!("  Administradores:");
    for (chave, nome) in lista.administradores(&cumpridos) {
        let este = if Some(chave) == minha { "  (este aparelho)" } else { "" };
        println!("    {}  {}{este}", mostravel(&nome), curta(&chave));
    }
    let nomes = nomes(&lista);
    for p in lista.pedidos() {
        let autor = nomes.get(&p.autor).map_or_else(|| curta(&p.autor), |n| mostravel(n));
        let situacao = if p.cancelado {
            "cancelado".to_string()
        } else {
            match familia.falta(&p.id) {
                Some(f) if !f.is_zero() => format!("vale daqui a {} h, se ninguém cancelar", f.as_secs().div_ceil(3600)),
                _ => "já vale neste aparelho".into(),
            }
        };
        println!("  Pedido de {autor} para retirar {}: {situacao}.", mostravel(&p.nome));
        if !p.cancelado && Some(p.admin) == minha {
            println!("    É contra este aparelho. Para o cancelar: pombo familia cancelar");
        }
    }
    println!("  Membros:");
    for nome in lista.membros(&cumpridos).values() {
        println!("    {}", mostravel(nome));
    }
    let revogados = lista.revogados(&cumpridos).len();
    if revogados > 0 {
        println!("  Revogados: {revogados}");
    }
    Ok(())
}
