#![expect(clippy::needless_pass_by_value, reason = "tauri commands receive State, AppHandle and their arguments by value")]
#![cfg_attr(test, allow(clippy::disallowed_methods, reason = "tests read back the files they wrote themselves"))]

use std::sync::Arc;

#[cfg(target_os = "android")]
mod downloads;
mod family;
mod guests;
mod notices;
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
mod service_copies;
#[cfg(desktop)]
mod updates;
mod settings;

use pombo_correio_core::identity::{Identity, PublicIdentity};
use pombo_correio_net::{
    Cancel, Cancellables, Event, Metrics, discovery,
    asks::{Ask, Asks},
    settings::SettingsFile,
    trusted::Trusted,
    data_dir::DataDir,
    destinations::{Destinations, ToConfirm},
    outbox::{Outbox, Outgoing},
    send::{self, NotYetAccepted},
    device_name, receive, exchange,
};
use serde::{Deserialize, Serialize};
use tauri::{Emitter, Manager};

const CHANNEL: &str = "pombo";

use pombo_correio_net::DEFAULT_PORT as PORT;

struct State {
    me: Identity,
    device: String,
    notices: Vec<String>,
    cancellables: Cancellables,
    sends: std::sync::Mutex<std::collections::HashMap<String, Cancel>>,
    metrics: Metrics,
    reception: ReceptionState,
    destinations: Arc<Destinations>,
    waits: std::sync::Mutex<Waits>,
    outbox: Arc<Outbox>,
    links: pombo_correio_net::guests::Links,
    making: std::sync::Mutex<Option<Cancel>>,
    screen_is_listening: tokio::sync::Notify,
    trusted: Arc<Trusted>,
    requests: Requests,
    settings: Arc<SettingsFile>,
    asks: Arc<Asks>,
}

const MAX_REQUESTS: usize = 32;

type Requests = Arc<std::sync::Mutex<std::collections::HashMap<String, (PublicIdentity, ToInterface)>>>;

#[derive(Default)]
struct Waits {
    per_destination: std::collections::HashMap<String, Wait>,
}

struct Wait {
    key: String,
    sources: Vec<Box<dyn pombo_correio_net::Source>>,
    destination: Neighbor,
    notice: ToInterface,
}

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
    fn keep(
        &mut self,
        reason: &Reason,
        me: &PublicIdentity,
        sources: Vec<Box<dyn pombo_correio_net::Source>>,
        destination: Neighbor,
    ) -> ToInterface {
        let fingerprint = pombo_correio_net::trusted::fingerprint(reason.destination());
        let wait = self.per_destination.entry(fingerprint.clone()).or_insert_with(|| Wait {
            key: format!("espera-{fingerprint}"),
            sources: Vec::new(),
            destination: destination.clone(),
            notice: ToInterface::Reception(Reception::Starting),
        });
        wait.sources.extend(sources);
        wait.destination = destination;
        wait.notice = reason.notice(&wait.key, me);
        wait.notice.clone()
    }

    fn keep_for_wifi(&mut self, source: Box<dyn pombo_correio_net::Source>, size: u64, destination: Neighbor) -> ToInterface {
        let key = send_key();
        let notice = ToInterface::OnMobileData { key: key.clone(), name: displayable(&destination.name), file: displayable(&source.name()), size };
        self.per_destination.insert(key.clone(), Wait { key, sources: vec![source], destination, notice: notice.clone() });
        notice
    }

    fn take_out(&mut self, key: &str) -> Option<Wait> {
        let fingerprint = self.per_destination.iter().find(|(_, e)| e.key == key)?.0.clone();
        self.per_destination.remove(&fingerprint)
    }

    fn notices(&self) -> impl Iterator<Item = ToInterface> + '_ {
        self.per_destination.values().map(|e| e.notice.clone())
    }
}

#[derive(Serialize, Clone, Default, Debug, PartialEq)]
#[serde(tag = "state", rename_all = "snake_case")]
enum Reception {
    #[default]
    Starting,
    Listening { port: u16, announced: bool },
    Failed { error: String },
}

type ReceptionState = Arc<std::sync::Mutex<Reception>>;

fn record(saved: &ReceptionState, new: Reception) -> ToInterface {
    *saved.lock().unwrap() = new.clone();
    ToInterface::Reception(new)
}

#[tauri::command]
fn reception_state(state: tauri::State<'_, State>) -> Reception {
    state.reception.lock().unwrap().clone()
}

#[derive(Serialize)]
struct Me {
    name: String,
    safety_number: String,
    notices: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone)]
pub(crate) struct Neighbor {
    name: String,
    address: String,
    fingerprint: Option<String>,
    #[serde(default)]
    member: Option<String>,
    #[serde(default)]
    away: bool,
}

struct StartFailure(Option<String>);

#[tauri::command]
fn start_failure(failure: tauri::State<'_, StartFailure>) -> Option<String> {
    failure.0.clone()
}

#[tauri::command]
fn identity(state: tauri::State<'_, State>) -> Me {
    Me {
        name: state.me.label(),
        safety_number: state.me.public().safety_number(),
        notices: state.notices.clone(),
    }
}

#[tauri::command]
async fn devices(state: tauri::State<'_, State>, family: tauri::State<'_, family::FamilyState>) -> Result<Vec<Neighbor>, String> {
    let fp = discovery::short_fingerprint(&state.me.public());
    let family = family.family.clone();
    let searching = family.clone();
    let mine = state.me.public().fingerprint();
    let found: Vec<Neighbor> = tokio::task::spawn_blocking(move || {
        discovery::search_with(std::time::Duration::from_secs(3), Some(&fp), &searching)
    })
        .await
        .map_err(|e| e.to_string())?
        .map(|v| {
            v.into_iter()
                .map(|d| Neighbor {
                    name: d.name,
                    address: d.address.to_string(),
                    fingerprint: d.fingerprint,
                    member: None,
                    away: false,
                })
                .collect()
        })
        .map_err(|e| e.to_string())?;
    let members = family.list().map_or_default(|list| list.members(&family.matured()));
    let others = members.into_iter().filter(|(fingerprint, _)| *fingerprint != mine).collect();
    Ok(with_the_members(found, others, family.relay().is_some()))
}

