use std::{
    net::SocketAddr,
    path::PathBuf,
    sync::{Arc, Mutex},
};

use anyhow::{Context, Result, bail};
use pombo_correio_core::{
    crypto::SEAL_OVERHEAD,
    guest::{ByHash, LARGEST, Link, MOST_ADDRESSES, Pin, claim_hash, seal_for_guest},
    identity::{Identity, PublicIdentity},
    regular,
};
use serde::{Deserialize, Serialize};
use tokio::io::AsyncSeekExt;

use crate::{
    Cancel, Event, Listener,
    protocol::{Rejection, route_for},
    relayed::{Deposited, ForAGuest, GuestDoor, GuestState, GuestStatus, PASS_HEADER, ROUTE_DOOR, ROUTE_GUEST, ROUTE_GUEST_CHUNKS, ROUTE_GUESTS, RelayAt, Shape, Signed, WRITING_HEADER, Withdrawal, new_nonce, new_token},
    send::{self, Attempt, Sealing, Unreachable},
    texts,
};

pub const PAGE: &str = "https://santolass06.github.io/pombo-correio/";
pub const LASTS: u64 = 24 * 60 * 60;
const FORGOTTEN_AFTER: u64 = 8 * 24 * 60 * 60;
const LARGEST_FILE: u64 = 4 << 20;

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Made {
    pub number: String,
    pub file: String,
    pub size: u64,
    pub at: u64,
    pub has_pin: bool,
    pub relay: RelayAt,
    withdraw: [u8; 32],
    link: Option<String>,
    pub kept: bool,
    pub state: GuestState,
    pub opened: Option<u64>,
    pub changed: u64,
    #[serde(skip)]
    pub making: bool,
}

impl std::fmt::Debug for Made {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Made").field("number", &self.number).field("state", &self.state).finish_non_exhaustive()
    }
}

impl Made {
    pub fn link(&self) -> Option<String> {
        self.link.as_ref().filter(|_| self.kept).map(|link| format!("{PAGE}#{link}"))
    }

    fn may_have_changed(&self) -> bool {
        self.state == GuestState::Open && !self.making
    }

    fn saw(&mut self, status: &GuestStatus) {
        self.kept |= status.state == GuestState::Open && status.kept >= status.total;
        (self.state, self.opened, self.changed) = (status.state, status.opened, status.changed);
        if self.state != GuestState::Open {
            self.link = None;
        }
    }
}

pub struct Links {
    path: PathBuf,
    made: Mutex<Vec<Made>>,
}

impl Links {
    pub fn load(path: PathBuf) -> Self {
        let made = match regular::read(&path, LARGEST_FILE) {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|_| {
                let _ = regular::set_aside(&path, ".unreadable");
                Vec::new()
            }),
            Err(_) => Vec::new(),
        };
        Self { path, made: Mutex::new(made) }
    }

    fn change<T>(&self, change: impl FnOnce(&mut Vec<Made>) -> T) -> Result<T> {
        let mut held = self.made.lock().unwrap();
        let mut made = held.clone();
        let changed = change(&mut made);
        regular::write_whole(&self.path, &serde_json::to_vec(&made)?).context("could not write down the links")?;
        *held = made;
        Ok(changed)
    }

    pub fn all(&self) -> Vec<Made> {
        self.made.lock().unwrap().clone()
    }

    fn update(&self, number: &str, change: impl FnOnce(&mut Made)) -> Result<()> {
        self.change(|made| made.iter_mut().find(|m| m.number == number).map(change)).map(drop)
    }

    pub async fn look(&self, now: u64) -> Vec<Made> {
        for made in self.all().iter().filter(|m| m.may_have_changed()) {
            match status(&made.relay, &made.number, &made.withdraw).await {
                Ok(Some(status)) => drop(self.update(&made.number, |m| m.saw(&status))),
                Ok(None) => drop(self.update(&made.number, |m| {
                    (m.state, m.changed, m.link) = (GuestState::Expired, now, None);
                })),
                Err(_) => {}
            }
        }
        let forgotten = |m: &Made| now >= m.at.saturating_add(FORGOTTEN_AFTER);
        if self.all().iter().any(forgotten) {
            let _ = self.change(|made| made.retain(|m| !forgotten(m)));
        }
        self.all()
    }

    pub async fn cancel(&self, number: &str) -> Result<()> {
        let made = self.all().into_iter().find(|m| m.number == number).ok_or_else(|| anyhow::anyhow!("no link here has that number"))?;
        if made.state == GuestState::Open {
            withdraw(&made.relay, &made.number, &made.withdraw).await?;
        }
        self.change(|all| all.retain(|m| m.number != number))
    }
}

