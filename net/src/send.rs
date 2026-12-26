use anyhow::{Context, Result, bail};
use pombo_correio_core::{
    chunk::Manifest,
    crypto::{Envelope, TransferKey, seal_chunk},
    identity::{Identity, PublicIdentity},
};
use tokio::io::{AsyncReadExt, AsyncSeekExt};

use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use crate::{
    Cancel, Event, Listener, Deadlines,
    protocol::{Acceptance, Offer, ROUTE_CHUNKS, ROUTE_IDENTITY, ROUTE_KEY, ROUTE_TRANSFER, Rejection, RejectionBody, VERSION, route_for},
    texts,
};

pub(crate) fn friendly(e: &reqwest::Error) -> String {
    if e.is_connect() {
        texts::NO_CONNECTION.into()
    } else if e.is_timeout() {
        texts::TOOK.into()
    } else {
        texts::CONNECTION_ENDED.into()
    }
}

pub(crate) async fn rejection_of(reply: reqwest::Response) -> (Option<Rejection>, String) {
    read_rejection(&String::from_utf8_lossy(&crate::body_within(reply, crate::ANSWER_LIMIT).await.unwrap_or_default()))
}

fn read_rejection(body: &str) -> (Option<Rejection>, String) {
    match serde_json::from_str::<RejectionBody>(body) {
        Ok(r) => (Some(r.code), texts::for_sender(r.code).into()),
        Err(_) if body.trim().is_empty() => (None, texts::for_sender(Rejection::UnknownCode).into()),
        Err(_) => (None, crate::readable(body)),
    }
}

fn verify_acceptance(accepted: &Acceptance, manifest: &Manifest, from: &PublicIdentity, offer: &Offer) -> Result<()> {
    if accepted.version != VERSION {
        bail!(texts::for_sender(Rejection::DifferentVersion));
    }
    if !accepted.verify(from, offer) {
        bail!(texts::INVALID_ACCEPTANCE);
    }
    let total = manifest.expected_chunks();
    let good_session = if accepted.have >= total { accepted.session.is_empty() } else { accepted.session == offer.session() };
    if accepted.have > total || !good_session {
        bail!(texts::INVALID_ACCEPTANCE);
    }
    Ok(())
}

fn stop_watching_unless_cancelled(watch: &tokio::task::JoinHandle<()>, cancel: &Cancel) {
    if !cancel.is_cancelled() {
        watch.abort();
    }
}

fn left_to_send(manifest: &Manifest, have: u32) -> u64 {
    manifest.size - u64::from(have) * u64::from(manifest.chunk_size)
}

#[cfg(test)]
mod sentence_and_size_tests {
    use super::*;
    use pombo_correio_core::chunk::SMALL_FILE_CHUNK as CHUNK_SIZE;

