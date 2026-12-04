//! Lado de quem recebe: servidor HTTP.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail};
use axum::{
    Json, Router,
    body::Body,
    extract::{ConnectInfo, DefaultBodyLimit, Path, Query, State},
    http::StatusCode,
    routing::{get, post, put},
};
use futures_util::StreamExt;
use pombo_correio_core::{
    chunk::Manifest,
    crypto::{SEAL_OVERHEAD, TransferKey, open_chunk, open_manifest},
    identity::{Identity, PublicIdentity},
};
use tokio::io::{AsyncSeekExt, AsyncWriteExt};

use crate::{
    Cancelaveis, Evento, Metricas, Ouvinte, Prazos,
    aceites::Entrada,
    metricas::{Fases, cronometrar},
    protocolo::{Cancelamento, Lado, assinar_cancelamento},
    registo::Avisado,
    protocolo::{Aceite, LIMITE_DA_OFERTA, Oferta, Recusa, Recusado, VERSAO},
    textos,
};

/// Decide se uma oferta de um aparelho passa. Em produção é
/// [`crate::aceites::Aceites::entrada`].
pub type Porteiro = Arc<dyn Fn(&PublicIdentity) -> Result<Entrada> + Send + Sync>;

/// Uma recusa, pronta a responder: o código no corpo e o estado HTTP que lhe
/// corresponde. O estado serve só quem não lê o corpo (uma app antiga).
type Recusada = (StatusCode, Json<Recusado>);

/// Só o código viaja: o pormenor de uma falha pode ter caminhos e erros deste
/// aparelho, que não são da conta de quem envia.
fn recusa(codigo: Recusa) -> Recusada {
    let estado = match codigo {
        Recusa::VersaoDiferente => StatusCode::UPGRADE_REQUIRED,
        Recusa::AssinaturaInvalida | Recusa::NaoEParaMim | Recusa::Revogado => StatusCode::FORBIDDEN,
        Recusa::PorAceitar => StatusCode::UNAUTHORIZED,
        Recusa::Ocupado => StatusCode::LOCKED,
        Recusa::Cheio => StatusCode::SERVICE_UNAVAILABLE,
        Recusa::Cancelado | Recusa::JaEmFamilia => StatusCode::CONFLICT,
        Recusa::NaoGravou | Recusa::Interno => StatusCode::INTERNAL_SERVER_ERROR,
        Recusa::ManifestoInvalido
        | Recusa::Desconhecida
        | Recusa::Mudou
        | Recusa::NaoConfere
        | Recusa::ForaDeOrdem
        | Recusa::Caiu
        | Recusa::Calou
        | Recusa::Desconhecido => StatusCode::BAD_REQUEST,
    };
    (estado, Json(Recusado { codigo }))
}

/// O código de uma falha de receção, posto por `context` ou `bail!`; sem
/// nenhum, é interno. O `downcast_ref` do próprio erro é o que alcança um
/// contexto (a cadeia só mostra os erros, embrulhados).
fn codigo_de(e: &anyhow::Error) -> Recusa {
    e.downcast_ref::<Recusa>()
        .or_else(|| e.chain().find_map(|c| c.downcast_ref::<Recusa>()))
        .copied()
        .unwrap_or(Recusa::Interno)
}

/// Em que ponto está uma receção. Há no máximo uma por identificador.
enum Fase {
    /// A oferta chegou e está a ser preparada.
    AVerificar,
    /// Aceite, à espera dos blocos.
    Pendente(Box<Proposta>),
    /// Há um `PUT` a escrever no parcial.
    AReceber,
}

struct Proposta {
    /// Ver [`Aceite::sessao`].
    sessao: String,
    /// Blocos verificados em disco quando a oferta foi aceite.
    tenho: u32,
    /// Como o parcial ficou nesse momento; `None` se não havia.
    marca: Option<Marca>,
    manifesto: Manifest,
    chave: TransferKey,
    /// Porta do servidor de quem envia, anunciada na oferta. Zero = sem
    /// servidor, não avisar de cancelamentos.
    porta_resposta: u16,
    /// De onde veio a oferta: para onde vai o aviso de cancelamento.
    ip_emissor: std::net::IpAddr,
    /// O botão de cancelar já fechou o cartão e avisou quem envia; a oferta só
    /// fica para responder «cancelado» a um `PUT` que ainda chegue.
    anunciado: bool,
    /// Sinal de cancelamento desta transferência. Criado quando a oferta é
    /// aceite — não quando o PUT começa. Senão há uma janela entre os dois em
    /// que um aviso /cancelar chega e não encontra token, e o cancelamento
    /// perde-se (era o bug do emissor cancelar cedo).
    cancelar: crate::Cancelar,
}

struct Estado {
    eu: Identity,
    destino: std::path::PathBuf,
    /// Trinco síncrono, nunca detido através de um `await`.
    em_curso: Mutex<HashMap<String, Fase>>,
    publicacao: Arc<tokio::sync::Mutex<()>>,
    /// O que se concluiu da última leitura de cada parcial.
    verificados: Mutex<HashMap<String, Verificado>>,
    porteiro: Porteiro,
    cancelaveis: Cancelaveis,
    metricas: Metricas,
    ouvinte: Ouvinte,
    prazos: Prazos,
    familia: Arc<crate::familia::Familia>,
    /// Pedidos recusados por endereço (ver «Arrumações» no PLANO).
    limite: crate::limite::Limite,
}

/// A posse de um identificador. Só quem a tem mexe no parcial, e ao ser largada
/// — por que caminho for — o identificador fica livre.
///
/// Pertence à **tarefa** que faz o trabalho, não ao pedido HTTP: se o pedido for
/// largado a meio, ninguém começa um segundo trabalho sobre o mesmo parcial.
struct Reserva {
    estado: Arc<Estado>,
    id: String,
    /// O sinal inscrito para esta transferência, quando já o há.
    sinal: Option<crate::Cancelar>,
    entregue: bool,
}

impl Reserva {
    /// Recusa se alguém está a trabalhar neste identificador, ou se já há
    /// demasiados. Uma oferta ainda pendente é substituída: ganha a mais
    /// recente.
    fn para_oferta(estado: &Arc<Estado>, id: &str) -> Result<Self, Recusada> {
        let mut mapa = estado.em_curso.lock().unwrap();
        match mapa.get(id) {
            Some(Fase::AVerificar | Fase::AReceber) => {
                return Err(recusa(Recusa::Ocupado));
            }
            // Cada oferta guarda o manifesto em memória, e qualquer um na rede
            // pode fazê-las.
            None if mapa.len() >= MAXIMO_EM_CURSO => {
                return Err(recusa(Recusa::Cheio));
            }
            _ => {}
        }
        if let Some(Fase::Pendente(antiga)) = mapa.insert(id.to_string(), Fase::AVerificar) {
            estado.cancelaveis.retirar(&antiga.cancelar);
        }
        Ok(Self { estado: estado.clone(), id: id.to_string(), sinal: None, entregue: false })
    }

    /// Toma a oferta pendente desta sessão, para receber os blocos.
    fn para_blocos(
        estado: &Arc<Estado>,
        id: &str,
        sessao: &str,
    ) -> Result<(Self, Box<Proposta>), Recusada> {
        let ocupado = || recusa(Recusa::Ocupado);
        let mut mapa = estado.em_curso.lock().unwrap();
        match mapa.remove(id) {
            // Já cancelada pelo botão: quem envia reconhece o 409 como
            // cancelamento, mesmo que o aviso não lhe tenha chegado.
            Some(Fase::Pendente(p)) if p.sessao == sessao && p.anunciado => Err(recusa(Recusa::Cancelado)),
            Some(Fase::Pendente(p)) if p.sessao == sessao => {
                mapa.insert(id.to_string(), Fase::AReceber);
                let reserva = Self {
                    estado: estado.clone(),
                    id: id.to_string(),
                    sinal: Some(p.cancelar.clone()),
                    entregue: false,
                };
                Ok((reserva, p))
            }
            Some(outra) => {
                mapa.insert(id.to_string(), outra);
                Err(ocupado())
            }
            None => Err(recusa(Recusa::Desconhecida)),
        }
    }

