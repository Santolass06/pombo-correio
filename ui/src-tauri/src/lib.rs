//! Bridge between the interface and the network layer.
//!
//! **File bytes never pass through here.** The Tauri IPC serializes
//! everything to JSON and collapses with large payloads; a 4 GB file crossing
//! this boundary would be 4 GB of text. Rust owns the file from start to
//! finish, and only events go to the WebView: names, sizes, counts.
//!
//! This rule is architectural, not an optimization.

use std::sync::Arc;

mod family;

use pombo_correio_core::identity::{Identity, PublicIdentity};
use pombo_correio_net::{
    Cancel, Cancellables, Event, Metrics, discovery,
    trusted::Trusted,
    data_dir::DataDir,
    destinations::{Destinations, ToConfirm},
    send::{self, NotYetAccepted},
    device_name, receive, exchange,
};
use serde::{Deserialize, Serialize};
use tauri::{Emitter, Manager};

/// Name of the event in the WebView. A single channel: the interface puts
/// sends and receptions in the same panel.
const CHANNEL: &str = "pombo";

use pombo_correio_net::DEFAULT_PORT as PORT;

struct State {
    me: Identity,
    /// Cancellation signals of everything running. Shared with the reception
    /// server, which is who hears the other side's notices.
    cancellables: Cancellables,
    /// The signal of each running send, by card key.
    sends: std::sync::Mutex<std::collections::HashMap<String, Cancel>>,
    /// Metrics log, shared with the server and with each send.
    metrics: Metrics,
    reception: ReceptionState,
    /// Who has already had their safety number confirmed.
    destinations: Arc<Destinations>,
    /// Sends stopped waiting for a person.
    waits: std::sync::Mutex<Waits>,
    /// Who this device receives from.
    trusted: Arc<Trusted>,
    /// Devices that wanted to send and wait for the person to decide.
    requests: Requests,
}

/// More acceptance requests waiting than this, and the next ones are ignored
/// until the person decides some: a strange device on the network does not
/// fill the window.
const MAX_REQUESTS: usize = 32;

/// By fingerprint in hexadecimal: one request per device, however much it
/// insists. The notice given to the window is kept, to repeat it if the
/// window reloads.
type Requests = Arc<std::sync::Mutex<std::collections::HashMap<String, (PublicIdentity, ToInterface)>>>;

/// Sends stopped waiting for a person (for the sender to compare the
/// destination's number, or for the destination to accept this device),
/// **one per destination**: two sends to the same unknown destination give a
/// single card, and confirming it resumes both. They keep the files already
/// chosen (on Android the picker is not opened again) and the notice given
/// to the window, to repeat it if the window reloads.
#[derive(Default)]
struct Waits {
    /// Destination fingerprint → wait.
    per_destination: std::collections::HashMap<String, Wait>,
}

struct Wait {
    key: String,
    sources: Vec<Box<dyn pombo_correio_net::Source>>,
    address: std::net::SocketAddr,
    notice: ToInterface,
}

/// Why a send stopped to wait for a person.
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
    /// Puts `sources` on hold, joined with those already waiting for the same
    /// destination. Returns the notice to give the window: the reason may have
    /// changed (number compared, now it needs to be accepted), but the key stays
    /// the same.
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

    /// Takes out this key's wait, with all its files.
    fn take_out(&mut self, key: &str) -> Option<Wait> {
        let fingerprint = self.per_destination.iter().find(|(_, e)| e.key == key)?.0.clone();
        self.per_destination.remove(&fingerprint)
    }

    fn notices(&self) -> impl Iterator<Item = ToInterface> + '_ {
        self.per_destination.values().map(|e| e.notice.clone())
    }
}

/// How the reception is doing. It is stored, not just announced: the server
/// starts with the application, often before the window is listening.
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

/// Stores the new state and returns the notice to give the window.
fn record(saved: &ReceptionState, new: Reception) -> ToInterface {
    *saved.lock().unwrap() = new.clone();
    ToInterface::Reception(new)
}

