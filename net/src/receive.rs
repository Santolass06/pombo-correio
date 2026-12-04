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
    Cancellables, Event, Metrics, Listener, Deadlines,
    trusted::Admission,
    metrics::{Phases, time_it},
    protocol::{Cancellation, Side, sign_cancellation},
    registry::Warned,
    protocol::{Acceptance, OFFER_LIMIT, Offer, Rejection, RejectionBody, VERSION},
    texts,
};

/// Decide se uma oferta de um aparelho passa. Em produção é
/// [`crate::trusted::Aceites::entrada`].
pub type Gatekeeper = Arc<dyn Fn(&PublicIdentity) -> Result<Admission> + Send + Sync>;

/// Uma recusa, pronta a responder: o código no corpo e o estado HTTP que lhe
/// corresponde. O estado serve só quem não lê o corpo (uma app antiga).
type Rejected = (StatusCode, Json<RejectionBody>);

/// Só o código viaja: o pormenor de uma falha pode ter caminhos e erros deste
/// aparelho, que não são da conta de quem envia.
fn rejection(code: Rejection) -> Rejected {
    let state = match code {
        Rejection::DifferentVersion => StatusCode::UPGRADE_REQUIRED,
        Rejection::InvalidSignature | Rejection::NotForMe | Rejection::Revoked => StatusCode::FORBIDDEN,
        Rejection::NotYetAccepted => StatusCode::UNAUTHORIZED,
        Rejection::Busy => StatusCode::LOCKED,
        Rejection::Full => StatusCode::SERVICE_UNAVAILABLE,
        Rejection::Cancelled | Rejection::AlreadyInFamily => StatusCode::CONFLICT,
        Rejection::NotSaved | Rejection::Internal => StatusCode::INTERNAL_SERVER_ERROR,
        Rejection::InvalidManifest
        | Rejection::Unknown
        | Rejection::Changed
        | Rejection::Mismatch
        | Rejection::OutOfOrder
        | Rejection::Dropped
        | Rejection::WentSilent
        | Rejection::UnknownCode => StatusCode::BAD_REQUEST,
    };
    (state, Json(RejectionBody { code }))
}

/// O código de uma falha de receção, posto por `context` ou `bail!`; sem
/// nenhum, é interno. O `downcast_ref` do próprio erro é o que alcança um
/// contexto (a cadeia só mostra os erros, embrulhados).
fn code_of(e: &anyhow::Error) -> Rejection {
    e.downcast_ref::<Rejection>()
        .or_else(|| e.chain().find_map(|c| c.downcast_ref::<Rejection>()))
        .copied()
        .unwrap_or(Rejection::Internal)
}

/// Em que ponto está uma receção. Há no máximo uma por identificador.
enum Phase {
    /// A oferta chegou e está a ser preparada.
    Verifying,
    /// Aceite, à espera dos blocos.
    Pending(Box<Proposal>),
    /// Há um `PUT` a escrever no parcial.
    Receiving,
}

struct Proposal {
    /// Ver [`Aceite::sessao`].
    session: String,
    /// Blocos verificados em disco quando a oferta foi aceite.
    have: u32,
    /// Como o parcial ficou nesse momento; `None` se não havia.
    stamp: Option<Stamp>,
    manifest: Manifest,
    key: TransferKey,
    /// Porta do servidor de quem envia, anunciada na oferta. Zero = sem
    /// servidor, não avisar de cancelamentos.
    reply_port: u16,
    /// De onde veio a oferta: para onde vai o aviso de cancelamento.
    sender_ip: std::net::IpAddr,
    /// O botão de cancelar já fechou o cartão e avisou quem envia; a oferta só
    /// fica para responder «cancelado» a um `PUT` que ainda chegue.
    announced: bool,
    /// Sinal de cancelamento desta transferência. Criado quando a oferta é
    /// aceite — não quando o PUT começa. Senão há uma janela entre os dois em
    /// que um aviso /cancelar chega e não encontra token, e o cancelamento
    /// perde-se (era o bug do emissor cancelar cedo).
    cancel: crate::Cancel,
}

struct ServerState {
    me: Identity,
    destination: std::path::PathBuf,
    /// Trinco síncrono, nunca detido através de um `await`.
    in_progress: Mutex<HashMap<String, Phase>>,
    publication: Arc<tokio::sync::Mutex<()>>,
    /// O que se concluiu da última leitura de cada parcial.
    verified: Mutex<HashMap<String, Verified>>,
    gatekeeper: Gatekeeper,
    cancellables: Cancellables,
    metrics: Metrics,
    listener: Listener,
    deadlines: Deadlines,
    family: Arc<crate::family::Family>,
    /// Pedidos recusados por endereço (ver «Arrumações» no PLANO).
    limit: crate::limit::Limit,
}

/// A posse de um identificador. Só quem a tem mexe no parcial, e ao ser largada
/// — por que caminho for — o identificador fica livre.
///
/// Pertence à **tarefa** que faz o trabalho, não ao pedido HTTP: se o pedido for
/// largado a meio, ninguém começa um segundo trabalho sobre o mesmo parcial.
struct Standby {
    state: Arc<ServerState>,
    id: String,
    /// O sinal inscrito para esta transferência, quando já o há.
    signal_value: Option<crate::Cancel>,
    delivered: bool,
}

impl Standby {
    /// Recusa se alguém está a trabalhar neste identificador, ou se já há
    /// demasiados. Uma oferta ainda pendente é substituída: ganha a mais
    /// recente.
    fn for_offer(state: &Arc<ServerState>, id: &str) -> Result<Self, Rejected> {
        let mut map = state.in_progress.lock().unwrap();
        match map.get(id) {
            Some(Phase::Verifying | Phase::Receiving) => {
                return Err(rejection(Rejection::Busy));
            }
            // Cada oferta guarda o manifesto em memória, e qualquer um na rede
            // pode fazê-las.
            None if map.len() >= MAX_IN_PROGRESS => {
                return Err(rejection(Rejection::Full));
            }
            _ => {}
        }
        if let Some(Phase::Pending(old)) = map.insert(id.to_string(), Phase::Verifying) {
            state.cancellables.remove(&old.cancel);
        }
        Ok(Self { state: state.clone(), id: id.to_string(), signal_value: None, delivered: false })
    }

    /// Toma a oferta pendente desta sessão, para receber os blocos.
    fn for_chunks(
        state: &Arc<ServerState>,
        id: &str,
        session: &str,
    ) -> Result<(Self, Box<Proposal>), Rejected> {
        let busy = || rejection(Rejection::Busy);
        let mut map = state.in_progress.lock().unwrap();
        match map.remove(id) {
            // Já cancelada pelo botão: quem envia reconhece o 409 como
            // cancelamento, mesmo que o aviso não lhe tenha chegado.
            Some(Phase::Pending(p)) if p.session == session && p.announced => Err(rejection(Rejection::Cancelled)),
            Some(Phase::Pending(p)) if p.session == session => {
                map.insert(id.to_string(), Phase::Receiving);
                let standby = Self {
                    state: state.clone(),
                    id: id.to_string(),
                    signal_value: Some(p.cancel.clone()),
                    delivered: false,
                };
                Ok((standby, p))
            }
            Some(other) => {
                map.insert(id.to_string(), other);
                Err(busy())
            }
            None => Err(rejection(Rejection::Unknown)),
        }
    }