pub(crate) async fn address_of(app: &tauri::AppHandle, destination: &Neighbor) -> Result<std::net::SocketAddr, String> {
    let fp = discovery::short_fingerprint(&app.state::<State>().me.public());
    discovery::resolve_with_hint(
        destination.address.parse().ok(),
        &destination.name,
        destination.fingerprint.as_deref(),
        PORT,
        Some(&fp),
        app.state::<family::FamilyState>().family.clone(),
    )
    .await
    .map_err(|e| e.to_string())
}

async fn reachable(app: &tauri::AppHandle, destination: &Neighbor) -> Result<(), String> {
    if at_the_relay(app, destination).is_some() {
        return Ok(());
    }
    address_of(app, destination).await.map(|_| ())
}

fn at_the_relay(app: &tauri::AppHandle, destination: &Neighbor) -> Option<(pombo_correio_net::relayed::RelayAt, [u8; 32])> {
    let to = <[u8; 32]>::try_from(hex::decode(destination.member.as_deref()?).ok()?).ok()?;
    Some((app.state::<family::FamilyState>().family.relay()?, to))
}

async fn route_to(app: tauri::AppHandle, destination: Neighbor) -> send::Route {
    send::Route { address: address_of(&app, &destination).await.ok(), relay: at_the_relay(&app, &destination) }
}

fn with_the_members(found: Vec<Neighbor>, members: Vec<([u8; 32], String)>, relay: bool) -> Vec<Neighbor> {
    let mut members = members;
    let mut all: Vec<Neighbor> = found
        .into_iter()
        .map(|n| {
            let at = members.iter().position(|(to, _)| n.fingerprint.as_deref().is_some_and(|short| !short.is_empty() && hex::encode(to).starts_with(short)));
            Neighbor { member: at.map(|i| hex::encode(members.remove(i).0)), ..n }
        })
        .collect();
    if relay {
        all.extend(members.into_iter().map(|(to, name)| member_away(to, displayable(&name))));
    }
    all
}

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
        "Android will strip the location from these photos or videos, so they will not arrive \
         identical to the original. To send them whole, allow «Photos and videos» in the app's \
         settings and send again."
            .into()
    })
}

#[cfg(target_os = "android")]
fn warn_of_the_location(app: &tauri::AppHandle, names: &[String]) {
    let no_permission = app.path().app_data_dir().is_ok_and(|d| d.join("no-media-location").exists());
    if let Some(text) = location_alert(no_permission, names) {
        let _ = app.emit(CHANNEL, ToInterface::Alert { text });
    }
}

fn size_of(source: &dyn pombo_correio_net::Source) -> u64 {
    source.open().and_then(|f| f.metadata()).map_or(0, |m| m.len())
}

