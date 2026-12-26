use pombo_correio_core::guest::Pin;
use pombo_correio_net::{
    Cancel, Event, Source, displayable,
    guests::{LASTS, Made, make},
    keys,
    relayed::GuestState,
    texts,
};
use serde::Serialize;
use tauri::{AppHandle, Manager, ipc::Channel};

use crate::{State, family::FamilyState, size_of};

#[derive(Serialize)]
pub(crate) struct GuestLink {
    number: String,
    file: String,
    size: u64,
    has_pin: bool,
    whole: bool,
    state: GuestState,
    link: Option<String>,
    seconds_left: u64,
    opened: bool,
}

impl GuestLink {
    fn of(made: &Made, now: u64) -> Self {
        Self {
            number: made.number.clone(),
            file: displayable(&made.file),
            size: made.size,
            has_pin: made.has_pin,
            whole: made.kept,
            state: made.state,
            link: made.link(),
            seconds_left: (made.at + LASTS).saturating_sub(now),
            opened: made.opened.is_some(),
        }
    }
}

#[derive(Serialize)]
pub(crate) struct Fresh {
    number: String,
    pin: Option<String>,
}

fn shown(made: &[Made], now: u64) -> Vec<GuestLink> {
    made.iter().rev().filter(|m| !m.making).map(|m| GuestLink::of(m, now)).collect()
}

fn text(e: anyhow::Error) -> String {
    format!("{e:#}")
}

#[tauri::command]
pub(crate) async fn guest_links(app: AppHandle, ask: bool) -> Vec<GuestLink> {
    let state = app.state::<State>();
    let now = keys::now();
    let made = if ask { state.links.look(now).await } else { state.links.all() };
    shown(&made, now)
}

#[cfg(target_os = "android")]
async fn picked(app: &AppHandle, _file: Option<std::path::PathBuf>) -> Result<Option<Box<dyn Source>>, String> {
    let Some(source) = crate::pick_on_android(app).await? else { return Ok(None) };
    crate::warn_of_the_location(app, &[source.name()]);
    Ok(Some(Box::new(source)))
}

#[cfg(not(target_os = "android"))]
async fn picked(_app: &AppHandle, file: Option<std::path::PathBuf>) -> Result<Option<Box<dyn Source>>, String> {
    Ok(file.map(|file| Box::new(pombo_correio_net::PathSource(file)) as Box<dyn Source>))
}

#[tauri::command]
pub(crate) async fn guest_make(app: AppHandle, file: Option<std::path::PathBuf>, with_pin: bool, progress: Channel<u32>) -> Result<Option<Fresh>, String> {
    let state = app.state::<State>();
    let relay = app.state::<FamilyState>().family.relay().ok_or(texts::NO_RELAY_FOR_A_GUEST)?;
    let Some(source) = picked(&app, file).await? else { return Ok(None) };
    if state.settings.asks_for_the_size(size_of(source.as_ref())) {
        return Err(texts::NOT_ON_MOBILE_DATA.into());
    }
    let cancel = Cancel::default();
    {
        let mut making = state.making.lock().unwrap();
        if making.is_some() {
            return Err(texts::ONE_LINK_AT_A_TIME.into());
        }
        *making = Some(cancel.clone());
    }
    let pin = with_pin.then(Pin::generate);
    let listener: pombo_correio_net::Listener = std::sync::Arc::new(move |e| {
        if let Event::Progress { done, total, .. } = e {
            let _ = progress.send(done.saturating_mul(100) / total.max(1));
        }
    });
    let made = make(&state.me, source.as_ref(), &relay, pin.as_ref(), &state.links, listener, cancel).await;
    *state.making.lock().unwrap() = None;
    Ok(made.map_err(text)?.map(|made| Fresh { number: made.number, pin: pin.map(|pin| pin.shown().to_string()) }))
}

#[tauri::command]
pub(crate) fn guest_stop(state: tauri::State<'_, State>) {
    if let Some(cancel) = state.making.lock().unwrap().as_ref() {
        cancel.cancel();
    }
}

#[tauri::command]
pub(crate) async fn guest_cancel(app: AppHandle, number: String) -> Result<Vec<GuestLink>, String> {
    let links = &app.state::<State>().links;
    links.cancel(&number).await.map_err(text)?;
    Ok(shown(&links.all(), keys::now()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guest_structures() {
        let link = |state, whole| GuestLink {
            number: "1".into(), file: "f".into(), size: 1, has_pin: true, whole, state,
            link: Some("l".into()), seconds_left: 1, opened: false,
        };
        use GuestState::{Collected, Expired, Open, ServedTooMuch, TooManyTries};
        let all: Vec<_> = [Open, Collected, Expired, TooManyTries, ServedTooMuch].map(|state| link(state, true)).into_iter().chain([link(Open, false)]).collect();
        crate::check_ts_fixture("ipc_guests.fixture.ts", &[
            ("links", "GuestLink[]", serde_json::to_value(all).unwrap()),
            ("fresh", "Fresh", serde_json::to_value(Fresh { number: "1".into(), pin: Some("000000".into()) }).unwrap()),
        ]);
    }
}