    /// Deixa a oferta à espera dos blocos, e dá-lhe um prazo. O botão de
    /// cancelar fecha-a logo: o sinal vê-se em fatias de 100 ms, como no ciclo
    /// dos blocos, em vez de esperar pelo prazo inteiro.
    fn pendente(mut self, proposta: Proposta) {
        let (estado, id, sessao) = (self.estado.clone(), self.id.clone(), proposta.sessao.clone());
        let sinal = proposta.cancelar.clone();
        estado
            .em_curso
            .lock()
            .unwrap()
            .insert(id.clone(), Fase::Pendente(Box::new(proposta)));
        self.entregue = true;
        tokio::spawn(async move {
            let fim = tokio::time::Instant::now() + estado.prazos.oferta_pendente;
            while !sinal.load(std::sync::atomic::Ordering::Relaxed) {
                let falta = fim.saturating_duration_since(tokio::time::Instant::now());
                if falta.is_zero() {
                    break;
                }
                tokio::time::sleep(falta.min(std::time::Duration::from_millis(100))).await;
            }
            if sinal.load(std::sync::atomic::Ordering::Relaxed) {
                anunciar_cancelamento(&estado, &id, &sessao).await;
                tokio::time::sleep_until(fim).await;
            }
            // Se os blocos já começaram, já não está pendente e isto não faz nada.
            fechar_pendente(&estado, &id, Some(&sessao));
        });
    }
}

impl Drop for Reserva {
    fn drop(&mut self) {
        if !self.entregue {
            self.estado.em_curso.lock().unwrap().remove(&self.id);
            if let Some(sinal) = &self.sinal {
                self.estado.cancelaveis.retirar(sinal);
            }
        }
    }
}

/// Transferências abertas ao mesmo tempo, entre ofertas à espera e receções.
const MAXIMO_EM_CURSO: usize = 32;

/// O botão de cancelar numa oferta ainda sem blocos: o cartão fecha logo e
/// quem envia é avisado. A oferta fica, marcada, até ao prazo: se o aviso se
/// perder (quem envia ainda não tinha inscrito o envio), o `PUT` que vier leva
/// um 409, que também diz «cancelado». Sai do registo dos canceláveis, para um
/// aviso que chegue depois não dar um segundo «cancelado».
async fn anunciar_cancelamento(estado: &Estado, id: &str, sessao: &str) {
    let (sinal, destino) = {
        let mut mapa = estado.em_curso.lock().unwrap();
        // Se um aviso de quem envia já a fechou, já foi tudo dito.
        let Some(Fase::Pendente(p)) = mapa.get_mut(id) else { return };
        if p.sessao != sessao || p.anunciado {
            return;
        }
        p.anunciado = true;
        let destino = (p.porta_resposta != 0).then(|| std::net::SocketAddr::new(p.ip_emissor, p.porta_resposta));
        (p.cancelar.clone(), destino)
    };
    estado.cancelaveis.retirar(&sinal);
    (estado.ouvinte)(Evento::Cancelado { id: id.to_string() });
    if let Some(destino) = destino {
        let aviso = assinar_cancelamento(&estado.eu, Lado::Rececao, id, sessao);
        crate::avisar_cancelamento(&format!("http://{destino}"), id, sessao, &aviso).await;
    }
}

/// Fecha uma oferta que não vai ser seguida de blocos, para o cartão não ficar
/// à espera para sempre. Com `sessao`, só fecha essa. Uma oferta já anunciada
/// como cancelada sai sem mais nada.
fn fechar_pendente(estado: &Estado, id: &str, sessao: Option<&str>) {
    let sinal = {
        let mut mapa = estado.em_curso.lock().unwrap();
        let Some(Fase::Pendente(p)) = mapa.get(id) else { return };
        if sessao.is_some_and(|s| s != p.sessao) {
            return;
        }
        let (sinal, anunciado) = (p.cancelar.clone(), p.anunciado);
        mapa.remove(id);
        if anunciado {
            return;
        }
        sinal
    };
    estado.cancelaveis.retirar(&sinal);
    let cancelado = sinal.load(std::sync::atomic::Ordering::Relaxed);
    let id = id.to_string();
    (estado.ouvinte)(if cancelado {
        Evento::Cancelado { id }
    } else {
        Evento::Falhou { id, erro: "quem enviava não chegou a mandar o ficheiro".into() }
    });
}

/// Reduz o nome recebido ao seu último componente.
///
/// O nome vem de outra máquina e nunca pode ser usado como caminho: `..` ou uma
/// barra à frente escreveriam fora da pasta de destino. Ficar só com o nome do
/// ficheiro fecha isso, nos dois sistemas — o `Path` do Windows trata `/` e `\`
/// como separadores, o do Unix só `/`, e nenhum dos dois deixa passar um `..`
/// inteiro.
fn nome_seguro(bruto: &str) -> String {
    let base = std::path::Path::new(bruto)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .filter(|n| !n.is_empty() && n != "." && n != "..")
        .unwrap_or_else(|| "recebido".into())
        // Nenhum sistema aceita o byte nulo num nome: a receção falharia sempre.
        .replace('\0', "_");

    // Só no Windows. Em Unix estes caracteres são legítimos e trocá-los seria
    // estragar nomes perfeitamente válidos.
    #[cfg(windows)]
    let base = aceitavel_no_windows(&base);

    // `.parcial` é dos parciais, que vivem na mesma pasta: quem envia escolhe o
    // nome, e com este apagava o próprio ficheiro ou mexia no de outra
    // transferência.
    if base.to_ascii_lowercase().ends_with(SUFIXO_PARCIAL) {
        return format!("{base}_");
    }
    base
}

const SUFIXO_PARCIAL: &str = ".parcial";

/// Torna um nome aceitável para o sistema de ficheiros do Windows.
///
/// Um nome vindo de Linux ou Android traz com frequência `:` — carimbos
/// temporais como `2026-06-22 23:04:58.mkv` são o caso comum — e o Windows
/// recusa-o ao gravar. Sem isto, a transferência corria até ao fim, verificava
/// todos os blocos, e só falhava no `rename` final.
///
/// Compilado em todas as plataformas para poder ser testado em todas; só é
/// aplicado no Windows. Sem isto, esta lógica só teria cobertura de testes na
/// máquina onde é mais incómodo corrê-los.
#[cfg_attr(not(windows), allow(dead_code))]
fn aceitavel_no_windows(nome: &str) -> String {
    const PROIBIDOS: &[char] = &['<', '>', ':', '"', '/', '\\', '|', '?', '*'];

    let limpo: String = nome
        .chars()
        .map(|c| {
            // Os de controlo também são recusados, e passam despercebidos.
            if PROIBIDOS.contains(&c) || (c as u32) < 0x20 {
                '_'
            } else {
                c
            }
        })
        .collect();

    // Pontos e espaços no fim são silenciosamente removidos pelo Windows, o que
    // faria o ficheiro aparecer com outro nome do que aquele que se confirmou.
    let limpo = limpo.trim_end_matches(['.', ' ']);

    // Nomes de dispositivo herdados do MS-DOS. Continuam reservados, com ou sem
    // extensão: `CON.txt` é tão inutilizável como `CON`.
    const RESERVADOS: &[&str] = &[
        "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
        "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
    ];

    let raiz = limpo.split('.').next().unwrap_or("");
    if RESERVADOS.iter().any(|r| raiz.eq_ignore_ascii_case(r)) {
        return format!("_{limpo}");
    }

    if limpo.is_empty() {
        return "recebido".into();
    }
    limpo.to_string()
}

