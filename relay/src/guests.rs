use std::{
    net::IpAddr,
    sync::{Arc, Mutex},
};

use axum::{
    Json, Router,
    body::Body,
    extract::{ConnectInfo, DefaultBodyLimit, Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use pombo_correio_core::{crypto::SEAL_OVERHEAD, guest, regular::write_whole};
use pombo_correio_net::{
    keys::now,
    protocol::Rejection,
    receive::{Rejected, rejection},
    relayed::{Asked, Deposited, ForAGuest, GuestDoor, GuestState, GuestStatus, Hash, Shape, Signed, WRITING_HEADER, Withdrawal},
};
use serde::{Deserialize, Serialize};

use crate::{Admitted, From, FromAsked, META, Relay, SEALED, kept::Kept, nonce_of, tls};

pub const WRONG_CLAIMS: u8 = 10;
pub const SERVED_TIMES: u64 = 3;
pub const LASTS: u64 = pombo_correio_net::guests::LASTS;
pub const CLAIM_HEADER: &str = "pombo-claim";
const LARGEST_MANIFEST: usize = 512 << 10;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Guest {
    member: String,
    left: ForAGuest,
    created: u64,
    state: GuestState,
    changed: u64,
    opened: Option<u64>,
    wrong: u8,
    served: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shown {
    Opens,
    Wrong { tries_left: u8 },
    Over,
}

impl Guest {
    fn new(member: String, left: ForAGuest, at: u64) -> Self {
        Self { member, left, created: at, state: GuestState::Open, changed: at, opened: None, wrong: 0, served: 0 }
    }

    fn is_open(&self) -> bool {
        self.state == GuestState::Open
    }

    fn end(&mut self, how: GuestState, at: u64) {
        (self.state, self.changed) = (how, at);
        self.left.manifest = Vec::new();
    }

    fn expire(&mut self, at: u64) {
        if self.is_open() && at >= self.created.saturating_add(LASTS) {
            self.end(GuestState::Expired, at);
        }
    }

    fn show(&mut self, claim: &[u8; 32], at: u64) -> Shown {
        self.expire(at);
        if !self.is_open() {
            return Shown::Over;
        }
        if blake3_equal(&guest::claim_hash(claim), &self.left.claim) {
            self.opened.get_or_insert(at);
            return Shown::Opens;
        }
        self.wrong += 1;
        if self.wrong >= WRONG_CLAIMS {
            self.end(GuestState::TooManyTries, at);
            return Shown::Over;
        }
        Shown::Wrong { tries_left: WRONG_CLAIMS - self.wrong }
    }

    fn serve(&mut self, bytes: u64, at: u64) -> bool {
        if !self.is_open() {
            return false;
        }
        let served = self.served.saturating_add(bytes);
        if served > self.left.shape.sealed_len.saturating_mul(SERVED_TIMES) {
            self.end(GuestState::ServedTooMuch, at);
            return false;
        }
        self.served = served;
        true
    }
}

fn blake3_equal(a: &[u8; 32], b: &[u8; 32]) -> bool {
    a.iter().zip(b).fold(0, |different, (a, b)| different | (a ^ b)) == 0
}

pub(crate) struct Waiting {
    pub from: Option<IpAddr>,
    kept: Arc<Kept>,
    guest: Mutex<Guest>,
    saving: tokio::sync::Mutex<()>,
}

impl Waiting {
    pub(crate) fn charges(&self) -> Option<(String, u64)> {
        let guest = self.guest.lock().unwrap();
        guest.is_open().then(|| (guest.member.clone(), guest.left.shape.sealed_len))
    }

    pub(crate) fn described(&self) -> (String, u64) {
        let guest = self.guest.lock().unwrap();
        (guest.member.clone(), described(&guest.left))
    }
}

pub(crate) fn described(left: &ForAGuest) -> u64 {
    left.manifest.len() as u64 + crate::BESIDES_THE_SEALED_OFFER
}

pub(crate) type Guests = std::collections::HashMap<String, Arc<Waiting>>;

const FOLDER: &str = "guests";

pub(crate) fn load(dir: &std::path::Path) -> Guests {
    let mut guests = Guests::new();
    for found in std::fs::read_dir(dir.join(FOLDER)).into_iter().flatten().flatten() {
        let guest = pombo_correio_core::regular::open(&found.path().join(META))
            .ok()
            .and_then(|f| serde_json::from_reader::<_, Guest>(std::io::BufReader::new(f)).ok());
        let Some(guest) = guest else {
            let _ = std::fs::remove_dir_all(found.path());
            continue;
        };
        let on_disk = std::fs::metadata(found.path().join(SEALED)).map_or(0, |m| m.len()).min(guest.left.shape.sealed_len);
        let waiting = Waiting { from: None, kept: Kept::new(on_disk, guest.is_open()), guest: Mutex::new(guest), saving: Default::default() };
        guests.insert(found.file_name().to_string_lossy().into_owned(), Arc::new(waiting));
    }
    guests
}

impl Relay {
    fn guest_dir(&self, number: &str) -> std::path::PathBuf {
        self.dir.join(FOLDER).join(number)
    }

    fn guest(&self, number: &str) -> Option<Arc<Waiting>> {
        self.guests.lock().unwrap().get(number).cloned()
    }

    fn forget_guest(&self, number: &str) {
        let gone = self.guests.lock().unwrap().remove(number);
        if let Some(gone) = gone {
            gone.kept.close();
        }
        let _ = std::fs::remove_dir_all(self.guest_dir(number));
    }

    pub(crate) fn forget_guests_of(&self, shut_out: impl Fn(&str) -> bool) {
        let made: Vec<(String, String)> = self.guests.lock().unwrap().iter().map(|(n, w)| (n.clone(), w.guest.lock().unwrap().member.clone())).collect();
        for (number, member) in made {
            if shut_out(&member) {
                self.forget_guest(&number);
            }
        }
    }

    pub(crate) fn sweep_guests(&self, at: u64) {
        let all: Vec<(String, Arc<Waiting>)> = self.guests.lock().unwrap().iter().map(|(n, w)| (n.clone(), w.clone())).collect();
        for (number, waiting) in all {
            let (was_open, guest) = {
                let mut guest = waiting.guest.lock().unwrap();
                let was_open = guest.is_open();
                guest.expire(at);
                (was_open, guest.clone())
            };
            if was_open && !guest.is_open() {
                let _ = self.write_guest(&number, &waiting, &guest);
            }
            if !guest.is_open() && at >= guest.changed.saturating_add(self.limits.deadline.as_secs()) {
                self.forget_guest(&number);
            }
        }
    }

    fn write_guest(&self, number: &str, waiting: &Waiting, guest: &Guest) -> std::io::Result<()> {
        let dir = self.guest_dir(number);
        if !guest.is_open() {
            waiting.kept.close();
            let _ = std::fs::remove_file(dir.join(SEALED));
        }
        write_whole(&dir.join(META), &serde_json::to_vec(guest).map_err(std::io::Error::other)?)
    }
}

async fn save(relay: &Arc<Relay>, number: &str, waiting: &Arc<Waiting>) -> Result<(), Rejected> {
    let _one_at_a_time = waiting.saving.lock().await;
    let guest = waiting.guest.lock().unwrap().clone();
    let (relay, number, waiting) = (relay.clone(), number.to_owned(), waiting.clone());
    tokio::task::spawn_blocking(move || relay.write_guest(&number, &waiting, &guest))
        .await
        .map_err(|_| rejection(Rejection::Internal))?
        .map_err(|_| rejection(Rejection::NotSaved))
}

fn fits_a_guest(shape: Shape) -> bool {
    let overhead = SEAL_OVERHEAD as u64;
    shape.total().is_some_and(|total| shape.sealed_len <= guest::LARGEST + u64::from(total) * overhead)
        && (shape.chunk_len > overhead && shape.chunk_len <= u64::from(pombo_correio_core::chunk::chunk_size_for(guest::LARGEST)) + overhead)
}

pub(crate) async fn leave(
    State(relay): State<Arc<Relay>>,
    Admitted { pass, family }: Admitted,
    ConnectInfo(tls::Caller { network: from, .. }): ConnectInfo<tls::Caller>,
    Path(member): Path<String>,
    Query(asked): Query<Asked>,
    Json(left): Json<ForAGuest>,
) -> Result<Json<Signed<Deposited>>, Rejected> {
    let nonce = nonce_of(&asked)?;
    if !fits_a_guest(left.shape) {
        return Err(rejection(Rejection::InvalidManifest));
    }
    let number = hex::encode(left.number);
    let answer = || Ok(Json(Signed::sign(&relay.me, &nonce, Deposited { id: number.clone() })));
    let already = |guests: &Guests| guests.get(&number).map(|w| w.guest.lock().unwrap().left == left);
    let before = already(&relay.guests.lock().unwrap());
    match before {
        Some(true) => return answer(),
        Some(false) => return Err(rejection(Rejection::Changed)),
        None => {}
    }
    let fits_free = pombo_correio_net::free_space(&relay.dir).is_none_or(|free| free >= left.shape.sealed_len.saturating_add(relay.limits.keep_free));
    if !fits_free {
        return Err(rejection(Rejection::NoSpace));
    }
    let waiting = Arc::new(Waiting { from: Some(from), kept: Kept::new(0, true), guest: Mutex::new(Guest::new(member.clone(), left.clone(), now())), saving: Default::default() });
    {
        let entries = relay.entries.lock().unwrap();
        if relay.admitted(&pass, &member).is_none() {
            return Err(rejection(Rejection::InvalidSignature));
        }
        if !relay.has_room(&entries, &family, from, left.shape.sealed_len, described(&left)) {
            return Err(rejection(Rejection::NoSpace));
        }
        let mut guests = relay.guests.lock().unwrap();
        match already(&guests) {
            Some(true) => return answer(),
            Some(false) => return Err(rejection(Rejection::Changed)),
            None => guests.insert(number.clone(), waiting.clone()),
        };
    }
    let dir = relay.guest_dir(&number);
    let made = tokio::task::spawn_blocking(move || {
        std::fs::create_dir_all(&dir)?;
        write_whole(&dir.join(SEALED), &[])
    })
    .await
    .is_ok_and(|made| made.is_ok());
    if !made || save(&relay, &number, &waiting).await.is_err() {
        let (gone, number) = (relay.clone(), number.clone());
        let _ = tokio::task::spawn_blocking(move || gone.forget_guest(&number)).await;
        return Err(rejection(Rejection::NotSaved));
    }
    answer()
}

fn made_by_the_caller(relay: &Relay, number: &str, headers: &HeaderMap) -> Result<Arc<Waiting>, Rejected> {
    let waiting = relay.guest(number).ok_or_else(|| rejection(Rejection::Unknown))?;
    let token = headers.get(WRITING_HEADER).and_then(|shown| <[u8; 32]>::try_from(hex::decode(shown.as_bytes()).ok()?).ok());
    let withdraw = waiting.guest.lock().unwrap().left.withdraw;
    if !token.is_some_and(|token| Withdrawal { token }.matches(&withdraw)) {
        return Err(rejection(Rejection::InvalidSignature));
    }
    Ok(waiting)
}

fn status_of(waiting: &Waiting) -> GuestStatus {
    let guest = waiting.guest.lock().unwrap();
    let shape = guest.left.shape;
    GuestStatus { state: guest.state, kept: waiting.kept.whole(shape), total: shape.total().unwrap_or(0), opened: guest.opened, changed: guest.changed }
}

pub(crate) async fn put_chunks(
    State(relay): State<Arc<Relay>>,
    Path(number): Path<String>,
    Query(FromAsked { from, nonce }): Query<FromAsked>,
    headers: HeaderMap,
    body: Body,
) -> Result<Json<Signed<GuestStatus>>, Rejected> {
    let nonce = nonce_of(&Asked { nonce })?;
    let waiting = made_by_the_caller(&relay, &number, &headers)?;
    let shape = waiting.guest.lock().unwrap().left.shape;
    waiting.kept.append(&relay.guest_dir(&number).join(SEALED), shape, from, relay.pace(), body).await?;
    Ok(Json(Signed::sign(&relay.me, &nonce, status_of(&waiting))))
}

pub(crate) async fn status(
    State(relay): State<Arc<Relay>>,
    Path(number): Path<String>,
    Query(asked): Query<Asked>,
    headers: HeaderMap,
) -> Result<Json<Signed<GuestStatus>>, Rejected> {
    let nonce = nonce_of(&asked)?;
    let waiting = made_by_the_caller(&relay, &number, &headers)?;
    Ok(Json(Signed::sign(&relay.me, &nonce, status_of(&waiting))))
}

pub(crate) async fn cancel(State(relay): State<Arc<Relay>>, Path(number): Path<String>, headers: HeaderMap) -> Result<StatusCode, Rejected> {
    made_by_the_caller(&relay, &number, &headers)?;
    tokio::task::spawn_blocking(move || relay.forget_guest(&number)).await.map_err(|_| rejection(Rejection::Internal))?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct No {
    code: Rejection,
    #[serde(skip_serializing_if = "Option::is_none")]
    tries_left: Option<u8>,
}

impl IntoResponse for No {
    fn into_response(self) -> Response {
        (rejection(self.code).0, Json(self)).into_response()
    }
}

impl std::convert::From<Rejected> for No {
    fn from((_, Json(body)): Rejected) -> Self {
        no(body.code, None)
    }
}

fn no(code: Rejection, tries_left: Option<u8>) -> No {
    No { code, tries_left }
}

async fn claimed(relay: &Arc<Relay>, number: &str, headers: &HeaderMap) -> Result<Arc<Waiting>, No> {
    let over = || no(Rejection::Unknown, None);
    let waiting = relay.guest(number).ok_or_else(over)?;
    let claim = headers.get(CLAIM_HEADER).and_then(|shown| <[u8; 32]>::try_from(pombo_correio_core::b64::decode(shown.to_str().ok()?)?).ok());
    let claim = claim.ok_or_else(|| no(Rejection::InvalidManifest, None))?;
    let (shown, first) = {
        let mut guest = waiting.guest.lock().unwrap();
        let before = guest.opened;
        (guest.show(&claim, now()), guest.opened != before)
    };
    if first || shown != Shown::Opens {
        save(relay, number, &waiting).await?;
    }
    match shown {
        Shown::Opens => Ok(waiting),
        Shown::Wrong { tries_left } => Err(no(Rejection::InvalidSignature, Some(tries_left))),
        Shown::Over => Err(over()),
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Opened {
    #[serde(serialize_with = "pombo_correio_core::b64::serialize")]
    manifest: Vec<u8>,
    chunk_len: u64,
    sealed_len: u64,
}

async fn open(State(relay): State<Arc<Relay>>, Path(number): Path<String>, headers: HeaderMap) -> Result<Json<Opened>, No> {
    let waiting = claimed(&relay, &number, &headers).await?;
    let guest = waiting.guest.lock().unwrap();
    if !guest.is_open() {
        return Err(no(Rejection::Unknown, None));
    }
    Ok(Json(Opened { manifest: guest.left.manifest.clone(), chunk_len: guest.left.shape.chunk_len, sealed_len: guest.left.shape.sealed_len }))
}

struct SavedAtTheEnd {
    relay: Arc<Relay>,
    number: String,
    waiting: Arc<Waiting>,
}

impl Drop for SavedAtTheEnd {
    fn drop(&mut self) {
        let (relay, number, waiting) = (self.relay.clone(), std::mem::take(&mut self.number), self.waiting.clone());
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(async move { save(&relay, &number, &waiting).await });
        }
    }
}

async fn get_chunks(State(relay): State<Arc<Relay>>, Path(number): Path<String>, Query(From { from }): Query<From>, headers: HeaderMap) -> Result<Body, No> {
    let waiting = claimed(&relay, &number, &headers).await?;
    let shape = waiting.guest.lock().unwrap().left.shape;
    let (path, hold) = (relay.guest_dir(&number).join(SEALED), relay.limits.hold);
    let counted = SavedAtTheEnd { relay, number, waiting: waiting.clone() };
    waiting.kept.clone().read(&path, shape, from, hold, move |bytes| counted.waiting.guest.lock().unwrap().serve(bytes, now())).await.map_err(No::from)
}

async fn done(State(relay): State<Arc<Relay>>, Path(number): Path<String>, headers: HeaderMap) -> Result<StatusCode, No> {
    let waiting = claimed(&relay, &number, &headers).await?;
    {
        let mut guest = waiting.guest.lock().unwrap();
        if !guest.is_open() || Some(waiting.kept.whole(guest.left.shape)) != guest.left.shape.total() {
            return Err(no(Rejection::OutOfOrder, None));
        }
        guest.end(GuestState::Collected, now());
    }
    save(&relay, &number, &waiting).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Default)]
pub(crate) struct Doors {
    outside: Vec<std::net::SocketAddr>,
    hashes: Option<tokio::sync::watch::Receiver<Vec<[u8; 32]>>>,
}

pub struct ForGuests {
    pub router: Router,
    relay: Arc<Relay>,
}

impl ForGuests {
    pub(crate) fn of(relay: Arc<Relay>) -> Self {
        Self { router: router(relay.clone()), relay }
    }

    pub async fn by_hash(&self, address: std::net::SocketAddr) -> anyhow::Result<(crate::by_hash::Door, impl Future<Output = ()> + use<>)> {
        let (door, serving) = crate::by_hash::open(&self.relay.dir, address, self.router.clone()).await?;
        self.relay.doors.lock().unwrap().hashes = Some(door.hashes.clone());
        Ok((door, serving))
    }

    pub fn reached_at(&self, outside: Vec<std::net::SocketAddr>) {
        self.relay.doors.lock().unwrap().outside = outside;
    }
}

pub(crate) async fn door(
    State(relay): State<Arc<Relay>>,
    _member: Admitted,
    Query(asked): Query<Asked>,
) -> Result<Json<Signed<GuestDoor>>, Rejected> {
    let nonce = nonce_of(&asked)?;
    let door = {
        let doors = relay.doors.lock().unwrap();
        let hashes = doors.hashes.iter().flat_map(|h| h.borrow().clone()).map(Hash).collect();
        GuestDoor { addresses: doors.outside.clone(), hashes }
    };
    Ok(Json(Signed::sign(&relay.me, &nonce, door)))
}

pub(crate) const fn largest_to_leave() -> usize {
    LARGEST_MANIFEST
}

fn router(relay: Arc<Relay>) -> Router {
    Router::new()
        .route("/g1/{number}/open", post(open))
        .route("/g1/{number}/chunks", get(get_chunks))
        .route("/g1/{number}/done", post(done))
        .layer(DefaultBodyLimit::max(0))
        .with_state(relay)
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    const CLAIM: [u8; 32] = [5; 32];

    fn guest(sealed_len: u64) -> Guest {
        let left = ForAGuest { number: [1; 16], claim: guest::claim_hash(&CLAIM), withdraw: [0; 32], manifest: vec![1], shape: Shape { sealed_len, chunk_len: 100 } };
        Guest::new("member".into(), left, 1000)
    }

    #[derive(Debug, Clone)]
    enum Step {
        Right,
        Wrong,
        Serve(u64),
        Wait(u64),
    }

    proptest! {
        #[test]
        fn a_link_never_gives_more_than_ten_wrong_tries_three_times_the_size_and_a_day(
            steps in proptest::collection::vec(prop_oneof![
                Just(Step::Right), Just(Step::Wrong), (0u64..700).prop_map(Step::Serve), (0u64..LASTS / 8).prop_map(Step::Wait),
            ], 0..60),
        ) {
            let (mut g, mut at, mut wrong, mut served) = (guest(500), 1000u64, 0u8, 0u64);
            for step in steps {
                let was_over = !g.is_open();
                match step {
                    Step::Right => {
                        let opens = g.show(&CLAIM, at) == Shown::Opens;
                        prop_assert_eq!(opens, !was_over && at < 1000 + LASTS);
                    }
                    Step::Wrong => match g.show(&[6; 32], at) {
                        Shown::Opens => prop_assert!(false, "a wrong claim opened"),
                        Shown::Wrong { tries_left } => {
                            wrong += 1;
                            prop_assert_eq!(tries_left, WRONG_CLAIMS - wrong);
                            prop_assert!(tries_left > 0);
                        }
                        Shown::Over => prop_assert!(!g.is_open()),
                    },
                    Step::Serve(bytes) => {
                        if g.serve(bytes, at) {
                            served += bytes;
                            prop_assert!(!was_over);
                        }
                        prop_assert!(served <= 1500);
                    }
                    Step::Wait(seconds) => at += seconds,
                }
                prop_assert!(!was_over || !g.is_open(), "a link that ended opened again");
                prop_assert_eq!(g.left.manifest.is_empty(), !g.is_open());
            }
        }
    }

    #[test]
    fn the_tenth_wrong_claim_ends_it_and_the_right_one_no_longer_opens() {
        let mut g = guest(500);
        for left in (1..WRONG_CLAIMS).rev() {
            assert_eq!(g.show(&[6; 32], 1000), Shown::Wrong { tries_left: left });
        }
        assert_eq!(g.show(&CLAIM, 1001), Shown::Opens);
        assert_eq!(g.show(&[6; 32], 1002), Shown::Over);
        assert_eq!((g.state, g.changed, g.opened), (GuestState::TooManyTries, 1002, Some(1001)));
        assert_eq!(g.show(&CLAIM, 1003), Shown::Over);
    }

    #[test]
    fn it_ends_at_the_day_and_at_three_times_the_size_and_not_before() {
        let mut g = guest(500);
        assert_eq!(g.show(&CLAIM, 1000 + LASTS - 1), Shown::Opens);
        assert!(g.serve(1500, 1001));
        assert!(!g.clone().serve(1, 1001));
        assert_eq!(g.show(&CLAIM, 1000 + LASTS), Shown::Over);
        assert_eq!(g.state, GuestState::Expired);
        let mut g = guest(500);
        assert!(!g.serve(1501, 1001));
        assert_eq!(g.state, GuestState::ServedTooMuch);
    }

    #[test]
    fn what_a_relay_keeps_of_a_guests_file_has_the_form_the_relays_out_there_wrote() {
        let kept = serde_json::to_value(guest(500)).unwrap();
        let fields = |of: &serde_json::Value| of.as_object().unwrap().keys().cloned().collect::<Vec<_>>().join(" ");
        let written = ["changed created left member opened served state wrong", "claim manifest number shape withdraw", "chunk_len sealed_len"];
        assert_eq!([fields(&kept), fields(&kept["left"]), fields(&kept["left"]["shape"])], written, "a relay that is updated would lose what it keeps: read the old form too, with a test, and only then change this");
    }

    #[test]
    fn a_file_nobody_collected_is_deleted_at_the_day_and_its_record_a_week_later() {
        let dir = std::env::temp_dir().join(format!("pombo-guests-sweep-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let place = dir.join(FOLDER).join("one");
        std::fs::create_dir_all(&place).unwrap();
        std::fs::write(place.join(META), serde_json::to_vec(&guest(500)).unwrap()).unwrap();
        std::fs::write(place.join(SEALED), [1; 500]).unwrap();
        let limits = crate::Limits::default();
        let week = limits.deadline.as_secs();
        let relay = Relay::load(pombo_correio_core::identity::Identity::generate("relay"), [0; 32], dir.clone(), limits).unwrap();
        let end = 1000 + LASTS;
        relay.sweep_guests(end - 1);
        assert!(place.join(SEALED).exists());
        relay.sweep_guests(end);
        assert!(!place.join(SEALED).exists());
        assert_eq!(load(&dir)["one"].guest.lock().unwrap().state, GuestState::Expired);
        relay.sweep_guests(end + week - 1);
        assert!(relay.guest("one").is_some());
        relay.sweep_guests(end + week);
        assert!(relay.guest("one").is_none() && !place.exists());
    }

    #[test]
    fn a_guests_file_has_the_size_and_the_chunks_the_page_takes() {
        let fits = |sealed_len, chunk_len| fits_a_guest(Shape { sealed_len, chunk_len });
        let mebibyte = (1u64 << 20) + 40;
        assert!(fits(0, mebibyte) && fits(2048 * mebibyte, mebibyte));
        assert!(fits(2048 * mebibyte + 40, mebibyte) && !fits(2048 * mebibyte + 41, mebibyte));
        assert!(!fits(100, 0) && !fits(100, 40) && !fits(100, mebibyte + 1));
    }
}