fn dispatch_or_ask(app: &tauri::AppHandle, sources: Vec<Box<dyn pombo_correio_net::Source>>, destination: Neighbor) {
    let state = app.state::<State>();
    let mut now = Vec::new();
    for source in sources {
        let size = size_of(source.as_ref());
        if state.settings.asks_for_the_size(size) {
            let notice = state.waits.lock().unwrap().keep_for_wifi(source, size, destination.clone());
            let _ = app.emit(CHANNEL, notice);
        } else {
            now.push(source);
        }
    }
    if !now.is_empty() {
        dispatch(app, now, destination, None, Over::WifiIfLarge);
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Over {
    WifiIfLarge,
    Anything,
}

fn dispatch(
    app: &tauri::AppHandle,
    sources: Vec<Box<dyn pombo_correio_net::Source>>,
    destination: Neighbor,
    confirm: Option<String>,
    over: Over,
) {
    let app = app.clone();

    #[cfg(target_os = "android")]
    warn_of_the_location(&app, &sources.iter().map(|f| f.name()).collect::<Vec<_>>());

    let to = at_the_relay(&app, &destination).map(|(_, to)| to);
    let queue: Vec<Queued> = sources.into_iter().map(|source| (send_key(), source)).collect();
    for (key, source) in &queue {
        if let Some(to) = to {
            app.state::<State>().outbox.add(key, source.as_ref(), to, &destination.name);
        }
    }
    send_in_turn(app, queue, destination, confirm, over);
}

type Queued = (String, Box<dyn pombo_correio_net::Source>);

fn send_in_turn(app: tauri::AppHandle, queue: Vec<Queued>, destination: Neighbor, confirm: Option<String>, over: Over) {
    let me = app.state::<State>().me.clone();
    let metrics = app.state::<State>().metrics.clone();
    let destinations = app.state::<State>().destinations.clone();
    let cancels: Vec<Cancel> = queue.iter().map(|_| Cancel::default()).collect();
    for ((key, _), cancel) in queue.iter().zip(&cancels) {
        app.state::<State>().sends.lock().unwrap().insert(key.clone(), cancel.clone());
    }

    tauri::async_runtime::spawn(async move {
        let seen: std::sync::Mutex<Option<PublicIdentity>> = Default::default();
        let gatekeeper = |who: &PublicIdentity| {
            *seen.lock().unwrap() = Some(who.clone());
            destinations.verify(who, confirm.as_deref())
        };
        let mut sent = None;
        let mut queue = queue.into_iter().zip(cancels);
        while let Some(((key, source), cancel)) = queue.next() {
            let state = app.state::<State>();
            let followed = state.outbox.follow(key.clone(), send_listener(app.clone(), key.clone()));
            let listener = state.cancellables.follow_send(cancel.clone(), followed);
            let last_address: Arc<std::sync::Mutex<Option<std::net::SocketAddr>>> = Default::default();
            let size = size_of(source.as_ref());
            let find = || {
                let (app, destination, last_address) = (app.clone(), destination.clone(), last_address.clone());
                Box::pin(async move {
                    if over == Over::WifiIfLarge && app.state::<State>().settings.asks_for_the_size(size) {
                        return send::Route { address: None, relay: None };
                    }
                    let route = route_to(app, destination).await;
                    *last_address.lock().unwrap() = route.address;
                    route
                }) as std::pin::Pin<Box<dyn Future<Output = send::Route> + Send>>
            };
            let outgoing = send::send_when_reachable(
                &me,
                source.as_ref(),
                &find,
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
                    let state = app.state::<State>();
                    let mut sources = vec![source];
                    state.outbox.give_up(&key);
                    for ((key, source), _) in queue {
                        state.sends.lock().unwrap().remove(&key);
                        state.outbox.give_up(&key);
                        sources.push(source);
                    }
                    let notice = state.waits.lock().unwrap().keep(&reason, &me.public(), sources, destination);
                    let _ = app.emit(CHANNEL, notice);
                    return;
                }
                Err(e) => listener(Event::Failed { id: String::new(), error: e.to_string() }),
                Ok(d) => {
                    if *d == send::Outcome::Sent {
                        sent = *last_address.lock().unwrap();
                    }
                }
            }
        }
        let who = seen.lock().unwrap().clone();
        if let (Some(address), Some(who)) = (sent, who) {
            let state = app.state::<family::FamilyState>();
            if let Err(e) = exchange::exchange(&me, &state.family, &state.admin(), address, &who).await {
                eprintln!("The family list exchange failed: {e:#}");
            }
        }
    });
}

#[cfg(not(target_os = "android"))]
fn source_at(_app: &tauri::AppHandle, outgoing: &Outgoing) -> Box<dyn pombo_correio_net::Source> {
    Box::new(pombo_correio_net::PathSource(outgoing.place.clone().into()))
}

#[cfg(target_os = "android")]
fn source_at(app: &tauri::AppHandle, outgoing: &Outgoing) -> Box<dyn pombo_correio_net::Source> {
    let uri = tauri_plugin_android_fs::FsUri::from_uri(outgoing.place.clone());
    Box::new(AndroidSource { app: app.clone(), uri, name: outgoing.file.clone() })
}

#[cfg(target_os = "android")]
fn keep_only_the_permissions_in_use(app: &tauri::AppHandle) {
    use tauri_plugin_android_fs::AndroidFsExt;
    let state = app.state::<State>();
    let folder = state.settings.now().folder.and_then(|f| serde_json::from_str::<tauri_plugin_android_fs::FsUri>(&f.place).ok());
    let in_use: Vec<String> = state.outbox.all().into_iter().map(|(_, o)| o.place).chain(folder.map(|f| f.uri)).collect();
    let picker = app.android_fs().picker();
    for held in picker.get_all_persisted_uri_permissions().unwrap_or_default() {
        if !in_use.contains(&held.uri().uri) {
            let _ = picker.release_persisted_uri_permission(held.uri());
        }
    }
}

fn member_away(to: [u8; 32], name: String) -> Neighbor {
    let full = hex::encode(to);
    Neighbor { name, address: String::new(), fingerprint: Some(full[..16].to_string()), member: Some(full), away: true }
}

async fn look_at_what_was_left(app: tauri::AppHandle) {
    let outbox = app.state::<State>().outbox.clone();
    let screen = app.clone();
    let tell = move |key: &str, e: Event| send_listener(screen.clone(), key.into())(e);
    app.state::<State>().screen_is_listening.notified().await;
    let mut clock = tokio::time::interval(pombo_correio_net::outbox::LOOK_EVERY);
    clock.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        clock.tick().await;
        let mut again: std::collections::BTreeMap<[u8; 32], (String, Vec<Queued>)> = Default::default();
        for (key, outgoing) in outbox.look(pombo_correio_net::keys::now(), &tell).await {
            let source = source_at(&app, &outgoing);
            again.entry(outgoing.to).or_insert_with(|| (outgoing.name, Vec::new())).1.push((key, source));
        }
        for (to, (name, queue)) in again {
            send_in_turn(app.clone(), queue, member_away(to, name), None, Over::WifiIfLarge);
        }
    }
}

#[tauri::command]
async fn send_file(
    app: tauri::AppHandle,
    file: std::path::PathBuf,
    destination: Neighbor,
) -> Result<(), String> {
    reachable(&app, &destination).await?;
    dispatch_or_ask(&app, vec![Box::new(pombo_correio_net::PathSource(file))], destination);
    Ok(())
}

#[tauri::command]
fn pending(state: tauri::State<'_, State>, family: tauri::State<'_, family::FamilyState>) -> Vec<ToInterface> {
    all_pending(&state.waits.lock().unwrap(), &state.requests, &family.invitations, &state.outbox, &state.asks)
}

#[tauri::command]
fn screen_ready(#[cfg_attr(not(desktop), allow(unused_variables))] app: tauri::AppHandle, state: tauri::State<'_, State>) {
    #[cfg(desktop)]
    updates::started(&app);
    state.screen_is_listening.notify_one();
}

fn all_pending(waits: &Waits, requests: &Requests, invitations: &family::Invitations, outbox: &Outbox, asks: &Asks) -> Vec<ToInterface> {
    let mut all_of: Vec<ToInterface> = waits.notices().collect();
    all_of.extend(requests.lock().unwrap().values().map(|(_, notice)| notice.clone()));
    all_of.extend(invitations.lock().unwrap().values().filter_map(|c| to_interface(Event::Invitation(c.clone()), None)));
    all_of.extend(asks.pending().into_iter().map(asked));
    for (key, outgoing) in outbox.all() {
        all_of.push(ToInterface::Waiting { key: key.clone(), file: displayable(&outgoing.file) });
        if outgoing.kept {
            all_of.push(ToInterface::Kept { key });
        }
    }
    all_of
}

#[tauri::command]
fn resume_send(app: tauri::AppHandle, key: String, number: Option<String>) -> Result<(), String> {
    let wait = app.state::<State>().waits.lock().unwrap().take_out(&key);
    let Some(Wait { sources, destination, .. }) = wait else {
        return Err("this send is no longer waiting".into());
    };
    dispatch(&app, sources, destination, number, Over::Anything);
    Ok(())
}

#[tauri::command]
fn accept_device(state: tauri::State<'_, State>, fingerprint: String) -> Result<(), String> {
    accept_request(&state.requests, &state.trusted, &fingerprint)
}

fn accept_request(requests: &Requests, trusted: &Trusted, fingerprint: &str) -> Result<(), String> {
    let Some((who, _)) = requests.lock().unwrap().get(fingerprint).cloned() else {
        return Err("this request is no longer waiting".into());
    };
    trusted.accept(&who).map_err(|e| format!("{e:#}"))?;
    requests.lock().unwrap().remove(fingerprint);
    Ok(())
}