    #[test]
    fn a_resumed_send_counts_only_the_bytes_the_destination_lacks() {
        let manifest = Manifest::from_bytes("a.bin", &vec![7; 2 * CHUNK_SIZE + 5]);
        assert_eq!(left_to_send(&manifest, 0), 2 * CHUNK_SIZE as u64 + 5);
        assert_eq!(left_to_send(&manifest, 1), CHUNK_SIZE as u64 + 5);
        assert_eq!(left_to_send(&manifest, 2), 5);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_finished_send_stops_watching_and_a_cancelled_one_ends_its_notice() {
        let cancel = Cancel::default();
        let watch = tokio::spawn(std::future::pending());
        stop_watching_unless_cancelled(&watch, &cancel);
        assert!(watch.await.unwrap_err().is_cancelled());

        let (end, ended) = tokio::sync::oneshot::channel::<()>();
        let watch = tokio::spawn(async move { ended.await.unwrap() });
        cancel.cancel();
        stop_watching_unless_cancelled(&watch, &cancel);
        end.send(()).unwrap();
        watch.await.unwrap();
    }

    #[test]
    fn only_the_last_part_whole_or_delivered_ends_a_send() {
        use crate::relayed::{DepositState, Status};
        let of = |state, kept, last| aftermath(&Status { state, kept, total: 3, has: 0 }, last);
        for (state, kept, last, expected) in [
            (DepositState::Open, 3, true, Aftermath::Kept),
            (DepositState::Open, 2, true, Aftermath::Unfinished),
            (DepositState::Open, 3, false, Aftermath::Unfinished),
            (DepositState::Delivered, 3, true, Aftermath::Delivered),
            (DepositState::Delivered, 3, false, Aftermath::Unfinished),
            (DepositState::Declined, 3, true, Aftermath::Unfinished),
            (DepositState::Gone, 0, true, Aftermath::Gone),
            (DepositState::Refused, 3, true, Aftermath::Refused),
            (DepositState::Refused, 3, false, Aftermath::Refused),
        ] {
            assert_eq!(of(state, kept, last), expected, "{state:?} {kept}/3 last={last}");
        }
    }

    #[test]
    fn waiting_for_acceptance_names_the_device() {
        let destination = Identity::generate("Tablet").public();
        assert_eq!(NotYetAccepted { destination }.to_string(), "«Tablet» has not accepted this device yet");
    }
}

#[cfg(test)]
mod friendly_tests {
    #[test]
    fn a_relay_that_refuses_a_deposit_says_why_in_its_own_words() {
        let said = |code| super::refused_by_the_relay(code, "as the relay put it".into());
        assert_eq!(said(Some(super::Rejection::NotMember)), super::texts::RELAY_DOES_NOT_KNOW_THE_FAMILY);
        assert_eq!(said(Some(super::Rejection::NoSpace)), super::texts::RELAY_WITHOUT_ROOM);
        assert_eq!(said(None), "as the relay put it");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_pause_between_attempts_lasts_and_grows() {
        let start = std::time::Instant::now();
        super::pause_before_trying_again(0).await;
        assert!(start.elapsed().as_millis() >= 250);
        super::pause_before_trying_again(1).await;
        assert!(start.elapsed().as_millis() >= 750);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn each_way_a_connection_fails_reads_as_its_own_sentence() {
        let silent = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let hangs_up = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let (silent_at, hangs_up_at) = (silent.local_addr().unwrap(), hangs_up.local_addr().unwrap());
        tokio::spawn(async move {
            let mut held = Vec::new();
            while let Ok((s, _)) = silent.accept().await {
                held.push(s);
            }
        });
        tokio::spawn(async move {
            while let Ok((s, _)) = hangs_up.accept().await {
                drop(s);
            }
        });
        let client = reqwest::Client::new();
        let failure = |url: String| {
            let request = client.get(url).timeout(std::time::Duration::from_millis(300));
            async move { super::friendly(&request.send().await.unwrap_err()) }
        };
        assert_eq!(failure("http://127.0.0.1:0/".into()).await, super::texts::NO_CONNECTION);
        assert_eq!(failure(format!("http://{silent_at}/")).await, super::texts::TOOK);
        assert_eq!(failure(format!("http://{hangs_up_at}/")).await, super::texts::CONNECTION_ENDED);
    }
}

#[cfg(test)]
mod rejection_tests {
    use super::*;

    #[test]
    fn an_acceptance_that_does_not_match_the_offer_or_its_signer_is_rejected() {
        use pombo_correio_core::crypto::{Context, Envelope, TransferKey};
        let manifest = Manifest::from_reader("f", 3 << 20, std::io::Cursor::new(vec![1u8; 3 << 20])).unwrap();
        let (receiver, sender) = (Identity::from_master(&[2; 32], "Receiver"), Identity::from_master(&[4; 32], "Sender"));
        let key = TransferKey::generate();
        let plain = serde_json::to_vec(&manifest).unwrap();
        let envelope = Envelope::seal(&key, &receiver.public(), Context::File);
        let offer = Offer::signed(&sender, &key, &receiver.public().encrypting, envelope.clone(), &plain, 0);
        let other_offer = Offer::signed(&sender, &key, &receiver.public().encrypting, envelope, &plain, 0);
        let them = receiver.public();
        let sign = |have: u32, session: String| Acceptance::signed(&receiver, &offer, have, session);
        let good = sign(1, offer.session());
        verify_acceptance(&good, &manifest, &them, &offer).unwrap();
        let total = manifest.expected_chunks();
        verify_acceptance(&sign(total, String::new()), &manifest, &them, &offer).unwrap();
        for bad in [
            sign(total + 1, offer.session()),
            sign(1, other_offer.session()),
            sign(1, String::new()),
            sign(total, offer.session()),
            sign(1, "../../x".into()),
            Acceptance { have: total, ..good.clone() },
            Acceptance { version: VERSION + 1, ..good.clone() },
            Acceptance::signed(&sender, &offer, 1, offer.session()),
        ] {
            assert!(verify_acceptance(&bad, &manifest, &them, &offer).is_err(), "passed: {bad:?}");
        }
        assert!(verify_acceptance(&good, &manifest, &them, &other_offer).is_err(), "an acceptance of another offer passed");
    }

    #[test]
    fn shows_the_codes_text_and_copes_with_old_and_new_apps() {
        let (c, t) = read_rejection(r#"{"code":"busy","detail":"x"}"#);
        assert_eq!((c, t.as_str()), (Some(Rejection::Busy), texts::for_sender(Rejection::Busy)));
        assert_eq!(read_rejection(r#"{"code":"from_tomorrow"}"#).0, Some(Rejection::UnknownCode));
        assert_eq!(read_rejection("invalid signature\u{1b}[2J"), (None, "invalid signature?[2J".into()));
        assert_eq!(read_rejection("").1, texts::for_sender(Rejection::UnknownCode));
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Sent,
    Kept,
    Cancelled,
    Failed,
}

struct CancellableReader<R> {
    inside: R,
    cancel: Cancel,
}

impl<R: std::io::Read> std::io::Read for CancellableReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.cancel.is_cancelled() {
            return Err(std::io::Error::other("cancelled"));
        }
        self.inside.read(buf)
    }
}

#[derive(Debug, Clone)]
pub struct Unreachable {
    pub(crate) said: String,
}

impl std::fmt::Display for Unreachable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.said)
    }
}

impl std::error::Error for Unreachable {}

fn unreachable_or(e: anyhow::Error) -> anyhow::Error {
    let away = e.downcast_ref::<reqwest::Error>().is_some_and(|r| r.is_connect() || r.is_timeout());
    if away { Unreachable { said: format!("{e:#}") }.into() } else { e }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Route {
    pub address: Option<std::net::SocketAddr>,
    pub relay: Option<(crate::relayed::RelayAt, [u8; 32])>,
}

pub type FindRoute<'a> = &'a (dyn Fn() -> std::pin::Pin<Box<dyn Future<Output = Route> + Send>> + Sync);

#[allow(clippy::too_many_arguments)]
pub async fn send_or_leave(
    me: &Identity,
    source: &dyn crate::Source,
    route: Route,
    listener: Listener,
    cancel: Cancel,
    metrics: &crate::Metrics,
    reply_port: u16,
    gatekeeper: Gatekeeper<'_>,
) -> Result<Outcome> {
    let only_the_one_meant = |who: &PublicIdentity| {
        if route.relay.is_some_and(|(_, to)| to != who.fingerprint()) {
            bail!(Unreachable { said: texts::ANOTHER_DEVICE_ANSWERED.into() });
        }
        gatekeeper(who)
    };
    let direct = match route.address {
        Some(address) => {
            send_source(me, source, address, listener.clone(), cancel.clone(), metrics, reply_port, &only_the_one_meant).await
        }
        None => Err(Unreachable { said: texts::NO_CONNECTION.into() }.into()),
    };
    match (direct, route.relay) {
        (Err(e), Some((relay, to))) if e.is::<Unreachable>() => {
            deposit(me, source, &relay, &to, listener, cancel, gatekeeper).await
        }
        (direct, _) => direct,
    }
}

#[allow(clippy::too_many_arguments)]
pub async fn send_when_reachable(
    me: &Identity,
    source: &dyn crate::Source,
    find: FindRoute<'_>,
    listener: Listener,
    cancel: Cancel,
    metrics: &crate::Metrics,
    reply_port: u16,
    gatekeeper: Gatekeeper<'_>,
) -> Result<Outcome> {
    for failures in 1.. {
        let route = tokio::select! {
            route = find() => route,
            () = cancel.cancelled() => break,
        };
        match send_or_leave(me, source, route, listener.clone(), cancel.clone(), metrics, reply_port, gatekeeper).await {
            Err(e) if e.is::<Unreachable>() && route.relay.is_some() => {}
            ended => return ended,
        }
        listener(Event::Waiting { id: String::new(), file: source.name() });
        let again_at = tokio::time::Instant::now() + crate::receive::retry_a_deposit_after(failures);
        tokio::select! {
            () = tokio::time::sleep_until(again_at) => {}
            () = cancel.cancelled() => break,
        }
    }
    listener(Event::Cancelled { id: String::new() });
    Ok(Outcome::Cancelled)
}

pub type Gatekeeper<'a> = &'a (dyn Fn(&PublicIdentity) -> Result<()> + Sync);

#[derive(Debug, Clone)]
pub struct NotYetAccepted {
    pub destination: PublicIdentity,
}

impl std::fmt::Display for NotYetAccepted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "«{}» has not accepted this device yet", crate::displayable(&self.destination.label))
    }
}