    /// Deixa a oferta à espera dos blocos, e dá-lhe um prazo. O botão de
    /// cancelar fecha-a logo: o sinal vê-se em fatias de 100 ms, como no ciclo
    /// dos blocos, em vez de esperar pelo prazo inteiro.
    fn pending(mut self, proposal: Proposal) {
        let (state, id, session) = (self.state.clone(), self.id.clone(), proposal.session.clone());
        let signal_value = proposal.cancel.clone();
        state
            .in_progress
            .lock()
            .unwrap()
            .insert(id.clone(), Phase::Pending(Box::new(proposal)));
        self.delivered = true;
        tokio::spawn(async move {
            let end = tokio::time::Instant::now() + state.deadlines.pending_offer;
            while !signal_value.load(std::sync::atomic::Ordering::Relaxed) {
                let missing = end.saturating_duration_since(tokio::time::Instant::now());
                if missing.is_zero() {
                    break;
                }
                tokio::time::sleep(missing.min(std::time::Duration::from_millis(100))).await;
            }
            if signal_value.load(std::sync::atomic::Ordering::Relaxed) {
                announce_cancellation(&state, &id, &session).await;
                tokio::time::sleep_until(end).await;
            }
            // Se os blocos já começaram, já não está pendente e isto não faz nada.
            close_pending(&state, &id, Some(&session));
        });
    }
}

impl Drop for Standby {
    fn drop(&mut self) {
        if !self.delivered {
            self.state.in_progress.lock().unwrap().remove(&self.id);
            if let Some(signal_value) = &self.signal_value {
                self.state.cancellables.remove(signal_value);
            }
        }
    }
}

/// Transferências abertas ao mesmo tempo, entre ofertas à espera e receções.
const MAX_IN_PROGRESS: usize = 32;

/// O botão de cancelar numa oferta ainda sem blocos: o cartão fecha logo e
/// quem envia é avisado. A oferta fica, marcada, até ao prazo: se o aviso se
/// perder (quem envia ainda não tinha inscrito o envio), o `PUT` que vier leva
/// um 409, que também diz «cancelado». Sai do registo dos canceláveis, para um
/// aviso que chegue depois não dar um segundo «cancelado».
async fn announce_cancellation(state: &ServerState, id: &str, session: &str) {
    let (signal_value, destination) = {
        let mut map = state.in_progress.lock().unwrap();
        // Se um aviso de quem envia já a fechou, já foi tudo dito.
        let Some(Phase::Pending(p)) = map.get_mut(id) else { return };
        if p.session != session || p.announced {
            return;
        }
        p.announced = true;
        let destination = (p.reply_port != 0).then(|| std::net::SocketAddr::new(p.sender_ip, p.reply_port));
        (p.cancel.clone(), destination)
    };
    state.cancellables.remove(&signal_value);
    (state.listener)(Event::Cancelled { id: id.to_string() });
    if let Some(destination) = destination {
        let notice = sign_cancellation(&state.me, Side::Reception, id, session);
        crate::notify_cancellation(&format!("http://{destination}"), id, session, &notice).await;
    }
}

/// Fecha uma oferta que não vai ser seguida de blocos, para o cartão não ficar
/// à espera para sempre. Com `sessao`, só fecha essa. Uma oferta já anunciada
/// como cancelada sai sem mais nada.
fn close_pending(state: &ServerState, id: &str, session: Option<&str>) {
    let signal_value = {
        let mut map = state.in_progress.lock().unwrap();
        let Some(Phase::Pending(p)) = map.get(id) else { return };
        if session.is_some_and(|s| s != p.session) {
            return;
        }
        let (signal_value, announced) = (p.cancel.clone(), p.announced);
        map.remove(id);
        if announced {
            return;
        }
        signal_value
    };
    state.cancellables.remove(&signal_value);
    let cancelled = signal_value.load(std::sync::atomic::Ordering::Relaxed);
    let id = id.to_string();
    (state.listener)(if cancelled {
        Event::Cancelled { id }
    } else {
        Event::Failed { id, error: "quem enviava não chegou a mandar o ficheiro".into() }
    });
}

/// Reduz o nome recebido ao seu último componente.
///
/// O nome vem de outra máquina e nunca pode ser usado como caminho: `..` ou uma
/// barra à frente escreveriam fora da pasta de destino. Ficar só com o nome do
/// ficheiro fecha isso, nos dois sistemas — o `Path` do Windows trata `/` e `\`
/// como separadores, o do Unix só `/`, e nenhum dos dois deixa passar um `..`
/// inteiro.
fn safe_name(raw: &str) -> String {
    let base = std::path::Path::new(raw)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .filter(|n| !n.is_empty() && n != "." && n != "..")
        .unwrap_or_else(|| "recebido".into())
        // Nenhum sistema aceita o byte nulo num nome: a receção falharia sempre.
        .replace('\0', "_");

    // Só no Windows. Em Unix estes caracteres são legítimos e trocá-los seria
    // estragar nomes perfeitamente válidos.
    #[cfg(windows)]
    let base = acceptable_on_windows(&base);

    // `.parcial` é dos parciais, que vivem na mesma pasta: quem envia escolhe o
    // nome, e com este apagava o próprio ficheiro ou mexia no de outra
    // transferência.
    if base.to_ascii_lowercase().ends_with(PARTIAL_SUFFIX) {
        return format!("{base}_");
    }
    base
}

const PARTIAL_SUFFIX: &str = ".parcial";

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
fn acceptable_on_windows(name: &str) -> String {
    const FORBIDDEN_CHARS: &[char] = &['<', '>', ':', '"', '/', '\\', '|', '?', '*'];

    let clean: String = name
        .chars()
        .map(|c| {
            // Os de controlo também são recusados, e passam despercebidos.
            if FORBIDDEN_CHARS.contains(&c) || (c as u32) < 0x20 {
                '_'
            } else {
                c
            }
        })
        .collect();

    // Pontos e espaços no fim são silenciosamente removidos pelo Windows, o que
    // faria o ficheiro aparecer com outro nome do que aquele que se confirmou.
    let clean = clean.trim_end_matches(['.', ' ']);

    // Nomes de dispositivo herdados do MS-DOS. Continuam reservados, com ou sem
    // extensão: `CON.txt` é tão inutilizável como `CON`.
    const RESERVED: &[&str] = &[
        "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
        "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
    ];

    let root = clean.split('.').next().unwrap_or("");
    if RESERVED.iter().any(|r| root.eq_ignore_ascii_case(r)) {
        return format!("_{clean}");
    }

    if clean.is_empty() {
        return "recebido".into();
    }
    clean.to_string()
}

