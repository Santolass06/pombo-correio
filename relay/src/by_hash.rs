use std::{net::SocketAddr, path::Path, sync::Arc, time::Duration};

use axum::{Router, body::Body, http::Request};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use tokio::sync::watch;
use tower_service::Service;
use wtransport::{
    Connection, Endpoint, Identity, RecvStream, SendStream, ServerConfig, VarInt,
    endpoint::IncomingSession,
    tls::{Certificate, CertificateChain, PrivateKey},
};

use crate::{guests::CLAIM_HEADER, tls::{Open, Place}};

pub const FILE: &str = "guest-tls";
pub const SESSIONS_PER_ADDRESS: u32 = 16;

const DAY: u64 = 24 * 60 * 60;
const BACKDATED: u64 = DAY;
const NEXT_MADE_AFTER: u64 = 10 * DAY;
const SHOWN_FOR: u64 = 12 * DAY;
const VALID_FOR: u64 = 14 * DAY;
const LOOKED_AT_EVERY: Duration = Duration::from_secs(60 * 60);
const ASKED_WITHIN: Duration = Duration::from_secs(10);
const LONGEST_REQUEST: usize = 512;
const REQUESTS_AT_ONCE: usize = 4;
const SILENT_FOR: Duration = Duration::from_secs(30);

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Made {
    at: u64,
    #[serde(with = "pombo_correio_core::b64::vec")]
    certificate: Vec<u8>,
    #[serde(with = "pombo_correio_core::b64::vec")]
    key: Vec<u8>,
}

impl Made {
    fn new(at: u64) -> anyhow::Result<Self> {
        let when = |seconds: u64| Ok::<_, anyhow::Error>(time::OffsetDateTime::from_unix_timestamp(i64::try_from(seconds)?)?);
        let from = at.saturating_sub(BACKDATED);
        let identity = Identity::self_signed_builder().subject_alt_names(["relay.pombo"]).validity_period(when(from)?, when(from + VALID_FOR)?).build()?;
        Ok(Self { at, certificate: identity.certificate_chain().as_slice()[0].der().to_vec(), key: identity.private_key().secret_der().to_vec() })
    }

    fn identity(&self) -> anyhow::Result<Identity> {
        Ok(Identity::new(CertificateChain::single(Certificate::from_der(self.certificate.clone())?), PrivateKey::from_der_pkcs8(self.key.clone())))
    }

    fn hash(&self) -> anyhow::Result<[u8; 32]> {
        Ok(*Certificate::from_der(self.certificate.clone())?.hash().as_ref())
    }