impl std::error::Error for NotYetAccepted {}

pub(crate) struct Pulse {
    last: Instant,
    all_left: bool,
}

async fn no_progress(
    pulse: &Mutex<Pulse>,
    cancel: &Cancel,
    sending: Duration,
    at_end: Duration,
    noticed: tokio::sync::oneshot::Receiver<()>,
) {
    let stalled = async {
        loop {
            let deadline = {
                let p = pulse.lock().unwrap();
                p.last + if p.all_left { at_end } else { sending }
            };
            if Instant::now() >= deadline {
                return;
            }
            tokio::time::sleep_until(deadline.into()).await;
        }
    };
    let stuck_after_cancel = async {
        cancel.cancelled().await;
        let _ = tokio::time::timeout(crate::NOTICE_DEADLINE, noticed).await;
    };
    tokio::select! {
        () = stalled => {}
        () = stuck_after_cancel => {}
    }
}

pub(crate) async fn describe(source: &dyn crate::Source, cancel: &Cancel) -> Result<Option<Manifest>> {
    let name = source.name();
    let opened = source.open().context("could not open the file to send")?;
    let metadata = opened.metadata().context("could not read the file's size")?;
    let (size, modified) = (metadata.len(), metadata.modified().ok());
    if !Manifest::fits(size) {
        bail!("the file is over 128 GiB: it is not sent");
    }
    let reader = CancellableReader { inside: opened, cancel: cancel.clone() };
    let summary = tokio::task::spawn_blocking(move || Manifest::from_reader(&name, size, reader)).await?;
    if cancel.is_cancelled() {
        return Ok(None);
    }
    Ok(Some(summary?.with_modified(modified)))
}

pub(crate) struct Sealing {
    pub file: tokio::fs::File,
    pub manifest: Manifest,
    pub key: Arc<TransferKey>,
    pub from: u32,
    pub until: u32,
}

pub(crate) fn sealed_chunks(
    sealing: Sealing,
    cancel: Cancel,
    listener: Listener,
    id: String,
    pulse: Option<Arc<Mutex<Pulse>>>,
) -> std::pin::Pin<Box<dyn futures_util::Stream<Item = std::io::Result<bytes::Bytes>> + Send>> {
    let Sealing { mut file, manifest: m, key, from, until } = sealing;
    Box::pin(async_stream::try_stream! {
        let total = m.expected_chunks();
        let mut buf = vec![0u8; m.chunk_size as usize];
        let mut moved: u64 = 0;
        let mut pace = crate::metrics::Pace::new(Instant::now());

        for index in from..until.min(total) {
            if let Some(pulse) = &pulse {
                pulse.lock().unwrap().last = Instant::now();
            }
            if cancel.is_cancelled() {
                break;
            }

            let expected = m.plain_len(index).expect("index within the total");
            let parsed = read_chunk(&mut file, &mut buf[..expected]).await?;
            if parsed != expected {
                Err(std::io::Error::other(format!(
                    "the file changed size midway: expected {expected} bytes in chunk {index}, read {parsed}"
                )))?;
            }
            yield bytes::Bytes::from(seal_chunk(&key, index, &buf[..expected]));

            moved += expected as u64;
            let done = index + 1;
            if let Some(bytes_per_sec) = pace.bytes_per_sec(Instant::now(), moved, done >= total) {
                listener(Event::Progress { id: id.clone(), done, total, bytes: moved, bytes_per_sec });
            }
        }
        if let Some(pulse) = &pulse {
            *pulse.lock().unwrap() = Pulse { last: Instant::now(), all_left: true };
        }
    }) as std::pin::Pin<Box<dyn futures_util::Stream<Item = std::io::Result<bytes::Bytes>> + Send>>
}