async fn withdraw(relay: &RelayAt, number: &str, token: &[u8; 32]) -> Result<()> {
    let link = crate::relay_link::link(relay).await?;
    let asking = link.client.delete(format!("{}{}", link.base, route_for(ROUTE_GUEST, number))).header(WRITING_HEADER, hex::encode(token));
    let reply = asking.timeout(crate::NOTICE_DEADLINE).send().await.map_err(|e| anyhow::anyhow!(send::friendly(&e)))?;
    if !reply.status().is_success() {
        let (code, text) = send::rejection_of(reply).await;
        anyhow::ensure!(code == Some(Rejection::Unknown), text);
    }
    Ok(())
}

async fn status(relay: &RelayAt, number: &str, token: &[u8; 32]) -> Result<Option<GuestStatus>> {
    status_by(&crate::relay_link::link(relay).await?, number, token).await
}

async fn status_by(link: &crate::relay_link::Link, number: &str, token: &[u8; 32]) -> Result<Option<GuestStatus>> {
    let nonce = new_nonce();
    let url = format!("{}{}?nonce={}", link.base, route_for(ROUTE_GUEST, number), hex::encode(nonce));
    let asking = link.client.get(url).header(WRITING_HEADER, hex::encode(token)).timeout(crate::NOTICE_DEADLINE);
    let reply = asking.send().await.map_err(|e| Unreachable { said: send::friendly(&e) })?;
    if !reply.status().is_success() {
        let (code, text) = send::rejection_of(reply).await;
        anyhow::ensure!(code == Some(Rejection::Unknown), text);
        return Ok(None);
    }
    let signed: Signed<GuestStatus> = crate::json_within(reply, crate::ANSWER_LIMIT).await?;
    signed.open(&link.identity, &nonce).map(Some).ok_or_else(|| anyhow::anyhow!(texts::RELAY_NOT_PROVEN))
}

async fn asked<T: Serialize + serde::de::DeserializeOwned>(asking: reqwest::RequestBuilder, signer: &PublicIdentity, nonce: &[u8; 16]) -> Result<T> {
    let reply = asking.timeout(crate::NOTICE_DEADLINE).send().await.map_err(|e| anyhow::anyhow!(send::friendly(&e)))?;
    if !reply.status().is_success() {
        let (code, text) = send::rejection_of(reply).await;
        bail!(send::refused_by_the_relay(code, text));
    }
    let signed: Signed<T> = crate::json_within(reply, crate::ANSWER_LIMIT).await?;
    signed.open(signer, nonce).ok_or_else(|| anyhow::anyhow!(texts::RELAY_NOT_PROVEN))
}

fn doors_of(door: GuestDoor) -> Result<ByHash> {
    if door.hashes.is_empty() {
        bail!(texts::GUESTS_NOT_LET_IN);
    }
    let addresses: Vec<SocketAddr> = door.addresses.into_iter().take(MOST_ADDRESSES).collect();
    if addresses.is_empty() {
        bail!(texts::RELAY_NOT_SEEN_FROM_OUTSIDE);
    }
    Ok(ByHash { addresses, hashes: door.hashes.into_iter().map(|h| h.0).collect() })
}