#[tauri::command]
fn reception_state(state: tauri::State<'_, State>) -> Reception {
    state.reception.lock().unwrap().clone()
}

/// How the interface sees this device.
#[derive(Serialize)]
struct Me {
    #[serde(rename = "nome")]
    name: String,
    #[serde(rename = "numero_seguranca")]
    safety_number: String,
}

/// How the interface sees a device found on the network.
///
/// It also comes back here as is when sending: that is what lets the already
/// discovered address be used instead of looking for it again.
#[derive(Serialize, Deserialize)]
pub(crate) struct Neighbor {
    #[serde(rename = "nome")]
    name: String,
    #[serde(rename = "endereco")]
    address: String,
    #[serde(rename = "impressao")]
    fingerprint: Option<String>,
}

/// Copy of the identity, to take into a background task.
#[tauri::command]
fn identity(state: tauri::State<'_, State>) -> Me {
    Me {
        name: state.me.label.clone(),
        safety_number: state.me.public().safety_number(),
    }
}

/// Searches the local network. Takes a few seconds, so it leaves the
/// interface thread; otherwise the window would freeze while searching.
#[tauri::command]
async fn devices(state: tauri::State<'_, State>) -> Result<Vec<Neighbor>, String> {
    // Without its own fingerprint the device cannot filter itself out, and it
    // also announces itself on the network.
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

/// Where to send, starting from what the interface already had in the list.
///
/// The address comes as a hint and is confirmed in an instant; only if it
/// does not work is there a search. Without this, the whole discovery window
/// was paid before each send (and on Android before the file picker even
/// opened).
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

/// What to say when Android is going to alter one of these files: without
/// the media location permission, it strips the coordinates from the photos
/// and videos the app reads.
///
/// Compiled everywhere so the rule has a test where running it is
/// convenient.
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

/// Puts files on their way to the destination and returns at once; the rest
/// is told through events, so the interface does not sit waiting.
///
/// **One at a time, on purpose:** in parallel they would share the same
/// network and all finish later. Each one has its own cancellation signal, so
/// one's button does not stop the others.
///
/// If the destination has not been confirmed yet, nothing goes out: the send
/// stays pending and the window receives the number to compare. `confirm` is
/// the number the person said matches; it is checked inside the send, against
/// the identity the destination presents then.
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
            .is_ok_and(|d| d.join("no-media-location").exists());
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
            // The app runs a server on PORT, so the receiver can notify it of a
            // cancellation at that address.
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
                    // This one and the ones after it wait for the person.
                    let sources = std::iter::once(source).chain(queue).collect();
                    let state = app.state::<State>();
                    let notice = state.waits.lock().unwrap().keep(&reason, &me.public(), sources, address);
                    let _ = app.emit(CHANNEL, notice);
                    return;
                }
                // Only an error from before the send proper gets here (connecting or
                // opening the source). From the acceptance on, `send` itself closes the
                // transfer through an event.
                Err(e) => listener(Event::Failed { id: String::new(), error: e.to_string() }),
                Ok(d) => sent |= *d == send::Outcome::Sent,
            }
        }
        // After the sends, the family list is exchanged (once per batch).
        let who = seen.lock().unwrap().clone();
        if sent && let Some(who) = who {
            let state = app.state::<family::FamilyState>();
            if let Err(e) = exchange::exchange(&me, &state.family, &state.admin(), address, &who).await {
                eprintln!("A troca da lista da família falhou: {e:#}");
            }
        }
    });
}

/// Sends a file chosen through the desktop dialog.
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

/// Everything waiting for a person: sends and acceptance requests. The window
/// asks on starting, because the notices given before it was listening (or
/// before reloading) were lost.
#[tauri::command]
fn pending(state: tauri::State<'_, State>) -> Vec<ToInterface> {
    all_pending(&state.waits.lock().unwrap(), &state.requests)
}

fn all_pending(waits: &Waits, requests: &Requests) -> Vec<ToInterface> {
    let mut all_of: Vec<ToInterface> = waits.notices().collect();
    all_of.extend(requests.lock().unwrap().values().map(|(_, notice)| notice.clone()));
    all_of
}

