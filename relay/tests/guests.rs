#![allow(clippy::disallowed_methods, reason = "the answers of this test's own local relay, which is not a device on the LAN")]

use std::{path::PathBuf, time::Duration};

use pombo_correio_core::{
    b64::encode,
    chunk::Manifest,
    crypto::{SEAL_OVERHEAD, seal_chunk},
    guest::{Collecting, Link, Pin, claim_hash, seal_for_guest},
    identity::{Identity, PublicIdentity},
};
use pombo_correio_net::{
    protocol::{Rejection, route_for},
    relayed::{Deposited, ForAGuest, GuestState, GuestStatus, PASS_HEADER, ROUTE_GUEST, ROUTE_GUEST_CHUNKS, ROUTE_GUESTS, Shape, Signed, WRITING_HEADER, Withdrawal, new_nonce},
};
use pombo_relay::{Limits, guests::CLAIM_HEADER};

mod common;

const TOKEN: [u8; 32] = [9; 32];

struct Relay {
    base: String,
    guests: String,
    me: PublicIdentity,
    http: reqwest::Client,
    outside: reqwest::Client,
    family: common::Family,
    member: Identity,
    tasks: Vec<tokio::task::JoinHandle<()>>,
}

impl Drop for Relay {
    fn drop(&mut self) {
        self.tasks.iter().for_each(tokio::task::JoinHandle::abort);
    }
}