pub const RESUMES_AT_THE_RELAY: u32 = 3;
pub const HOLD_AN_ANSWER_FOR: Duration = Duration::from_secs(20);

const LONGEST_PAUSE: u32 = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Aftermath {
    Delivered,
    Kept,
    Unfinished,
    Gone,
    Refused,
}

pub async fn look_back(left: &crate::outbox::Left) -> Result<Aftermath> {
    let crate::relay_link::Link { client, base, identity } = crate::relay_link::link(&left.relay).await?;
    Ok(aftermath(&relay_status(&client, &base, &identity, &left.deposit).await?, left.last))
}

fn aftermath(status: &crate::relayed::Status, last: bool) -> Aftermath {
    use crate::relayed::DepositState;
    match status.state {
        DepositState::Gone => Aftermath::Gone,
        DepositState::Refused => Aftermath::Refused,
        DepositState::Delivered if last => Aftermath::Delivered,
        DepositState::Open if last && status.kept >= status.total => Aftermath::Kept,
        DepositState::Delivered | DepositState::Open | DepositState::Declined => Aftermath::Unfinished,
    }
}

pub async fn withdraw(left: &crate::outbox::Left) -> Result<()> {
    let link = crate::relay_link::link(&left.relay).await?;
    ask_to_withdraw(&link.client, &link.base, &left.deposit, &left.withdraw).await
}

async fn ask_to_withdraw(client: &reqwest::Client, relay: &str, deposit: &str, token: &[u8; 32]) -> Result<()> {
    let reply = client
        .delete(format!("{relay}{}", route_for(crate::relayed::ROUTE_DEPOSIT, deposit)))
        .json(&crate::relayed::Withdrawal { token: *token })
        .timeout(crate::NOTICE_DEADLINE)
        .send()
        .await?;
    anyhow::ensure!(!reply.status().is_server_error(), "the relay could not withdraw it now");
    Ok(())
}

async fn relay_status(client: &reqwest::Client, relay: &str, signer: &PublicIdentity, id: &str) -> Result<crate::relayed::Status> {
    let nonce = crate::relayed::new_nonce();
    let reply = client
        .get(format!("{relay}{}?nonce={}", route_for(crate::relayed::ROUTE_DEPOSIT, id), hex::encode(nonce)))
        .send()
        .await
        .map_err(|e| Unreachable { said: friendly(&e) })?;
    let signed: crate::relayed::Signed<crate::relayed::Status> = crate::json_within(reply, crate::ANSWER_LIMIT).await?;
    signed.open(signer, &nonce).ok_or_else(|| anyhow::anyhow!(texts::RELAY_NOT_PROVEN))
}

pub(crate) enum Attempt {
    Again(anyhow::Error),
    Stop(anyhow::Error),
}

pub(crate) async fn pause_before_trying_again(attempt: u32) {
    let at = tokio::time::Instant::now() + Duration::from_millis(250 << attempt.min(LONGEST_PAUSE));
    tokio::time::sleep_until(at).await;
}

pub(crate) fn refused_by_the_relay(code: Option<Rejection>, text: String) -> String {
    match code {
        Some(Rejection::NotMember) => texts::RELAY_DOES_NOT_KNOW_THE_FAMILY.into(),
        Some(Rejection::NoSpace) => texts::RELAY_WITHOUT_ROOM.into(),
        _ => text,
    }
}

pub(crate) async fn pass_at_the_relay(me: &Identity, client: &reqwest::Client, relay: &str, signer: &PublicIdentity) -> std::result::Result<String, Attempt> {
    let path = route_for(crate::relayed::ROUTE_PASS, &hex::encode(me.public().fingerprint()));
    let proof = crate::relayed::Proof::header(me, &signer.fingerprint(), &path, crate::keys::now());
    let asks = crate::relayed::AsksForAPass { identity: me.public(), proof };
    let reply = client
        .post(format!("{relay}{path}"))
        .json(&asks)
        .timeout(crate::NOTICE_DEADLINE)
        .send()
        .await
        .map_err(|e| Attempt::Again(anyhow::anyhow!(friendly(&e))))?;
    if !reply.status().is_success() {
        let (code, text) = rejection_of(reply).await;
        let text = if code == Some(Rejection::NotMember) { texts::RELAY_DOES_NOT_KNOW_THIS_DEVICE.into() } else { refused_by_the_relay(code, text) };
        return Err(Attempt::Stop(anyhow::anyhow!(text)));
    }
    let given: crate::relayed::Pass = crate::json_within(reply, crate::ANSWER_LIMIT)
        .await
        .map_err(|e| if e.is::<crate::Cut>() { Attempt::Again(e) } else { Attempt::Stop(e) })?;
    Ok(hex::encode(given.pass))
}