fn parcial(estado: &Estado, id: &str) -> std::path::PathBuf {
    estado.destino.join(format!("{id}{SUFIXO_PARCIAL}"))
}

/// O bastante para reconhecer um parcial que deixou de ser o que era.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Marca {
    tamanho: u64,
    alterado: Option<std::time::SystemTime>,
    /// Dispositivo e inode, que denunciam a troca por outro ficheiro. No Windows
    /// não há forma portável de os saber.
    ficheiro: (u64, u64),
    /// A hora de mudança de estado, que muda a cada escrita e não se repõe sem
    /// privilégios, ao contrário da de alteração. Só em Unix.
    estado: (i64, i64),
}

impl Marca {
    fn de(m: &std::fs::Metadata) -> Self {
        #[cfg(unix)]
        let (ficheiro, estado) = {
            use std::os::unix::fs::MetadataExt;
            ((m.dev(), m.ino()), (m.ctime(), m.ctime_nsec()))
        };
        #[cfg(not(unix))]
        let (ficheiro, estado) = ((0, 0), (0, 0));
        Self { tamanho: m.len(), alterado: m.modified().ok(), ficheiro, estado }
    }

    /// A do que está em `caminho`, sem seguir ligações; `None` se não há nada.
    fn ler(caminho: &std::path::Path) -> std::io::Result<Option<Self>> {
        match std::fs::symlink_metadata(caminho) {
            Ok(m) => Ok(Some(Self::de(&m))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }
}

/// Quantos blocos, a contar do início, conferem com o manifesto.
fn blocos_bons(mut leitor: impl std::io::Read, manifesto: &Manifest) -> std::io::Result<u32> {
    let mut buf = vec![0u8; manifesto.chunk_size as usize];
    let mut bons = 0;
    while let Some(tamanho) = manifesto.plain_len(bons) {
        match leitor.read_exact(&mut buf[..tamanho]) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(e) => return Err(e),
        }
        if manifesto.verify_chunk(bons, &buf[..tamanho]).is_err() {
            break;
        }
        bons += 1;
    }
    Ok(bons)
}

/// Deixa o parcial num estado de onde se pode continuar: só blocos que
/// conferem, e nada depois deles. Devolve quantos são.
///
/// Não se confia no que está em disco: uma queda de energia deixa meio bloco, e
/// o ficheiro pode ter sido alterado entretanto. Um ficheiro vazio não tem
/// blocos a receber, por isso o parcial é criado já aqui.
fn preparar_parcial(caminho: &std::path::Path, manifesto: &Manifest) -> std::io::Result<u32> {
    // Uma ligação simbólica no lugar do parcial faria cortar e escrever no alvo.
    if std::fs::symlink_metadata(caminho).is_ok_and(|m| !m.is_file()) {
        std::fs::remove_file(caminho)?;
    }
    let ficheiro = match std::fs::OpenOptions::new().read(true).write(true).open(caminho) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            if manifesto.size == 0 {
                std::fs::File::create(caminho)?;
            }
            return Ok(0);
        }
        Err(e) => return Err(e),
    };
    let bons = blocos_bons(&ficheiro, manifesto)?;
    let bytes = (bons as u64 * manifesto.chunk_size as u64).min(manifesto.size);
    if ficheiro.metadata()?.len() != bytes {
        ficheiro.set_len(bytes)?;
    }
    Ok(bons)
}

/// O resultado de uma leitura do parcial, válido enquanto ele não mudar.
#[derive(Debug, Clone, Copy)]
struct Verificado {
    marca: Marca,
    tamanho: u64,
    tamanho_do_bloco: u32,
    bons: u32,
}

/// O que há no parcial, pronto a continuar.
struct Parcial {
    bons: u32,
    marca: Option<Marca>,
    /// Foi preciso lê-lo.
    lido: bool,
    /// O que vale a pena lembrar para a próxima oferta.
    lembrar: Option<Verificado>,
}

/// Como [`preparar_parcial`], sem reler o que já foi lido e não mudou desde
/// então: cada oferta custa uns quilobytes a quem a faz, e a leitura pode custar
/// gigabytes.
///
/// No Windows lê sempre: sem a hora de mudança de estado, um programa que repusesse
/// a de alteração passaria despercebido, e a publicação não volta a conferir.
fn verificar_parcial(
    caminho: &std::path::Path,
    manifesto: &Manifest,
    anterior: Option<Verificado>,
) -> std::io::Result<Parcial> {
    let antes = Marca::ler(caminho)?;
    if let Some(v) = anterior
        && Some(v.marca) == antes
        && v.tamanho == manifesto.size
        && v.tamanho_do_bloco == manifesto.chunk_size
    {
        return Ok(Parcial { bons: v.bons, marca: antes, lido: false, lembrar: anterior });
    }
    let bons = preparar_parcial(caminho, manifesto)?;
    let marca = Marca::ler(caminho)?;
    // Só se lembra o que não mudou durante a própria leitura (nem por ela, que
    // corta o que não confere).
    let lembrar = marca
        .filter(|m| cfg!(unix) && bons > 0 && Some(*m) == antes)
        .map(|marca| Verificado {
            marca,
            tamanho: manifesto.size,
            tamanho_do_bloco: manifesto.chunk_size,
            bons,
        });
    Ok(Parcial { bons, marca, lido: true, lembrar })
}

/// O nome a tentar na `n`-ésima vez: `foto.jpg`, `foto (1).jpg`, … Encurta o
/// nome se for preciso para caber no limite dos sistemas de ficheiros.
fn nome_alternativo(nome: &str, n: u32) -> String {
    // 255 bytes é o limite comum.
    const LIMITE: usize = 255;
    let caminho = std::path::Path::new(nome);
    let (mut raiz, mut extensao) = match (caminho.file_stem(), caminho.extension()) {
        (Some(r), Some(e)) => (r.to_string_lossy().into_owned(), format!(".{}", e.to_string_lossy())),
        _ => (nome.to_string(), String::new()),
    };
    // Uma «extensão» desmesurada é parte do nome.
    if extensao.len() > 32 {
        raiz = nome.to_string();
        extensao.clear();
    }
    let sufixo = if n == 0 { String::new() } else { format!(" ({n})") };
    let sobra = LIMITE - sufixo.len() - extensao.len();
    if raiz.len() > sobra {
        let mut fim = sobra;
        while !raiz.is_char_boundary(fim) {
            fim -= 1;
        }
        raiz.truncate(fim);
    }
    format!("{raiz}{sufixo}{extensao}")
}

/// Só um ficheiro normal: uma ligação simbólica, mesmo para um ficheiro com o
/// mesmo conteúdo, não conta (o alvo pode mudar depois, fora da pasta).
fn mesmo_conteudo(caminho: &std::path::Path, manifesto: &Manifest) -> bool {
    std::fs::symlink_metadata(caminho).is_ok_and(|m| m.is_file() && m.len() == manifesto.size)
        && std::fs::File::open(caminho)
            .and_then(|f| blocos_bons(f, manifesto))
            .is_ok_and(|n| n == manifesto.expected_chunks())
}