#[tauri::command]
fn older_numbers(state: tauri::State<'_, State>, name: String, number: String) -> Vec<String> {
    pombo_correio_net::destinations::older_numbers(&state.destinations, &state.trusted, &name, &number)
}

#[tauri::command]
fn forget_device(state: tauri::State<'_, State>, number: String) -> Result<(), String> {
    pombo_correio_net::destinations::forget_device(&state.destinations, &state.trusted, &number).map(drop).map_err(|e| format!("{e:#}"))
}

#[tauri::command]
fn reject_device(state: tauri::State<'_, State>, fingerprint: String) {
    state.requests.lock().unwrap().remove(&fingerprint);
}

#[tauri::command]
fn give_up_send(state: tauri::State<'_, State>, key: String) {
    state.waits.lock().unwrap().take_out(&key);
}

fn send_key() -> String {
    format!("envio-{}", hex::encode(&pombo_correio_net::relayed::new_token()[..8]))
}

const RECEPTION_PREFIX: &str = "rececao-";

fn send_listener(app: tauri::AppHandle, key: String) -> pombo_correio_net::Listener {
    Arc::new(move |e: Event| {
        if let Some(notice) = to_interface(e, Some(&key)) {
            let _ = app.emit(CHANNEL, notice);
        }
    })
}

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
    fn place(&self) -> Option<String> {
        Some(self.uri.uri.clone())
    }
}

#[tauri::command]
async fn send_android(app: tauri::AppHandle, destination: Neighbor) -> Result<(), String> {
    #[cfg(not(target_os = "android"))]
    {
        let _ = (app, destination);
        Err("only on Android".into())
    }
    #[cfg(target_os = "android")]
    {
        reachable(&app, &destination).await?;
        let Some(picked) = pick_on_android(&app).await? else { return Ok(()) };
        dispatch_or_ask(&app, vec![Box::new(picked)], destination);
        Ok(())
    }
}

#[cfg(target_os = "android")]
async fn pick_on_android(app: &tauri::AppHandle) -> Result<Option<AndroidSource>, String> {
    use tauri_plugin_android_fs::AndroidFsExt;

    let app_sel = app.clone();
    let choice = tokio::task::spawn_blocking(move || {
        let afs = app_sel.android_fs();
        let uri = afs
            .picker()
            .pick_file(None, &[], false)
            .map_err(|e| e.to_string())?;
        match uri {
            Some(uri) => {
                let name = afs.get_name(&uri).unwrap_or_else(|_| "file".into());
                let _ = afs.picker().persist_uri_permission(&uri);
                Ok::<_, String>(Some((uri, name)))
            }
            None => Ok(None),
        }
    })
    .await
    .map_err(|e| e.to_string())??;

    Ok(choice.map(|(uri, name)| AndroidSource { app: app.clone(), uri, name }))
}

#[derive(Serialize, Deserialize, Clone)]
struct SharedItem {
    uri: String,
    name: String,
}

#[cfg_attr(not(target_os = "android"), allow(dead_code))]
fn shareable(uri: &str) -> bool {
    uri.starts_with("content://")
}

#[cfg_attr(not(target_os = "android"), allow(dead_code))]
fn take_pending(path: &std::path::Path) -> Vec<String> {
    let Ok(text) = pombo_correio_core::regular::read_text(path, 1 << 20) else {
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

#[tauri::command]
fn pending_share(app: tauri::AppHandle) -> Vec<SharedItem> {
    #[cfg(not(target_os = "android"))]
    {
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
                    .unwrap_or_else(|_| "file".into());
                SharedItem { uri, name }
            })
            .collect()
    }
}

#[tauri::command]
async fn send_shared(
    app: tauri::AppHandle,
    destination: Neighbor,
    files: Vec<SharedItem>,
) -> Result<(), String> {
    #[cfg(not(target_os = "android"))]
    {
        let _ = (app, destination, files);
        Err("only on Android".into())
    }
    #[cfg(target_os = "android")]
    {
        if files.is_empty() {
            return Ok(());
        }
        if !files.iter().all(|f| shareable(&f.uri)) {
            return Err("only files that another app shared are sent".into());
        }
        reachable(&app, &destination).await?;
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
        dispatch_or_ask(&app, sources, destination);
        Ok(())
    }
}

#[tauri::command]
async fn open_received(app: tauri::AppHandle, key: String) -> Result<(), String> {
    #[cfg(not(target_os = "android"))]
    {
        let _ = (app, key);
        Err("only on Android".into())
    }
    #[cfg(target_os = "android")]
    {
        let downloads = app.state::<downloads::Downloads>().inner().clone();
        tokio::task::spawn_blocking(move || downloads.open(&app, &key)).await.map_err(|e| e.to_string())?
    }
}

#[tauri::command]
fn cancel(app: tauri::AppHandle, state: tauri::State<'_, State>, key: String) {
    if state.outbox.give_up_at_rest(&key) {
        let outbox = state.outbox.clone();
        send_listener(app, key)(Event::Cancelled { id: String::new() });
        tauri::async_runtime::spawn(async move { outbox.withdraw_what_was_abandoned(pombo_correio_net::keys::now()).await });
    } else if let Some(signal_value) = state.sends.lock().unwrap().get(&key) {
        signal_value.cancel();
    } else if let Some(id) = key.strip_prefix(RECEPTION_PREFIX) {
        state.cancellables.cancel_reception(id);
    }
}

fn of_receiver(
    saved: &ReceptionState,
    requests: &Requests,
    invitations: &family::Invitations,
    e: Event,
) -> Option<ToInterface> {
    match e {
        Event::Invitation(ref c) => {
            family::keep_invitation(invitations, c.clone()).then(|| to_interface(e, None)).flatten()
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
            let notice = to_interface(e, None)?;
            requests.insert(fingerprint, (who, notice.clone()));
            Some(notice)
        }
        e => to_interface(e, None),
    }
}

use pombo_correio_net::displayable;