async fn leave_at_the_relay(
    me: &Identity,
    client: &reqwest::Client,
    relay: &str,
    to: &[u8; 32],
    deposit: &crate::relayed::Deposit,
    signer: &PublicIdentity,
) -> std::result::Result<crate::relayed::Deposited, Attempt> {
    let pass = pass_at_the_relay(me, client, relay, signer).await?;
    let nonce = crate::relayed::new_nonce();
    let reply = client
        .post(format!("{relay}{}?nonce={}", route_for(crate::relayed::ROUTE_DEPOSITS, &hex::encode(to)), hex::encode(nonce)))
        .header(crate::relayed::PASS_HEADER, pass)
        .json(deposit)
        .send()
        .await
        .map_err(|e| Attempt::Again(anyhow::anyhow!(friendly(&e))))?;
    if !reply.status().is_success() {
        let (code, text) = rejection_of(reply).await;
        let refused = anyhow::anyhow!(refused_by_the_relay(code, text));
        return Err(if code == Some(Rejection::InvalidSignature) { Attempt::Again(refused) } else { Attempt::Stop(refused) });
    }
    let deposited: crate::relayed::Signed<crate::relayed::Deposited> = crate::json_within(reply, crate::ANSWER_LIMIT)
        .await
        .map_err(|e| if e.is::<crate::Cut>() { Attempt::Again(e) } else { Attempt::Stop(e) })?;
    deposited.open(signer, &nonce).ok_or_else(|| Attempt::Stop(anyhow::anyhow!(texts::RELAY_NOT_PROVEN)))
}

pub async fn relay_identity_at(address: std::net::SocketAddr) -> Result<PublicIdentity> {
    crate::relay_link::identity_at(address).await
}

async fn daily_key_at_the_relay(
    client: &reqwest::Client,
    relay: &str,
    to: &[u8; 32],
) -> Result<(PublicIdentity, pombo_correio_core::xwing::XWingPublic)> {
    let url = format!("{relay}{}", route_for(crate::relayed::ROUTE_KEY_OF, &hex::encode(to)));
    let reply = client.get(url).send().await.map_err(|e| anyhow::anyhow!(friendly(&e)))?;
    if !reply.status().is_success() {
        let (code, _) = rejection_of(reply).await;
        bail!(if code == Some(Rejection::NotMember) { texts::RELAY_DOES_NOT_KNOW_THE_FAMILY } else { texts::NOT_AT_THE_RELAY });
    }
    let published: crate::relayed::PublishedKey = crate::json_within(reply, crate::ANSWER_LIMIT).await.map_err(|e| crate::unless_cut(e, texts::KEY_NOT_PROVEN))?;
    let who = published.identity.clone();
    if &who.fingerprint() != to || !published.key.verify(&who) {
        bail!(texts::KEY_NOT_PROVEN);
    }
    let key = crate::relayed::key_for(&published, &who, crate::keys::now()).ok_or_else(|| anyhow::anyhow!(texts::AWAY_TOO_LONG))?;
    Ok((who, key))
}

pub async fn deposit(
    me: &Identity,
    source: &dyn crate::Source,
    pinned: &crate::relayed::RelayAt,
    to: &[u8; 32],
    listener: Listener,
    cancel: Cancel,
    gatekeeper: Gatekeeper<'_>,
) -> Result<Outcome> {
    let crate::relay_link::Link { client, base: relay, identity: signer } = crate::relay_link::link(pinned).await.map_err(unreachable_or)?;
    let (who, daily) = daily_key_at_the_relay(&client, &relay, to).await?;
    gatekeeper(&who)?;
    listener(Event::Destination { who });
    listener(Event::ThroughRelay);

    let Some(manifest) = describe(source, &cancel).await? else {
        listener(Event::Cancelled { id: String::new() });
        return Ok(Outcome::Cancelled);
    };
    let total = manifest.expected_chunks();
    let overhead = pombo_correio_core::crypto::SEAL_OVERHEAD as u64;
    let key = Arc::new(TransferKey::generate());
    let envelope = Envelope::seal_to(&key, &daily, pombo_correio_core::crypto::Context::File);
    let offer = Offer::signed(me, &key, &daily, envelope, &serde_json::to_vec(&manifest)?, 0);
    let withdraw = crate::relayed::new_token();
    let chunk_len = u64::from(manifest.chunk_size) + overhead;
    let limits = relay_limits(&client, &relay).await?;
    let parts = crate::relayed::Parts::new(total, chunk_len, limits.largest_deposit);
    let id = hex::encode(manifest.root);
    let plain_at = |chunk: u32| (u64::from(chunk) * u64::from(manifest.chunk_size)).min(manifest.size);
    let part_of = |part: u32| {
        let (first, end) = parts.range(part);
        crate::relayed::Deposit {
            offer: offer.clone(),
            withdraw: crate::relayed::Withdrawal::hash(&withdraw),
            sealed_len: plain_at(end) - plain_at(first) + u64::from(end - first) * overhead,
            chunk_len,
            first,
        }
    };
    let mut leaving = Leaving { link: crate::relay_link::Link { client: client.clone(), base: relay.clone(), identity: signer.clone() }, pinned: *pinned, signer: &signer, withdraw: &withdraw, cancel: &cancel, listener: &listener, id: &id, file: source.name() };
    let mut part = 0;
    let mut announced = false;
    let mut started_over = 0;
    loop {
        let deposit = part_of(part);
        let mut tries = 0;
        let deposited = loop {
            match leave_at_the_relay(me, &leaving.link.client, &leaving.link.base, to, &deposit, &signer).await {
                Ok(deposited) => break deposited,
                Err(Attempt::Again(_)) if tries < RESUMES_AT_THE_RELAY => {
                    tries += 1;
                    pause_before_trying_again(tries).await;
                }
                Err(Attempt::Again(e) | Attempt::Stop(e)) => return Err(e),
            }
        };
        listener(Event::Deposited {
            left: crate::outbox::Left {
                relay: *pinned,
                deposit: deposited.id.clone(),
                withdraw,
                last: part + 1 >= parts.count(),
                at: crate::keys::now(),
            },
        });
        if !announced {
            listener(Event::Offer {
                id: id.clone(),
                session: offer.session(),
                from: me.public(),
                file: source.name(),
                size: manifest.size,
                previous_name: None,
                resume: 0,
                total,
            });
            announced = true;
        }
        let collected = match leaving.upload(&deposited.id, &deposit, source, &manifest, &key).await? {
            Uploaded::Kept if part + 1 >= parts.count() => {
                listener(Event::Kept { id });
                return Ok(Outcome::Kept);
            }
            Uploaded::Kept => {
                let (_, end) = parts.range(part);
                listener(Event::PartKept { id: id.clone(), part: part + 1, parts: parts.count(), done: end, total });
                leaving.collected(&deposited.id).await
            }
            Uploaded::Declined { has } => Collected::Declined { has },
            Uploaded::Ended(outcome) => return Ok(outcome),
        };
        match collected {
            Collected::Delivered => part += 1,
            Collected::Declined { has } if started_over < RESUMES_AT_THE_RELAY => {
                started_over += 1;
                part = parts.of(has);
            }
            Collected::Declined { .. } => {
                listener(Event::Failed { id, error: texts::STARTED_OVER_TOO_OFTEN.into() });
                return Ok(Outcome::Failed);
            }
            Collected::Ended(outcome) => return Ok(outcome),
        }
    }
}