/// Dá ao parcial completo um nome final **sem nunca substituir** um ficheiro.
///
/// Se o nome já existe com o mesmo conteúdo, fica esse e o parcial apaga-se; se
/// o conteúdo é outro, passa ao nome seguinte.
fn guardar_sem_substituir(
    origem: &std::path::Path,
    destino: &std::path::Path,
    manifesto: &Manifest,
) -> std::io::Result<std::path::PathBuf> {
    // Em disco antes de aparecer com o nome final: um corte de energia não pode
    // deixar um ficheiro com nome de completo e conteúdo a meio. E nunca se
    // publica um parcial que não tenha o tamanho declarado.
    let parcial = std::fs::OpenOptions::new().write(true).open(origem)?;
    if parcial.metadata()?.len() != manifesto.size {
        return Err(std::io::Error::other("o parcial não tem o tamanho do ficheiro"));
    }
    parcial.sync_all()?;
    drop(parcial);

    let nome = nome_seguro(&manifesto.name);
    for n in 0..10_000 {
        let alvo = destino.join(nome_alternativo(&nome, n));
        match publicar_em(origem, &alvo) {
            Ok(()) => {
                // A entrada nova em disco: sem isto, um corte de energia podia
                // desfazer a publicação depois de a anunciar.
                crate::disco::sincronizar_pasta(&alvo);
                return Ok(alvo);
            }
            // Qualquer coisa com esse nome, também uma ligação simbólica
            // quebrada (que `exists()` dava como livre e bloqueava o nome).
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                if mesmo_conteudo(&alvo, manifesto) {
                    std::fs::remove_file(origem)?;
                    crate::disco::sincronizar_pasta(&alvo);
                    return Ok(alvo);
                }
            }
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::other("há demasiados ficheiros com este nome"))
}

/// Dá a `origem` o nome `alvo` sem substituir nada; `AlreadyExists` se o nome
/// estiver tomado.
///
/// Uma ligação física é atómica e não deixa rasto se falhar. Onde não as há
/// (Android, FAT numa pen), reserva-se o nome em exclusivo e muda-se o nome
/// por cima do que é nosso: `rename` sozinho substituiria o que lá estivesse.
/// Só neste caminho, um processo morto entre os dois passos deixa um ficheiro
/// vazio com o nome final.
fn publicar_em(origem: &std::path::Path, alvo: &std::path::Path) -> std::io::Result<()> {
    match std::fs::hard_link(origem, alvo) {
        Ok(()) => return std::fs::remove_file(origem),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => return Err(e),
        Err(_) => {}
    }
    std::fs::OpenOptions::new().write(true).create_new(true).open(alvo)?;
    std::fs::rename(origem, alvo).inspect_err(|_| {
        let _ = std::fs::remove_file(alvo);
    })
}

/// Publica um de cada vez: dois ficheiros com o mesmo nome não podem disputar o
/// mesmo candidato (um marcador vazio pareceria um ficheiro vazio já recebido).
async fn publicar(estado: &Estado, id: &str, manifesto: &Manifest) -> Result<std::path::PathBuf> {
    let vez = estado.publicacao.clone().lock_owned().await;
    let (origem, destino, manifesto) = (parcial(estado, id), estado.destino.clone(), manifesto.clone());
    let caminho = tokio::task::spawn_blocking(move || {
        let _vez = vez;
        guardar_sem_substituir(&origem, &destino, &manifesto)
    })
    .await??;
    estado.verificados.lock().unwrap().remove(id);
    Ok(caminho)
}

async fn identidade(State(e): State<Arc<Estado>>) -> Json<pombo_correio_core::identity::PublicIdentity> {
    Json(e.eu.public())
}

/// Confere e abre uma oferta até à decisão de a aceitar: tudo o que se faz
/// antes de reservar. Um erro aqui gasta do limite do endereço.
fn abrir_oferta(estado: &Estado, oferta: &Oferta) -> Result<(Manifest, TransferKey, Option<String>), Recusada> {
    if oferta.versao != VERSAO {
        return Err(recusa(Recusa::VersaoDiferente));
    }

    // Autenticar antes de abrir seja o que for: a assinatura prova que o
    // manifesto vem mesmo de quem diz vir.
    oferta
        .de
        .verify(&oferta.manifesto_selado, &oferta.assinatura)
        .map_err(|_| recusa(Recusa::AssinaturaInvalida))?;

    let chave = oferta
        .envelope
        .open(&estado.eu)
        .map_err(|_| recusa(Recusa::NaoEParaMim))?;

    let bruto = open_manifest(&chave, &oferta.manifesto_selado)
        .map_err(|_| recusa(Recusa::ManifestoInvalido))?;
    let manifesto: Manifest = serde_json::from_slice(&bruto)
        .map_err(|_| recusa(Recusa::ManifestoInvalido))?;

    // Validar antes de alocar o que quer que seja com base nele.
    manifesto
        .validate()
        .map_err(|_| recusa(Recusa::ManifestoInvalido))?;

    // Antes de reservar ou ler o que quer que seja: de um aparelho por aceitar
    // não fica nada à espera, só o pedido na janela.
    let nome_anterior = match (estado.porteiro)(&oferta.de) {
        Ok(Entrada::Aceite { nome_anterior }) => nome_anterior,
        Ok(Entrada::PorAceitar) => {
            (estado.ouvinte)(Evento::PorAceitar {
                de: oferta.de.clone(),
                ficheiro: manifesto.name.clone(),
                tamanho: manifesto.size,
            });
            return Err(recusa(Recusa::PorAceitar));
        }
        // Sem pergunta nem cartão: a família já decidiu.
        Ok(Entrada::Revogado) => return Err(recusa(Recusa::Revogado)),
        Err(e) => {
            // Por exemplo, não conseguiu gravar a aceitação: quem envia só
            // sabe que falhou deste lado; o pormenor fica aqui.
            (estado.ouvinte)(Evento::Falhou { id: hex::encode(manifesto.root), erro: format!("{e:#}") });
            return Err(recusa(Recusa::Interno));
        }
    };
    Ok((manifesto, chave, nome_anterior))
}

/// Reserva uma ficha do limite por endereço antes de o pedido seguir (e antes
/// de se ler o corpo). Sem ficha: 503 `cheio`, com `Retry-After`.
async fn por_endereco(
    State(estado): State<Arc<Estado>>,
    ConnectInfo(quem): ConnectInfo<std::net::SocketAddr>,
    pedido: axum::extract::Request,
    seguinte: axum::middleware::Next,
) -> axum::response::Response {
    use axum::response::IntoResponse;
    if !estado.limite.reservar(quem.ip()) {
        let mut r = recusa(Recusa::Cheio).into_response();
        r.headers_mut().insert(axum::http::header::RETRY_AFTER, axum::http::HeaderValue::from_static("6"));
        return r;
    }
    seguinte.run(pedido).await
}

async fn propor(
    State(estado): State<Arc<Estado>>,
    ConnectInfo(quem_envia): ConnectInfo<std::net::SocketAddr>,
    Json(oferta): Json<Oferta>,
) -> Result<Json<Aceite>, Recusada> {
    // A ficha reservada à entrada (`por_endereco`) volta se quem envia foi
    // aceite: só as recusas esvaziam o balde.
    let (manifesto, chave, nome_anterior) = abrir_oferta(&estado, &oferta)?;
    estado.limite.devolver(quem_envia.ip());

    let id = hex::encode(manifesto.root);
    let reserva = Reserva::para_oferta(&estado, &id)?;

    // Numa tarefa própria: verificar um parcial grande demora, e se quem envia
    // desistir entretanto, a reserva só se larga quando o trabalho acabar.
    tokio::spawn(preparar(reserva, oferta, quem_envia.ip(), manifesto, chave, nome_anterior))
        .await
        .map_err(|_| recusa(Recusa::Interno))?
        .map(Json)
}