pub async fn make(
    me: &Identity,
    source: &dyn crate::Source,
    relay: &RelayAt,
    pin: Option<&Pin>,
    links: &Links,
    listener: Listener,
    cancel: Cancel,
) -> Result<Option<Made>> {
    let link = crate::relay_link::link(relay).await?;
    let pass = match send::pass_at_the_relay(me, &link.client, &link.base, &link.identity).await {
        Ok(pass) => pass,
        Err(Attempt::Again(e) | Attempt::Stop(e)) => return Err(e),
    };
    let member = hex::encode(me.public().fingerprint());
    let nonce = new_nonce();
    let asking = link.client.get(format!("{}{}?nonce={}", link.base, route_for(ROUTE_DOOR, &member), hex::encode(nonce))).header(PASS_HEADER, &pass);
    let doors = doors_of(asked(asking, &link.identity, &nonce).await?)?;
    if source.open()?.metadata()?.len() > LARGEST {
        bail!(texts::TOO_LARGE_FOR_A_GUEST);
    }
    let Some(manifest) = send::describe(source, &cancel).await? else { return Ok(None) };
    let guest = Link::new(new_nonce(), pin.is_some(), Some(doors), None).context("the relay named too many doors")?;
    let (number, withdraw_token) = (hex::encode(guest.deposit), new_token());
    let key = Arc::new(guest.file_key(pin));
    let overhead = SEAL_OVERHEAD as u64;
    let total = manifest.expected_chunks();
    let left = ForAGuest {
        number: guest.deposit,
        claim: claim_hash(&guest.claim(pin)),
        withdraw: Withdrawal::hash(&withdraw_token),
        manifest: seal_for_guest(&key, &manifest)?,
        shape: Shape { sealed_len: manifest.size + u64::from(total) * overhead, chunk_len: u64::from(manifest.chunk_size) + overhead },
    };
    let now = crate::keys::now();
    let made = Made {
        number: number.clone(),
        file: source.name(),
        size: manifest.size,
        at: now,
        has_pin: pin.is_some(),
        relay: *relay,
        withdraw: withdraw_token,
        link: Some(guest.encode()),
        kept: false,
        state: GuestState::Open,
        opened: None,
        changed: now,
        making: true,
    };
    links.change(|all| all.push(made))?;
    let nonce = new_nonce();
    let url = format!("{}{}?nonce={}", link.base, route_for(ROUTE_GUESTS, &member), hex::encode(nonce));
    let leaving = async {
        asked::<Deposited>(link.client.post(url).header(PASS_HEADER, &pass).json(&left), &link.identity, &nonce).await?;
        listener(Event::Offer { id: number.clone(), session: number.clone(), from: me.public(), file: source.name(), size: manifest.size, previous_name: None, resume: 0, total });
        upload(link, relay, source, &manifest, &key, (&number, &withdraw_token), &listener, &cancel).await
    };
    let kept = leaving.await;
    if let Ok(true) = kept {
        links.update(&number, |m| (m.kept, m.making) = (true, false))?;
        listener(Event::Kept { id: number.clone() });
        return Ok(links.all().into_iter().find(|m| m.number == number));
    }
    let _ = links.update(&number, |m| m.making = false);
    let _ = links.cancel(&number).await;
    kept?;
    listener(Event::Cancelled { id: number });
    Ok(None)
}