struct Leaving<'a> {
    link: crate::relay_link::Link,
    pinned: crate::relayed::RelayAt,
    signer: &'a PublicIdentity,
    withdraw: &'a [u8; 32],
    cancel: &'a Cancel,
    listener: &'a Listener,
    id: &'a str,
    file: String,
}

enum Uploaded {
    Kept,
    Declined { has: u32 },
    Ended(Outcome),
}

enum Collected {
    Delivered,
    Declined { has: u32 },
    Ended(Outcome),
}

impl Leaving<'_> {
    async fn withdrawn(&self, deposit: &str) -> Outcome {
        let _ = ask_to_withdraw(&self.link.client, &self.link.base, deposit, self.withdraw).await;
        (self.listener)(Event::Cancelled { id: self.id.to_string() });
        Outcome::Cancelled
    }

    fn refused(&self) -> Outcome {
        (self.listener)(Event::Failed { id: self.id.to_string(), error: texts::for_sender(Rejection::Declined).into() });
        Outcome::Failed
    }

    async fn pause_and_link_again(&mut self) {
        pause_before_trying_again(LONGEST_PAUSE).await;
        if let Ok(link) = crate::relay_link::link(&self.pinned).await {
            self.link = link;
        }
    }

    async fn upload(
        &mut self,
        deposited: &str,
        deposit: &crate::relayed::Deposit,
        source: &dyn crate::Source,
        manifest: &Manifest,
        key: &Arc<TransferKey>,
    ) -> Result<Uploaded> {
        let part_total = deposit.total().unwrap_or(0);
        let mut attempts = 0;
        let mut refused = None;
        let mut most_kept = 0;
        let mut waiting = false;
        loop {
            if self.cancel.is_cancelled() {
                return Ok(Uploaded::Ended(self.withdrawn(deposited).await));
            }
            let status = relay_status(&self.link.client, &self.link.base, self.signer, deposited).await;
            if let Ok(crate::relayed::Status { state: crate::relayed::DepositState::Declined, has, .. }) = status {
                return Ok(Uploaded::Declined { has });
            }
            if status.as_ref().is_ok_and(|s| s.state == crate::relayed::DepositState::Refused) {
                return Ok(Uploaded::Ended(self.refused()));
            }
            if status.as_ref().is_ok_and(|s| s.state == crate::relayed::DepositState::Delivered) {
                return Ok(Uploaded::Kept);
            }
            if status.is_ok()
                && let Some(error) = refused.take()
            {
                (self.listener)(Event::Failed { id: self.id.to_string(), error });
                return Ok(Uploaded::Ended(Outcome::Failed));
            }
            if status.as_ref().is_err_and(anyhow::Error::is::<Unreachable>) {
                if !std::mem::replace(&mut waiting, true) {
                    (self.listener)(Event::Waiting { id: self.id.to_string(), file: self.file.clone() });
                }
                self.pause_and_link_again().await;
                continue;
            }
            waiting = false;
            let kept = status.map(|s| s.kept);
            if let Ok(kept) = kept
                && kept > most_kept
            {
                most_kept = kept;
                attempts = 0;
            }
            if let Ok(kept) = kept
                && kept >= part_total
            {
                return Ok(Uploaded::Kept);
            }
            if attempts > RESUMES_AT_THE_RELAY {
                let error = kept.err().map_or_else(|| texts::CONNECTION_ENDED.to_string(), |e| format!("{e:#}"));
                (self.listener)(Event::Failed { id: self.id.to_string(), error });
                return Ok(Uploaded::Ended(Outcome::Failed));
            }
            attempts += 1;
            let Ok(kept) = kept else {
                pause_before_trying_again(attempts).await;
                continue;
            };
            let from = deposit.first + kept;
            let mut file = tokio::fs::File::from_std(source.open()?);
            file.seek(std::io::SeekFrom::Start(u64::from(from) * u64::from(manifest.chunk_size))).await?;
            let stream = sealed_chunks(
                Sealing { file, manifest: manifest.clone(), key: key.clone(), from, until: deposit.first + part_total },
                self.cancel.clone(),
                self.listener.clone(),
                self.id.to_string(),
                None,
            );
            let put = self
                .link
                .client
                .put(format!(
                    "{}{}?from={kept}&nonce={}",
                    self.link.base,
                    route_for(crate::relayed::ROUTE_DEPOSIT_CHUNKS, deposited),
                    hex::encode(crate::relayed::new_nonce())
                ))
                .header(crate::relayed::WRITING_HEADER, hex::encode(self.withdraw))
                .body(reqwest::Body::wrap_stream(stream))
                .send()
                .await;
            if let Ok(reply) = put
                && !reply.status().is_success()
            {
                let (code, text) = rejection_of(reply).await;
                if !matches!(code, Some(Rejection::Dropped | Rejection::OutOfOrder | Rejection::Busy)) {
                    refused = Some(text);
                }
            }
        }
    }

    async fn collected(&mut self, deposited: &str) -> Collected {
        loop {
            if self.cancel.is_cancelled() {
                return Collected::Ended(self.withdrawn(deposited).await);
            }
            match relay_status(&self.link.client, &self.link.base, self.signer, deposited).await {
                Ok(s) if s.state == crate::relayed::DepositState::Delivered => return Collected::Delivered,
                Ok(s) if s.state == crate::relayed::DepositState::Declined => return Collected::Declined { has: s.has },
                Ok(s) if s.state == crate::relayed::DepositState::Refused => return Collected::Ended(self.refused()),
                Ok(s) if s.state == crate::relayed::DepositState::Gone => {
                    (self.listener)(Event::Failed { id: self.id.to_string(), error: texts::NOT_COLLECTED.into() });
                    return Collected::Ended(Outcome::Failed);
                }
                Err(_) => self.pause_and_link_again().await,
                Ok(_) => pause_before_trying_again(LONGEST_PAUSE).await,
            }
        }
    }
}