fn partial(state: &ServerState, id: &str) -> std::path::PathBuf {
    state.destination.join(format!("{id}{PARTIAL_SUFFIX}"))
}

/// O bastante para reconhecer um parcial que deixou de ser o que era.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Stamp {
    size: u64,
    altered: Option<std::time::SystemTime>,
    /// Dispositivo e inode, que denunciam a troca por outro ficheiro. No Windows
    /// não há forma portável de os saber.
    file: (u64, u64),
    /// A hora de mudança de estado, que muda a cada escrita e não se repõe sem
    /// privilégios, ao contrário da de alteração. Só em Unix.
    state: (i64, i64),
}

impl Stamp {
    fn from(m: &std::fs::Metadata) -> Self {
        #[cfg(unix)]
        let (file, state) = {
            use std::os::unix::fs::MetadataExt;
            ((m.dev(), m.ino()), (m.ctime(), m.ctime_nsec()))
        };
        #[cfg(not(unix))]
        let (file, state) = ((0, 0), (0, 0));
        Self { size: m.len(), altered: m.modified().ok(), file, state }
    }

    /// A do que está em `caminho`, sem seguir ligações; `None` se não há nada.
    fn read(path: &std::path::Path) -> std::io::Result<Option<Self>> {
        match std::fs::symlink_metadata(path) {
            Ok(m) => Ok(Some(Self::from(&m))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }
}

/// Quantos blocos, a contar do início, conferem com o manifesto.
fn good_chunks(mut reader: impl std::io::Read, manifest: &Manifest) -> std::io::Result<u32> {
    let mut buf = vec![0u8; manifest.chunk_size as usize];
    let mut good = 0;
    while let Some(size) = manifest.plain_len(good) {
        match reader.read_exact(&mut buf[..size]) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(e) => return Err(e),
        }
        if manifest.verify_chunk(good, &buf[..size]).is_err() {
            break;
        }
        good += 1;
    }
    Ok(good)
}

/// Deixa o parcial num estado de onde se pode continuar: só blocos que
/// conferem, e nada depois deles. Devolve quantos são.
///
/// Não se confia no que está em disco: uma queda de energia deixa meio bloco, e
/// o ficheiro pode ter sido alterado entretanto. Um ficheiro vazio não tem
/// blocos a receber, por isso o parcial é criado já aqui.
fn prepare_partial(path: &std::path::Path, manifest: &Manifest) -> std::io::Result<u32> {
    // Uma ligação simbólica no lugar do parcial faria cortar e escrever no alvo.
    if std::fs::symlink_metadata(path).is_ok_and(|m| !m.is_file()) {
        std::fs::remove_file(path)?;
    }
    let file = match std::fs::OpenOptions::new().read(true).write(true).open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            if manifest.size == 0 {
                std::fs::File::create(path)?;
            }
            return Ok(0);
        }
        Err(e) => return Err(e),
    };
    let good = good_chunks(&file, manifest)?;
    let bytes = (good as u64 * manifest.chunk_size as u64).min(manifest.size);
    if file.metadata()?.len() != bytes {
        file.set_len(bytes)?;
    }
    Ok(good)
}

/// O resultado de uma leitura do parcial, válido enquanto ele não mudar.
#[derive(Debug, Clone, Copy)]
struct Verified {
    stamp: Stamp,
    size: u64,
    chunk_size_of: u32,
    good: u32,
}

/// O que há no parcial, pronto a continuar.
struct Partial {
    good: u32,
    stamp: Option<Stamp>,
    /// Foi preciso lê-lo.
    parsed: bool,
    /// O que vale a pena lembrar para a próxima oferta.
    remember: Option<Verified>,
}

/// Como [`preparar_parcial`], sem reler o que já foi lido e não mudou desde
/// então: cada oferta custa uns quilobytes a quem a faz, e a leitura pode custar
/// gigabytes.
///
/// No Windows lê sempre: sem a hora de mudança de estado, um programa que repusesse
/// a de alteração passaria despercebido, e a publicação não volta a conferir.
fn verify_partial(
    path: &std::path::Path,
    manifest: &Manifest,
    previous: Option<Verified>,
) -> std::io::Result<Partial> {
    let before = Stamp::read(path)?;
    if let Some(v) = previous
        && Some(v.stamp) == before
        && v.size == manifest.size
        && v.chunk_size_of == manifest.chunk_size
    {
        return Ok(Partial { good: v.good, stamp: before, parsed: false, remember: previous });
    }
    let good = prepare_partial(path, manifest)?;
    let stamp = Stamp::read(path)?;
    // Só se lembra o que não mudou durante a própria leitura (nem por ela, que
    // corta o que não confere).
    let remember = stamp
        .filter(|m| cfg!(unix) && good > 0 && Some(*m) == before)
        .map(|stamp| Verified {
            stamp,
            size: manifest.size,
            chunk_size_of: manifest.chunk_size,
            good,
        });
    Ok(Partial { good, stamp, parsed: true, remember })
}

/// O nome a tentar na `n`-ésima vez: `foto.jpg`, `foto (1).jpg`, … Encurta o
/// nome se for preciso para caber no limite dos sistemas de ficheiros.
fn alternative_name(name: &str, n: u32) -> String {
    // 255 bytes é o limite comum.
    const LIMIT: usize = 255;
    let path = std::path::Path::new(name);
    let (mut root, mut extension) = match (path.file_stem(), path.extension()) {
        (Some(r), Some(e)) => (r.to_string_lossy().into_owned(), format!(".{}", e.to_string_lossy())),
        _ => (name.to_string(), String::new()),
    };
    // Uma «extensão» desmesurada é parte do nome.
    if extension.len() > 32 {
        root = name.to_string();
        extension.clear();
    }
    let suffix = if n == 0 { String::new() } else { format!(" ({n})") };
    let leftover = LIMIT - suffix.len() - extension.len();
    if root.len() > leftover {
        let mut end = leftover;
        while !root.is_char_boundary(end) {
            end -= 1;
        }
        root.truncate(end);
    }
    format!("{root}{suffix}{extension}")
}

/// Só um ficheiro normal: uma ligação simbólica, mesmo para um ficheiro com o
/// mesmo conteúdo, não conta (o alvo pode mudar depois, fora da pasta).
fn same_content(path: &std::path::Path, manifest: &Manifest) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.is_file() && m.len() == manifest.size)
        && std::fs::File::open(path)
            .and_then(|f| good_chunks(f, manifest))
            .is_ok_and(|n| n == manifest.expected_chunks())
}