#[expect(clippy::too_many_arguments, reason = "one call, from make, with what it has just built")]
async fn upload(
    mut link: crate::relay_link::Link,
    relay: &RelayAt,
    source: &dyn crate::Source,
    manifest: &pombo_correio_core::chunk::Manifest,
    key: &Arc<pombo_correio_core::crypto::TransferKey>,
    (number, token): (&str, &[u8; 32]),
    listener: &Listener,
    cancel: &Cancel,
) -> Result<bool> {
    let total = manifest.expected_chunks();
    let (mut attempts, mut most_kept) = (0, 0);
    loop {
        if cancel.is_cancelled() {
            return Ok(false);
        }
        let kept = match status_by(&link, number, token).await {
            Ok(Some(s)) if s.state == GuestState::Open => s.kept,
            Ok(_) => bail!(texts::LINK_ENDED),
            Err(e) if attempts > send::RESUMES_AT_THE_RELAY => return Err(e),
            Err(_) => {
                attempts += 1;
                send::pause_before_trying_again(attempts).await;
                if let Ok(again) = crate::relay_link::link(relay).await {
                    link = again;
                }
                continue;
            }
        };
        if kept >= total {
            return Ok(true);
        }
        if kept > most_kept {
            (most_kept, attempts) = (kept, 0);
        }
        if attempts > send::RESUMES_AT_THE_RELAY {
            bail!(texts::CONNECTION_ENDED);
        }
        attempts += 1;
        let mut file = tokio::fs::File::from_std(source.open()?);
        file.seek(std::io::SeekFrom::Start(u64::from(kept) * u64::from(manifest.chunk_size))).await?;
        let sealing = Sealing { file, manifest: manifest.clone(), key: key.clone(), from: kept, until: total };
        let stream = send::sealed_chunks(sealing, cancel.clone(), listener.clone(), number.to_owned(), None);
        let url = format!("{}{}?from={kept}&nonce={}", link.base, route_for(ROUTE_GUEST_CHUNKS, number), hex::encode(new_nonce()));
        let put = link.client.put(url).header(WRITING_HEADER, hex::encode(token)).body(reqwest::Body::wrap_stream(stream)).send().await;
        if let Ok(reply) = put
            && !reply.status().is_success()
        {
            let (code, text) = send::rejection_of(reply).await;
            if !matches!(code, Some(Rejection::Dropped | Rejection::OutOfOrder | Rejection::Busy)) {
                bail!(send::refused_by_the_relay(code, text));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::relayed::Hash;

    fn made(at: u64) -> Made {
        let relay = RelayAt { address: "127.0.0.1:9".parse().unwrap(), fingerprint: [1; 32] };
        Made { number: at.to_string(), file: "a.txt".into(), size: 1, at, has_pin: false, relay, withdraw: [2; 32], link: Some("abc".into()), kept: false, state: GuestState::Open, opened: None, changed: at, making: false }
    }

    #[test]
    fn a_link_is_given_only_once_the_file_is_kept_and_forgotten_when_it_ends() {
        let mut m = made(1);
        assert_eq!(m.link(), None);
        let status = |state, kept| GuestStatus { state, kept, total: 3, opened: Some(5), changed: 6 };
        m.saw(&status(GuestState::Open, 2));
        assert_eq!(m.link(), None);
        m.saw(&status(GuestState::Open, 3));
        assert_eq!(m.link().unwrap(), format!("{PAGE}#abc"));
        m.saw(&status(GuestState::Collected, 3));
        assert_eq!((m.link(), m.opened, m.changed, m.kept), (None, Some(5), 6, true));
        assert!(!format!("{m:?}").contains("abc") && !format!("{m:?}").contains("[2, 2"));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_link_still_being_made_is_not_asked_about_and_one_cut_by_a_restart_is() {
        let dir = std::env::temp_dir().join(format!("pombo-making-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("guests.json");
        let links = Links::load(path.clone());
        links.change(|all| all.push(Made { making: true, ..made(1) })).unwrap();
        assert!(!links.all()[0].may_have_changed());
        assert!(Links::load(path).all()[0].may_have_changed());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_relay_with_the_door_closed_or_not_seen_from_outside_makes_no_link() {
        let at: SocketAddr = "203.0.113.9:53912".parse().unwrap();
        let of = |addresses: Vec<SocketAddr>, hashes: usize| doors_of(GuestDoor { addresses, hashes: vec![Hash([3; 32]); hashes] });
        assert_eq!(of(vec![at], 0).unwrap_err().to_string(), texts::GUESTS_NOT_LET_IN);
        assert_eq!(of(vec![], 1).unwrap_err().to_string(), texts::RELAY_NOT_SEEN_FROM_OUTSIDE);
        assert_eq!(of(vec![at; 9], 2).unwrap(), ByHash { addresses: vec![at; MOST_ADDRESSES], hashes: vec![[3; 32]; 2] });
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn links_survive_a_restart_and_are_forgotten_after_the_relay_forgot_them() {
        let dir = std::env::temp_dir().join(format!("pombo-links-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("guests.json");
        let ended = |at| Made { state: GuestState::Collected, ..made(at) };
        Links::load(path.clone()).change(|all| all.extend([ended(100), ended(200)])).unwrap();
        let links = Links::load(path.clone());
        assert_eq!(links.look(100 + FORGOTTEN_AFTER - 1).await, [ended(100), ended(200)]);
        assert_eq!(links.look(100 + FORGOTTEN_AFTER).await, [ended(200)]);
        links.cancel("200").await.unwrap();
        assert!(links.cancel("200").await.is_err());
        assert!(Links::load(path).all().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