fn folder(name: &str) -> PathBuf {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("guests-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

fn quick() -> Limits {
    Limits { keep_free: 0, hold: Duration::from_secs(2), sync_every: 100, least_charged: 0, ..Limits::default() }
}

async fn relay(name: &str, limits: Limits) -> Relay {
    let dir = folder(name);
    let family = common::Family::admitted_at(&dir);
    started(dir, limits, family, Identity::generate("member")).await
}

async fn started(dir: PathBuf, limits: Limits, family: common::Family, member: Identity) -> Relay {
    let (bound, guests, serving) = pombo_relay::open(dir, ([127, 0, 0, 1], 0).into(), limits).await.unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let at = listener.local_addr().unwrap();
    let tasks = vec![
        tokio::spawn(async move { serving.await.unwrap() }),
        tokio::spawn(async move { axum::serve(listener, guests).await.unwrap() }),
    ];
    let pombo_correio_net::relay_link::Link { client: http, base, identity: me } = common::link(bound).await;
    family.admit(&http, &base, &[&member]).await;
    Relay { base, guests: format!("http://{at}"), me, http, outside: reqwest::Client::new(), family, member, tasks }
}

struct File {
    link: Link,
    pin: Option<Pin>,
    data: Vec<u8>,
    sealed: Vec<Vec<u8>>,
    left: ForAGuest,
}

fn file(number: u8, len: u32, pin: Option<&str>) -> File {
    let data: Vec<u8> = (0..len.div_ceil(4)).flat_map(u32::to_le_bytes).take(len as usize).collect();
    let link = Link::new([number; 16], pin.is_some(), None, Some("relay.example.org".into())).unwrap();
    let pin = pin.map(|p| Pin::parse(p).unwrap());
    let key = link.file_key(pin.as_ref());
    let manifest = Manifest::from_bytes("a.bin", &data);
    let sealed: Vec<Vec<u8>> = (0u32..).zip(data.chunks(manifest.chunk_size as usize)).map(|(i, c)| seal_chunk(&key, i, c)).collect();
    let left = ForAGuest {
        number: link.deposit,
        claim: claim_hash(&link.claim(pin.as_ref())),
        withdraw: Withdrawal::hash(&TOKEN),
        manifest: seal_for_guest(&key, &manifest).unwrap(),
        shape: Shape { sealed_len: sealed.iter().map(|s| s.len() as u64).sum(), chunk_len: u64::from(manifest.chunk_size) + SEAL_OVERHEAD as u64 },
    };
    File { link, pin, data, sealed, left }
}

impl File {
    fn number(&self) -> String {
        hex::encode(self.link.deposit)
    }

    fn claim(&self) -> [u8; 32] {
        *self.link.claim(self.pin.as_ref())
    }
}

async fn code(reply: reqwest::Response) -> (Rejection, Option<u64>) {
    assert!(!reply.status().is_success(), "{}", reply.status());
    let body: serde_json::Value = reply.json().await.unwrap();
    (serde_json::from_value(body["code"].clone()).unwrap(), body["triesLeft"].as_u64())
}

impl Relay {
    async fn leave_by(&self, who: &Identity, left: &ForAGuest) -> reqwest::Response {
        let pass = common::pass(&self.http, &self.base, who, &self.me).await;
        let member = hex::encode(who.public().fingerprint());
        let url = format!("{}{}?nonce={}", self.base, route_for(ROUTE_GUESTS, &member), hex::encode(new_nonce()));
        self.http.post(url).header(PASS_HEADER, pass).json(left).send().await.unwrap()
    }

    async fn left(&self, f: &File) {
        let reply = self.leave_by(&self.member, &f.left).await;
        assert!(reply.status().is_success(), "{}", reply.status());
        assert_eq!(reply.json::<Signed<Deposited>>().await.unwrap().body.id, f.number());
    }

    async fn put(&self, f: &File, from: u32, bytes: Vec<u8>, token: [u8; 32]) -> reqwest::Response {
        let url = format!("{}{}?from={from}&nonce={}", self.base, route_for(ROUTE_GUEST_CHUNKS, &f.number()), hex::encode(new_nonce()));
        self.http.put(url).header(WRITING_HEADER, hex::encode(token)).body(bytes).send().await.unwrap()
    }

    async fn kept(&self, f: &File) {
        self.left(f).await;
        assert!(self.put(f, 0, f.sealed.concat(), TOKEN).await.status().is_success());
    }

    async fn status(&self, f: &File) -> Option<GuestStatus> {
        let nonce = new_nonce();
        let url = format!("{}{}?nonce={}", self.base, route_for(ROUTE_GUEST, &f.number()), hex::encode(nonce));
        let reply = self.http.get(url).header(WRITING_HEADER, hex::encode(TOKEN)).send().await.unwrap();
        if !reply.status().is_success() {
            return None;
        }
        Some(reply.json::<Signed<GuestStatus>>().await.unwrap().open(&self.me, &nonce).expect("the relay did not sign the status"))
    }

    async fn asks(&self, what: &str, f: &File, claim: [u8; 32]) -> reqwest::Response {
        let url = format!("{}/g1/{}/{what}", self.guests, f.number());
        let asking = if what.starts_with("chunks") { self.outside.get(url) } else { self.outside.post(url) };
        asking.header(CLAIM_HEADER, encode(&claim)).send().await.unwrap()
    }

    async fn collects(&self, f: &File) -> Vec<u8> {
        let opened: serde_json::Value = self.asks("open", f, f.claim()).await.json().await.unwrap();
        let sealed = pombo_correio_core::b64::decode(opened["manifest"].as_str().unwrap()).unwrap();
        let collecting = Collecting::open(f.link.file_key(f.pin.as_ref()), &sealed).unwrap();
        let bytes = self.asks("chunks?from=0", f, f.claim()).await.bytes().await.unwrap();
        let pieces = bytes.chunks(usize::try_from(opened["chunkLen"].as_u64().unwrap()).unwrap());
        (0u32..).zip(pieces).flat_map(|(i, sealed)| collecting.chunk(i, sealed).unwrap()).collect()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_guest_receives_the_file_once_and_the_relay_deletes_it() {
    let r = relay("once", quick()).await;
    let f = file(1, 600_000, Some("123456"));
    r.kept(&f).await;
    let before = r.status(&f).await.unwrap();
    assert_eq!((before.state, before.kept, before.total, before.opened), (GuestState::Open, 3, 3, None));
    assert_eq!(r.collects(&f).await, f.data);
    assert!(r.status(&f).await.unwrap().opened.is_some());
    assert!(r.asks("done", &f, f.claim()).await.status().is_success());
    assert_eq!(r.status(&f).await.unwrap().state, GuestState::Collected);
    for what in ["open", "chunks?from=0", "done"] {
        assert_eq!(code(r.asks(what, &f, f.claim()).await).await, (Rejection::Unknown, None), "{what}");
    }
    assert!(!std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("guests-once-{}/guests/{}/sealed", std::process::id(), f.number())).exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn ten_wrong_claims_at_once_end_the_link_and_the_tries_left_are_told() {
    let r = relay("claims", quick()).await;
    let f = file(2, 1000, Some("123456"));
    r.kept(&f).await;
    let wrong = *f.link.claim(Pin::parse("123457").as_ref());
    let tries = futures_util::future::join_all((0..12).map(|_| async { code(r.asks("open", &f, wrong).await).await })).await;
    let mut left: Vec<u64> = tries.iter().filter_map(|(_, left)| *left).collect();
    left.sort_unstable();
    assert_eq!(left, (1..=9).collect::<Vec<u64>>());
    assert_eq!(tries.iter().filter(|(code, _)| *code == Rejection::Unknown).count(), 3);
    assert_eq!(code(r.asks("open", &f, f.claim()).await).await, (Rejection::Unknown, None));
    assert_eq!(r.status(&f).await.unwrap().state, GuestState::TooManyTries);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_guest_who_never_confirms_is_cut_off_at_three_times_the_size() {
    let r = relay("served", quick()).await;
    let f = file(3, 300_000, None);
    r.kept(&f).await;
    let whole = f.sealed.concat();
    for _ in 0..3 {
        assert_eq!(r.asks("chunks?from=0", &f, f.claim()).await.bytes().await.unwrap(), whole);
    }
    assert!(r.asks("chunks?from=0", &f, f.claim()).await.bytes().await.unwrap().is_empty());
    assert_eq!(r.status(&f).await.unwrap().state, GuestState::ServedTooMuch);
    assert_eq!(code(r.asks("open", &f, f.claim()).await).await.0, Rejection::Unknown);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cut_collection_goes_on_from_the_chunk_it_had_and_a_file_not_all_here_is_not_done() {
    let r = relay("resume", quick()).await;
    let f = file(4, 600_000, None);
    r.left(&f).await;
    assert!(r.put(&f, 0, f.sealed[0].clone(), TOKEN).await.status().is_success());
    assert_eq!(code(r.asks("done", &f, f.claim()).await).await.0, Rejection::OutOfOrder);
    let (rest, sent) = tokio::join!(r.asks("chunks?from=1", &f, f.claim()), r.put(&f, 1, f.sealed[1..].concat(), TOKEN));
    assert!(sent.status().is_success());
    assert_eq!(rest.bytes().await.unwrap(), f.sealed[1..].concat());
    assert_eq!(code(r.asks("chunks?from=4", &f, f.claim()).await).await.0, Rejection::OutOfOrder);
}

#[tokio::test(flavor = "multi_thread")]
async fn only_a_member_leaves_a_file_and_only_who_left_it_writes_asks_or_cancels() {
    let r = relay("owner", quick()).await;
    let f = file(5, 1000, None);
    let stranger = Identity::generate("stranger");
    let url = format!("{}{}?nonce={}", r.base, route_for(ROUTE_GUESTS, &hex::encode(stranger.public().fingerprint())), hex::encode(new_nonce()));
    let reply = r.http.post(url).header(PASS_HEADER, "00").json(&f.left).send().await.unwrap();
    assert_eq!(code(reply).await.0, Rejection::NotMember);
    r.left(&f).await;
    r.left(&f).await;
    let other = ForAGuest { claim: [0; 32], ..f.left.clone() };
    assert_eq!(code(r.leave_by(&r.member, &other).await).await.0, Rejection::Changed);
    assert_eq!(code(r.put(&f, 0, f.sealed.concat(), [8; 32]).await).await.0, Rejection::InvalidSignature);
    let url = format!("{}{}", r.base, route_for(ROUTE_GUEST, &f.number()));
    assert_eq!(code(r.http.delete(&url).send().await.unwrap()).await.0, Rejection::InvalidSignature);
    assert!(r.status(&f).await.is_some());
    assert!(r.http.delete(&url).header(WRITING_HEADER, hex::encode(TOKEN)).send().await.unwrap().status().is_success());
    assert!(r.status(&f).await.is_none());
    assert_eq!(code(r.asks("open", &f, f.claim()).await).await.0, Rejection::Unknown);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_guests_file_counts_in_the_space_of_the_family_and_leaves_with_the_member() {
    let r = relay("space", Limits { per_family: 1500, ..quick() }).await;
    let (one, two) = (file(6, 1000, None), file(7, 1000, None));
    r.left(&one).await;
    assert_eq!(code(r.leave_by(&r.member, &two.left).await).await.0, Rejection::NoSpace);
    let handed = r.family.revoking(&r.member);
    let url = format!("{}{}", r.base, pombo_correio_net::relayed::ROUTE_FAMILY);
    assert!(r.http.put(url).json(&handed).send().await.unwrap().status().is_success());
    assert!(r.status(&one).await.is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_restart_keeps_the_file_the_wrong_tries_and_what_was_served() {
    let dir = folder("restart");
    let family = common::Family::admitted_at(&dir);
    let r = started(dir.clone(), quick(), family, Identity::generate("member")).await;
    let f = file(8, 1000, None);
    r.kept(&f).await;
    assert_eq!(code(r.asks("open", &f, [1; 32]).await).await, (Rejection::InvalidSignature, Some(9)));
    assert_eq!(r.collects(&f).await, f.data);
    let served = || std::fs::read_to_string(dir.join("guests").join(f.number()).join("meta.json")).unwrap().contains(&format!("\"served\":{}", f.left.shape.sealed_len));
    common::until("what was served to be written down", || async { served().then_some(()) }).await;
    drop(r);
    let family = common::Family::admitted_at(&dir);
    let again = started(dir, quick(), family, Identity::generate("member")).await;
    assert_eq!(code(again.asks("open", &f, [1; 32]).await).await, (Rejection::InvalidSignature, Some(8)));
    assert_eq!(again.collects(&f).await, f.data);
}

#[tokio::test(flavor = "multi_thread")]
async fn what_is_not_a_guests_file_is_refused() {
    let r = relay("shape", quick()).await;
    let mut f = file(9, 1000, None);
    f.left.shape.chunk_len = 0;
    assert_eq!(code(r.leave_by(&r.member, &f.left).await).await.0, Rejection::InvalidManifest);
    let url = format!("{}/g1/{}/open", r.guests, f.number());
    assert_eq!(code(r.outside.post(url).header(CLAIM_HEADER, "x").send().await.unwrap()).await.0, Rejection::Unknown);
}