async fn relay_limits(client: &reqwest::Client, relay: &str) -> Result<crate::relayed::RelayLimits> {
    let reply = client.get(format!("{relay}{}", crate::relayed::ROUTE_LIMITS)).send().await.map_err(|e| anyhow::anyhow!(friendly(&e)))?;
    crate::json_within(reply, crate::ANSWER_LIMIT).await
}

async fn answer_to(client: &reqwest::Client, base: &str, session: &str) -> Result<()> {
    use crate::asks::Said;
    loop {
        let asking = client
            .get(format!("{base}{}", route_for(crate::protocol::ROUTE_ANSWER, session)))
            .timeout(Deadlines::default().reply_to_a_question_held(HOLD_AN_ANSWER_FOR))
            .send()
            .await;
        let reply = asking.map_err(|e| Unreachable { said: friendly(&e) })?;
        if !reply.status().is_success() {
            return Ok(());
        }
        match crate::json_within(reply, crate::ANSWER_LIMIT).await? {
            Said::Nothing => {}
            Said::Yes => return Ok(()),
            Said::No => bail!(texts::for_sender(Rejection::Declined)),
        }
    }
}

async fn read_chunk<R: AsyncReadExt + Unpin>(r: &mut R, buf: &mut [u8]) -> std::io::Result<usize> {
    let mut full = 0;
    while full < buf.len() {
        match r.read(&mut buf[full..]).await? {
            0 => break,
            n => full += n,
        }
    }
    Ok(full)
}

#[allow(clippy::too_many_arguments)]
pub async fn send(
    me: &Identity,
    file: &std::path::Path,
    destination: std::net::SocketAddr,
    listener: Listener,
    cancel: Cancel,
    metrics: &crate::Metrics,
    reply_port: u16,
    gatekeeper: Gatekeeper<'_>,
) -> Result<Outcome> {
    let source = crate::PathSource(file.to_owned());
    send_source(me, &source, destination, listener, cancel, metrics, reply_port, gatekeeper).await
}

#[allow(clippy::too_many_arguments)]
pub async fn send_source(
    me: &Identity,
    source: &dyn crate::Source,
    destination: std::net::SocketAddr,
    listener: Listener,
    cancel: Cancel,
    metrics: &crate::Metrics,
    reply_port: u16,
    gatekeeper: Gatekeeper<'_>,
) -> Result<Outcome> {
    let deadlines = Deadlines::default();
    send_source_with_deadlines(me, source, destination, listener, cancel, metrics, reply_port, gatekeeper, deadlines).await
}