/// A segunda metade da oferta, já com o identificador reservado.
async fn preparar(
    mut reserva: Reserva,
    oferta: Oferta,
    ip_emissor: std::net::IpAddr,
    manifesto: Manifest,
    chave: TransferKey,
    nome_anterior: Option<String>,
) -> Result<Aceite, Recusada> {
    let estado = reserva.estado.clone();
    let id = reserva.id.clone();
    let total = manifesto.expected_chunks();

    let inicio = Instant::now();
    let caminho = parcial(&estado, &id);
    let anterior = estado.verificados.lock().unwrap().get(&id).copied();
    let (achado, manifesto) = tokio::task::spawn_blocking(move || {
        Ok((verificar_parcial(&caminho, &manifesto, anterior)?, manifesto))
    })
    .await
    .map_err(std::io::Error::other)
    .and_then(|r| r)
    .map_err(|e| {
        estado.metricas.registar("rececao_falhou", serde_json::json!({ "id": id, "erro": format!("não consegui verificar o que já tinha chegado: {e}") }));
        recusa(Recusa::Interno)
    })?;
    let Parcial { bons: ja, marca, lido, lembrar } = achado;
    {
        let mut verificados = estado.verificados.lock().unwrap();
        match lembrar {
            Some(v) => verificados.insert(id.clone(), v),
            None => verificados.remove(&id),
        };
    }
    if lido && ja > 0 {
        estado.metricas.registar(
            "parcial_verificado",
            serde_json::json!({ "id": id, "blocos": ja, "ms": inicio.elapsed().as_millis() as u64 }),
        );
    }

    // Se já cá está tudo não há sessão: não vai chegar nenhum `PUT`.
    let sessao = if ja == total { String::new() } else { hex::encode(&oferta.assinatura[..16]) };
    let cancelar: crate::Cancelar = Default::default();
    // Quem envia é quem pode mandar parar: a identidade que assinou a oferta.
    estado.cancelaveis.inscrever(Lado::Rececao, &id, &sessao, &oferta.de, &cancelar);
    reserva.sinal = Some(cancelar.clone());

    (estado.ouvinte)(Evento::Oferta {
        id: id.clone(),
        sessao: sessao.clone(),
        de: oferta.de.clone(),
        ficheiro: manifesto.name.clone(),
        tamanho: manifesto.size,
        nome_anterior,
        retoma: ja,
        total,
    });

    // Já cá está tudo: publica-se agora, porque não vai chegar nenhum `PUT`.
    if ja == total {
        let publicado = publicar(&estado, &id, &manifesto).await;
        drop(reserva);
        return match publicado {
            Ok(caminho) => {
                (estado.ouvinte)(Evento::Recebido { id: id.clone(), caminho });
                Ok(Aceite { versao: VERSAO, id, tenho: ja, sessao })
            }
            Err(e) => {
                estado.metricas.registar("rececao_falhou", serde_json::json!({ "id": id, "erro": e.to_string() }));
                let erro = textos::para_quem_recebe(Recusa::NaoGravou).to_string();
                (estado.ouvinte)(Evento::Falhou { id, erro });
                Err(recusa(Recusa::NaoGravou))
            }
        };
    }

    reserva.pendente(Proposta {
        sessao: sessao.clone(),
        tenho: ja,
        marca,
        manifesto,
        chave,
        porta_resposta: oferta.porta_resposta,
        ip_emissor,
        anunciado: false,
        cancelar,
    });

    Ok(Aceite { versao: VERSAO, id, tenho: ja, sessao })
}

#[derive(serde::Deserialize)]
struct Pedido {
    de: u32,
    #[serde(default)]
    sessao: String,
}

#[derive(serde::Deserialize)]
struct Aviso {
    sessao: String,
}

/// O outro lado de uma transferência avisa que a cancelou. Só vale assinado por
/// ele, e para esta sessão: aciona o sinal local — de um envio ou de uma
/// receção — e o resto trata-se sozinho no ciclo respetivo. Uma oferta ainda
/// sem blocos fecha-se logo.
async fn cancelar_endpoint(
    State(estado): State<Arc<Estado>>,
    Path(id): Path<String>,
    Query(Aviso { sessao }): Query<Aviso>,
    Json(aviso): Json<Cancelamento>,
) -> Result<StatusCode, Recusada> {
    match estado.cancelaveis.avisado(&id, &sessao, &aviso) {
        Avisado::Parou => fechar_pendente(&estado, &id, Some(&sessao)),
        Avisado::NaoConfere => return Err(recusa(Recusa::AssinaturaInvalida)),
        // Já acabou: não há nada a parar.
        Avisado::Ninguem => {}
    }
    Ok(StatusCode::OK)
}

/// Um administrador convida este aparelho: confere-se e mostra-se; aceitar é
/// da pessoa. 202: entregue, por decidir.
async fn convite(
    State(estado): State<Arc<Estado>>,
    Json(corpo): Json<crate::protocolo::ListaCifrada>,
) -> Result<StatusCode, Recusada> {
    // Quem convida ainda não é ninguém para este aparelho: a ficha reservada
    // à entrada não volta.
    // Decifrar e conferir cada ato da lista (até 16 MiB): fora do executor,
    // como a troca, para um convite grande não parar o servidor.
    let e = estado.clone();
    let convite = tokio::task::spawn_blocking(move || {
        let corpo = corpo.abrir(&e.eu).ok_or(Recusa::NaoEParaMim)?;
        crate::troca::conferir_convite(&e.eu.public(), &e.familia, &corpo)
    })
    .await
    .map_err(|_| recusa(Recusa::Interno))?
    .map_err(recusa)?;
    (estado.ouvinte)(Evento::Convite(convite));
    Ok(StatusCode::ACCEPTED)
}

/// Um membro troca listas: junta-se a dele e devolve-se a deste aparelho; 204
/// quando não há troca (sem família, outra, ou quem pede não é membro).
async fn troca(
    State(estado): State<Arc<Estado>>,
    ConnectInfo(quem): ConnectInfo<std::net::SocketAddr>,
    Json(corpo): Json<crate::protocolo::ListaCifrada>,
) -> Result<axum::response::Response, Recusada> {
    use axum::response::IntoResponse;
    // Decifra, junta, grava em disco e cifra a resposta: fora do executor.
    let e = estado.clone();
    let resposta = tokio::task::spawn_blocking(move || {
        let corpo = corpo.abrir(&e.eu).ok_or(Recusa::NaoEParaMim)?;
        let de = corpo.de.clone();
        match crate::troca::atender_troca(&e.eu, &e.familia, &corpo)? {
            Some(lista) => lista.cifrar(&de).map(Some).map_err(|_| Recusa::Interno),
            None => Ok(None),
        }
    })
    .await
    .map_err(|_| recusa(Recusa::Interno))?;
    // Só a troca entre membros (ou que acaba entre membros) devolve a ficha.
    if matches!(resposta, Ok(Some(_))) {
        estado.limite.devolver(quem.ip());
    }
    Ok(match resposta.map_err(recusa)? {
        Some(lista) => Json(lista).into_response(),
        None => StatusCode::NO_CONTENT.into_response(),
    })
}

async fn blocos(
    State(estado): State<Arc<Estado>>,
    Path(id): Path<String>,
    Query(Pedido { de, sessao }): Query<Pedido>,
    ConnectInfo(quem_envia): ConnectInfo<std::net::SocketAddr>,
    corpo: Body,
) -> Result<&'static str, Recusada> {
    // O botão carregado e o ciclo da oferta ainda sem o ver (só o vê de 100 em
    // 100 ms): anuncia-se aqui, e **antes** de responder. O 409 sai com quem
    // envia ainda a mandar o corpo, e a ligação pode cair-lhe antes de o ler;
    // com o aviso já entregue, o sinal dele está ligado e conclui «cancelado»
    // em vez de «falhou».
    let por_anunciar = matches!(
        estado.em_curso.lock().unwrap().get(&id),
        Some(Fase::Pendente(p)) if p.sessao == sessao && !p.anunciado && p.cancelar.load(std::sync::atomic::Ordering::Relaxed)
    );
    if por_anunciar {
        anunciar_cancelamento(&estado, &id, &sessao).await;
    }
    let (reserva, proposta) = Reserva::para_blocos(&estado, &id, &sessao)?;
    // Numa tarefa própria: se a ligação cair, o hyper larga este pedido, e a
    // receção tem de chegar na mesma ao seu fim e dizê-lo.
    tokio::spawn(receber(reserva, proposta, de, quem_envia.ip(), corpo))
        .await
        .map_err(|_| recusa(Recusa::Interno))?
}

