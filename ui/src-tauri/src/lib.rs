//! Ponte entre a interface e a camada de rede.
//!
//! **Os bytes dos ficheiros nunca passam por aqui.** O IPC do Tauri serializa
//! tudo para JSON e colapsa com cargas grandes; um ficheiro de 4 GB a atravessar
//! esta fronteira seria 4 GB de texto. O Rust é dono do ficheiro do princípio ao
//! fim, e para a WebView só vão acontecimentos: nomes, tamanhos, contagens.
//!
//! Esta regra é arquitetural, não uma otimização.

use std::sync::Arc;

mod family;

use pombo_correio_core::identity::{Identity, PublicIdentity};
use pombo_correio_net::{
    Cancel, Cancellables, Event, Metrics, discovery,
    trusted::Trusted,
    destinations::{Destinations, ToConfirm},
    send::{self, NotYetAccepted},
    device_name, receive, exchange,
};
use serde::{Deserialize, Serialize};
use tauri::{Emitter, Manager};

/// Nome do acontecimento na WebView. Um só canal: a interface junta envios e
/// receções no mesmo painel.
const CHANNEL: &str = "pombo";

use pombo_correio_net::DEFAULT_PORT as PORT;

struct State {
    me: Identity,
    /// Sinais de cancelamento de tudo o que está a decorrer. Partilhado com o
    /// servidor de receção, que é quem ouve os avisos do outro lado.
    cancellables: Cancellables,
    /// O sinal de cada envio a decorrer, pela chave do cartão.
    sends: std::sync::Mutex<std::collections::HashMap<String, Cancel>>,
    /// Registo de métricas, partilhado com o servidor e com cada envio.
    metrics: Metrics,
    reception: ReceptionState,
    /// Para quem já se confirmou o número de segurança.
    destinations: Arc<Destinations>,
    /// Envios parados à espera de uma pessoa.
    waits: std::sync::Mutex<Waits>,
    /// De quem este aparelho recebe.
    trusted: Arc<Trusted>,
    /// Aparelhos que quiseram enviar e esperam que a pessoa decida.
    requests: Requests,
}

/// Mais pedidos de aceitação à espera do que isto, e os seguintes ignoram-se até
/// a pessoa decidir alguns: um aparelho estranho na rede não enche a janela.
const MAX_REQUESTS: usize = 32;

/// Pela impressão digital em hexadecimal: um pedido por aparelho, por muito que
/// ele insista. Guarda-se o aviso dado à janela, para o repetir se ela
/// recarregar.
type Requests = Arc<std::sync::Mutex<std::collections::HashMap<String, (PublicIdentity, ToInterface)>>>;

/// Envios parados à espera de uma pessoa — de quem envia comparar o número do
/// destino, ou de o destino aceitar este aparelho —, **um por destino**: dois
/// envios para o mesmo destino desconhecido dão um só cartão, e confirmá-lo
/// retoma os dois. Ficam com os ficheiros já escolhidos (no Android não se volta
/// a abrir o seletor) e com o aviso dado à janela, para o repetir se ela
/// recarregar.
#[derive(Default)]
struct Waits {
    /// Impressão digital do destino → espera.
    per_destination: std::collections::HashMap<String, Wait>,
}

struct Wait {
    key: String,
    sources: Vec<Box<dyn pombo_correio_net::Source>>,
    address: std::net::SocketAddr,
    notice: ToInterface,
}

/// Porque é que um envio parou à espera de uma pessoa.
enum Reason<'a> {
    Confirm(&'a ToConfirm),
    Acceptance(&'a NotYetAccepted),
}

impl Reason<'_> {
    fn from<'e>(e: &'e (dyn std::error::Error + Send + Sync + 'static)) -> Option<Reason<'e>> {
        e.downcast_ref::<ToConfirm>()
            .map(Reason::Confirm)
            .or_else(|| e.downcast_ref::<NotYetAccepted>().map(Reason::Acceptance))
    }

    fn destination(&self) -> &PublicIdentity {
        match self {
            Reason::Confirm(p) => &p.who,
            Reason::Acceptance(p) => &p.destination,
        }
    }

    fn notice(&self, key: &str, me: &PublicIdentity) -> ToInterface {
        match self {
            Reason::Confirm(p) => ToInterface::ToConfirm {
                key: key.into(),
                name: displayable(&p.who.label),
                safety_number: p.who.safety_number(),
                changed: p.changed,
            },
            Reason::Acceptance(p) => ToInterface::AwaitingAcceptance {
                key: key.into(),
                name: displayable(&p.destination.label),
                my_number: me.safety_number(),
            },
        }
    }
}

impl Waits {
    /// Põe `fontes` à espera, juntas às que já esperassem pelo mesmo destino.
    /// Devolve o aviso a dar à janela: o motivo pode ter mudado (comparado o
    /// número, falta agora ser aceite), mas a chave fica a mesma.
    fn keep(
        &mut self,
        reason: &Reason,
        me: &PublicIdentity,
        sources: Vec<Box<dyn pombo_correio_net::Source>>,
        address: std::net::SocketAddr,
    ) -> ToInterface {
        let fingerprint = pombo_correio_net::trusted::fingerprint(reason.destination());
        let wait = self.per_destination.entry(fingerprint.clone()).or_insert_with(|| Wait {
            key: format!("espera-{fingerprint}"),
            sources: Vec::new(),
            address,
            notice: ToInterface::Reception(Reception::Starting),
        });
        wait.sources.extend(sources);
        wait.address = address;
        wait.notice = reason.notice(&wait.key, me);
        wait.notice.clone()
    }

    /// Tira a espera desta chave, com todos os ficheiros.
    fn take_out(&mut self, key: &str) -> Option<Wait> {
        let fingerprint = self.per_destination.iter().find(|(_, e)| e.key == key)?.0.clone();
        self.per_destination.remove(&fingerprint)
    }

    fn notices(&self) -> impl Iterator<Item = ToInterface> + '_ {
        self.per_destination.values().map(|e| e.notice.clone())
    }
}