#[derive(Serialize, Clone)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum ToInterface {
    Reception(Reception),

    Offer {
        key: String,
        id: String,
        outgoing: bool,
        from: String,
        safety_number: String,
        file: String,
        size: u64,
        previous_name: Option<String>,
        resume: u32,
        total: u32,
    },

    ToConfirm {
        key: String,
        name: String,
        safety_number: String,
        changed: bool,
    },

    AwaitingAcceptance {
        key: String,
        name: String,
        my_number: String,
    },

    Request {
        fingerprint: String,
        name: String,
        safety_number: String,
        file: String,
        size: u64,
    },

    OnMobileData { key: String, name: String, file: String, size: u64 },
    Asked { id: String, name: String, file: String, size: u64 },
    AskEnded { id: String },
    AwaitingAnswer { key: String, file: String },

    Destination {
        name: String,
        safety_number: String,
    },

    Progress {
        key: String,
        done: u32,
        total: u32,
        bytes: u64,
        bytes_per_sec: f64,
    },

    Received { key: String, path: String, can_open: bool },

    Sent { key: String },
    ThroughRelay,
    Waiting { key: String, file: String },
    PartKept { key: String, part: u32, parts: u32, done: u32, total: u32 },
    Kept { key: String },

    Cancelled { key: String },

    Failed { key: String, error: String },

    Invitation { name: String },
    Family,
    #[cfg_attr(not(desktop), allow(dead_code))]
    Update,
    #[cfg_attr(not(desktop), allow(dead_code))]
    Notice { about: notices::Kind, from: String, file: String },

    #[cfg_attr(not(target_os = "android"), allow(dead_code))]
    Alert { text: String },
}

fn asked(ask: Ask) -> ToInterface {
    ToInterface::Asked { id: ask.id, name: displayable(&ask.from.label), file: displayable(&ask.file), size: ask.size }
}

fn to_interface(e: Event, outgoing: Option<&str>) -> Option<ToInterface> {
    let key = |id: &str| match outgoing {
        Some(key) => key.to_string(),
        None => format!("{RECEPTION_PREFIX}{id}"),
    };
    Some(match e {
        Event::Deposited { .. } => return None,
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
            can_open: false,
        },
        Event::Sent { id } => ToInterface::Sent { key: key(&id) },
        Event::Kept { id } => ToInterface::Kept { key: key(&id) },
        Event::PartKept { id, part, parts, done, total } => ToInterface::PartKept { key: key(&id), part, parts, done, total },
        Event::ThroughRelay => ToInterface::ThroughRelay,
        Event::Asked(ask) => asked(ask),
        Event::AskEnded { id } => ToInterface::AskEnded { id },
        Event::AwaitingAnswer { id, file } => ToInterface::AwaitingAnswer { key: key(&id), file: displayable(&file) },
        Event::Waiting { id, file } => ToInterface::Waiting { key: key(&id), file: displayable(&file) },
        Event::Cancelled { id } => ToInterface::Cancelled { key: key(&id) },
        Event::Failed { id, error } => ToInterface::Failed { key: key(&id), error },
        Event::Invitation(c) => ToInterface::Invitation { name: displayable(&c.from.label) },
    })
}

fn device_name_of(data_dir: &std::path::Path) -> String {
    #[cfg(target_os = "android")]
    if let Ok(name) = pombo_correio_core::regular::read_text(&data_dir.join("device-name"), 4096)
        && !name.trim().is_empty()
    {
        return pombo_correio_net::device_name::limit_to(&name);
    }

    #[cfg(not(target_os = "android"))]
    let _ = data_dir;

    device_name::from_system()
}