/// Como acabou uma receção que não falhou.
enum Fim {
    Completo(std::path::PathBuf),
    Cancelado { blocos: u32 },
}

/// A **única saída** de uma receção: aconteça o que acontecer, o identificador
/// fica livre e a transferência fecha-se com um evento.
async fn receber(
    reserva: Reserva,
    proposta: Box<Proposta>,
    de: u32,
    ip_emissor: std::net::IpAddr,
    corpo: Body,
) -> Result<&'static str, Recusada> {
    let estado = reserva.estado.clone();
    let id = reserva.id.clone();
    let fim = receber_blocos(&estado, &id, &proposta, de, corpo).await;
    drop(reserva);

    match fim {
        Ok(Fim::Completo(caminho)) => {
            (estado.ouvinte)(Evento::Recebido { id, caminho });
            Ok("ok")
        }
        // O parcial fica em disco (retomar continua a valer). Avisa-se quem
        // envia por uma ligação nova, e devolve-se 409 — que ele reconhece —
        // para o caso de a resposta ainda lhe chegar apesar de estar a meio do
        // upload.
        Ok(Fim::Cancelado { blocos }) => {
            estado.metricas.registar("rececao_cancelada", serde_json::json!({ "id": id, "blocos": blocos }));
            // Só se quem envia tiver servidor (porta anunciada na oferta).
            if proposta.porta_resposta != 0 {
                let base = format!("http://{}", std::net::SocketAddr::new(ip_emissor, proposta.porta_resposta));
                let aviso = assinar_cancelamento(&estado.eu, Lado::Rececao, &id, &proposta.sessao);
                crate::avisar_cancelamento(&base, &id, &proposta.sessao, &aviso).await;
            }
            (estado.ouvinte)(Evento::Cancelado { id });
            Err(recusa(Recusa::Cancelado))
        }
        Err(e) => {
            estado.metricas.registar("rececao_falhou", serde_json::json!({ "id": id, "erro": format!("{e:#}") }));
            let codigo = codigo_de(&e);
            (estado.ouvinte)(Evento::Falhou { id, erro: textos::para_quem_recebe(codigo).into() });
            Err(recusa(codigo))
        }
    }
}


async fn receber_blocos(
    estado: &Estado,
    id: &str,
    proposta: &Proposta,
    de: u32,
    corpo: Body,
) -> Result<Fim> {
    let Proposta { tenho: ja, marca, manifesto, chave, cancelar, .. } = proposta;

    if de != *ja {
        return Err(anyhow::Error::new(Recusa::ForaDeOrdem).context(format!("pediu o bloco {de}, tenho {ja}")));
    }

    // A oferta verificou o que estava em disco e prometeu `ja` blocos. Se isso
    // mudou entretanto (limpeza, antivírus, outro programa), escrever a seguir
    // publicaria um ficheiro errado. Quem envia volta a oferecer, e o que houver
    // é verificado de novo.
    let caminho = parcial(estado, id);
    if Marca::ler(&caminho).context(Recusa::NaoGravou)? != *marca {
        bail!(Recusa::Mudou);
    }
    // Nunca se recria o que existia, nem se abre o que apareceu entretanto.
    let mut ficheiro = tokio::fs::OpenOptions::new()
        .write(true)
        .create_new(marca.is_none())
        .open(&caminho)
        .await
        .context(Recusa::NaoGravou)?;
    // No sítio do bloco `de`, e não no fim que o ficheiro tiver.
    let inicio = (de as u64 * manifesto.chunk_size as u64).min(manifesto.size);
    ficheiro.seek(std::io::SeekFrom::Start(inicio)).await.context(Recusa::NaoGravou)?;

    let total = manifesto.expected_chunks();
    let mut indice = de;
    let mut fluxo = corpo.into_data_stream();
    let mut sobra: Vec<u8> = Vec::new();
    let mut movidos: u64 = 0;
    // Mesma cadência do lado que envia, e pela mesma razão: um evento por bloco
    // inundaria o IPC e o débito mostrado ficaria para trás do real.
    let mut ultimo_evento = std::time::Instant::now();
    let mut bytes_no_ultimo_evento: u64 = 0;

    // Diagnóstico: tempo por fase, e uma amostra por segundo com a repartição
    // acumulada. É isto que diz onde a velocidade se perde.
    let comeco = std::time::Instant::now();
    let mut fases = Fases::default();
    let mut ultima_amostra = std::time::Instant::now();
    estado.metricas.registar(
        "rececao_inicio",
        serde_json::json!({ "id": id, "ficheiro": manifesto.name, "tamanho": manifesto.size, "de_bloco": de, "total_blocos": total }),
    );

    let cancelado = std::sync::atomic::Ordering::Relaxed;
    'blocos: while indice < total {
        // Cancelado localmente (a interface carregou em cancelar) ou por aviso
        // de quem envia (o endpoint /cancelar acionou o mesmo sinal).
        if cancelar.load(cancelado) {
            break 'blocos;
        }

        let esperado = manifesto.plain_len(indice).context("índice fora do manifesto")? + SEAL_OVERHEAD;

        // Encher até ter um bloco selado inteiro. O fluxo chega em pedaços de
        // tamanho arbitrário, que não coincidem com as fronteiras dos blocos.
        // O tempo aqui é "rede", mas inclui esperar que o outro lado envie — se
        // domina, o gargalo pode ser a ligação ou o emissor, não este disco.
        let t_rede = std::time::Instant::now();
        let mut ultimo_pedaco = Instant::now();
        while sobra.len() < esperado {
            if cancelar.load(cancelado) {
                break 'blocos;
            }
            // Em fatias curtas, para o cancelamento não esperar pelo prazo.
            let fatia = Duration::from_millis(100).min(estado.prazos.inatividade);
            match tokio::time::timeout(fatia, fluxo.next()).await {
                Err(_) if ultimo_pedaco.elapsed() >= estado.prazos.inatividade => bail!(Recusa::Calou),
                Err(_) => {}
                Ok(Some(Ok(pedaco))) => {
                    sobra.extend_from_slice(&pedaco);
                    ultimo_pedaco = Instant::now();
                }
                Ok(Some(Err(_)) | None) => {
                    // O fluxo acabou antes de tempo. Pode ser um cancelamento de
                    // quem envia cujo aviso ainda vem a caminho — dá-se uma folga
                    // a ver se o sinal chega. 2 s cobre um aviso atrasado por
                    // carga; num cancelamento real chega em milissegundos.
                    for _ in 0..20 {
                        if cancelar.load(cancelado) {
                            break 'blocos;
                        }
                        tokio::time::sleep(Duration::from_millis(100)).await;
                    }
                    bail!(Recusa::Caiu);
                }
            }
        }
        fases.rede += t_rede.elapsed();

        let selado: Vec<u8> = sobra.drain(..esperado).collect();
        let claro = cronometrar(&mut fases.decifra, || open_chunk(chave, indice, &selado))
            .context(Recusa::NaoConfere)?;
        cronometrar(&mut fases.verifica, || manifesto.verify_chunk(indice, &claro))
            .context(Recusa::NaoConfere)?;

        let t_disco = std::time::Instant::now();
        ficheiro.write_all(&claro).await.context(Recusa::NaoGravou)?;
        fases.disco += t_disco.elapsed();

        indice += 1;
        movidos += claro.len() as u64;

        if indice >= total || ultimo_evento.elapsed().as_millis() >= 100 {
            let dt = ultimo_evento.elapsed().as_secs_f64();
            let bytes_por_seg = if dt > 0.0 { (movidos - bytes_no_ultimo_evento) as f64 / dt } else { 0.0 };
            ultimo_evento = std::time::Instant::now();
            bytes_no_ultimo_evento = movidos;
            (estado.ouvinte)(Evento::Progresso {
                id: id.to_string(),
                feitos: indice,
                total,
                bytes: movidos,
                bytes_por_seg,
            });
        }

        if ultima_amostra.elapsed().as_secs_f64() >= 1.0 {
            ultima_amostra = std::time::Instant::now();
            let s = comeco.elapsed().as_secs_f64();
            let mut amostra = fases.json();
            amostra["blocos"] = indice.into();
            amostra["bytes"] = movidos.into();
            amostra["mb_por_s"] = (movidos as f64 / 1e6 / s.max(1e-9)).into();
            estado.metricas.registar("rececao_amostra", amostra);
        }
    }

    ficheiro.flush().await.context(Recusa::NaoGravou)?;
    let escrito = Marca::de(&ficheiro.metadata().await.context(Recusa::NaoGravou)?);
    drop(ficheiro);

    // Saiu do ciclo sem chegar ao fim: foi cancelamento.
    if indice < total {
        return Ok(Fim::Cancelado { blocos: indice });
    }

    // O que se vai publicar é o que está no caminho: tem de ser o ficheiro onde
    // se escreveu, inteiro.
    let no_disco = Marca::ler(&caminho).context(Recusa::NaoGravou)?;
    if !no_disco.is_some_and(|m| m.ficheiro == escrito.ficheiro && m.tamanho == manifesto.size) {
        bail!(Recusa::Mudou);
    }

    let final_ = publicar(estado, id, manifesto).await.context(Recusa::NaoGravou)?;

    let s = comeco.elapsed().as_secs_f64();
    let mut resumo = fases.json();
    resumo["id"] = id.into();
    resumo["bytes"] = movidos.into();
    resumo["segundos"] = s.into();
    resumo["mb_por_s"] = (movidos as f64 / 1e6 / s.max(1e-9)).into();
    estado.metricas.registar("rececao_fim", resumo);

    Ok(Fim::Completo(final_))
}