/// Como está a receção. Guarda-se, e não só se anuncia: o servidor arranca com a
/// aplicação, muitas vezes antes de a janela estar a ouvir.
#[derive(Serialize, Clone, Default, Debug, PartialEq)]
#[serde(tag = "estado", rename_all = "snake_case")]
enum Reception {
    #[default]
    #[serde(rename = "a_arrancar")]
    Starting,
    #[serde(rename = "a_escuta")]
    Listening { #[serde(rename = "porta")] port: u16, #[serde(rename = "anunciado")] announced: bool },
    #[serde(rename = "falhou")]
    Failed { #[serde(rename = "erro")] error: String },
}

type ReceptionState = Arc<std::sync::Mutex<Reception>>;

/// Guarda o novo estado e devolve o aviso a dar à janela.
fn record(saved: &ReceptionState, new: Reception) -> ToInterface {
    *saved.lock().unwrap() = new.clone();
    ToInterface::Reception(new)
}

#[tauri::command]
fn reception_state(state: tauri::State<'_, State>) -> Reception {
    state.reception.lock().unwrap().clone()
}

/// Como a interface vê este dispositivo.
#[derive(Serialize)]
struct Me {
    #[serde(rename = "nome")]
    name: String,
    #[serde(rename = "numero_seguranca")]
    safety_number: String,
}

/// Como a interface vê um dispositivo encontrado na rede.
///
/// Também volta para cá tal e qual quando se envia: é o que permite aproveitar
/// o endereço já descoberto em vez de o procurar de novo.
#[derive(Serialize, Deserialize)]
pub(crate) struct Neighbor {
    #[serde(rename = "nome")]
    name: String,
    #[serde(rename = "endereco")]
    address: String,
    #[serde(rename = "impressao")]
    fingerprint: Option<String>,
}

/// Cópia da identidade, para levar a uma tarefa em segundo plano.
///
#[tauri::command]
fn identity(state: tauri::State<'_, State>) -> Me {
    Me {
        name: state.me.label.clone(),
        safety_number: state.me.public().safety_number(),
    }
}

/// Procura na rede local. Demora alguns segundos, por isso sai da thread da
/// interface — senão a janela congelava enquanto procura.
#[tauri::command]
async fn devices(state: tauri::State<'_, State>) -> Result<Vec<Neighbor>, String> {
    // Sem a própria impressão digital não se filtra o próprio dispositivo, que
    // também se anuncia na rede.
    let fp = discovery::short_fingerprint(&state.me.public());
    tokio::task::spawn_blocking(move || {
        discovery::search(std::time::Duration::from_secs(3), Some(&fp))
    })
        .await
        .map_err(|e| e.to_string())?
        .map(|v| {
            v.into_iter()
                .map(|d| Neighbor {
                    name: d.name,
                    address: d.address.to_string(),
                    fingerprint: d.fingerprint,
                })
                .collect()
        })
        .map_err(|e| e.to_string())
}

/// Para onde enviar, partindo do que a interface já tinha na lista.
///
/// O endereço vem como dica e confirma-se num instante; só se não servir é que
/// se procura. Sem isto pagava-se a janela inteira da descoberta antes de cada
/// envio — e no Android antes mesmo de o seletor de ficheiros abrir.
pub(crate) async fn address_of(app: &tauri::AppHandle, destination: &Neighbor) -> Result<std::net::SocketAddr, String> {
    let fp = discovery::short_fingerprint(&app.state::<State>().me.public());
    discovery::resolve_with_hint(
        destination.address.parse().ok(),
        &destination.name,
        destination.fingerprint.as_deref(),
        PORT,
        Some(&fp),
    )
    .await
    .map_err(|e| e.to_string())
}

/// O que dizer quando o Android vai alterar algum destes ficheiros: sem a
/// permissão de localização de multimédia, apaga as coordenadas das fotos e dos
/// vídeos que a app lê.
///
/// Compilado em toda a parte para a regra ter teste onde é cómodo corrê-lo.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
fn location_alert(no_permission: bool, names: &[String]) -> Option<String> {
    const MULTIMEDIA: &[&str] = &[
        "jpg", "jpeg", "png", "webp", "heic", "heif", "avif", "tif", "tiff", "dng", "mp4", "m4v",
        "mov", "3gp", "mkv", "webm",
    ];
    let affected = names.iter().any(|n| {
        std::path::Path::new(n)
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| MULTIMEDIA.iter().any(|m| e.eq_ignore_ascii_case(m)))
    });
    (no_permission && affected).then(|| {
        "O Android vai retirar a localização destas fotos ou vídeos, por isso não chegam \
         iguais ao original. Para irem completos, permite «Fotos e vídeos» nas definições \
         da app e envia de novo."
            .into()
    })
}

/// Põe ficheiros a caminho do destino e devolve logo; o resto conta-se por
/// acontecimentos, para a interface não ficar presa à espera.
///
/// **Um de cada vez, de propósito:** em paralelo dividiriam a mesma rede e
/// acabariam todos mais tarde. Cada um leva o seu sinal de cancelamento, para o
/// botão de um não parar os outros.
///
/// Se o destino ainda não foi confirmado, nada sai: o envio fica pendente e a
/// janela recebe o número para comparar. `confirmar` é o número que a pessoa
/// disse ser igual; confere-se dentro do envio, com a identidade que o destino
/// apresentar então.
fn dispatch(
    app: &tauri::AppHandle,
    sources: Vec<Box<dyn pombo_correio_net::Source>>,
    address: std::net::SocketAddr,
    confirm: Option<String>,
) {
    let me = app.state::<State>().me.clone();
    let metrics = app.state::<State>().metrics.clone();
    let destinations = app.state::<State>().destinations.clone();
    let app = app.clone();

    #[cfg(target_os = "android")]
    {
        let no_permission = app
            .path()
            .app_data_dir()
            .is_ok_and(|d| d.join("sem-localizacao").exists());
        let names: Vec<String> = sources.iter().map(|f| f.name()).collect();
        if let Some(text) = location_alert(no_permission, &names) {
            let _ = app.emit(CHANNEL, ToInterface::Alert { text });
        }
    }

    tauri::async_runtime::spawn(async move {
        let seen: std::sync::Mutex<Option<PublicIdentity>> = Default::default();
        let gatekeeper = |who: &PublicIdentity| {
            *seen.lock().unwrap() = Some(who.clone());
            destinations.verify(who, confirm.as_deref())
        };
        let mut sent = false;
        let mut queue = sources.into_iter();
        while let Some(source) = queue.next() {
            let cancel: Cancel = Default::default();
            let key = send_key();
            let state = app.state::<State>();
            state.sends.lock().unwrap().insert(key.clone(), cancel.clone());
            let listener = state
                .cancellables
                .follow_send(cancel.clone(), send_listener(app.clone(), key.clone()));
            // A app corre servidor na PORTA, por isso quem recebe pode avisá-la
            // de um cancelamento por esse endereço.
            let outgoing = send::send_source(
                &me,
                source.as_ref(),
                address,
                listener.clone(),
                cancel,
                &metrics,
                PORT,
                &gatekeeper,
            )
            .await;
            app.state::<State>().sends.lock().unwrap().remove(&key);
            match &outgoing {
                Err(e) if let Some(reason) = Reason::from(e.as_ref()) => {
                    // Este e os que vinham a seguir esperam pela pessoa.
                    let sources = std::iter::once(source).chain(queue).collect();
                    let state = app.state::<State>();
                    let notice = state.waits.lock().unwrap().keep(&reason, &me.public(), sources, address);
                    let _ = app.emit(CHANNEL, notice);
                    return;
                }
                // Só chega aqui um erro anterior ao envio propriamente dito —
                // ligar ou abrir a origem. A partir do aceite, o próprio
                // `enviar` fecha a transferência por evento.
                Err(e) => listener(Event::Failed { id: String::new(), error: e.to_string() }),
                Ok(d) => sent |= *d == send::Outcome::Sent,
            }
        }
        // Depois dos envios, troca-se a lista da família (uma vez por lote).
        let who = seen.lock().unwrap().clone();
        if sent && let Some(who) = who {
            let state = app.state::<family::FamilyState>();
            if let Err(e) = exchange::exchange(&me, &state.family, &state.admin(), address, &who).await {
                eprintln!("A troca da lista da família falhou: {e:#}");
            }
        }
    });
}

/// Envia um ficheiro escolhido pelo diálogo do desktop.
#[tauri::command]
async fn send_file(
    app: tauri::AppHandle,
    file: std::path::PathBuf,
    destination: Neighbor,
) -> Result<(), String> {
    let address = address_of(&app, &destination).await?;
    dispatch(&app, vec![Box::new(pombo_correio_net::PathSource(file))], address, None);
    Ok(())
}

/// Tudo o que espera por uma pessoa: envios e pedidos de aceitação. A janela
/// pergunta ao arrancar, porque os avisos dados antes de ela ouvir (ou antes de
/// recarregar) perderam-se.
#[tauri::command]
fn pending(state: tauri::State<'_, State>) -> Vec<ToInterface> {
    all_pending(&state.waits.lock().unwrap(), &state.requests)
}

fn all_pending(waits: &Waits, requests: &Requests) -> Vec<ToInterface> {
    let mut all_of: Vec<ToInterface> = waits.notices().collect();
    all_of.extend(requests.lock().unwrap().values().map(|(_, notice)| notice.clone()));
    all_of
}

/// Retoma um envio que estava à espera. `numero`: o do destino, que a pessoa
/// disse ser igual ao que ele mostra; confere-se com a identidade que o destino
/// apresentar agora, não com a de antes. Sem número, só repete (o destino
/// entretanto aceitou este aparelho, espera-se).
#[tauri::command]
fn resume_send(app: tauri::AppHandle, key: String, number: Option<String>) -> Result<(), String> {
    let wait = app.state::<State>().waits.lock().unwrap().take_out(&key);
    let Some(Wait { sources, address, .. }) = wait else {
        return Err("este envio já não está à espera".into());
    };
    dispatch(&app, sources, address, number);
    Ok(())
}

/// A pessoa comparou o número e aceita o aparelho que quis enviar. Quem envia
/// tem de repetir.
#[tauri::command]
fn accept_device(state: tauri::State<'_, State>, fingerprint: String) -> Result<(), String> {
    accept_request(&state.requests, &state.trusted, &fingerprint)
}

/// O pedido só sai depois de a aceitação ficar gravada: se a gravação falhar,
/// continua à espera, e a janela pode voltar a tentar.
fn accept_request(requests: &Requests, trusted: &Trusted, fingerprint: &str) -> Result<(), String> {
    let Some((who, _)) = requests.lock().unwrap().get(fingerprint).cloned() else {
        return Err("este pedido já não está à espera".into());
    };
    trusted.accept(&who).map_err(|e| format!("{e:#}"))?;
    requests.lock().unwrap().remove(fingerprint);
    Ok(())
}

/// Não aceita, por agora. Se o aparelho voltar a tentar, volta a perguntar.
#[tauri::command]
fn reject_device(state: tauri::State<'_, State>, fingerprint: String) {
    state.requests.lock().unwrap().remove(&fingerprint);
}

/// Desiste de um envio que esperava por uma pessoa, com todos os ficheiros.
#[tauri::command]
fn give_up_send(state: tauri::State<'_, State>, key: String) {
    state.waits.lock().unwrap().take_out(&key);
}

/// Chave do cartão de um envio. Cada um tem a sua: o identificador de
/// transferência não distingue o mesmo ficheiro a ir para dois destinos.
fn send_key() -> String {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    format!("envio-{}", NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
}

/// Há no máximo uma receção por identificador, por isso ele basta para a chave.
const RECEPTION_PREFIX: &str = "rececao-";

/// Ouvinte de um envio: reencaminha para a WebView, com a chave dele.
fn send_listener(app: tauri::AppHandle, key: String) -> pombo_correio_net::Listener {
    Arc::new(move |e: Event| {
        let _ = app.emit(CHANNEL, to_interface(e, Some(&key)));
    })
}

/// Origem de um ficheiro escolhido no Android — um URI `content://` que o
/// plugin resolve num `std::fs::File`. Reabre a cada chamada (o `enviar` lê a
/// origem duas vezes: manifesto e streaming).
#[cfg(target_os = "android")]
struct AndroidSource {
    app: tauri::AppHandle,
    uri: tauri_plugin_android_fs::FsUri,
    name: String,
}

#[cfg(target_os = "android")]
impl pombo_correio_net::Source for AndroidSource {
    fn name(&self) -> String {
        self.name.clone()
    }
    fn open(&self) -> std::io::Result<std::fs::File> {
        use tauri_plugin_android_fs::AndroidFsExt;
        self.app
            .android_fs()
            .open_file_readable(&self.uri)
            .map_err(std::io::Error::other)
    }
}

/// Envio a partir do Android: abre o seletor de ficheiros do sistema (que
/// devolve um `content://`), e envia. Comando separado do `enviar_ficheiro`
/// porque o Android não trabalha com caminhos.
#[tauri::command]
async fn send_android(app: tauri::AppHandle, destination: Neighbor) -> Result<(), String> {
    #[cfg(not(target_os = "android"))]
    {
        let _ = (app, destination);
        Err("só no Android".into())
    }
    #[cfg(target_os = "android")]
    {
        use tauri_plugin_android_fs::AndroidFsExt;

        // Antes do seletor, de propósito: se o destino já lá não estiver, mais
        // vale dizê-lo do que deixar escolher um ficheiro para nada. Custa
        // milissegundos enquanto a dica servir.
        let address = address_of(&app, &destination).await?;

        // O seletor é bloqueante (abre uma atividade e espera), por isso fora da
        // thread da interface.
        let app_sel = app.clone();
        let choice = tokio::task::spawn_blocking(move || {
            let afs = app_sel.android_fs();
            let uri = afs
                .picker()
                .pick_file(None, &[], false)
                .map_err(|e| e.to_string())?;
            match uri {
                Some(uri) => {
                    let name = afs.get_name(&uri).unwrap_or_else(|_| "ficheiro".into());
                    Ok::<_, String>(Some((uri, name)))
                }
                None => Ok(None), // o utilizador cancelou o seletor
            }
        })
        .await
        .map_err(|e| e.to_string())??;

        let Some((uri, name)) = choice else {
            return Ok(()); // cancelado, sem erro
        };

        dispatch(&app, vec![Box::new(AndroidSource { app: app.clone(), uri, name })], address, None);
        Ok(())
    }
}

/// Um ficheiro que outra app partilhou para cá, à espera de destino.
#[derive(Serialize, Deserialize, Clone)]
struct SharedItem {
    uri: String,
    #[serde(rename = "nome")]
    name: String,
}

/// Só `content://`: um `file://` seria aberto com as permissões desta app, e
/// há um que leva à identidade.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
fn shareable(uri: &str) -> bool {
    uri.starts_with("content://")
}

/// Lê e **apaga** a lista de URIs que a `MainActivity` deixou em disco.
///
/// Apagar não é limpeza, é correção: a permissão de leitura de um `content://`
/// partilhado morre com a atividade que o recebeu, por isso entregar o mesmo URI
/// uma segunda vez seria entregar uma coisa que já não abre.
///
/// Fora do Android só o teste lhe pega — não há folha de partilha em mais lado
/// nenhum — mas fica compilada em toda a parte para a regra "consome uma vez"
/// ter teste onde é cómodo corrê-lo.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
fn take_pending(path: &std::path::Path) -> Vec<String> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    let _ = std::fs::remove_file(path);
    text
        .lines()
        .map(str::trim)
        .filter(|l| shareable(l))
        .map(str::to_string)
        .collect()
}

/// O que outra app partilhou para cá desde a última vez que se perguntou.
///
/// A interface pergunta ao montar e sempre que a janela volta a ficar visível —
/// é por aí que entra uma partilha com a app já aberta.
#[tauri::command]
fn pending_share(app: tauri::AppHandle) -> Vec<SharedItem> {
    #[cfg(not(target_os = "android"))]
    {
        // Só o Android tem folha de partilha; no desktop não há nada à espera.
        let _ = app;
        Vec::new()
    }
    #[cfg(target_os = "android")]
    {
        use tauri_plugin_android_fs::{AndroidFsExt, FsUri};

        let Ok(data_dir) = app.path().app_data_dir() else {
            return Vec::new();
        };
        let afs = app.android_fs();
        take_pending(&data_dir.join("partilha-pendente"))
            .into_iter()
            .map(|uri| {
                let name = afs
                    .get_name(&FsUri::from_uri(uri.clone()))
                    .unwrap_or_else(|_| "ficheiro".into());
                SharedItem { uri, name }
            })
            .collect()
    }
}

/// Envia o que outra app partilhou para cá.
///
/// Os URIs vêm da interface, e não do disco: o ficheiro já foi consumido em
/// `partilha_pendente`, de propósito.
#[tauri::command]
async fn send_shared(
    app: tauri::AppHandle,
    destination: Neighbor,
    files: Vec<SharedItem>,
) -> Result<(), String> {
    #[cfg(not(target_os = "android"))]
    {
        let _ = (app, destination, files);
        Err("só no Android".into())
    }
    #[cfg(target_os = "android")]
    {
        if files.is_empty() {
            return Ok(());
        }
        if !files.iter().all(|f| shareable(&f.uri)) {
            return Err("só se enviam ficheiros que outra app tenha partilhado".into());
        }
        let address = address_of(&app, &destination).await?;
        let sources = files
            .into_iter()
            .map(|f| {
                Box::new(AndroidSource {
                    app: app.clone(),
                    uri: tauri_plugin_android_fs::FsUri::from_uri(f.uri),
                    name: f.name,
                }) as Box<dyn pombo_correio_net::Source>
            })
            .collect();
        dispatch(&app, sources, address, None);
        Ok(())
    }
}

/// Manda parar um envio a decorrer. Silencioso se já terminou — a interface
/// pode carregar em cancelar mesmo no instante em que a transferência acaba.
#[tauri::command]
fn cancel(state: tauri::State<'_, State>, key: String) {
    if let Some(signal_value) = state.sends.lock().unwrap().get(&key) {
        signal_value.store(true, std::sync::atomic::Ordering::Relaxed);
    } else if let Some(id) = key.strip_prefix(RECEPTION_PREFIX) {
        state.cancellables.cancel_reception(id);
    }
}

/// Os acontecimentos do servidor de receção, prontos para a janela. O estado
/// fica guardado antes de seguir, para quem perguntar depois.
/// O aviso a dar à janela; `None` se o acontecimento não merece um.
fn of_receiver(
    saved: &ReceptionState,
    requests: &Requests,
    invitations: &family::Invitations,
    e: Event,
) -> Option<ToInterface> {
    match e {
        Event::Invitation(ref c) => {
            family::keep_invitation(invitations, c.clone()).then(|| to_interface(e, None))
        }
        Event::Listening { port, announced } => {
            Some(record(saved, Reception::Listening { port, announced }))
        }
        Event::NotYetAccepted { ref from, .. } => {
            let fingerprint = pombo_correio_net::trusted::fingerprint(from);
            let mut requests = requests.lock().unwrap();
            if requests.len() >= MAX_REQUESTS && !requests.contains_key(&fingerprint) {
                return None;
            }
            let who = from.clone();
            let notice = to_interface(e, None);
            requests.insert(fingerprint, (who, notice.clone()));
            Some(notice)
        }
        e => Some(to_interface(e, None)),
    }
}

use pombo_correio_net::displayable;

/// Os acontecimentos, na forma que a interface consome.
///
/// Tipo próprio em vez de serializar o [`Evento`] diretamente: a chave `tipo`
/// dá à interface um `switch` simples, e a fronteira fica documentada num sítio
/// só em vez de espalhada pelo TypeScript.
#[derive(Serialize, Clone)]
#[serde(tag = "tipo")]
enum ToInterface {
    #[serde(rename = "rececao")]
    Reception(Reception),