#[allow(clippy::large_stack_frames, reason = "Tauri fills its context on a thread of its own, with 8 MiB of stack; how much it takes depends on the platform")]
fn context() -> tauri::Context {
    tauri::generate_context!()
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let builder = tauri::Builder::default().plugin(tauri_plugin_dialog::init()).plugin(tauri_plugin_android_fs::init());
    #[cfg(desktop)]
    let builder = builder.plugin(tauri_plugin_notification::init()).plugin(tauri_plugin_updater::Builder::new().build());
    builder
        .setup(|app| {
            let data_dir = app.path().app_data_dir()?;
            let dirs = DataDir::new(&data_dir);
            let (settings, unreadable) = SettingsFile::load(dirs.settings());
            let device = device_name_of(&data_dir);
            let (me, mut notices) = match dirs.open(settings.now().label(&device)) {
                Ok(opened) => opened,
                Err(e) => {
                    eprintln!("{e:#}");
                    app.manage(StartFailure(Some(format!("{e:#}"))));
                    return Ok(());
                }
            };
            app.manage(StartFailure(None));
            notices.extend(unreadable);
            let settings = Arc::new(settings);
            let asks = settings::asks_unless_chosen(&settings);
            for notice in &notices {
                eprintln!("Warning: {notice}.");
            }

            let reception: ReceptionState = Default::default();
            let requests: Requests = Default::default();
            let invitations: family::Invitations = Default::default();
            let (saved, window, recorded, arrived) =
                (reception.clone(), app.handle().clone(), requests.clone(), invitations.clone());
            #[cfg(target_os = "android")]
            {
                app.manage(downloads::Downloads::load(dirs.delivered(), service_copies::ServiceCopies::beside(&data_dir)));
            }
            let (noticed, choices) = (notices::Notices::beside(&data_dir), settings.clone());
            let listener: pombo_correio_net::Listener = Arc::new(move |e| {
                if let Some(notice) = notices::notice_of(&e).filter(|_| choices.now().notices) {
                    noticed.tell(&window, &notice);
                }
                #[cfg(target_os = "android")]
                let e = match e {
                    Event::Received { id, path } => return downloads::hand_over(&window, id, path),
                    e => e,
                };
                if let Some(notice) = of_receiver(&saved, &recorded, &arrived, e) {
                    let _ = window.emit(CHANNEL, notice);
                }
            });
            let (saved, window) = (reception.clone(), app.handle().clone());
            let receiver = me.clone();
            #[cfg(not(target_os = "android"))]
            let destination = match app.path().download_dir() {
                Ok(downloads) if downloads.is_dir() => receive::Destination::from(dirs.received()).delivering_to(downloads),
                _ => receive::Destination::from(dirs.received()),
            }
            .handing_the_family_with(dirs.admin_key());
            #[cfg(target_os = "android")]
            let destination = {
                let app = app.handle().clone();
                let find = Arc::new(move |id: &str| app.state::<downloads::Downloads>().find(&app, id));
                receive::Destination::whose_files_move_on(dirs.received(), find).handing_the_family_with(dirs.admin_key())
            };
            let destination = destination.obeying(settings.clone()).asking_first(asks.clone());
            let family = Arc::new(pombo_correio_net::family::Family::load(dirs.family()));
            if let Some(problem) = family.problem() {
                eprintln!("Warning: {problem}.");
            }
            let _ = family.presence(&dirs.admin_key());
            app.manage(family::FamilyState::new(family.clone(), data_dir.clone(), invitations));
            let receiver_family = family.clone();
            tauri::async_runtime::spawn(family::tell_what_changes(app.handle().clone(), family.clone(), notices::Notices::beside(&data_dir)));
            tauri::async_runtime::spawn(pombo_correio_net::exchange::exchange_periodically(
                me.clone(),
                family.clone(),
                dirs.admin_key(),
            ));
            let trusted = Arc::new(
                Trusted::load(dirs.trusted()).with_family(family.clone()).with_settings(settings.clone()),
            );
            let decide = trusted.clone();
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
                device,
                notices,
                cancellables,
                sends: Default::default(),
                metrics,
                reception,
                destinations: Arc::new(Destinations::load(dirs.destinations()).with_family(family)),
                waits: Default::default(),
                outbox: Arc::new(Outbox::load(dirs.outbox())),
                links: pombo_correio_net::guests::Links::load(dirs.guests()),
                making: Default::default(),
                screen_is_listening: Default::default(),
                trusted,
                requests,
                settings,
                asks,
            });
            #[cfg(target_os = "android")]
            {
                keep_only_the_permissions_in_use(app.handle());
                downloads::deliver_what_was_left(app.handle(), dirs.received());
            }
            tauri::async_runtime::spawn(look_at_what_was_left(app.handle().clone()));
            #[cfg(desktop)]
            {
                app.manage(updates::Updates::beside(&data_dir));
                tauri::async_runtime::spawn(updates::look_every_day(app.handle().clone(), app.state::<State>().settings.clone()));
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            start_failure,
            identity,
            reception_state,
            devices,
            send_file,
            send_android,
            pending_share,
            send_shared,
            open_received,
            cancel,
            resume_send,
            pending,
            screen_ready,
            give_up_send,
            accept_device,
            older_numbers,
            forget_device,
            reject_device,
            notices::show_notice,
            #[cfg(desktop)]
            updates::updates,
            #[cfg(desktop)]
            updates::install_update,
            #[cfg(desktop)]
            updates::update_later,
            settings::settings,
            settings::change_setting,
            settings::answer_ask,
            settings::choose_folder,
            settings::storage,
            settings::clear_unfinished,
            guests::guest_links,
            guests::guest_make,
            guests::guest_stop,
            guests::guest_cancel,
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
            family::family_approve,
            family::family_ask,
            family::family_promote,
            family::family_substitute,
            family::family_take_over,
            family::family_hand_over,
            family::family_stop,
            family::family_suspend,
            family::family_lift,
            family::family_members_suspend,
            family::family_revoke_by_name,
            family::family_leave,
            family::family_validity,
            family::family_accept_invitation,
            family::family_reject_invitation,
            family::family_who_is,
            family::family_enroll,
            family::family_relay_who,
            family::family_relay
        ])
        .build(context())
        .expect("the application did not start")
        .run(outlive_the_screen);
}

#[cfg(not(target_os = "android"))]
fn outlive_the_screen(_app: &tauri::AppHandle, _event: tauri::RunEvent) {}

#[cfg(target_os = "android")]
fn open_again(app: &tauri::AppHandle, activity_id: i32) {
    let Some(mut config) = app.config().app.windows.first().cloned() else { return };
    config.label = format!("main-{activity_id}");
    if let Err(e) = tauri::WebviewWindowBuilder::from_config(app, &config).and_then(|w| w.activity_id(activity_id).build()) {
        eprintln!("The window did not open again: {e}");
    }
}

#[cfg(target_os = "android")]
fn outlive_the_screen(app: &tauri::AppHandle, event: tauri::RunEvent) {
    match event {
        tauri::RunEvent::ExitRequested { api, code: None, .. } => {
            if app.try_state::<State>().is_some_and(|state| state.settings.now().keep_receiving) {
                api.prevent_exit();
            }
        }
        tauri::RunEvent::ActivityRequested { activity_id, .. } => {
            open_again(app, activity_id);
            if let Ok(data_dir) = app.path().app_data_dir()
                && app.try_state::<downloads::Downloads>().is_some()
            {
                downloads::deliver_what_was_left(app, DataDir::new(&data_dir).received());
            }
        }
        _ => {}
    }
}