/// Resumes a send that was waiting. `number`: the destination's, which the
/// person said matches what it shows; it is checked against the identity the
/// destination presents now, not the earlier one. Without a number, it just
/// retries (the destination has meanwhile accepted this device, hopefully).
#[tauri::command]
fn resume_send(app: tauri::AppHandle, key: String, number: Option<String>) -> Result<(), String> {
    let wait = app.state::<State>().waits.lock().unwrap().take_out(&key);
    let Some(Wait { sources, address, .. }) = wait else {
        return Err("este envio já não está à espera".into());
    };
    dispatch(&app, sources, address, number);
    Ok(())
}

/// The person compared the number and accepts the device that wanted to
/// send. The sender has to retry.
#[tauri::command]
fn accept_device(state: tauri::State<'_, State>, fingerprint: String) -> Result<(), String> {
    accept_request(&state.requests, &state.trusted, &fingerprint)
}

/// The request only goes away after the acceptance is saved: if saving
/// fails, it keeps waiting, and the window can try again.
fn accept_request(requests: &Requests, trusted: &Trusted, fingerprint: &str) -> Result<(), String> {
    let Some((who, _)) = requests.lock().unwrap().get(fingerprint).cloned() else {
        return Err("este pedido já não está à espera".into());
    };
    trusted.accept(&who).map_err(|e| format!("{e:#}"))?;
    requests.lock().unwrap().remove(fingerprint);
    Ok(())
}

/// Does not accept, for now. If the device tries again, it asks again.
#[tauri::command]
fn reject_device(state: tauri::State<'_, State>, fingerprint: String) {
    state.requests.lock().unwrap().remove(&fingerprint);
}

/// Gives up a send that was waiting for a person, with all its files.
#[tauri::command]
fn give_up_send(state: tauri::State<'_, State>, key: String) {
    state.waits.lock().unwrap().take_out(&key);
}

/// Card key of a send. Each has its own: the transfer identifier does not
/// tell apart the same file going to two destinations.
fn send_key() -> String {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    format!("envio-{}", NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
}

/// There is at most one reception per identifier, so it is enough for the
/// key.
const RECEPTION_PREFIX: &str = "rececao-";

/// Listener of a send: forwards to the WebView, with its key.
fn send_listener(app: tauri::AppHandle, key: String) -> pombo_correio_net::Listener {
    Arc::new(move |e: Event| {
        let _ = app.emit(CHANNEL, to_interface(e, Some(&key)));
    })
}

/// Source of a file chosen on Android: a `content://` URI the plugin resolves
/// into a `std::fs::File`. Reopens on every call (`send` reads the source
/// twice: manifest and streaming).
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

/// Sending from Android: opens the system file picker (which returns a
/// `content://`), and sends. A command separate from `send_file` because
/// Android does not work with paths.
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

        // Before the picker, on purpose: if the destination is no longer there,
        // better say so than let a file be chosen for nothing. It costs milliseconds
        // while the hint works.
        let address = address_of(&app, &destination).await?;

        // The picker blocks (it opens an activity and waits), so it runs off the
        // interface thread.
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
                None => Ok(None), // the user cancelled the picker
            }
        })
        .await
        .map_err(|e| e.to_string())??;

        let Some((uri, name)) = choice else {
            return Ok(()); // cancelled, no error
        };

        dispatch(&app, vec![Box::new(AndroidSource { app: app.clone(), uri, name })], address, None);
        Ok(())
    }
}

/// A file another app shared here, waiting for a destination.
#[derive(Serialize, Deserialize, Clone)]
struct SharedItem {
    uri: String,
    #[serde(rename = "nome")]
    name: String,
}

/// Only `content://`: a `file://` would be opened with this app's
/// permissions, and there is one that leads to the identity.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
fn shareable(uri: &str) -> bool {
    uri.starts_with("content://")
}