    #[serde(rename = "oferta")]
    Offer {
        #[serde(rename = "chave")]
        key: String,
        id: String,
        #[serde(rename = "envio")]
        outgoing: bool,
        #[serde(rename = "de")]
        from: String,
        #[serde(rename = "numero_seguranca")]
        safety_number: String,
        #[serde(rename = "ficheiro")]
        file: String,
        #[serde(rename = "tamanho")]
        size: u64,
        #[serde(rename = "nome_anterior")]
        previous_name: Option<String>,
        #[serde(rename = "retoma")]
        resume: u32,
        total: u32,
    },

    /// Um envio parou antes de sair: falta comparar o número do destino.
    #[serde(rename = "por_confirmar")]
    ToConfirm {
        #[serde(rename = "chave")]
        key: String,
        #[serde(rename = "nome")]
        name: String,
        #[serde(rename = "numero_seguranca")]
        safety_number: String,
        /// Já se confirmou um aparelho com este nome, mas com outra chave.
        #[serde(rename = "mudou")]
        changed: bool,
    },

    /// Um envio parou antes de sair: o destino ainda não aceitou este aparelho.
    #[serde(rename = "a_espera_de_aceitacao")]
    AwaitingAcceptance {
        #[serde(rename = "chave")]
        key: String,
        #[serde(rename = "nome")]
        name: String,
        /// Para o outro lado comparar com o que lhe aparece no pedido.
        #[serde(rename = "meu_numero")]
        my_number: String,
    },