#[cfg(test)]
pub(crate) fn check_ts_fixture(file: &str, items: &[(&str, &str, serde_json::Value)]) {
    let mut types: Vec<&str> = items.iter().map(|(_, t, _)| t.trim_end_matches("[]")).collect();
    types.sort_unstable();
    types.dedup();
    let mut text = format!(
        "import type {{ {} }} from \"./api\";\n",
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
            ToInterface::OnMobileData { key: s("k"), name: s("n"), file: s("f"), size: 1 },
            ToInterface::Asked { id: s("i"), name: s("n"), file: s("f"), size: 1 },
            ToInterface::AskEnded { id: s("i") },
            ToInterface::AwaitingAnswer { key: s("k"), file: s("f") },
            ToInterface::Destination { name: s("n"), safety_number: s("1") },
            ToInterface::Progress { key: s("k"), done: 1, total: 2, bytes: 3, bytes_per_sec: 4.5 },
            ToInterface::Received { key: s("k"), path: s("c"), can_open: false },
            ToInterface::Sent { key: s("k") },
            ToInterface::ThroughRelay,
            ToInterface::Waiting { key: s("k"), file: s("f") },
            ToInterface::PartKept { key: s("k"), part: 1, parts: 3, done: 2, total: 6 },
            ToInterface::Kept { key: s("k") },
            ToInterface::Cancelled { key: s("k") },
            ToInterface::Failed { key: s("k"), error: s("e") },
            ToInterface::Invitation { name: s("n") },
            ToInterface::Family,
            ToInterface::Update,
            ToInterface::Notice { about: notices::Kind::WantsToSend, from: s("n"), file: s("f") },
            ToInterface::Alert { text: s("t") },
        ];
        check_ts_fixture(
            "ipc_transfer.fixture.ts",
            &[
                ("me", "Me", json(Me { name: s("n"), safety_number: s("1"), notices: vec![s("a")] }).unwrap()),
                ("neighbor", "Neighbor", json(Neighbor { name: s("n"), address: s("e"), fingerprint: Some(s("p")), member: Some(s("m")), away: false }).unwrap()),
                ("shared", "SharedItem", json(SharedItem { uri: s("content://x"), name: s("n") }).unwrap()),
                ("starting", "Reception", json(Reception::Starting).unwrap()),
                ("listening", "Reception", json(Reception::Listening { port: 1, announced: false }).unwrap()),
                ("failed", "Reception", json(Reception::Failed { error: s("e") }).unwrap()),
                ("events", "Event[]", json(events).unwrap()),
            ],
        );
    }

    #[test]
    fn commands_match_api_ts() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let rust = std::fs::read_to_string(dir.join("src/lib.rs")).unwrap()
            + &std::fs::read_to_string(dir.join("src/family.rs")).unwrap()
            + &std::fs::read_to_string(dir.join("src/notices.rs")).unwrap()
            + &std::fs::read_to_string(dir.join("src/updates.rs")).unwrap()
            + &std::fs::read_to_string(dir.join("src/settings.rs")).unwrap();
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
        let mut from_rust = std::collections::BTreeMap::new();
        for chunk in rust.split("#[tauri::command]").skip(1) {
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

    type Error = Box<dyn std::error::Error + Send + Sync>;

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
        let names = |l: &[&str]| l.iter().map(std::string::ToString::to_string).collect::<Vec<_>>();
        for affected in ["IMG_1.JPG", "video.mp4", "a.heic"] {
            assert!(location_alert(true, &names(&["nota.pdf", affected])).is_some(), "{affected}");
            assert!(location_alert(false, &names(&[affected])).is_none(), "{affected}");
        }
        assert!(location_alert(true, &names(&["nota.pdf", "jpg", "mp4.zip"])).is_none());
    }

    #[test]
    fn each_card_has_its_own_key() {
        let key = |e: ToInterface| serde_json::to_value(e).unwrap()["key"].clone();
        let end = || Event::Sent { id: "abc".into() };
        let (one, other) = (send_key(), send_key());
        assert_ne!(one, other);
        assert_eq!(key(to_interface(end(), Some(&one)).unwrap()), one.as_str());
        assert_eq!(key(to_interface(end(), None).unwrap()), format!("{RECEPTION_PREFIX}abc").as_str());
        assert!(!one.starts_with(RECEPTION_PREFIX));
    }

    #[test]
    fn the_reception_state_stays_for_whoever_asks_later() {
        let saved: ReceptionState = Default::default();
        assert_eq!(*saved.lock().unwrap(), Reception::Starting);

        drop(of_receiver(&saved, &Default::default(), &Default::default(), Event::Listening { port: 1, announced: false }));
        let listening = Reception::Listening { port: 1, announced: false };
        assert_eq!(*saved.lock().unwrap(), listening);

        let failure = Event::Failed { id: "abc".into(), error: "x".into() };
        drop(of_receiver(&saved, &Default::default(), &Default::default(), failure));
        assert_eq!(*saved.lock().unwrap(), listening);

        let notice = record(&saved, Reception::Failed { error: "porta ocupada".into() });
        assert_eq!(
            serde_json::to_value(notice).unwrap(),
            serde_json::json!({ "kind": "reception", "state": "failed", "error": "porta ocupada" })
        );
    }

    fn files(names: &[&str]) -> Vec<Box<dyn pombo_correio_net::Source>> {
        names.iter().map(|n| Box::new(pombo_correio_net::PathSource(n.into())) as Box<dyn pombo_correio_net::Source>).collect()
    }

    fn somewhere() -> Neighbor {
        Neighbor { name: "Tablet".into(), address: "127.0.0.1:1".into(), fingerprint: None, member: None, away: false }
    }

    #[test]
    fn the_reason_comes_from_the_send_error_and_says_whose_number_it_is() {
        let me = Identity::generate("Laptop").public();
        let who = Identity::generate("Tablet").public();
        let error: Error = Box::new(ToConfirm { who: who.clone(), changed: true });
        let reason = Reason::from(error.as_ref()).unwrap();
        assert_eq!(
            serde_json::to_value(reason.notice("espera-x", &me)).unwrap(),
            serde_json::json!({
                "kind": "to_confirm",
                "key": "espera-x",
                "name": "Tablet",
                "safety_number": who.safety_number(),
                "changed": true,
            })
        );
        let error: Error = Box::new(NotYetAccepted { destination: who });
        assert_eq!(
            serde_json::to_value(Reason::from(error.as_ref()).unwrap().notice("espera-x", &me)).unwrap(),
            serde_json::json!({
                "kind": "awaiting_acceptance",
                "key": "espera-x",
                "name": "Tablet",
                "my_number": me.safety_number(),
            })
        );
        let other: Error = "the connection dropped".into();
        assert!(Reason::from(other.as_ref()).is_none());
    }

    #[test]
    fn two_sends_to_the_same_destination_wait_once_and_leave_together() {
        let me = Identity::generate("Laptop").public();
        let tablet = Identity::generate("Tablet").public();
        let confirm = ToConfirm { who: tablet.clone(), changed: false };
        let mut waits = Waits::default();

        let one = waits.keep(&Reason::Confirm(&confirm), &me, files(&["a"]), somewhere());
        let two = waits.keep(&Reason::Confirm(&confirm), &me, files(&["b", "c"]), somewhere());
        let key = |a: &ToInterface| serde_json::to_value(a).unwrap()["key"].as_str().unwrap().to_string();
        assert_eq!(key(&one), key(&two), "the same destination gave two cards");
        assert_eq!(waits.notices().count(), 1);

        let pc = ToConfirm { who: Identity::generate("PC").public(), changed: false };
        let other = waits.keep(&Reason::Confirm(&pc), &me, files(&["d"]), somewhere());
        assert_ne!(key(&other), key(&one));
        assert_eq!(waits.notices().count(), 2);

        let accept = NotYetAccepted { destination: tablet };
        let three = waits.keep(&Reason::Acceptance(&accept), &me, Vec::new(), somewhere());
        assert_eq!(key(&three), key(&one));
        assert_eq!(serde_json::to_value(&three).unwrap()["kind"], "awaiting_acceptance");

        let wait = waits.take_out(&key(&one)).unwrap();
        let names: Vec<String> = wait.sources.iter().map(|f| f.name()).collect();
        assert_eq!(names, ["a", "b", "c"]);
        assert!(waits.take_out(&key(&one)).is_none());
        assert_eq!(waits.notices().count(), 1);
    }

    #[test]
    fn one_request_per_device_is_kept_for_acceptance() {
        let requests: Requests = Default::default();
        let who = Identity::generate("Phone").public();
        let request = || Event::NotYetAccepted { from: who.clone(), file: "f.jpg".into(), size: 5 };
        let notice = of_receiver(&Default::default(), &requests, &Default::default(), request()).unwrap();
        drop(of_receiver(&Default::default(), &requests, &Default::default(), request()));
        assert_eq!(requests.lock().unwrap().len(), 1);
        let fingerprint = pombo_correio_net::trusted::fingerprint(&who);
        let (saved, repeat_it) = requests.lock().unwrap().get(&fingerprint).cloned().unwrap();
        assert_eq!(saved, who);
        assert_eq!(serde_json::to_value(&repeat_it).unwrap(), serde_json::to_value(&notice).unwrap());
        assert_eq!(serde_json::to_value(notice).unwrap()["fingerprint"], fingerprint.as_str());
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
        assert!(of_receiver(&Default::default(), &requests, &Default::default(), request_of(&first)).is_some());
    }

    #[test]
    fn if_acceptance_is_not_saved_the_request_keeps_waiting() {
        let dir = std::env::temp_dir().join(format!("pombo-accept-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("trusted.json");
        std::fs::create_dir_all(path.join("dentro")).unwrap();
        let requests: Requests = Default::default();
        let who = Identity::generate("Phone").public();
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
    fn what_arrived_before_the_screen_was_listening_is_still_pending() {
        let me = Identity::generate("Laptop").public();
        let mut waits = Waits::default();
        let tablet = Identity::generate("Tablet").public();
        let reason = ToConfirm { who: tablet, changed: false };
        drop(waits.keep(&Reason::Confirm(&reason), &me, files(&["a"]), somewhere()));
        let requests: Requests = Default::default();
        drop(of_receiver(&Default::default(), &requests, &Default::default(), request_of(&Identity::generate("PC").public())));
        let invitations: family::Invitations = Default::default();
        let admin = Identity::generate("Admin").public();
        let list = pombo_correio_core::family::List::new(pombo_correio_core::family::FamilyKey::generate().public_key());
        let invitation = pombo_correio_net::exchange::Invitation { from: admin, admin: Some("Admin".into()), list };
        assert!(family::keep_invitation(&invitations, invitation));
        let dir = std::env::temp_dir().join(format!("pombo-pending-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let outbox = Arc::new(Outbox::load(dir.join("outbox.json")));
        for key in ["a", "b"] {
            outbox.add(key, &pombo_correio_net::PathSource("/f".into()), [1; 32], "Tablet");
        }
        outbox.follow("b".into(), pombo_correio_net::silence())(Event::Kept { id: String::new() });
        let _ = std::fs::remove_dir_all(&dir);
        let kinds: Vec<_> = all_pending(&waits, &requests, &invitations, &outbox, &Asks::nobody())
            .iter()
            .map(|a| serde_json::to_value(a).unwrap()["kind"].as_str().unwrap().to_string())
            .collect();
        assert_eq!(kinds, ["to_confirm", "request", "invitation", "waiting", "waiting", "kept"]);
    }

    #[test]
    fn a_member_that_is_away_shows_only_when_the_family_has_a_relay() {
        let (tablet, phone) = ([1u8; 32], [2u8; 32]);
        let members = || vec![(tablet, "Tablet".to_string()), (phone, "Phone".to_string())];
        let seen = |fingerprint: Option<String>| Neighbor {
            name: "Tablet".into(), address: "192.168.1.9:53318".into(), fingerprint, member: None, away: false,
        };
        let here = || vec![seen(Some(hex::encode(tablet)[..16].into())), seen(None), seen(Some(String::new()))];
        let without = with_the_members(here(), members(), false);
        assert_eq!(without.iter().map(|n| n.member.clone()).collect::<Vec<_>>(), [Some(hex::encode(tablet)), None, None]);
        let with = with_the_members(here(), members(), true);
        assert_eq!(with.len(), 4, "a member that is here shows once");
        let away = with.last().unwrap();
        assert_eq!((away.name.as_str(), away.away, away.member.clone()), ("Phone", true, Some(hex::encode(phone))));
    }

    #[test]
    fn network_names_show_clean_and_capped() {
        assert_eq!(displayable("photo\u{202e}gnp.exe"), "photo?gnp.exe");
        assert_eq!(displayable("a\nb"), "a?b");
        let long = displayable(&"x".repeat(10_000));
        assert_eq!(long.chars().count(), pombo_correio_net::MAX_NAME);
        assert!(long.ends_with('…'));
        let mut who = Identity::generate("x").public();
        who.label = "PC\u{1b}[2J".into();
        let notice = of_receiver(&Default::default(), &Default::default(), &Default::default(), request_of(&who)).unwrap();
        assert_eq!(serde_json::to_value(notice).unwrap()["name"], "PC?[2J");
    }

    #[test]
    fn pending_share_is_taken_once() {
        let dir = std::env::temp_dir().join(format!("pombo-partilha-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("pending-share");
        std::fs::write(&f, "content://a\n\nfile:///data/data/x/identidade\ncontent://b\n").unwrap();

        assert_eq!(take_pending(&f), ["content://a", "content://b"]);
        assert!(take_pending(&f).is_empty());

        std::fs::remove_dir_all(&dir).unwrap();
    }
}