/// Reads and **deletes** the list of URIs the `MainActivity` left on disk.
///
/// Deleting is not cleanup, it is correctness: the read permission of a
/// shared `content://` dies with the activity that received it, so handing
/// out the same URI a second time would hand out something that no longer
/// opens.
///
/// Outside Android only the test touches it (there is no share sheet
/// anywhere else) but it stays compiled everywhere so the "consumed once"
/// rule has a test where running it is convenient.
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

/// What another app shared here since the last time it was asked.
///
/// The interface asks on mounting and whenever the window becomes visible
/// again: that is how a share comes in with the app already open.
#[tauri::command]
fn pending_share(app: tauri::AppHandle) -> Vec<SharedItem> {
    #[cfg(not(target_os = "android"))]
    {
        // Only Android has a share sheet; on desktop nothing is waiting.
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
        take_pending(&data_dir.join("pending-share"))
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

/// Sends what another app shared here.
///
/// The URIs come from the interface, not from disk: the file was already
/// consumed in `pending_share`, on purpose.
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

/// Stops a running send. Silent if it already ended: the interface may press
/// cancel at the very instant the transfer finishes.
#[tauri::command]
fn cancel(state: tauri::State<'_, State>, key: String) {
    if let Some(signal_value) = state.sends.lock().unwrap().get(&key) {
        signal_value.store(true, std::sync::atomic::Ordering::Relaxed);
    } else if let Some(id) = key.strip_prefix(RECEPTION_PREFIX) {
        state.cancellables.cancel_reception(id);
    }
}

/// The reception server's events, ready for the window. The state is stored
/// before going on, for whoever asks later.
/// The notice to give the window; `None` if the event does not deserve one.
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

/// The events, in the form the interface consumes.
///
/// A type of its own instead of serializing [`Event`] directly: the `tipo`
/// key gives the interface a simple `switch`, and the boundary is documented
/// in one place instead of spread across the TypeScript.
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

    /// A send stopped before going out: the destination's number still has to be
    /// compared.
    #[serde(rename = "por_confirmar")]
    ToConfirm {
        #[serde(rename = "chave")]
        key: String,
        #[serde(rename = "nome")]
        name: String,
        #[serde(rename = "numero_seguranca")]
        safety_number: String,
        /// A device with this name was already confirmed, but with another key.
        #[serde(rename = "mudou")]
        changed: bool,
    },

    /// A send stopped before going out: the destination has not accepted this
    /// device yet.
    #[serde(rename = "a_espera_de_aceitacao")]
    AwaitingAcceptance {
        #[serde(rename = "chave")]
        key: String,
        #[serde(rename = "nome")]
        name: String,
        /// For the other side to compare with what shows up in the request.
        #[serde(rename = "meu_numero")]
        my_number: String,
    },

    /// A device not yet accepted wanted to send here.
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

    /// A family invitation arrived: the Family tab shows it.
    #[serde(rename = "convite")]
    Invitation { #[serde(rename = "nome")] name: String },

    /// Stays visible until the person closes it. Only Android emits it.
    #[serde(rename = "alerta")]
    #[cfg_attr(not(target_os = "android"), allow(dead_code))]
    Alert { #[serde(rename = "texto")] text: String },
}

/// `outgoing` is the card key when the event belongs to a send; the others
/// come from the reception server.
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
    // On Android the name the person recognizes is the one in Settings
    // (`Settings.Global.device_name`, e.g. "Living room tablet"), not the model.
    // It is only reachable from Android code, so the MainActivity (Kotlin) reads
    // it and writes it to this file before Rust starts. Falls back to the model
    // if it is not there yet.
    #[cfg(target_os = "android")]
    if let Ok(name) = std::fs::read_to_string(data_dir.join("device-name"))
        && !name.trim().is_empty()
    {
        return pombo_correio_net::device_name::limit_to(&name);
    }

    // Only Android reads the name from the data folder.
    #[cfg(not(target_os = "android"))]
    let _ = data_dir;

    device_name::from_system()
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // On Android, the foreground service that keeps the app receiving in the
    // background is a native Kotlin service (ReceiverService), started by the
    // MainActivity, not a plugin. The attempt with the background plugin is
    // recorded in PLANO.md: its headless architecture requires JNI symbols we do
    // not have, and it crashed the process. The native service is simple and
    // reliable. The reception server keeps running in the process (in `setup`).
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_android_fs::init())
        .setup(|app| {
            let data_dir = app.path().app_data_dir()?;
            let dirs = DataDir::new(&data_dir);
            // Only devices that had a version from before S7b have something to
            // move; whoever runs the app from the terminal sees what happened.
            for notice in dirs.migrate() {
                eprintln!("Atenção: {notice}.");
            }
            let me = Identity::load_or_create(&dirs.identity(), device_name_of(&data_dir))?;

            // The server starts with the application: having the window open is what
            // being available to receive means. Asking for something to be switched on
            // separately would be the first thing anyone forgets.
            // Created before the server starts, and not read from `State`, which is only
            // registered afterwards.
            let reception: ReceptionState = Default::default();
            let requests: Requests = Default::default();
            let invitations: family::Invitations = Default::default();
            let (saved, window, recorded, arrived) =
                (reception.clone(), app.handle().clone(), requests.clone(), invitations.clone());
            // Losing an event must not bring down a transfer: if the window already
            // closed, there is nowhere to send it, and that is normal.
            let listener: pombo_correio_net::Listener = Arc::new(move |e| {
                if let Some(notice) = of_receiver(&saved, &recorded, &arrived, e) {
                    let _ = window.emit(CHANNEL, notice);
                }
            });
            let (saved, window) = (reception.clone(), app.handle().clone());
            let receiver = me.clone();
            let destination = dirs.received();
            let family = Arc::new(pombo_correio_net::family::Family::load(dirs.family()));
            // The window shows it at the top (`family_view`); here it is for whoever
            // runs the app from the terminal.
            if let Some(problem) = family.problem() {
                eprintln!("Atenção: {problem}.");
            }
            // An admin device says it is here on starting.
            let _ = family.presence(&dirs.admin_key());
            app.manage(family::FamilyState::new(family.clone(), data_dir.clone(), invitations));
            let receiver_family = family.clone();
            // Revocations reach whoever is connected without waiting for a transfer.
            tauri::async_runtime::spawn(pombo_correio_net::exchange::exchange_periodically(
                me.clone(),
                family.clone(),
                dirs.admin_key(),
            ));
            let trusted = Arc::new(
                Trusted::load(dirs.trusted()).with_family(family.clone()),
            );
            let decide = trusted.clone();
            // The same registry serves receptions and sends, so the cancel button works
            // on both sides.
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
                destinations: Arc::new(Destinations::load(dirs.destinations()).with_family(family)),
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
        .expect("the application did not start");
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
                ("me", "Me", json(Me { name: s("n"), safety_number: s("1") }).unwrap()),
                ("neighbor", "Neighbor", json(Neighbor { name: s("n"), address: s("e"), fingerprint: Some(s("p")) }).unwrap()),
                ("shared", "SharedItem", json(SharedItem { uri: s("content://x"), name: s("n") }).unwrap()),
                ("starting", "Reception", json(Reception::Starting).unwrap()),
                ("listening", "Reception", json(Reception::Listening { port: 1, announced: false }).unwrap()),
                ("failed", "Reception", json(Reception::Failed { error: s("e") }).unwrap()),
                ("events", "Event[]", json(events).unwrap()),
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
        assert!(ts.contains(&format!("listen<Event>(\"{CHANNEL}\"")), "event channel");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An error like the one the send returns.
    type Error = Box<dyn std::error::Error + Send + Sync>;

    /// Tauri's template brought a FileProvider with all external storage and the
    /// cache (`path="."`), unused (android-4). If it is needed again, it should
    /// be with a folder of its own and never the root.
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
        // The reception of the same content is not mistaken for a send, and the
        // button knows it is one.
        assert_eq!(key(to_interface(end(), None)), format!("{RECEPTION_PREFIX}abc").as_str());
        assert!(!one.starts_with(RECEPTION_PREFIX));
    }

    #[test]
    fn the_reception_state_stays_for_whoever_asks_later() {
        let saved: ReceptionState = Default::default();
        assert_eq!(*saved.lock().unwrap(), Reception::Starting);

        // Nobody listening: the notice is lost, the state is not.
        drop(of_receiver(&saved, &Default::default(), &Default::default(), Event::Listening { port: 1, announced: false }));
        let listening = Reception::Listening { port: 1, announced: false };
        assert_eq!(*saved.lock().unwrap(), listening);

        // A transfer's failure is not the reception's failure.
        let failure = Event::Failed { id: "abc".into(), error: "x".into() };
        drop(of_receiver(&saved, &Default::default(), &Default::default(), failure));
        assert_eq!(*saved.lock().unwrap(), listening);

        // This is the shape the window reads.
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
        // This is the shape the window reads, and the number it returns on
        // confirming.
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
        // Waiting to be accepted: **this** device's number is shown, which is what
        // the other side has in front of it to compare.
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
        assert_eq!(key(&one), key(&two), "the same destination gave two cards");
        assert_eq!(waits.notices().count(), 1);

        // Another destination is another wait.
        let pc = ToConfirm { who: Identity::generate("PC").public(), changed: false };
        let other = waits.keep(&Reason::Confirm(&pc), &me, files(&["d"]), address());
        assert_ne!(key(&other), key(&one));
        assert_eq!(waits.notices().count(), 2);

        // Number compared, it still needs to be accepted: the same card changes
        // reason.
        let accept = NotYetAccepted { destination: tablet };
        let three = waits.keep(&Reason::Acceptance(&accept), &me, Vec::new(), address());
        assert_eq!(key(&three), key(&one));
        assert_eq!(serde_json::to_value(&three).unwrap()["tipo"], "a_espera_de_aceitacao");

        // Resuming takes all the files for that destination, and only once.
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
        // The stored notice is the one that was given, to repeat it if the window
        // reloads.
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
        // Whoever already asked shows up again (the window may have reloaded).
        assert!(of_receiver(&Default::default(), &requests, &Default::default(), request_of(&first)).is_some());
    }

    #[test]
    fn if_acceptance_is_not_saved_the_request_keeps_waiting() {
        let dir = std::env::temp_dir().join(format!("pombo-aceitar-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        // A folder in place of the file: saving fails.
        let path = dir.join("trusted.json");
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
        // A direction mark would make "exe.png" look like "gnp.exe".
        assert_eq!(displayable("foto\u{202e}gnp.exe"), "foto?gnp.exe");
        assert_eq!(displayable("a\nb"), "a?b");
        let long = displayable(&"x".repeat(10_000));
        assert_eq!(long.chars().count(), pombo_correio_net::MAX_NAME);
        assert!(long.ends_with('…'));
        // What reaches the acceptance card already comes cleaned.
        let mut who = Identity::generate("x").public();
        who.label = "PC\u{1b}[2J".into();
        let notice = of_receiver(&Default::default(), &Default::default(), &Default::default(), request_of(&who)).unwrap();
        assert_eq!(serde_json::to_value(notice).unwrap()["nome"], "PC?[2J");
    }

    #[test]
    fn pending_share_is_taken_once() {
        let dir = std::env::temp_dir().join(format!("pombo-partilha-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("pending-share");
        // The `file://` to the identity is dropped along the way.
        std::fs::write(&f, "content://a\n\nfile:///data/data/x/identidade\ncontent://b\n").unwrap();

        assert_eq!(take_pending(&f), ["content://a", "content://b"]);
        // The second read must come back empty. A share URI is not valid outside
        // the session that received it; resurrecting it would give a permission
        // error nobody could read.
        assert!(take_pending(&f).is_empty());

        std::fs::remove_dir_all(&dir).unwrap();
    }
}