#[allow(clippy::too_many_arguments)]
pub async fn send_source_with_deadlines(
    me: &Identity,
    source: &dyn crate::Source,
    destination: std::net::SocketAddr,
    listener: Listener,
    cancel: Cancel,
    metrics: &crate::Metrics,
    reply_port: u16,
    gatekeeper: Gatekeeper<'_>,
    deadlines: Deadlines,
) -> Result<Outcome> {
    let base = format!("http://{destination}");

    let client = reqwest::Client::builder()
        .connect_timeout(deadlines.link)
        .build()?;

    let theirs = crate::read_identity(
        client.get(format!("{base}{ROUTE_IDENTITY}")).timeout(deadlines.reply),
        "could not reach the destination",
    )
    .await
    .map_err(unreachable_or)?;

    gatekeeper(&theirs)?;
    let daily = crate::read_daily_key(client.get(format!("{base}{ROUTE_KEY}")).timeout(deadlines.reply), &theirs).await?;
    listener(Event::Destination { who: theirs.clone() });

    let name = source.name();
    let Some(manifest) = describe(source, &cancel).await? else {
        listener(Event::Cancelled { id: String::new() });
        return Ok(Outcome::Cancelled);
    };

    let key = TransferKey::generate();
    let envelope = Envelope::seal_to(&key, &daily, pombo_correio_core::crypto::Context::File);
    let offer = Offer::signed(me, &key, &daily, envelope, &serde_json::to_vec(&manifest)?, reply_port);

    let reply = loop {
        let reply = client
            .post(format!("{base}{ROUTE_TRANSFER}"))
            .timeout(deadlines.reply_to_an_offer_of(manifest.size))
            .json(&offer)
            .send()
            .await
            .map_err(|e| anyhow::anyhow!(friendly(&e)))?;
        if reply.status().is_success() {
            break reply;
        }
        let (code, text) = rejection_of(reply).await;
        match code {
            Some(Rejection::NotYetAccepted) => return Err(NotYetAccepted { destination: theirs }.into()),
            Some(Rejection::Asking) => {
                listener(Event::AwaitingAnswer { id: String::new(), file: name.clone() });
                let session = offer.session();
                let answered = tokio::select! {
                    answered = answer_to(&client, &base, &session) => answered,
                    () = cancel.cancelled() => {
                        listener(Event::Cancelled { id: String::new() });
                        return Ok(Outcome::Cancelled);
                    }
                };
                answered?;
            }
            _ => bail!("{text}"),
        }
    };
    let accepted: Acceptance = crate::json_within(reply, crate::ANSWER_LIMIT).await?;
    verify_acceptance(&accepted, &manifest, &theirs, &offer)?;
    let id = hex::encode(manifest.root);

    let total = manifest.expected_chunks();
    let mut source_path = tokio::fs::File::from_std(source.open()?);
    source_path
        .seek(std::io::SeekFrom::Start(
            u64::from(accepted.have) * u64::from(manifest.chunk_size),
        ))
        .await?;

    listener(Event::Offer {
        id: id.clone(),
        session: accepted.session.clone(),
        from: me.public(),
        file: name.clone(),
        size: manifest.size,
        previous_name: None,
        resume: accepted.have,
        total,
    });

    if accepted.have >= total {
        listener(Event::Sent { id: id.clone() });
        return Ok(Outcome::Sent);
    }

    metrics.register_it(
        "send_start",
        serde_json::json!({ "id": id, "size": manifest.size, "from_chunk": accepted.have, "total_chunks": total, "destination": destination.to_string() }),
    );
    let beginning = std::time::Instant::now();

    let watch = {
        let cancel = cancel.clone();
        let base = base.clone();
        let session = accepted.session.clone();
        let notice = crate::protocol::sign_cancellation(me, crate::protocol::Side::Sending, &session);
        let (noticed, noticed_rx) = tokio::sync::oneshot::channel();
        (
            tokio::spawn(async move {
                cancel.cancelled().await;
                crate::notify_cancellation(&base, &session, &notice).await;
                let _ = noticed.send(());
            }),
            noticed_rx,
        )
    };
    let (watch, noticed) = watch;

    let pulse = Arc::new(Mutex::new(Pulse { last: Instant::now(), all_left: false }));
    let pulse_stream = pulse.clone();

    let stream = sealed_chunks(
        Sealing { file: source_path, manifest: manifest.clone(), key: Arc::new(key), from: accepted.have, until: manifest.expected_chunks() },
        cancel.clone(),
        listener.clone(),
        id.clone(),
        Some(pulse_stream),
    );

    let request = client
        .put(format!(
            "{base}{}?from={}",
            route_for(ROUTE_CHUNKS, &accepted.session), accepted.have
        ))
        .body(reqwest::Body::wrap_stream(stream))
        .send();
    let stalled = deadlines.inactivity * 2;
    let outgoing = tokio::select! {
        r = request => Some(r),
        () = no_progress(
            &pulse,
            &cancel,
            stalled,
            stalled + deadlines.disk_slack(manifest.size),
            noticed,
        ) => None,
    };

    stop_watching_unless_cancelled(&watch, &cancel);

    if cancel.is_cancelled() {
        metrics.register_it("send_cancelled", serde_json::json!({ "id": id }));
        listener(Event::Cancelled { id });
        return Ok(Outcome::Cancelled);
    }

    let s = beginning.elapsed().as_secs_f64();
    let sent = left_to_send(&manifest, accepted.have);

    let failed = |id: String, error: String| {
        listener(Event::Failed { id, error });
        Ok(Outcome::Failed)
    };
    let Some(outgoing) = outgoing else {
        metrics.register_it("send_failed", serde_json::json!({ "id": id, "error": "no progress" }));
        return failed(id, texts::STOPPED.into());
    };
    match outgoing {
        Err(e) => {
            metrics.register_it("send_failed", serde_json::json!({ "id": id, "error": e.to_string() }));
            failed(id, friendly(&e))
        }
        Ok(r) if r.status() == reqwest::StatusCode::CONFLICT => {
            metrics.register_it("send_cancelled_by_destination", serde_json::json!({ "id": id }));
            listener(Event::Cancelled { id });
            Ok(Outcome::Cancelled)
        }
        Ok(r) if !r.status().is_success() => {
            let (_, error) = rejection_of(r).await;
            metrics.register_it("send_failed", serde_json::json!({ "id": id, "error": error }));
            failed(id, error)
        }
        Ok(_) => {
            metrics.register_it(
                "send_end",
                serde_json::json!({ "id": id, "bytes": sent, "seconds": s, "mb_per_s": crate::receive::mb_per_s(sent, s) }),
            );
            listener(Event::Sent { id });
            Ok(Outcome::Sent)
        }
    }
}