    fn shown_at(&self, now: u64) -> bool {
        self.at <= now.saturating_add(BACKDATED) && now < self.at + SHOWN_FOR
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Certificates {
    shown: Made,
    next: Option<Made>,
}

impl Certificates {
    fn turned(before: Option<Self>, now: u64) -> anyhow::Result<Self> {
        let (shown, next) = before.map_or((None, None), |b| (Some(b.shown), b.next));
        let (shown, next) = match shown.filter(|s| s.shown_at(now)) {
            Some(shown) => (shown, next),
            None => match next.filter(|n| n.shown_at(now)) {
                Some(next) => (next, None),
                None => (Made::new(now)?, None),
            },
        };
        let next = match next {
            None if now >= shown.at + NEXT_MADE_AFTER => Some(Made::new(now)?),
            next => next,
        };
        Ok(Self { shown, next })
    }

    fn hashes(&self) -> anyhow::Result<Vec<[u8; 32]>> {
        std::iter::once(&self.shown).chain(&self.next).map(Made::hash).collect()
    }
}

fn read(path: &Path) -> Option<Certificates> {
    let bytes = pombo_correio_core::regular::read(path, 1 << 16).ok()?;
    serde_json::from_slice(&bytes).ok()
}

fn turn(path: &Path, now: u64) -> anyhow::Result<Certificates> {
    let before = read(path);
    let after = Certificates::turned(before.clone(), now)?;
    if before.as_ref() != Some(&after) {
        pombo_correio_core::regular::write_whole(path, &serde_json::to_vec(&after)?)?;
    }
    Ok(after)
}

fn config(address: SocketAddr, shown: &Made) -> anyhow::Result<ServerConfig> {
    Ok(ServerConfig::builder()
        .with_bind_address(address)
        .with_identity(shown.identity()?)
        .keep_alive_interval(Some(SILENT_FOR / 3))
        .max_idle_timeout(Some(SILENT_FOR))?
        .build())
}

pub struct Door {
    pub address: SocketAddr,
    pub hashes: watch::Receiver<Vec<[u8; 32]>>,
}

pub async fn open(dir: &Path, address: SocketAddr, router: Router) -> anyhow::Result<(Door, impl Future<Output = ()> + use<>)> {
    let path = dir.join(FILE);
    let turning = path.clone();
    let mut held = tokio::task::spawn_blocking(move || turn(&turning, pombo_correio_net::keys::now())).await??;
    let endpoint = Endpoint::server(config(address, &held.shown)?)?;
    let address = endpoint.local_addr()?;
    let (told, hashes) = watch::channel(held.hashes()?);
    let serving = async move {
        let places = Open::default();
        let mut look = tokio::time::interval(LOOKED_AT_EVERY);
        loop {
            tokio::select! {
                incoming = endpoint.accept() => {
                    let network = pombo_correio_net::limit::network(incoming.remote_address().ip());
                    match Place::take(&places, network, SESSIONS_PER_ADDRESS) {
                        Some(place) => drop(tokio::spawn(session(incoming, router.clone(), place))),
                        None => incoming.refuse(),
                    }
                }
                _ = look.tick() => {
                    let turning = path.clone();
                    let turned = tokio::task::spawn_blocking(move || turn(&turning, pombo_correio_net::keys::now())).await;
                    let Ok(Ok(after)) = turned else { continue };
                    if after != held
                        && let (Ok(config), Ok(hashes)) = (config(address, &after.shown), after.hashes())
                        && endpoint.reload_config(config, false).is_ok()
                    {
                        told.send_replace(hashes);
                        held = after;
                    }
                }
            }
        }
    };
    Ok((Door { address, hashes }, serving))
}

async fn session(incoming: IncomingSession, router: Router, _place: Place) {
    let arriving = async { incoming.await.ok()?.accept().await.ok() };
    let Ok(Some(connection)) = tokio::time::timeout(ASKED_WITHIN, arriving).await else { return };
    let connection: Connection = connection;
    let turns = Arc::new(tokio::sync::Semaphore::new(REQUESTS_AT_ONCE));
    while let Ok((send, recv)) = connection.accept_bi().await {
        let Ok(turn) = turns.clone().acquire_owned().await else { break };
        let router = router.clone();
        tokio::spawn(async move {
            let _turn = turn;
            let _ = answer(send, recv, router).await;
        });
    }
    connection.close(VarInt::from_u32(0), b"");
}

fn request(text: &str) -> Option<Request<Body>> {
    let mut words = text.split(' ');
    let (method, path, claim) = (words.next()?, words.next()?, words.next()?);
    if words.next().is_some() {
        return None;
    }
    Request::builder().method(method).uri(path).header(CLAIM_HEADER, claim).body(Body::empty()).ok()
}

async fn asked(recv: &mut RecvStream) -> Option<Request<Body>> {
    let mut text = Vec::new();
    let mut piece = [0u8; LONGEST_REQUEST];
    while let Some(n) = recv.read(&mut piece).await.ok()? {
        text.extend_from_slice(&piece[..n]);
        if text.len() > LONGEST_REQUEST {
            return None;
        }
    }
    request(std::str::from_utf8(&text).ok()?)
}

async fn answer(mut send: SendStream, mut recv: RecvStream, mut router: Router) -> anyhow::Result<()> {
    let Ok(Some(request)) = tokio::time::timeout(ASKED_WITHIN, asked(&mut recv)).await else {
        send.write_all(&400u16.to_be_bytes()).await?;
        return Ok(send.finish().await?);
    };
    let reply = Service::call(&mut router, request).await?;
    send.write_all(&reply.status().as_u16().to_be_bytes()).await?;
    let mut body = reply.into_body().into_data_stream();
    while let Some(piece) = body.next().await {
        send.write_all(&piece?).await?;
    }
    Ok(send.finish().await?)
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    const START: u64 = 1_800_000_000;
    const LINK: u64 = crate::guests::LASTS;

    #[test]
    fn a_certificate_is_valid_for_the_two_weeks_a_browser_takes_and_starts_a_day_back() {
        const { assert!(VALID_FOR == 14 * DAY && SHOWN_FOR + BACKDATED < VALID_FOR, "a guest whose clock is ahead would refuse it") };
        let made = Made::new(START).unwrap();
        assert_eq!(made.hash().unwrap(), *made.identity().unwrap().certificate_chain().as_slice()[0].hash().as_ref());
        let der = made.certificate;
        let says = |at: u64| {
            let t = time::OffsetDateTime::from_unix_timestamp(i64::try_from(at).unwrap()).unwrap();
            let text = format!("{:02}{:02}{:02}{:02}{:02}{:02}Z", t.year() % 100, u8::from(t.month()), t.day(), t.hour(), t.minute(), t.second());
            der.windows(text.len()).any(|w| w == text.as_bytes())
        };
        assert!(says(START - DAY) && says(START + 13 * DAY) && !says(START));
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(24))]
        #[test]
        fn a_link_made_at_any_moment_still_names_the_certificate_shown_until_it_ends(
            looks in proptest::collection::vec(1u64..20 * 3600, 20..60), asked in 0u64..3600,
        ) {
            let mut now = START;
            let mut held = Certificates::turned(None, now).unwrap();
            let mut links: Vec<(u64, Vec<[u8; 32]>)> = Vec::new();
            for wait in looks {
                links.push((now + asked.min(wait), held.hashes().unwrap()));
                now += wait;
                held = Certificates::turned(Some(held), now).unwrap();
                let shown = held.shown.hash().unwrap();
                for (made, hashes) in links.iter().filter(|(made, _)| now < made + LINK) {
                    prop_assert!(hashes.contains(&shown), "a link {} h old names another certificate", (now - made) / 3600);
                }
                prop_assert!(now < held.shown.at + SHOWN_FOR && held.hashes().unwrap().len() <= pombo_correio_core::guest::MOST_HASHES);
            }
        }
    }

    #[test]
    fn a_relay_that_was_off_for_a_month_or_whose_clock_went_back_shows_a_new_one() {
        let held = Certificates::turned(None, START).unwrap();
        for now in [START + 30 * DAY, START - 2 * DAY] {
            let after = Certificates::turned(Some(held.clone()), now).unwrap();
            assert_eq!(after.shown.at, now);
        }
        assert!(Certificates::turned(Some(held.clone()), START - 60).unwrap() == held);
    }

    #[test]
    fn a_request_is_a_method_a_path_and_a_claim() {
        let asked = request("GET /g1/00/chunks?from=3 abc").unwrap();
        assert_eq!((asked.method().as_str(), asked.uri().to_string().as_str(), &asked.headers()[CLAIM_HEADER]), ("GET", "/g1/00/chunks?from=3", &"abc".parse().unwrap()));
        for bad in ["", "GET", "GET /g1/00/open", "GET /g1/00/open a b", "GET /g1 a\nb", "G\u{0}T /g1 a"] {
            assert!(request(bad).is_none(), "{bad:?}");
        }
    }
}