/// Dá ao parcial completo um nome final **sem nunca substituir** um ficheiro.
///
/// Se o nome já existe com o mesmo conteúdo, fica esse e o parcial apaga-se; se
/// o conteúdo é outro, passa ao nome seguinte.
fn save_without_replacing(
    source_path: &std::path::Path,
    destination: &std::path::Path,
    manifest: &Manifest,
) -> std::io::Result<std::path::PathBuf> {
    // Em disco antes de aparecer com o nome final: um corte de energia não pode
    // deixar um ficheiro com nome de completo e conteúdo a meio. E nunca se
    // publica um parcial que não tenha o tamanho declarado.
    let partial = std::fs::OpenOptions::new().write(true).open(source_path)?;
    if partial.metadata()?.len() != manifest.size {
        return Err(std::io::Error::other("o parcial não tem o tamanho do ficheiro"));
    }
    partial.sync_all()?;
    drop(partial);

    let name = safe_name(&manifest.name);
    for n in 0..10_000 {
        let target = destination.join(alternative_name(&name, n));
        match publish_at(source_path, &target) {
            Ok(()) => {
                // A entrada nova em disco: sem isto, um corte de energia podia
                // desfazer a publicação depois de a anunciar.
                crate::disk::sync_dir(&target);
                return Ok(target);
            }
            // Qualquer coisa com esse nome, também uma ligação simbólica
            // quebrada (que `exists()` dava como livre e bloqueava o nome).
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                if same_content(&target, manifest) {
                    std::fs::remove_file(source_path)?;
                    crate::disk::sync_dir(&target);
                    return Ok(target);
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
fn publish_at(source_path: &std::path::Path, target: &std::path::Path) -> std::io::Result<()> {
    match std::fs::hard_link(source_path, target) {
        Ok(()) => return std::fs::remove_file(source_path),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => return Err(e),
        Err(_) => {}
    }
    std::fs::OpenOptions::new().write(true).create_new(true).open(target)?;
    std::fs::rename(source_path, target).inspect_err(|_| {
        let _ = std::fs::remove_file(target);
    })
}

/// Publica um de cada vez: dois ficheiros com o mesmo nome não podem disputar o
/// mesmo candidato (um marcador vazio pareceria um ficheiro vazio já recebido).
async fn publish(state: &ServerState, id: &str, manifest: &Manifest) -> Result<std::path::PathBuf> {
    let turn = state.publication.clone().lock_owned().await;
    let (source_path, destination, manifest) = (partial(state, id), state.destination.clone(), manifest.clone());
    let path = tokio::task::spawn_blocking(move || {
        let _turn = turn;
        save_without_replacing(&source_path, &destination, &manifest)
    })
    .await??;
    state.verified.lock().unwrap().remove(id);
    Ok(path)
}

async fn identity(State(e): State<Arc<ServerState>>) -> Json<pombo_correio_core::identity::PublicIdentity> {
    Json(e.me.public())
}

/// Confere e abre uma oferta até à decisão de a aceitar: tudo o que se faz
/// antes de reservar. Um erro aqui gasta do limite do endereço.
fn open_offer(state: &ServerState, offer: &Offer) -> Result<(Manifest, TransferKey, Option<String>), Rejected> {
    if offer.version != VERSION {
        return Err(rejection(Rejection::DifferentVersion));
    }

    // Autenticar antes de abrir seja o que for: a assinatura prova que o
    // manifesto vem mesmo de quem diz vir.
    offer
        .from
        .verify(&offer.sealed_manifest, &offer.signature)
        .map_err(|_| rejection(Rejection::InvalidSignature))?;

    let key = offer
        .envelope
        .open(&state.me)
        .map_err(|_| rejection(Rejection::NotForMe))?;

    let raw = open_manifest(&key, &offer.sealed_manifest)
        .map_err(|_| rejection(Rejection::InvalidManifest))?;
    let manifest: Manifest = serde_json::from_slice(&raw)
        .map_err(|_| rejection(Rejection::InvalidManifest))?;

    // Validar antes de alocar o que quer que seja com base nele.
    manifest
        .validate()
        .map_err(|_| rejection(Rejection::InvalidManifest))?;

    // Antes de reservar ou ler o que quer que seja: de um aparelho por aceitar
    // não fica nada à espera, só o pedido na janela.
    let previous_name = match (state.gatekeeper)(&offer.from) {
        Ok(Admission::Acceptance { previous_name }) => previous_name,
        Ok(Admission::NotYetAccepted) => {
            (state.listener)(Event::NotYetAccepted {
                from: offer.from.clone(),
                file: manifest.name.clone(),
                size: manifest.size,
            });
            return Err(rejection(Rejection::NotYetAccepted));
        }
        // Sem pergunta nem cartão: a família já decidiu.
        Ok(Admission::Revoked) => return Err(rejection(Rejection::Revoked)),
        Err(e) => {
            // Por exemplo, não conseguiu gravar a aceitação: quem envia só
            // sabe que falhou deste lado; o pormenor fica aqui.
            (state.listener)(Event::Failed { id: hex::encode(manifest.root), error: format!("{e:#}") });
            return Err(rejection(Rejection::Internal));
        }
    };
    Ok((manifest, key, previous_name))
}

/// Reserva uma ficha do limite por endereço antes de o pedido seguir (e antes
/// de se ler o corpo). Sem ficha: 503 `cheio`, com `Retry-After`.
async fn per_address(
    State(state): State<Arc<ServerState>>,
    ConnectInfo(who): ConnectInfo<std::net::SocketAddr>,
    request: axum::extract::Request,
    next_one: axum::middleware::Next,
) -> axum::response::Response {
    use axum::response::IntoResponse;
    if !state.limit.reserve(who.ip()) {
        let mut r = rejection(Rejection::Full).into_response();
        r.headers_mut().insert(axum::http::header::RETRY_AFTER, axum::http::HeaderValue::from_static("6"));
        return r;
    }
    next_one.run(request).await
}

async fn propose(
    State(state): State<Arc<ServerState>>,
    ConnectInfo(sender): ConnectInfo<std::net::SocketAddr>,
    Json(offer): Json<Offer>,
) -> Result<Json<Acceptance>, Rejected> {
    // A ficha reservada à entrada (`por_endereco`) volta se quem envia foi
    // aceite: só as recusas esvaziam o balde.
    let (manifest, key, previous_name) = open_offer(&state, &offer)?;
    state.limit.refund(sender.ip());

    let id = hex::encode(manifest.root);
    let standby = Standby::for_offer(&state, &id)?;

    // Numa tarefa própria: verificar um parcial grande demora, e se quem envia
    // desistir entretanto, a reserva só se larga quando o trabalho acabar.
    tokio::spawn(prepare(standby, offer, sender.ip(), manifest, key, previous_name))
        .await
        .map_err(|_| rejection(Rejection::Internal))?
        .map(Json)
}

/// A segunda metade da oferta, já com o identificador reservado.
async fn prepare(
    mut standby: Standby,
    offer: Offer,
    sender_ip: std::net::IpAddr,
    manifest: Manifest,
    key: TransferKey,
    previous_name: Option<String>,
) -> Result<Acceptance, Rejected> {
    let state = standby.state.clone();
    let id = standby.id.clone();
    let total = manifest.expected_chunks();

    let start = Instant::now();
    let path = partial(&state, &id);
    let previous = state.verified.lock().unwrap().get(&id).copied();
    let (found, manifest) = tokio::task::spawn_blocking(move || {
        Ok((verify_partial(&path, &manifest, previous)?, manifest))
    })
    .await
    .map_err(std::io::Error::other)
    .and_then(|r| r)
    .map_err(|e| {
        state.metrics.register_it("rececao_falhou", serde_json::json!({ "id": id, "erro": format!("não consegui verificar o que já tinha chegado: {e}") }));
        rejection(Rejection::Internal)
    })?;
    let Partial { good: already, stamp, parsed, remember } = found;
    {
        let mut verified = state.verified.lock().unwrap();
        match remember {
            Some(v) => verified.insert(id.clone(), v),
            None => verified.remove(&id),
        };
    }
    if parsed && already > 0 {
        state.metrics.register_it(
            "parcial_verificado",
            serde_json::json!({ "id": id, "blocos": already, "ms": start.elapsed().as_millis() as u64 }),
        );
    }

    // Se já cá está tudo não há sessão: não vai chegar nenhum `PUT`.
    let session = if already == total { String::new() } else { hex::encode(&offer.signature[..16]) };
    let cancel: crate::Cancel = Default::default();
    // Quem envia é quem pode mandar parar: a identidade que assinou a oferta.
    state.cancellables.enroll(Side::Reception, &id, &session, &offer.from, &cancel);
    standby.signal_value = Some(cancel.clone());

    (state.listener)(Event::Offer {
        id: id.clone(),
        session: session.clone(),
        from: offer.from.clone(),
        file: manifest.name.clone(),
        size: manifest.size,
        previous_name,
        resume: already,
        total,
    });

    // Já cá está tudo: publica-se agora, porque não vai chegar nenhum `PUT`.
    if already == total {
        let published = publish(&state, &id, &manifest).await;
        drop(standby);
        return match published {
            Ok(path) => {
                (state.listener)(Event::Received { id: id.clone(), path });
                Ok(Acceptance { version: VERSION, id, have: already, session })
            }
            Err(e) => {
                state.metrics.register_it("rececao_falhou", serde_json::json!({ "id": id, "erro": e.to_string() }));
                let error = texts::for_receiver(Rejection::NotSaved).to_string();
                (state.listener)(Event::Failed { id, error });
                Err(rejection(Rejection::NotSaved))
            }
        };
    }

    standby.pending(Proposal {
        session: session.clone(),
        have: already,
        stamp,
        manifest,
        key,
        reply_port: offer.reply_port,
        sender_ip,
        announced: false,
        cancel,
    });

    Ok(Acceptance { version: VERSION, id, have: already, session })
}

#[derive(serde::Deserialize)]
struct Request {
    #[serde(rename = "de")]
    from: u32,
    #[serde(default)]
    #[serde(rename = "sessao")]
    session: String,
}

#[derive(serde::Deserialize)]
struct Notice {
    #[serde(rename = "sessao")]
    session: String,
}

/// O outro lado de uma transferência avisa que a cancelou. Só vale assinado por
/// ele, e para esta sessão: aciona o sinal local — de um envio ou de uma
/// receção — e o resto trata-se sozinho no ciclo respetivo. Uma oferta ainda
/// sem blocos fecha-se logo.
async fn cancel_endpoint(
    State(state): State<Arc<ServerState>>,
    Path(id): Path<String>,
    Query(Notice { session }): Query<Notice>,
    Json(notice): Json<Cancellation>,
) -> Result<StatusCode, Rejected> {
    match state.cancellables.warned(&id, &session, &notice) {
        Warned::Stopped => close_pending(&state, &id, Some(&session)),
        Warned::Mismatch => return Err(rejection(Rejection::InvalidSignature)),
        // Já acabou: não há nada a parar.
        Warned::Nobody => {}
    }
    Ok(StatusCode::OK)
}

/// Um administrador convida este aparelho: confere-se e mostra-se; aceitar é
/// da pessoa. 202: entregue, por decidir.
async fn invitation(
    State(state): State<Arc<ServerState>>,
    Json(body): Json<crate::protocol::EncryptedList>,
) -> Result<StatusCode, Rejected> {
    // Quem convida ainda não é ninguém para este aparelho: a ficha reservada
    // à entrada não volta.
    // Decifrar e conferir cada ato da lista (até 16 MiB): fora do executor,
    // como a troca, para um convite grande não parar o servidor.
    let e = state.clone();
    let invitation = tokio::task::spawn_blocking(move || {
        let body = body.open(&e.me).ok_or(Rejection::NotForMe)?;
        crate::exchange::verify_invitation(&e.me.public(), &e.family, &body)
    })
    .await
    .map_err(|_| rejection(Rejection::Internal))?
    .map_err(rejection)?;
    (state.listener)(Event::Invitation(invitation));
    Ok(StatusCode::ACCEPTED)
}

/// Um membro troca listas: junta-se a dele e devolve-se a deste aparelho; 204
/// quando não há troca (sem família, outra, ou quem pede não é membro).
async fn exchange(
    State(state): State<Arc<ServerState>>,
    ConnectInfo(who): ConnectInfo<std::net::SocketAddr>,
    Json(body): Json<crate::protocol::EncryptedList>,
) -> Result<axum::response::Response, Rejected> {
    use axum::response::IntoResponse;
    // Decifra, junta, grava em disco e cifra a resposta: fora do executor.
    let e = state.clone();
    let reply = tokio::task::spawn_blocking(move || {
        let body = body.open(&e.me).ok_or(Rejection::NotForMe)?;
        let from = body.from.clone();
        match crate::exchange::serve_exchange(&e.me, &e.family, &body)? {
            Some(list) => list.encrypt(&from).map(Some).map_err(|_| Rejection::Internal),
            None => Ok(None),
        }
    })
    .await
    .map_err(|_| rejection(Rejection::Internal))?;
    // Só a troca entre membros (ou que acaba entre membros) devolve a ficha.
    if matches!(reply, Ok(Some(_))) {
        state.limit.refund(who.ip());
    }
    Ok(match reply.map_err(rejection)? {
        Some(list) => Json(list).into_response(),
        None => StatusCode::NO_CONTENT.into_response(),
    })
}

async fn chunks(
    State(state): State<Arc<ServerState>>,
    Path(id): Path<String>,
    Query(Request { from, session }): Query<Request>,
    ConnectInfo(sender): ConnectInfo<std::net::SocketAddr>,
    body: Body,
) -> Result<&'static str, Rejected> {
    // O botão carregado e o ciclo da oferta ainda sem o ver (só o vê de 100 em
    // 100 ms): anuncia-se aqui, e **antes** de responder. O 409 sai com quem
    // envia ainda a mandar o corpo, e a ligação pode cair-lhe antes de o ler;
    // com o aviso já entregue, o sinal dele está ligado e conclui «cancelado»
    // em vez de «falhou».
    let to_announce = matches!(
        state.in_progress.lock().unwrap().get(&id),
        Some(Phase::Pending(p)) if p.session == session && !p.announced && p.cancel.load(std::sync::atomic::Ordering::Relaxed)
    );
    if to_announce {
        announce_cancellation(&state, &id, &session).await;
    }
    let (standby, proposal) = Standby::for_chunks(&state, &id, &session)?;
    // Numa tarefa própria: se a ligação cair, o hyper larga este pedido, e a
    // receção tem de chegar na mesma ao seu fim e dizê-lo.
    tokio::spawn(receive(standby, proposal, from, sender.ip(), body))
        .await
        .map_err(|_| rejection(Rejection::Internal))?
}

/// Como acabou uma receção que não falhou.
enum End {
    Complete(std::path::PathBuf),
    Cancelled { chunks: u32 },
}

/// A **única saída** de uma receção: aconteça o que acontecer, o identificador
/// fica livre e a transferência fecha-se com um evento.
async fn receive(
    standby: Standby,
    proposal: Box<Proposal>,
    from: u32,
    sender_ip: std::net::IpAddr,
    body: Body,
) -> Result<&'static str, Rejected> {
    let state = standby.state.clone();
    let id = standby.id.clone();
    let end = receive_chunks(&state, &id, &proposal, from, body).await;
    drop(standby);

    match end {
        Ok(End::Complete(path)) => {
            (state.listener)(Event::Received { id, path });
            Ok("ok")
        }
        // O parcial fica em disco (retomar continua a valer). Avisa-se quem
        // envia por uma ligação nova, e devolve-se 409 — que ele reconhece —
        // para o caso de a resposta ainda lhe chegar apesar de estar a meio do
        // upload.
        Ok(End::Cancelled { chunks }) => {
            state.metrics.register_it("rececao_cancelada", serde_json::json!({ "id": id, "blocos": chunks }));
            // Só se quem envia tiver servidor (porta anunciada na oferta).
            if proposal.reply_port != 0 {
                let base = format!("http://{}", std::net::SocketAddr::new(sender_ip, proposal.reply_port));
                let notice = sign_cancellation(&state.me, Side::Reception, &id, &proposal.session);
                crate::notify_cancellation(&base, &id, &proposal.session, &notice).await;
            }
            (state.listener)(Event::Cancelled { id });
            Err(rejection(Rejection::Cancelled))
        }
        Err(e) => {
            state.metrics.register_it("rececao_falhou", serde_json::json!({ "id": id, "erro": format!("{e:#}") }));
            let code = code_of(&e);
            (state.listener)(Event::Failed { id, error: texts::for_receiver(code).into() });
            Err(rejection(code))
        }
    }
}


async fn receive_chunks(
    state: &ServerState,
    id: &str,
    proposal: &Proposal,
    from: u32,
    body: Body,
) -> Result<End> {
    let Proposal { have: already, stamp, manifest, key, cancel, .. } = proposal;

    if from != *already {
        return Err(anyhow::Error::new(Rejection::OutOfOrder).context(format!("pediu o bloco {from}, tenho {already}")));
    }

    // A oferta verificou o que estava em disco e prometeu `ja` blocos. Se isso
    // mudou entretanto (limpeza, antivírus, outro programa), escrever a seguir
    // publicaria um ficheiro errado. Quem envia volta a oferecer, e o que houver
    // é verificado de novo.
    let path = partial(state, id);
    if Stamp::read(&path).context(Rejection::NotSaved)? != *stamp {
        bail!(Rejection::Changed);
    }
    // Nunca se recria o que existia, nem se abre o que apareceu entretanto.
    let mut file = tokio::fs::OpenOptions::new()
        .write(true)
        .create_new(stamp.is_none())
        .open(&path)
        .await
        .context(Rejection::NotSaved)?;
    // No sítio do bloco `de`, e não no fim que o ficheiro tiver.
    let start = (from as u64 * manifest.chunk_size as u64).min(manifest.size);
    file.seek(std::io::SeekFrom::Start(start)).await.context(Rejection::NotSaved)?;

    let total = manifest.expected_chunks();
    let mut index = from;
    let mut stream = body.into_data_stream();
    let mut leftover: Vec<u8> = Vec::new();
    let mut moved: u64 = 0;
    // Mesma cadência do lado que envia, e pela mesma razão: um evento por bloco
    // inundaria o IPC e o débito mostrado ficaria para trás do real.
    let mut last_event = std::time::Instant::now();
    let mut bytes_at_last_event: u64 = 0;

    // Diagnóstico: tempo por fase, e uma amostra por segundo com a repartição
    // acumulada. É isto que diz onde a velocidade se perde.
    let beginning = std::time::Instant::now();
    let mut phases = Phases::default();
    let mut last_sample = std::time::Instant::now();
    state.metrics.register_it(
        "rececao_inicio",
        serde_json::json!({ "id": id, "ficheiro": manifest.name, "tamanho": manifest.size, "de_bloco": from, "total_blocos": total }),
    );

    let cancelled = std::sync::atomic::Ordering::Relaxed;
    'blocos: while index < total {
        // Cancelado localmente (a interface carregou em cancelar) ou por aviso
        // de quem envia (o endpoint /cancelar acionou o mesmo sinal).
        if cancel.load(cancelled) {
            break 'blocos;
        }

        let expected = manifest.plain_len(index).context("índice fora do manifesto")? + SEAL_OVERHEAD;

        // Encher até ter um bloco selado inteiro. O fluxo chega em pedaços de
        // tamanho arbitrário, que não coincidem com as fronteiras dos blocos.
        // O tempo aqui é "rede", mas inclui esperar que o outro lado envie — se
        // domina, o gargalo pode ser a ligação ou o emissor, não este disco.
        let t_network = std::time::Instant::now();
        let mut last_piece = Instant::now();
        while leftover.len() < expected {
            if cancel.load(cancelled) {
                break 'blocos;
            }
            // Em fatias curtas, para o cancelamento não esperar pelo prazo.
            let slice = Duration::from_millis(100).min(state.deadlines.inactivity);
            match tokio::time::timeout(slice, stream.next()).await {
                Err(_) if last_piece.elapsed() >= state.deadlines.inactivity => bail!(Rejection::WentSilent),
                Err(_) => {}
                Ok(Some(Ok(piece))) => {
                    leftover.extend_from_slice(&piece);
                    last_piece = Instant::now();
                }
                Ok(Some(Err(_)) | None) => {
                    // O fluxo acabou antes de tempo. Pode ser um cancelamento de
                    // quem envia cujo aviso ainda vem a caminho — dá-se uma folga
                    // a ver se o sinal chega. 2 s cobre um aviso atrasado por
                    // carga; num cancelamento real chega em milissegundos.
                    for _ in 0..20 {
                        if cancel.load(cancelled) {
                            break 'blocos;
                        }
                        tokio::time::sleep(Duration::from_millis(100)).await;
                    }
                    bail!(Rejection::Dropped);
                }
            }
        }
        phases.network += t_network.elapsed();

        let sealed: Vec<u8> = leftover.drain(..expected).collect();
        let plain = time_it(&mut phases.decrypts, || open_chunk(key, index, &sealed))
            .context(Rejection::Mismatch)?;
        time_it(&mut phases.verifies, || manifest.verify_chunk(index, &plain))
            .context(Rejection::Mismatch)?;

        let t_disk = std::time::Instant::now();
        file.write_all(&plain).await.context(Rejection::NotSaved)?;
        phases.disk += t_disk.elapsed();

        index += 1;
        moved += plain.len() as u64;

        if index >= total || last_event.elapsed().as_millis() >= 100 {
            let dt = last_event.elapsed().as_secs_f64();
            let bytes_per_sec = if dt > 0.0 { (moved - bytes_at_last_event) as f64 / dt } else { 0.0 };
            last_event = std::time::Instant::now();
            bytes_at_last_event = moved;
            (state.listener)(Event::Progress {
                id: id.to_string(),
                done: index,
                total,
                bytes: moved,
                bytes_per_sec,
            });
        }

        if last_sample.elapsed().as_secs_f64() >= 1.0 {
            last_sample = std::time::Instant::now();
            let s = beginning.elapsed().as_secs_f64();
            let mut sample = phases.json();
            sample["blocos"] = index.into();
            sample["bytes"] = moved.into();
            sample["mb_por_s"] = (moved as f64 / 1e6 / s.max(1e-9)).into();
            state.metrics.register_it("rececao_amostra", sample);
        }
    }

    file.flush().await.context(Rejection::NotSaved)?;
    let written = Stamp::from(&file.metadata().await.context(Rejection::NotSaved)?);
    drop(file);

    // Saiu do ciclo sem chegar ao fim: foi cancelamento.
    if index < total {
        return Ok(End::Cancelled { chunks: index });
    }

    // O que se vai publicar é o que está no caminho: tem de ser o ficheiro onde
    // se escreveu, inteiro.
    let no_disk = Stamp::read(&path).context(Rejection::NotSaved)?;
    if !no_disk.is_some_and(|m| m.file == written.file && m.size == manifest.size) {
        bail!(Rejection::Changed);
    }

    let final_ = publish(state, id, manifest).await.context(Rejection::NotSaved)?;

    let s = beginning.elapsed().as_secs_f64();
    let mut summary = phases.json();
    summary["id"] = id.into();
    summary["bytes"] = moved.into();
    summary["segundos"] = s.into();
    summary["mb_por_s"] = (moved as f64 / 1e6 / s.max(1e-9)).into();
    state.metrics.register_it("rececao_fim", summary);

    Ok(End::Complete(final_))
}

pub async fn serve(
    me: Identity,
    destination: std::path::PathBuf,
    gatekeeper: Gatekeeper,
    port: u16,
    listener: Listener,
    cancellables: Cancellables,
    metrics: Metrics,
) -> Result<()> {
    serve_in_family(me, destination, gatekeeper, port, listener, cancellables, metrics, Arc::new(crate::family::Family::none()))
        .await
}

/// Como [`servir`], numa família: atende convites e trocas de listas.
#[allow(clippy::too_many_arguments)]
pub async fn serve_in_family(
    me: Identity,
    destination: std::path::PathBuf,
    gatekeeper: Gatekeeper,
    port: u16,
    listener: Listener,
    cancellables: Cancellables,
    metrics: Metrics,
    family: Arc<crate::family::Family>,
) -> Result<()> {
    serve_with_deadlines(me, destination, gatekeeper, port, listener, cancellables, metrics, Deadlines::default(), family).await
}

/// Como [`servir`], com os prazos escolhidos por quem chama.
#[allow(clippy::too_many_arguments)]
pub async fn serve_with_deadlines(
    me: Identity,
    destination: std::path::PathBuf,
    gatekeeper: Gatekeeper,
    port: u16,
    listener: Listener,
    cancellables: Cancellables,
    metrics: Metrics,
    deadlines: Deadlines,
    family: Arc<crate::family::Family>,
) -> Result<()> {
    tokio::fs::create_dir_all(&destination).await?;

    let state = Arc::new(ServerState {
        me,
        destination: destination.clone(),
        in_progress: Default::default(),
        publication: Default::default(),
        verified: Default::default(),
        gatekeeper,
        cancellables,
        metrics,
        listener: listener.clone(),
        deadlines,
        family,
        limit: Default::default(),
    });

    // O limite por endereço admite à entrada, antes de ler o corpo.
    let limited = || axum::middleware::from_fn_with_state(state.clone(), per_address);
    let app = Router::new()
        .route("/identidade", get(identity))
        .route("/transferencia", post(propose).layer(DefaultBodyLimit::max(OFFER_LIMIT)).layer(limited()))
        .route("/transferencia/{id}/blocos", put(chunks))
        .route("/cancelar/{id}", post(cancel_endpoint))
        .route(
            "/familia/convite",
            post(invitation).layer(DefaultBodyLimit::max(crate::exchange::DELIVERY_LIMIT)).layer(limited()),
        )
        .route(
            "/familia/troca",
            post(exchange).layer(DefaultBodyLimit::max(crate::exchange::DELIVERY_LIMIT)).layer(limited()),
        )
        .with_state(state.clone());

    let tcp_listener = tokio::net::TcpListener::bind(("0.0.0.0", port))
        .await
        .with_context(|| format!("não consegui escutar na porta {port} — já está em uso?"))?;
    let real_port = tcp_listener.local_addr()?.port();

    // Falhar a anunciar não é motivo para não receber: numa rede que bloqueie
    // multicast, escrever o endereço à mão continua a funcionar.
    let announcement = crate::discovery::announce(&state.me.public(), real_port).ok();

    listener(Event::Listening {
        port: real_port,
        announced: announcement.is_some(),
    });
    let _announcement = announcement;

    // `into_make_service_with_connect_info` para o `blocos` saber o endereço de
    // quem envia, e assim o poder avisar num cancelamento.
    axum::serve(
        tcp_listener,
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
    fn each_code_has_its_status_and_the_body_only_carries_the_code() {
        let table = [
            (Rejection::DifferentVersion, 426),
            (Rejection::InvalidSignature, 403),
            (Rejection::NotForMe, 403),
            (Rejection::Revoked, 403),
            (Rejection::NotYetAccepted, 401),
            (Rejection::Busy, 423),
            (Rejection::Full, 503),
            (Rejection::Cancelled, 409),
            (Rejection::AlreadyInFamily, 409),
            (Rejection::NotSaved, 500),
            (Rejection::Internal, 500),
            (Rejection::InvalidManifest, 400),
            (Rejection::Unknown, 400),
            (Rejection::Changed, 400),
            (Rejection::Mismatch, 400),
            (Rejection::OutOfOrder, 400),
            (Rejection::Dropped, 400),
            (Rejection::WentSilent, 400),
        ];
        for (code, state) in table {
            let (s, Json(body)) = rejection(code);
            assert_eq!(s.as_u16(), state, "{code:?}");
            assert_eq!(serde_json::to_value(&body).unwrap(), serde_json::json!({ "codigo": code }));
        }
    }

    /// Uma ligação simbólica quebrada com o nome final é um nome tomado: passa
    /// ao seguinte, em vez de falhar para sempre (receber-7). E o que se
    /// publica é o conteúdo, não um marcador vazio.
    #[cfg(unix)]
    #[test]
    fn a_broken_link_at_the_name_moves_to_the_next() {
        let d = std::env::temp_dir().join(format!("pombo-publicar-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let content = vec![7u8; 3000];
        let manifest = Manifest::from_reader("foto.jpg", std::io::Cursor::new(content.clone())).unwrap();
        std::os::unix::fs::symlink(d.join("nao-existe"), d.join("foto.jpg")).unwrap();
        let source_path = d.join("x.parcial");
        std::fs::write(&source_path, &content).unwrap();
        let published = save_without_replacing(&source_path, &d, &manifest).unwrap();
        assert_eq!(published, d.join("foto (1).jpg"));
        assert_eq!(std::fs::read(&published).unwrap(), content);
        assert!(!source_path.exists());
        assert!(std::fs::symlink_metadata(d.join("foto.jpg")).unwrap().file_type().is_symlink(), "não se mexe no que lá estava");
        // O mesmo ficheiro outra vez: fica o que já lá está.
        std::fs::write(&source_path, &content).unwrap();
        assert_eq!(save_without_replacing(&source_path, &d, &manifest).unwrap(), published);
        assert!(!source_path.exists());
        // Uma ligação válida, para um ficheiro com o mesmo conteúdo, também
        // não serve de nome final: passa ao seguinte.
        std::fs::write(d.join("fora.jpg"), &content).unwrap();
        std::os::unix::fs::symlink(d.join("fora.jpg"), d.join("outra.jpg")).unwrap();
        let manifest = Manifest::from_reader("outra.jpg", std::io::Cursor::new(content.clone())).unwrap();
        std::fs::write(&source_path, &content).unwrap();
        let published = save_without_replacing(&source_path, &d, &manifest).unwrap();
        assert_eq!(published, d.join("outra (1).jpg"));
        assert!(std::fs::symlink_metadata(&published).unwrap().is_file());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_code_survives_context_above_and_below() {
        let io = || Err::<(), _>(std::io::Error::other("disco cheio"));
        assert_eq!(code_of(&io().context(Rejection::NotSaved).unwrap_err()), Rejection::NotSaved);
        let outsider = anyhow::Error::new(Rejection::OutOfOrder).context("pediu o bloco 3");
        assert_eq!(code_of(&outsider), Rejection::OutOfOrder);
        assert_eq!(code_of(&anyhow::anyhow!("outra coisa")), Rejection::Internal);
    }

    #[test]
    fn name_is_reduced_to_the_last_component() {
        assert_eq!(safe_name("ferias.mp4"), "ferias.mp4");
        assert_eq!(safe_name("com espaços.mkv"), "com espaços.mkv");
    }

    #[test]
    fn path_traversal_is_neutralized() {
        // O nome vem de outra máquina; sem isto escrevia fora da pasta.
        assert_eq!(safe_name("/etc/passwd"), "passwd");
        assert_eq!(safe_name("../../../etc/passwd"), "passwd");
        assert_eq!(safe_name(".."), "recebido");
        assert_eq!(safe_name("/"), "recebido");
        assert_eq!(safe_name(""), "recebido");
    }

    #[test]
    fn a_linux_timestamp_becomes_writable_on_windows() {
        // O caso real: nomes assim saem de gravadores de ecrã em Linux e
        // Android, e o Windows recusa-os ao gravar.
        assert_eq!(
            acceptable_on_windows("2026-06-22 23:04:58.mkv"),
            "2026-06-22 23_04_58.mkv"
        );
    }

    #[test]
    fn characters_forbidden_on_windows_are_replaced() {
        assert_eq!(acceptable_on_windows(r#"a<b>c:d"e|f?g*h"#), "a_b_c_d_e_f_g_h");
        assert_eq!(acceptable_on_windows("com\u{1}controlo"), "com_controlo");
    }

    #[test]
    fn trailing_dot_or_space_is_removed() {
        // O Windows removia-os em silêncio, e o ficheiro ficava com um nome
        // diferente daquele que se confirmou na oferta.
        assert_eq!(acceptable_on_windows("nota."), "nota");
        assert_eq!(acceptable_on_windows("nota "), "nota");
    }

    #[test]
    fn ms_dos_device_names_are_avoided() {
        // Continuam reservados, com ou sem extensão.
        assert_eq!(acceptable_on_windows("CON"), "_CON");
        assert_eq!(acceptable_on_windows("con.txt"), "_con.txt");
        assert_eq!(acceptable_on_windows("COM1.log"), "_COM1.log");
        assert_eq!(acceptable_on_windows("console.txt"), "console.txt");
    }

    #[test]
    fn alternative_names_keep_the_extension_and_fit_the_limit() {
        assert_eq!(alternative_name("foto.jpg", 0), "foto.jpg");
        assert_eq!(alternative_name("foto.jpg", 2), "foto (2).jpg");
        assert_eq!(alternative_name(".bashrc", 1), ".bashrc (1)");
        assert_eq!(alternative_name("LEIAME", 1), "LEIAME (1)");
        let long = format!("{}.mkv", "á".repeat(130));
        let short = alternative_name(&long, 7);
        assert!(short.len() <= 255 && short.ends_with(" (7).mkv"), "{short}");
    }

    proptest::proptest! {
        /// O nome vem de outra máquina: venha o que vier, o que se grava é um
        /// só componente, utilizável e dentro do limite.
        #[test]
        fn any_received_name_gives_a_file_inside_the_folder(
            raw in proptest::prop_oneof![
                "\\PC*",
                ".{0,400}",
                r"(\.\.|/|\\|\x00|\n| |\.|a|á){0,300}",
            ],
            n in 0u32..10_000,
        ) {
            let name = alternative_name(&safe_name(&raw), n);
            proptest::prop_assert!(!name.is_empty() && name.len() <= 255, "{name:?}");
            proptest::prop_assert!(!name.contains('\0'), "{name:?}");
            let components: Vec<_> = std::path::Path::new(&name).components().collect();
            proptest::prop_assert!(
                matches!(components[..], [std::path::Component::Normal(c)] if c == name.as_str()),
                "{name:?} → {components:?}"
            );
        }
    }

    #[test]
    fn a_read_error_does_not_pass_for_end_of_partial() {
        // Tratá-lo como fim faria truncar blocos bons.
        struct Broken;
        impl std::io::Read for Broken {
            fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
                Err(std::io::Error::other("setor ilegível"))
            }
        }
        assert!(good_chunks(Broken, &Manifest::from_bytes("f", b"ola")).is_err());
    }

    #[test]
    fn an_oversized_extension_counts_as_part_of_the_name() {
        let fair = format!("f.{}", "x".repeat(31));
        assert_eq!(alternative_name(&fair, 1), format!("f (1).{}", "x".repeat(31)));
        let oversized = format!("f.{}", "x".repeat(32));
        assert_eq!(alternative_name(&oversized, 1), format!("{oversized} (1)"));
    }

    #[test]
    fn a_name_that_vanishes_entirely_has_a_fallback() {
        assert_eq!(acceptable_on_windows("..."), "recebido");
    }
}