    /// Um aparelho por aceitar quis enviar para cá.
    #[serde(rename = "pedido")]
    Request {
        #[serde(rename = "impressao")]
        fingerprint: String,
        #[serde(rename = "nome")]
        name: String,
        #[serde(rename = "numero_seguranca")]
        safety_number: String,
        #[serde(rename = "ficheiro")]
        file: String,
        #[serde(rename = "tamanho")]
        size: u64,
    },

    #[serde(rename = "destino")]
    Destination {
        #[serde(rename = "nome")]
        name: String,
        #[serde(rename = "numero_seguranca")]
        safety_number: String,
    },

    #[serde(rename = "progresso")]
    Progress {
        #[serde(rename = "chave")]
        key: String,
        #[serde(rename = "feitos")]
        done: u32,
        total: u32,
        bytes: u64,
        #[serde(rename = "bytes_por_seg")]
        bytes_per_sec: f64,
    },

    #[serde(rename = "recebido")]
    Received { #[serde(rename = "chave")] key: String, #[serde(rename = "caminho")] path: String },

    #[serde(rename = "enviado")]
    Sent { #[serde(rename = "chave")] key: String },

    #[serde(rename = "cancelado")]
    Cancelled { #[serde(rename = "chave")] key: String },

    #[serde(rename = "falhou")]
    Failed { #[serde(rename = "chave")] key: String, #[serde(rename = "erro")] error: String },

    /// Chegou um convite para a família: a aba Família mostra-o.
    #[serde(rename = "convite")]
    Invitation { #[serde(rename = "nome")] name: String },

    /// Fica à vista até a pessoa o fechar. Só o Android o emite.
    #[serde(rename = "alerta")]
    #[cfg_attr(not(target_os = "android"), allow(dead_code))]
    Alert { #[serde(rename = "texto")] text: String },
}

/// `envio` é a chave do cartão quando o acontecimento é de um envio; os outros
/// vêm do servidor de receção.
fn to_interface(e: Event, outgoing: Option<&str>) -> ToInterface {
    let key = |id: &str| match outgoing {
        Some(key) => key.to_string(),
        None => format!("{RECEPTION_PREFIX}{id}"),
    };
    match e {
        Event::Listening { port, announced } => {
            ToInterface::Reception(Reception::Listening { port, announced })
        }
        Event::Offer {
            id,
            session: _,
            from,
            file,
            size,
            previous_name,
            resume,
            total,
        } => ToInterface::Offer {
            key: key(&id),
            id,
            outgoing: outgoing.is_some(),
            safety_number: from.safety_number(),
            from: displayable(&from.label),
            file: displayable(&file),
            size,
            previous_name: previous_name.as_deref().map(displayable),
            resume,
            total,
        },
        Event::NotYetAccepted { from, file, size } => ToInterface::Request {
            fingerprint: pombo_correio_net::trusted::fingerprint(&from),
            safety_number: from.safety_number(),
            name: displayable(&from.label),
            file: displayable(&file),
            size,
        },
        Event::Destination { who } => ToInterface::Destination {
            safety_number: who.safety_number(),
            name: displayable(&who.label),
        },
        Event::Progress { id, done, total, bytes, bytes_per_sec } => ToInterface::Progress {
            key: key(&id),
            done,
            total,
            bytes,
            bytes_per_sec,
        },
        Event::Received { id, path } => ToInterface::Received {
            key: key(&id),
            path: path.display().to_string(),
        },
        Event::Sent { id } => ToInterface::Sent { key: key(&id) },
        Event::Cancelled { id } => ToInterface::Cancelled { key: key(&id) },
        Event::Failed { id, error } => ToInterface::Failed { key: key(&id), error },
        Event::Invitation(c) => ToInterface::Invitation { name: displayable(&c.from.label) },
    }
}

fn device_name_of(data_dir: &std::path::Path) -> String {
    // No Android o nome que a pessoa reconhece é o das Definições
    // (`Settings.Global.device_name`, ex. "Tablet da sala"), não o modelo. Só é
    // acessível por código Android, por isso a MainActivity (Kotlin) lê-o e
    // escreve-o neste ficheiro antes de o Rust arrancar. Cai para o modelo se
    // ainda não estiver.
    #[cfg(target_os = "android")]
    if let Ok(name) = std::fs::read_to_string(data_dir.join("nome-dispositivo"))
        && !name.trim().is_empty()
    {
        return pombo_correio_net::device_name::limit_to(&name);
    }

    // Só o Android lê o nome da pasta de dados.
    #[cfg(not(target_os = "android"))]
    let _ = data_dir;

    device_name::from_system()
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // No Android, o foreground service que mantém a app a receber em segundo
    // plano é um serviço Kotlin nativo (RecetorService), arrancado pela
    // MainActivity — não um plugin. A tentativa com o plugin de segundo plano
    // ficou registada no PLANO.md: a arquitetura headless dele exige símbolos
    // JNI que não temos, e rebentava o processo. O serviço nativo é simples e
    // fiável. O servidor de receção continua a correr no processo (no `setup`).
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_android_fs::init())
        .setup(|app| {
            let data_dir = app.path().app_data_dir()?;
            let me = Identity::load_or_create(&data_dir.join("identidade"), device_name_of(&data_dir))?;

            // O servidor arranca com a aplicação: ter a janela aberta é o que
            // significa estar disponível para receber. Pedir que se ligue algo à
            // parte seria a primeira coisa que alguém esqueceria.
            // Criado antes de o servidor arrancar, e não lido do `Estado`, que
            // só é registado a seguir.
            let reception: ReceptionState = Default::default();
            let requests: Requests = Default::default();
            let invitations: family::Invitations = Default::default();
            let (saved, window, recorded, arrived) =
                (reception.clone(), app.handle().clone(), requests.clone(), invitations.clone());
            // Perder um acontecimento não pode derrubar uma transferência: se a
            // janela já fechou, não há para onde o enviar, e isso é normal.
            let listener: pombo_correio_net::Listener = Arc::new(move |e| {
                if let Some(notice) = of_receiver(&saved, &recorded, &arrived, e) {
                    let _ = window.emit(CHANNEL, notice);
                }
            });
            let (saved, window) = (reception.clone(), app.handle().clone());
            let receiver = me.clone();
            let destination = data_dir.join("recebidos");
            let family = Arc::new(pombo_correio_net::family::Family::load(data_dir.join("familia.json")));
            // A janela mostra-o no topo (`familia_vista`); aqui fica para quem
            // corre a app pelo terminal.
            if let Some(problem) = family.problem() {
                eprintln!("Atenção: {problem}.");
            }
            // Um aparelho de administração diz que está cá ao arrancar.
            let _ = family.presence(&data_dir.join("administracao"));
            app.manage(family::FamilyState::new(family.clone(), data_dir.clone(), invitations));
            let receiver_family = family.clone();
            // As revogações chegam a quem está ligado sem esperar por uma
            // transferência.
            tauri::async_runtime::spawn(pombo_correio_net::exchange::exchange_periodically(
                me.clone(),
                family.clone(),
                data_dir.join("administracao"),
            ));
            let trusted = Arc::new(
                Trusted::load(data_dir.join("aceites.json")).with_family(family.clone()),
            );
            let decide = trusted.clone();
            // O mesmo registo serve as receções e os envios, para o botão de
            // cancelar funcionar nos dois lados.
            let cancellables: Cancellables = Default::default();
            let receiver_cancellables = cancellables.clone();
            let metrics = Metrics::in_dir(&data_dir);
            let receiver_metrics = metrics.clone();

            tauri::async_runtime::spawn(async move {
                if let Err(e) = receive::serve_in_family(
                    receiver,
                    destination,
                    Arc::new(move |who| decide.item(who)),
                    PORT,
                    listener,
                    receiver_cancellables,
                    receiver_metrics,
                    receiver_family,
                )
                .await
                {
                    let failure = Reception::Failed { error: format!("{e:#}") };
                    let _ = window.emit(CHANNEL, record(&saved, failure));
                }
            });

            app.manage(State {
                me,
                cancellables,
                sends: Default::default(),
                metrics,
                reception,
                destinations: Arc::new(Destinations::load(data_dir.join("destinos.json")).with_family(family)),
                waits: Default::default(),
                trusted,
                requests,
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            identity,
            reception_state,
            devices,
            send_file,
            send_android,
            pending_share,
            send_shared,
            cancel,
            resume_send,
            pending,
            give_up_send,
            accept_device,
            reject_device,
            family::family_view,
            family::family_repair,
            family::family_begin,
            family::family_confirm,
            family::family_suggest,
            family::family_rate_password,
            family::family_give_up,
            family::family_create,
            family::family_open_file,
            family::family_appoint_this,
            family::family_remove,
            family::family_cancel,
            family::family_revoke,
            family::family_revoke_by_name,
            family::family_leave,
            family::family_validity,
            family::family_accept_invitation,
            family::family_reject_invitation,
            family::family_who_is,
            family::family_enroll
        ])
        .run(tauri::generate_context!())
        .expect("a aplicação não arrancou");
}

/// Writes (with `POMBO_UPDATE_SNAPSHOTS`) or checks a TypeScript file with
/// one example of each structure that crosses into the WebView, typed with the
/// types in `api.ts`: `npm run check` then proves the two sides agree, field by
/// field (S7b). `items`: (constant, TypeScript type, value).
#[cfg(test)]
pub(crate) fn check_ts_fixture(file: &str, items: &[(&str, &str, serde_json::Value)]) {
    let mut types: Vec<&str> = items.iter().map(|(_, t, _)| t.trim_end_matches("[]")).collect();
    types.sort();
    types.dedup();
    let mut text = format!(
        "// Generated by the Rust tests (`POMBO_UPDATE_SNAPSHOTS=1 cargo test -p pombo-correio-app`).\n\
         // Do not edit: it proves that api.ts matches what Rust sends.\n\
         import type {{ {} }} from \"./api\";\n",
        types.join(", ")
    );
    for (name, ty, value) in items {
        text += &format!("\nexport const {name}: {ty} = {};\n", serde_json::to_string_pretty(value).unwrap());
    }
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../src/lib").join(file);
    if std::env::var_os("POMBO_UPDATE_SNAPSHOTS").is_some() {
        std::fs::write(&path, &text).unwrap();
        return;
    }
    let saved = std::fs::read_to_string(&path).unwrap_or_else(|_| panic!("missing {}", path.display()));
    assert_eq!(saved, text, "{file} changed: regenerate it and run `npm run check`");
}

#[cfg(test)]
mod ipc_contract {
    use super::*;
    use serde_json::to_value as json;

    #[test]
    fn transfer_structures() {
        let s = |t: &str| t.to_string();
        let events = vec![
            ToInterface::Reception(Reception::Listening { port: 53318, announced: true }),
            ToInterface::Offer {
                key: s("k"), id: s("i"), outgoing: false, from: s("d"), safety_number: s("1"), file: s("f"),
                size: 1, previous_name: None, resume: 0, total: 1,
            },
            ToInterface::ToConfirm { key: s("k"), name: s("n"), safety_number: s("1"), changed: false },
            ToInterface::AwaitingAcceptance { key: s("k"), name: s("n"), my_number: s("1") },
            ToInterface::Request { fingerprint: s("p"), name: s("n"), safety_number: s("1"), file: s("f"), size: 1 },
            ToInterface::Destination { name: s("n"), safety_number: s("1") },
            ToInterface::Progress { key: s("k"), done: 1, total: 2, bytes: 3, bytes_per_sec: 4.5 },
            ToInterface::Received { key: s("k"), path: s("c") },
            ToInterface::Sent { key: s("k") },
            ToInterface::Cancelled { key: s("k") },
            ToInterface::Failed { key: s("k"), error: s("e") },
            ToInterface::Invitation { name: s("n") },
            ToInterface::Alert { text: s("t") },
        ];
        check_ts_fixture(
            "ipc_transfer.fixture.ts",
            &[
                ("me", "Eu", json(Me { name: s("n"), safety_number: s("1") }).unwrap()),
                ("neighbor", "Vizinho", json(Neighbor { name: s("n"), address: s("e"), fingerprint: Some(s("p")) }).unwrap()),
                ("shared", "Partilhado", json(SharedItem { uri: s("content://x"), name: s("n") }).unwrap()),
                ("starting", "Rececao", json(Reception::Starting).unwrap()),
                ("listening", "Rececao", json(Reception::Listening { port: 1, announced: false }).unwrap()),
                ("failed", "Rececao", json(Reception::Failed { error: s("e") }).unwrap()),
                ("events", "Evento[]", json(events).unwrap()),
            ],
        );
    }

    /// Each command `api.ts` invokes exists in Rust, with the same argument
    /// names (Tauri turns `snake_case` into `camelCase`), and the other way
    /// round; and the event channel is the same.
    #[test]
    fn commands_match_api_ts() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let rust = std::fs::read_to_string(dir.join("src/lib.rs")).unwrap()
            + &std::fs::read_to_string(dir.join("src/family.rs")).unwrap();
        let ts = std::fs::read_to_string(dir.join("../src/lib/api.ts")).unwrap();
        let camel = |s: &str| {
            let mut out = String::new();
            let mut up = false;
            for c in s.chars() {
                if c == '_' {
                    up = true;
                } else {
                    out.push(if up { c.to_ascii_uppercase() } else { c });
                    up = false;
                }
            }
            out
        };
        // Rust: name → argument names (without the injected ones).
        let mut from_rust = std::collections::BTreeMap::new();
        for chunk in rust.split("#[tauri::command]").skip(1) {
            // Only the attribute itself, not this test's mention of it.
            if !chunk.starts_with('\n') {
                continue;
            }
            let after = &chunk[chunk.find("fn ").unwrap() + 3..];
            let name = &after[..after.find(['(', '<']).unwrap()];
            let open = after.find('(').unwrap();
            let (mut depth, mut close) = (0, open);
            for (i, c) in after[open..].char_indices() {
                match c {
                    '(' | '<' | '[' => depth += 1,
                    ')' | '>' | ']' => {
                        depth -= 1;
                        if depth == 0 {
                            close = open + i;
                            break;
                        }
                    }
                    _ => {}
                }
            }
            let mut args = Vec::new();
            let (mut depth, mut start) = (0, open + 1);
            let params = &after[..close];
            for (i, c) in params.char_indices().skip(open + 1) {
                match c {
                    '(' | '<' | '[' => depth += 1,
                    ')' | '>' | ']' => depth -= 1,
                    ',' if depth == 0 => {
                        args.push(params[start..i].trim().to_string());
                        start = i + 1;
                    }
                    _ => {}
                }
            }
            args.push(params[start..].trim().to_string());
            let mut names: Vec<String> = args
                .iter()
                .filter(|a| !a.is_empty())
                .filter(|a| !["State<", "AppHandle", "Window", "Webview"].iter().any(|t| a.contains(t)))
                .map(|a| camel(a[..a.find(':').unwrap()].trim()))
                .collect();
            names.sort();
            from_rust.insert(name.to_string(), names);
        }
        // TypeScript: invoke<…>("name", { a, b: c }).
        let mut from_ts = std::collections::BTreeMap::new();
        for chunk in ts.split("invoke<").skip(1) {
            let at = chunk.find(">(\"").expect("invoke<T>(\"name\"") + 3;
            let rest = &chunk[at..];
            let name = &rest[..rest.find('"').unwrap()];
            let rest = rest[name.len() + 1..].trim_start();
            let mut names: Vec<String> = Vec::new();
            if let Some(obj) = rest.strip_prefix(',').map(str::trim_start).and_then(|r| r.strip_prefix('{')) {
                let obj = &obj[..obj.find('}').unwrap()];
                names = obj.split(',').map(|k| k.split(':').next().unwrap().trim().to_string()).filter(|k| !k.is_empty()).collect();
            }
            names.sort();
            from_ts.insert(name.to_string(), names);
        }
        assert_eq!(from_ts, from_rust);
        assert!(ts.contains(&format!("listen<Evento>(\"{CHANNEL}\"")), "event channel");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Um erro como o que o envio devolve.
    type Error = Box<dyn std::error::Error + Send + Sync>;

    /// O modelo do Tauri trazia um FileProvider com todo o armazenamento
    /// externo e a cache (`path="."`), sem uso (android-4). Se voltar a ser
    /// preciso, que seja com uma pasta própria e nunca a raiz.
    #[test]
    fn android_does_not_share_whole_folders() {
        let android = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("gen/android/app/src/main");
        let manifest = std::fs::read_to_string(android.join("AndroidManifest.xml")).unwrap();
        assert!(!manifest.contains("FileProvider") || android.join("res/xml/file_paths.xml").exists());
        if let Ok(paths) = std::fs::read_to_string(android.join("res/xml/file_paths.xml")) {
            assert!(!paths.contains("path=\".\"") && !paths.contains("external-path"), "{paths}");
        }
    }

    #[test]
    fn warns_only_when_android_will_really_alter_the_file() {
        let names = |l: &[&str]| l.iter().map(|n| n.to_string()).collect::<Vec<_>>();
        for affected in ["IMG_1.JPG", "video.mp4", "a.heic"] {
            assert!(location_alert(true, &names(&["nota.pdf", affected])).is_some(), "{affected}");
            assert!(location_alert(false, &names(&[affected])).is_none(), "{affected}");
        }
        assert!(location_alert(true, &names(&["nota.pdf", "jpg", "mp4.zip"])).is_none());
    }

    #[test]
    fn each_card_has_its_own_key() {
        let key = |e: ToInterface| serde_json::to_value(e).unwrap()["chave"].clone();
        let end = || Event::Sent { id: "abc".into() };
        let (one, other) = (send_key(), send_key());
        assert_ne!(one, other);
        assert_eq!(key(to_interface(end(), Some(&one))), one.as_str());
        // A receção do mesmo conteúdo não se confunde com um envio, e o botão
        // sabe que é uma.
        assert_eq!(key(to_interface(end(), None)), format!("{RECEPTION_PREFIX}abc").as_str());
        assert!(!one.starts_with(RECEPTION_PREFIX));
    }

    #[test]
    fn the_reception_state_stays_for_whoever_asks_later() {
        let saved: ReceptionState = Default::default();
        assert_eq!(*saved.lock().unwrap(), Reception::Starting);

        // Ninguém a ouvir: o aviso perde-se, o estado não.
        drop(of_receiver(&saved, &Default::default(), &Default::default(), Event::Listening { port: 1, announced: false }));
        let listening = Reception::Listening { port: 1, announced: false };
        assert_eq!(*saved.lock().unwrap(), listening);

        // A falha de uma transferência não é a falha da receção.
        let failure = Event::Failed { id: "abc".into(), error: "x".into() };
        drop(of_receiver(&saved, &Default::default(), &Default::default(), failure));
        assert_eq!(*saved.lock().unwrap(), listening);

        // É esta forma que a janela lê.
        let notice = record(&saved, Reception::Failed { error: "porta ocupada".into() });
        assert_eq!(
            serde_json::to_value(notice).unwrap(),
            serde_json::json!({ "tipo": "rececao", "estado": "falhou", "erro": "porta ocupada" })
        );
    }

    fn files(names: &[&str]) -> Vec<Box<dyn pombo_correio_net::Source>> {
        names.iter().map(|n| Box::new(pombo_correio_net::PathSource(n.into())) as Box<dyn pombo_correio_net::Source>).collect()
    }

    fn address() -> std::net::SocketAddr {
        ([127, 0, 0, 1], 1).into()
    }

    #[test]
    fn the_reason_comes_from_the_send_error_and_says_whose_number_it_is() {
        let me = Identity::generate("Portátil").public();
        let who = Identity::generate("Tablet").public();
        let error: Error = Box::new(ToConfirm { who: who.clone(), changed: true });
        let reason = Reason::from(error.as_ref()).unwrap();
        // É esta forma que a janela lê, e o número que devolve ao confirmar.
        assert_eq!(
            serde_json::to_value(reason.notice("espera-x", &me)).unwrap(),
            serde_json::json!({
                "tipo": "por_confirmar",
                "chave": "espera-x",
                "nome": "Tablet",
                "numero_seguranca": who.safety_number(),
                "mudou": true,
            })
        );
        // À espera de ser aceite: mostra-se o número **deste** aparelho, que é o
        // que o outro lado tem à frente para comparar.
        let error: Error = Box::new(NotYetAccepted { destination: who });
        assert_eq!(
            serde_json::to_value(Reason::from(error.as_ref()).unwrap().notice("espera-x", &me)).unwrap(),
            serde_json::json!({
                "tipo": "a_espera_de_aceitacao",
                "chave": "espera-x",
                "nome": "Tablet",
                "meu_numero": me.safety_number(),
            })
        );
        let other: Error = "a ligação caiu".into();
        assert!(Reason::from(other.as_ref()).is_none());
    }

    #[test]
    fn two_sends_to_the_same_destination_wait_once_and_leave_together() {
        let me = Identity::generate("Portátil").public();
        let tablet = Identity::generate("Tablet").public();
        let confirm = ToConfirm { who: tablet.clone(), changed: false };
        let mut waits = Waits::default();

        let one = waits.keep(&Reason::Confirm(&confirm), &me, files(&["a"]), address());
        let two = waits.keep(&Reason::Confirm(&confirm), &me, files(&["b", "c"]), address());
        let key = |a: &ToInterface| serde_json::to_value(a).unwrap()["chave"].as_str().unwrap().to_string();
        assert_eq!(key(&one), key(&two), "o mesmo destino deu dois cartões");
        assert_eq!(waits.notices().count(), 1);

        // Outro destino é outra espera.
        let pc = ToConfirm { who: Identity::generate("PC").public(), changed: false };
        let other = waits.keep(&Reason::Confirm(&pc), &me, files(&["d"]), address());
        assert_ne!(key(&other), key(&one));
        assert_eq!(waits.notices().count(), 2);

        // Comparado o número, falta ser aceite: o mesmo cartão muda de motivo.
        let accept = NotYetAccepted { destination: tablet };
        let three = waits.keep(&Reason::Acceptance(&accept), &me, Vec::new(), address());
        assert_eq!(key(&three), key(&one));
        assert_eq!(serde_json::to_value(&three).unwrap()["tipo"], "a_espera_de_aceitacao");

        // Retomar leva todos os ficheiros desse destino, e só uma vez.
        let wait = waits.take_out(&key(&one)).unwrap();
        let names: Vec<String> = wait.sources.iter().map(|f| f.name()).collect();
        assert_eq!(names, ["a", "b", "c"]);
        assert!(waits.take_out(&key(&one)).is_none());
        assert_eq!(waits.notices().count(), 1);
    }

    #[test]
    fn one_request_per_device_is_kept_for_acceptance() {
        let requests: Requests = Default::default();
        let who = Identity::generate("Telemóvel").public();
        let request = || Event::NotYetAccepted { from: who.clone(), file: "f.jpg".into(), size: 5 };
        let notice = of_receiver(&Default::default(), &requests, &Default::default(), request()).unwrap();
        drop(of_receiver(&Default::default(), &requests, &Default::default(), request()));
        assert_eq!(requests.lock().unwrap().len(), 1);
        let fingerprint = pombo_correio_net::trusted::fingerprint(&who);
        let (saved, repeat_it) = requests.lock().unwrap().get(&fingerprint).cloned().unwrap();
        assert_eq!(saved, who);
        // O aviso guardado é o que se deu, para o repetir se a janela recarregar.
        assert_eq!(serde_json::to_value(&repeat_it).unwrap(), serde_json::to_value(&notice).unwrap());
        assert_eq!(serde_json::to_value(notice).unwrap()["impressao"], fingerprint.as_str());
    }

    fn request_of(who: &PublicIdentity) -> Event {
        Event::NotYetAccepted { from: who.clone(), file: "f.jpg".into(), size: 5 }
    }

    #[test]
    fn requests_are_capped_and_whoever_is_in_stays() {
        let requests: Requests = Default::default();
        let first = Identity::generate("0").public();
        assert!(of_receiver(&Default::default(), &requests, &Default::default(), request_of(&first)).is_some());
        for i in 1..MAX_REQUESTS {
            let who = Identity::generate(i.to_string()).public();
            assert!(of_receiver(&Default::default(), &requests, &Default::default(), request_of(&who)).is_some());
        }
        let one_more = Identity::generate("a mais").public();
        assert!(of_receiver(&Default::default(), &requests, &Default::default(), request_of(&one_more)).is_none());
        assert_eq!(requests.lock().unwrap().len(), MAX_REQUESTS);
        // Quem já pediu volta a aparecer (a janela pode ter recarregado).
        assert!(of_receiver(&Default::default(), &requests, &Default::default(), request_of(&first)).is_some());
    }

    #[test]
    fn if_acceptance_is_not_saved_the_request_keeps_waiting() {
        let dir = std::env::temp_dir().join(format!("pombo-aceitar-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        // Uma pasta no lugar do ficheiro: a gravação falha.
        let path = dir.join("aceites.json");
        std::fs::create_dir_all(path.join("dentro")).unwrap();
        let requests: Requests = Default::default();
        let who = Identity::generate("Telemóvel").public();
        drop(of_receiver(&Default::default(), &requests, &Default::default(), request_of(&who)));
        let fingerprint = pombo_correio_net::trusted::fingerprint(&who);

        assert!(accept_request(&requests, &Trusted::load(path), &fingerprint).is_err());
        assert!(requests.lock().unwrap().contains_key(&fingerprint));

        let trusted = Trusted::in_memory();
        accept_request(&requests, &trusted, &fingerprint).unwrap();
        assert!(requests.lock().unwrap().is_empty());
        assert!(matches!(trusted.item(&who).unwrap(), pombo_correio_net::trusted::Admission::Acceptance { .. }));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn pending_items_combine_waiting_sends_and_requests() {
        let me = Identity::generate("Portátil").public();
        let mut waits = Waits::default();
        let tablet = Identity::generate("Tablet").public();
        let reason = ToConfirm { who: tablet, changed: false };
        drop(waits.keep(&Reason::Confirm(&reason), &me, files(&["a"]), address()));
        let requests: Requests = Default::default();
        drop(of_receiver(&Default::default(), &requests, &Default::default(), request_of(&Identity::generate("PC").public())));
        let kinds: Vec<_> = all_pending(&waits, &requests)
            .iter()
            .map(|a| serde_json::to_value(a).unwrap()["tipo"].as_str().unwrap().to_string())
            .collect();
        assert_eq!(kinds, ["por_confirmar", "pedido"]);
    }

    #[test]
    fn network_names_show_clean_and_capped() {
        // Uma marca de direção faria «exe.png» parecer «gnp.exe».
        assert_eq!(displayable("foto\u{202e}gnp.exe"), "foto?gnp.exe");
        assert_eq!(displayable("a\nb"), "a?b");
        let long = displayable(&"x".repeat(10_000));
        assert_eq!(long.chars().count(), pombo_correio_net::MAX_NAME);
        assert!(long.ends_with('…'));
        // O que chega ao cartão de aceitação já vem limpo.
        let mut who = Identity::generate("x").public();
        who.label = "PC\u{1b}[2J".into();
        let notice = of_receiver(&Default::default(), &Default::default(), &Default::default(), request_of(&who)).unwrap();
        assert_eq!(serde_json::to_value(notice).unwrap()["nome"], "PC?[2J");
    }

    #[test]
    fn pending_share_is_taken_once() {
        let dir = std::env::temp_dir().join(format!("pombo-partilha-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("partilha-pendente");
        // O `file://` à identidade fica pelo caminho.
        std::fs::write(&f, "content://a\n\nfile:///data/data/x/identidade\ncontent://b\n").unwrap();

        assert_eq!(take_pending(&f), ["content://a", "content://b"]);
        // A segunda leitura tem de vir vazia. Um URI de partilha não vale fora
        // da sessão que o recebeu; ressuscitá-lo daria um erro de permissão que
        // ninguém saberia ler.
        assert!(take_pending(&f).is_empty());

        std::fs::remove_dir_all(&dir).unwrap();
    }
}