pub async fn servir(
    eu: Identity,
    destino: std::path::PathBuf,
    porteiro: Porteiro,
    porta: u16,
    ouvinte: Ouvinte,
    cancelaveis: Cancelaveis,
    metricas: Metricas,
) -> Result<()> {
    servir_em_familia(eu, destino, porteiro, porta, ouvinte, cancelaveis, metricas, Arc::new(crate::familia::Familia::nenhuma()))
        .await
}

/// Como [`servir`], numa família: atende convites e trocas de listas.
#[allow(clippy::too_many_arguments)]
pub async fn servir_em_familia(
    eu: Identity,
    destino: std::path::PathBuf,
    porteiro: Porteiro,
    porta: u16,
    ouvinte: Ouvinte,
    cancelaveis: Cancelaveis,
    metricas: Metricas,
    familia: Arc<crate::familia::Familia>,
) -> Result<()> {
    servir_com_prazos(eu, destino, porteiro, porta, ouvinte, cancelaveis, metricas, Prazos::default(), familia).await
}

/// Como [`servir`], com os prazos escolhidos por quem chama.
#[allow(clippy::too_many_arguments)]
pub async fn servir_com_prazos(
    eu: Identity,
    destino: std::path::PathBuf,
    porteiro: Porteiro,
    porta: u16,
    ouvinte: Ouvinte,
    cancelaveis: Cancelaveis,
    metricas: Metricas,
    prazos: Prazos,
    familia: Arc<crate::familia::Familia>,
) -> Result<()> {
    tokio::fs::create_dir_all(&destino).await?;

    let estado = Arc::new(Estado {
        eu,
        destino: destino.clone(),
        em_curso: Default::default(),
        publicacao: Default::default(),
        verificados: Default::default(),
        porteiro,
        cancelaveis,
        metricas,
        ouvinte: ouvinte.clone(),
        prazos,
        familia,
        limite: Default::default(),
    });

    // O limite por endereço admite à entrada, antes de ler o corpo.
    let limitada = || axum::middleware::from_fn_with_state(estado.clone(), por_endereco);
    let app = Router::new()
        .route("/identidade", get(identidade))
        .route("/transferencia", post(propor).layer(DefaultBodyLimit::max(LIMITE_DA_OFERTA)).layer(limitada()))
        .route("/transferencia/{id}/blocos", put(blocos))
        .route("/cancelar/{id}", post(cancelar_endpoint))
        .route(
            "/familia/convite",
            post(convite).layer(DefaultBodyLimit::max(crate::troca::LIMITE_DA_ENTREGA)).layer(limitada()),
        )
        .route(
            "/familia/troca",
            post(troca).layer(DefaultBodyLimit::max(crate::troca::LIMITE_DA_ENTREGA)).layer(limitada()),
        )
        .with_state(estado.clone());

    let escuta = tokio::net::TcpListener::bind(("0.0.0.0", porta))
        .await
        .with_context(|| format!("não consegui escutar na porta {porta} — já está em uso?"))?;
    let porta_real = escuta.local_addr()?.port();

    // Falhar a anunciar não é motivo para não receber: numa rede que bloqueie
    // multicast, escrever o endereço à mão continua a funcionar.
    let anuncio = crate::descoberta::anunciar(&estado.eu.public(), porta_real).ok();

    ouvinte(Evento::AEscutar {
        porta: porta_real,
        anunciado: anuncio.is_some(),
    });
    let _anuncio = anuncio;

    // `into_make_service_with_connect_info` para o `blocos` saber o endereço de
    // quem envia, e assim o poder avisar num cancelamento.
    axum::serve(
        escuta,
        app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// O estado HTTP é o que uma app de antes dos códigos lê (o 401 é o «por
    /// aceitar» dela): não pode mudar. E o corpo leva só o código.
    #[test]
    fn cada_codigo_tem_o_seu_estado_e_o_corpo_so_leva_o_codigo() {
        let tabela = [
            (Recusa::VersaoDiferente, 426),
            (Recusa::AssinaturaInvalida, 403),
            (Recusa::NaoEParaMim, 403),
            (Recusa::Revogado, 403),
            (Recusa::PorAceitar, 401),
            (Recusa::Ocupado, 423),
            (Recusa::Cheio, 503),
            (Recusa::Cancelado, 409),
            (Recusa::JaEmFamilia, 409),
            (Recusa::NaoGravou, 500),
            (Recusa::Interno, 500),
            (Recusa::ManifestoInvalido, 400),
            (Recusa::Desconhecida, 400),
            (Recusa::Mudou, 400),
            (Recusa::NaoConfere, 400),
            (Recusa::ForaDeOrdem, 400),
            (Recusa::Caiu, 400),
            (Recusa::Calou, 400),
        ];
        for (codigo, estado) in tabela {
            let (s, Json(corpo)) = recusa(codigo);
            assert_eq!(s.as_u16(), estado, "{codigo:?}");
            assert_eq!(serde_json::to_value(&corpo).unwrap(), serde_json::json!({ "codigo": codigo }));
        }
    }

    /// Uma ligação simbólica quebrada com o nome final é um nome tomado: passa
    /// ao seguinte, em vez de falhar para sempre (receber-7). E o que se
    /// publica é o conteúdo, não um marcador vazio.
    #[cfg(unix)]
    #[test]
    fn uma_ligacao_quebrada_no_nome_passa_ao_seguinte() {
        let d = std::env::temp_dir().join(format!("pombo-publicar-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let conteudo = vec![7u8; 3000];
        let manifesto = Manifest::from_reader("foto.jpg", std::io::Cursor::new(conteudo.clone())).unwrap();
        std::os::unix::fs::symlink(d.join("nao-existe"), d.join("foto.jpg")).unwrap();
        let origem = d.join("x.parcial");
        std::fs::write(&origem, &conteudo).unwrap();
        let publicado = guardar_sem_substituir(&origem, &d, &manifesto).unwrap();
        assert_eq!(publicado, d.join("foto (1).jpg"));
        assert_eq!(std::fs::read(&publicado).unwrap(), conteudo);
        assert!(!origem.exists());
        assert!(std::fs::symlink_metadata(d.join("foto.jpg")).unwrap().file_type().is_symlink(), "não se mexe no que lá estava");
        // O mesmo ficheiro outra vez: fica o que já lá está.
        std::fs::write(&origem, &conteudo).unwrap();
        assert_eq!(guardar_sem_substituir(&origem, &d, &manifesto).unwrap(), publicado);
        assert!(!origem.exists());
        // Uma ligação válida, para um ficheiro com o mesmo conteúdo, também
        // não serve de nome final: passa ao seguinte.
        std::fs::write(d.join("fora.jpg"), &conteudo).unwrap();
        std::os::unix::fs::symlink(d.join("fora.jpg"), d.join("outra.jpg")).unwrap();
        let manifesto = Manifest::from_reader("outra.jpg", std::io::Cursor::new(conteudo.clone())).unwrap();
        std::fs::write(&origem, &conteudo).unwrap();
        let publicado = guardar_sem_substituir(&origem, &d, &manifesto).unwrap();
        assert_eq!(publicado, d.join("outra (1).jpg"));
        assert!(std::fs::symlink_metadata(&publicado).unwrap().is_file());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn o_codigo_sobrevive_a_contexto_por_cima_e_por_baixo() {
        let io = || Err::<(), _>(std::io::Error::other("disco cheio"));
        assert_eq!(codigo_de(&io().context(Recusa::NaoGravou).unwrap_err()), Recusa::NaoGravou);
        let fora = anyhow::Error::new(Recusa::ForaDeOrdem).context("pediu o bloco 3");
        assert_eq!(codigo_de(&fora), Recusa::ForaDeOrdem);
        assert_eq!(codigo_de(&anyhow::anyhow!("outra coisa")), Recusa::Interno);
    }

    #[test]
    fn nome_fica_reduzido_ao_ultimo_componente() {
        assert_eq!(nome_seguro("ferias.mp4"), "ferias.mp4");
        assert_eq!(nome_seguro("com espaços.mkv"), "com espaços.mkv");
    }

    #[test]
    fn travessia_de_caminho_e_neutralizada() {
        // O nome vem de outra máquina; sem isto escrevia fora da pasta.
        assert_eq!(nome_seguro("/etc/passwd"), "passwd");
        assert_eq!(nome_seguro("../../../etc/passwd"), "passwd");
        assert_eq!(nome_seguro(".."), "recebido");
        assert_eq!(nome_seguro("/"), "recebido");
        assert_eq!(nome_seguro(""), "recebido");
    }

    #[test]
    fn carimbo_temporal_de_linux_passa_a_ser_gravavel_no_windows() {
        // O caso real: nomes assim saem de gravadores de ecrã em Linux e
        // Android, e o Windows recusa-os ao gravar.
        assert_eq!(
            aceitavel_no_windows("2026-06-22 23:04:58.mkv"),
            "2026-06-22 23_04_58.mkv"
        );
    }

    #[test]
    fn caracteres_proibidos_no_windows_sao_trocados() {
        assert_eq!(aceitavel_no_windows(r#"a<b>c:d"e|f?g*h"#), "a_b_c_d_e_f_g_h");
        assert_eq!(aceitavel_no_windows("com\u{1}controlo"), "com_controlo");
    }

    #[test]
    fn ponto_ou_espaco_no_fim_e_removido() {
        // O Windows removia-os em silêncio, e o ficheiro ficava com um nome
        // diferente daquele que se confirmou na oferta.
        assert_eq!(aceitavel_no_windows("nota."), "nota");
        assert_eq!(aceitavel_no_windows("nota "), "nota");
    }

    #[test]
    fn nomes_de_dispositivo_do_ms_dos_sao_desviados() {
        // Continuam reservados, com ou sem extensão.
        assert_eq!(aceitavel_no_windows("CON"), "_CON");
        assert_eq!(aceitavel_no_windows("con.txt"), "_con.txt");
        assert_eq!(aceitavel_no_windows("COM1.log"), "_COM1.log");
        assert_eq!(aceitavel_no_windows("console.txt"), "console.txt");
    }

    #[test]
    fn nomes_alternativos_guardam_a_extensao_e_cabem_no_limite() {
        assert_eq!(nome_alternativo("foto.jpg", 0), "foto.jpg");
        assert_eq!(nome_alternativo("foto.jpg", 2), "foto (2).jpg");
        assert_eq!(nome_alternativo(".bashrc", 1), ".bashrc (1)");
        assert_eq!(nome_alternativo("LEIAME", 1), "LEIAME (1)");
        let comprido = format!("{}.mkv", "á".repeat(130));
        let curto = nome_alternativo(&comprido, 7);
        assert!(curto.len() <= 255 && curto.ends_with(" (7).mkv"), "{curto}");
    }

    proptest::proptest! {
        /// O nome vem de outra máquina: venha o que vier, o que se grava é um
        /// só componente, utilizável e dentro do limite.
        #[test]
        fn qualquer_nome_recebido_da_um_ficheiro_dentro_da_pasta(
            bruto in proptest::prop_oneof![
                "\\PC*",
                ".{0,400}",
                r"(\.\.|/|\\|\x00|\n| |\.|a|á){0,300}",
            ],
            n in 0u32..10_000,
        ) {
            let nome = nome_alternativo(&nome_seguro(&bruto), n);
            proptest::prop_assert!(!nome.is_empty() && nome.len() <= 255, "{nome:?}");
            proptest::prop_assert!(!nome.contains('\0'), "{nome:?}");
            let componentes: Vec<_> = std::path::Path::new(&nome).components().collect();
            proptest::prop_assert!(
                matches!(componentes[..], [std::path::Component::Normal(c)] if c == nome.as_str()),
                "{nome:?} → {componentes:?}"
            );
        }
    }

    #[test]
    fn um_erro_de_leitura_nao_passa_por_fim_do_parcial() {
        // Tratá-lo como fim faria truncar blocos bons.
        struct Avariado;
        impl std::io::Read for Avariado {
            fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
                Err(std::io::Error::other("setor ilegível"))
            }
        }
        assert!(blocos_bons(Avariado, &Manifest::from_bytes("f", b"ola")).is_err());
    }

    #[test]
    fn uma_extensao_desmesurada_conta_como_parte_do_nome() {
        let justa = format!("f.{}", "x".repeat(31));
        assert_eq!(nome_alternativo(&justa, 1), format!("f (1).{}", "x".repeat(31)));
        let desmesurada = format!("f.{}", "x".repeat(32));
        assert_eq!(nome_alternativo(&desmesurada, 1), format!("{desmesurada} (1)"));
    }

    #[test]
    fn nome_que_desaparece_todo_tem_recurso() {
        assert_eq!(aceitavel_no_windows("..."), "recebido");
    }
}
