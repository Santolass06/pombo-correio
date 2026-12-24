#![allow(clippy::disallowed_methods, reason = "the answers of this test's own local relay, which is not a device on the LAN")]

use std::{path::PathBuf, sync::Arc, time::Duration};

use pombo_correio_core::{
    crypto::{Context, Envelope, TransferKey},
    identity::Identity,
    keyring::Keyring,
};
use pombo_correio_net::{
    protocol::{Acceptance, Offer, Side, route_for, sign_cancellation},
    relayed::{
        PASS_HEADER, WRITING_HEADER, Withdrawal, Delivered, Deposit, DepositState, Deposited, PublishedKey, ROUTE_DELIVERED, ROUTE_DEPOSIT, ROUTE_DEPOSIT_CHUNKS,
        ROUTE_DEPOSITS, ROUTE_KEY, ROUTE_KEY_OF, ROUTE_WAITING, Signed, Status, Waiting, new_nonce,
    },
};
use pombo_relay::Limits;

mod common;

use common::PATIENCE;
const CHUNK: u64 = 100;

struct Relay {
    base: String,
    me: pombo_correio_core::identity::PublicIdentity,
    dir: PathBuf,
    task: tokio::task::JoinHandle<std::io::Result<()>>,
    http: reqwest::Client,
    family: common::Family,
}

impl Drop for Relay {
    fn drop(&mut self) {
        self.task.abort();
    }
}

fn folder(name: &str) -> PathBuf {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("relay-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

async fn relay_in(dir: PathBuf, limits: Limits) -> Relay {
    let family = common::Family::admitted_at(&dir);
    let (bound, serving) = pombo_relay::bind(dir.clone(), ([127, 0, 0, 1], 0).into(), limits).await.unwrap();
    let task = tokio::spawn(serving);
    let pombo_correio_net::relay_link::Link { client: http, base, identity: me } = common::link(bound).await;
    Relay { base, me, dir, task, http, family }
}

fn quick() -> Limits {
    Limits { keep_free: 0, hold: Duration::from_secs(2), sync_every: CHUNK, least_charged: 0, ..Limits::default() }
}

struct People {
    sender: Identity,
    receiver: Identity,
}

fn people() -> People {
    People { sender: Identity::generate("sender"), receiver: Identity::generate("receiver") }
}

const WITHDRAW: [u8; 32] = [9; 32];

fn deposit_for(p: &People, sealed_len: u64) -> Deposit {
    let key = TransferKey::generate();
    let envelope = Envelope::seal(&key, &p.receiver.public(), Context::File);
    let offer = Offer::signed(&p.sender, &key, p.receiver.encrypting(), envelope, b"{}", 0);
    Deposit { offer, withdraw: Withdrawal::hash(&WITHDRAW), sealed_len, chunk_len: CHUNK, first: 0 }
}

fn sealed(len: u64) -> Vec<u8> {
    (0..len).map(|i| u8::try_from(i % 251).unwrap()).collect()
}

fn fingerprint(who: &Identity) -> String {
    hex::encode(who.public().fingerprint())
}

impl Relay {
    async fn deposit_asking(&self, p: &People, d: &Deposit, nonce: [u8; 16]) -> reqwest::Response {
        self.family.admit(&self.http, &self.base, &[&p.sender, &p.receiver]).await;
        let url = format!("{}{}?nonce={}", self.base, route_for(ROUTE_DEPOSITS, &fingerprint(&p.receiver)), hex::encode(nonce));
        let pass = common::pass(&self.http, &self.base, &p.sender, &self.me).await;
        self.http.post(url).header(PASS_HEADER, pass).json(d).send().await.unwrap()
    }

    async fn deposit(&self, p: &People, d: &Deposit) -> reqwest::Response {
        self.deposit_asking(p, d, new_nonce()).await
    }

    async fn deposited(&self, p: &People, d: &Deposit) -> String {
        let nonce = new_nonce();
        let reply = self.deposit_asking(p, d, nonce).await;
        assert!(reply.status().is_success(), "{}", reply.status());
        reply.json::<Signed<Deposited>>().await.unwrap().open(&self.me, &nonce).expect("the relay did not sign the deposit").id
    }

    async fn put(&self, id: &str, from: u32, bytes: Vec<u8>) -> reqwest::Response {
        let url = format!("{}{}?from={from}&nonce={}", self.base, route_for(ROUTE_DEPOSIT_CHUNKS, id), hex::encode(new_nonce()));
        self.http.put(url).header(WRITING_HEADER, hex::encode(WITHDRAW)).body(bytes).send().await.unwrap()
    }

    async fn status(&self, id: &str) -> Status {
        let nonce = new_nonce();
        let url = format!("{}{}?nonce={}", self.base, route_for(ROUTE_DEPOSIT, id), hex::encode(nonce));
        let signed: Signed<Status> = self.http.get(url).send().await.unwrap().json().await.unwrap();
        signed.open(&self.me, &nonce).expect("the relay did not sign the status")
    }

    async fn collect(&self, who: &Identity, id: &str, from: u32) -> reqwest::Response {
        self.family.admit(&self.http, &self.base, &[who]).await;
        common::publish_own_key(&self.http, &self.base, who).await;
        common::chunks(&self.http, &self.base, who, &self.me, id, from).await
    }

    async fn waiting(&self, who: &Identity) -> Vec<Waiting> {
        self.family.admit(&self.http, &self.base, &[who]).await;
        common::publish_own_key(&self.http, &self.base, who).await;
        common::waiting(&self.http, &self.base, who, &self.me).await
    }

    async fn delivered(&self, id: &str, by: &Identity, offer: &Offer, have: u32) -> reqwest::Response {
        let acceptance = Acceptance::signed(by, offer, have, String::new());
        self.http
            .post(format!("{}{}", self.base, route_for(ROUTE_DELIVERED, id)))
            .json(&Delivered { identity: by.public(), acceptance })
            .send()
            .await
            .unwrap()
    }

    async fn until(&self, id: &str, what: impl Fn(&Status) -> bool) -> Status {
        common::until("the relay to reach the state", || async {
            let s = self.status(id).await;
            what(&s).then_some(s)
        })
        .await
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_deposit_is_kept_collected_whole_and_deleted_once_confirmed() {
    let r = relay_in(folder("whole"), quick()).await;
    let p = people();
    let d = deposit_for(&p, 250);
    let id = r.deposited(&p, &d).await;
    let reply = r.put(&id, 0, sealed(250)).await;
    assert!(reply.status().is_success());
    let kept: Status = reply.json::<Signed<Status>>().await.unwrap().body;
    assert_eq!((kept.state, kept.kept, kept.total), (DepositState::Open, 3, 3));

    let waiting = r.waiting(&p.receiver).await;
    assert_eq!(waiting.len(), 1);
    assert_eq!(waiting[0].id, id);
    assert!(r.waiting(&p.sender).await.is_empty(), "another device saw the deposit");

    assert_eq!(r.collect(&p.receiver, &id, 0).await.bytes().await.unwrap().to_vec(), sealed(250));
    assert_eq!(r.collect(&p.receiver, &id, 2).await.bytes().await.unwrap().to_vec(), sealed(250)[200..].to_vec());

    assert_eq!(r.delivered(&id, &p.sender, &d.offer, 3).await.status(), 403, "someone else confirmed it");
    assert_eq!(r.delivered(&id, &p.receiver, &d.offer, 2).await.status(), 403, "confirmed without every chunk");
    let forged = Delivered { identity: p.receiver.public(), acceptance: Acceptance::signed(&p.sender, &d.offer, 3, String::new()) };
    let url = format!("{}{}", r.base, route_for(ROUTE_DELIVERED, &id));
    assert_eq!(r.http.post(&url).json(&forged).send().await.unwrap().status(), 403, "an acceptance signed by another key confirmed it");
    assert_eq!(r.delivered(&id, &p.receiver, &d.offer, 3).await.status(), 204);
    assert_eq!(r.delivered(&id, &p.receiver, &d.offer, 3).await.status(), 204, "a repeated confirmation failed");
    assert_eq!(r.status(&id).await.state, DepositState::Delivered);
    assert!(!r.dir.join("deposits").join(&id).join("sealed").exists(), "the sealed bytes stayed after delivery");
    assert!(r.waiting(&p.receiver).await.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_deposit_resumes_only_where_the_relay_says_it_stopped() {
    let r = relay_in(folder("resume"), quick()).await;
    let p = people();
    let id = r.deposited(&p, &deposit_for(&p, 250)).await;
    let all = sealed(250);
    assert!(r.put(&id, 0, all[..150].to_vec()).await.status().is_success());
    assert_eq!(r.status(&id).await.kept, 1, "half a chunk counted as kept");
    assert_eq!(r.put(&id, 0, all.clone()).await.status(), 400, "it started again from a chunk already kept");
    assert_eq!(r.put(&id, 2, all[200..].to_vec()).await.status(), 400, "it skipped a chunk");
    assert!(r.put(&id, 1, all[100..].to_vec()).await.status().is_success());
    assert_eq!(r.status(&id).await.kept, 3);
    assert_eq!(r.collect(&p.receiver, &id, 0).await.bytes().await.unwrap().to_vec(), all);
    let more = r.put(&id, 3, vec![1]).await;
    assert_eq!(more.status(), 400, "it took more than was declared");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_receiver_collects_while_the_sender_is_still_depositing() {
    let r = relay_in(folder("through"), quick()).await;
    let p = people();
    let id = r.deposited(&p, &deposit_for(&p, 250)).await;
    let reading = r.collect(&p.receiver, &id, 0);
    let all = sealed(250);
    let (sender_side, rest) = (all[..100].to_vec(), all[100..].to_vec());
    let (got, ()) = tokio::join!(async { reading.await.bytes().await.unwrap().to_vec() }, async {
        assert!(r.put(&id, 0, sender_side).await.status().is_success());
        assert!(r.put(&id, 1, rest).await.status().is_success());
    });
    assert_eq!(got, all);
}

#[tokio::test(flavor = "multi_thread")]
async fn only_the_holder_of_the_token_withdraws_and_that_ends_the_collection() {
    let r = relay_in(folder("cancel"), quick()).await;
    let p = people();
    let d = deposit_for(&p, 250);
    let id = r.deposited(&p, &d).await;
    assert!(r.put(&id, 0, sealed(100)).await.status().is_success());
    let collecting = r.collect(&p.receiver, &id, 0).await;
    let url = format!("{}{}", r.base, route_for(ROUTE_DEPOSIT, &id));
    let guessed = Withdrawal { token: [8; 32] };
    assert_eq!(r.http.delete(&url).json(&guessed).send().await.unwrap().status(), 403);
    let the_hash_itself = Withdrawal { token: d.withdraw };
    assert_eq!(r.http.delete(&url).json(&the_hash_itself).send().await.unwrap().status(), 403, "the hash the relay shows withdrew it");
    let signed_by_the_sender = sign_cancellation(&p.sender, Side::Sending, &d.offer.session());
    assert_eq!(r.http.delete(&url).json(&signed_by_the_sender).send().await.unwrap().status(), 422, "a signed cancellation is no longer how a deposit is withdrawn");
    let notice = Withdrawal { token: WITHDRAW };
    assert_eq!(r.http.delete(&url).json(&notice).send().await.unwrap().status(), 204);
    let got = tokio::time::timeout(PATIENCE, collecting.bytes()).await.expect("the collection did not end");
    assert!(got.is_err() || got.unwrap().len() <= 100);
    assert_eq!(r.status(&id).await.state, DepositState::Gone);
    assert!(!r.dir.join("deposits").join(&id).exists());
    assert!(r.waiting(&p.receiver).await.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn the_relay_keeps_only_a_key_signed_by_its_owner_and_never_an_older_one() {
    let r = relay_in(folder("keys"), quick()).await;
    let (owner, other) = (Identity::generate("owner"), Identity::generate("other"));
    r.family.admit(&r.http, &r.base, &[&owner]).await;
    let mut ring = Keyring::empty();
    ring.refresh(1_800_000_000);
    let first = ring.newest(&owner).unwrap();
    ring.refresh(1_800_000_000 + 24 * 60 * 60);
    let second = ring.newest(&owner).unwrap();
    let put = |p: PublishedKey| r.http.put(format!("{}{ROUTE_KEY}", r.base)).json(&p).send();
    let url = format!("{}{}", r.base, route_for(ROUTE_KEY_OF, &fingerprint(&owner)));
    assert_eq!(r.http.get(&url).send().await.unwrap().status(), 400, "a key nobody published was given");
    assert_eq!(put(PublishedKey { identity: other.public(), key: second.clone() }).await.unwrap().status(), 403);
    assert_eq!(put(PublishedKey { identity: owner.public(), key: second.clone() }).await.unwrap().status(), 204);
    assert_eq!(put(PublishedKey { identity: owner.public(), key: first }).await.unwrap().status(), 204);
    let held: PublishedKey = r.http.get(&url).send().await.unwrap().json().await.unwrap();
    assert_eq!(held.key, second, "an older key replaced the newer");

    drop(r);
    let again = relay_in(folder_kept("keys"), quick()).await;
    let held: PublishedKey = again.http.get(format!("{}{}", again.base, route_for(ROUTE_KEY_OF, &fingerprint(&owner)))).send().await.unwrap().json().await.unwrap();
    assert_eq!(held.key, second, "the key did not survive a restart");
}

fn folder_kept(name: &str) -> PathBuf {
    std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("relay-{name}-{}", std::process::id()))
}

#[tokio::test(flavor = "multi_thread")]
async fn what_was_kept_survives_a_restart() {
    let r = relay_in(folder("restart"), quick()).await;
    let p = people();
    let id = r.deposited(&p, &deposit_for(&p, 250)).await;
    assert!(r.put(&id, 0, sealed(150)).await.status().is_success());
    let before = r.me.fingerprint();
    drop(r);
    let r = relay_in(folder_kept("restart"), quick()).await;
    assert_eq!(r.me.fingerprint(), before, "the relay changed identity on a restart, so every device would refuse it");
    assert_eq!(r.status(&id).await.kept, 1);
    assert!(r.put(&id, 1, sealed(250)[100..].to_vec()).await.status().is_success());
    assert_eq!(r.collect(&p.receiver, &id, 0).await.bytes().await.unwrap().to_vec(), sealed(250));
}

#[tokio::test(flavor = "multi_thread")]
async fn an_uncollected_deposit_is_deleted_at_the_deadline() {
    let r = relay_in(folder("deadline"), quick()).await;
    let p = people();
    let id = r.deposited(&p, &deposit_for(&p, 250)).await;
    assert!(r.put(&id, 0, sealed(250)).await.status().is_success());
    drop(r);
    let r = relay_in(folder_kept("deadline"), Limits { deadline: Duration::from_secs(1), sweep: Duration::from_millis(50), ..quick() }).await;
    r.until(&id, |s| s.state == DepositState::Gone).await;
    assert!(!r.dir.join("deposits").join(&id).exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_deposit_that_does_not_fit_is_refused_before_any_byte() {
    let limits = Limits { largest_deposit: 300, per_family: 400, ..quick() };
    let r = relay_in(folder("space"), limits).await;
    let p = people();
    assert_eq!(r.deposit(&p, &deposit_for(&p, 301)).await.status(), 507);
    r.deposited(&p, &deposit_for(&p, 300)).await;
    assert_eq!(r.deposit(&p, &deposit_for(&p, 101)).await.status(), 507, "the relay took more than its total");
    let unbounded = relay_in(folder("space-free"), Limits { keep_free: u64::MAX / 2, ..quick() }).await;
    assert_eq!(unbounded.deposit(&p, &deposit_for(&p, 10)).await.status(), 507, "the disk's free space was not checked");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_receiver_waiting_hears_of_a_deposit_at_once() {
    let r = Arc::new(relay_in(folder("hold"), Limits { hold: PATIENCE, ..quick() }).await);
    let p = Arc::new(people());
    let listening = {
        let (r, p) = (r.clone(), p.clone());
        tokio::spawn(async move { r.waiting(&p.receiver).await })
    };
    tokio::task::yield_now().await;
    let id = r.deposited(&p, &deposit_for(&p, 10)).await;
    let heard = tokio::time::timeout(PATIENCE, listening).await.expect("the waiting receiver never heard").unwrap();
    assert_eq!(heard.iter().map(|w| w.id.as_str()).collect::<Vec<_>>(), [id.as_str()]);
}

#[tokio::test(flavor = "multi_thread")]
async fn only_the_device_a_deposit_is_for_sees_it_or_reads_it() {
    let r = relay_in(folder("collector-proof"), quick()).await;
    let p = people();
    let id = r.deposited(&p, &deposit_for(&p, 250)).await;
    assert!(r.put(&id, 0, sealed(250)).await.status().is_success());
    common::publish_own_key(&r.http, &r.base, &p.receiver).await;
    common::publish_own_key(&r.http, &r.base, &p.sender).await;
    let waiting_path = route_for(ROUTE_WAITING, &fingerprint(&p.receiver));
    let chunks_path = route_for(ROUTE_DEPOSIT_CHUNKS, &id);
    let bare = r.http.get(format!("{}{waiting_path}", r.base)).send().await.unwrap();
    assert_eq!(bare.status(), 403, "the waiting list was given without a proof");
    let as_another = common::proven(r.http.get(format!("{}{waiting_path}", r.base)), &p.sender, &r.me, &waiting_path).send().await.unwrap();
    assert_eq!(as_another.status(), 403, "another device read the receiver's waiting list");
    let other_relay = Identity::generate("other relay").public();
    let for_elsewhere = common::proven(r.http.get(format!("{}{waiting_path}", r.base)), &p.receiver, &other_relay, &waiting_path).send().await.unwrap();
    assert_eq!(for_elsewhere.status(), 403, "a proof made for another relay counted here");
    let bare = r.http.get(format!("{}{chunks_path}?from=0", r.base)).send().await.unwrap();
    assert_eq!(bare.status(), 403, "the chunks were given without a proof");
    let as_another = common::chunks(&r.http, &r.base, &p.sender, &r.me, &id, 0).await;
    assert_eq!(as_another.status(), 403, "another device read the chunks");
    let reused = common::proven(r.http.get(format!("{}{chunks_path}?from=0", r.base)), &p.receiver, &r.me, &waiting_path).send().await.unwrap();
    assert_eq!(reused.status(), 403, "a proof for the waiting list opened the chunks");
    assert_eq!(common::chunks(&r.http, &r.base, &p.receiver, &r.me, &id, 0).await.bytes().await.unwrap().to_vec(), sealed(250));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_upload_takes_over_from_one_that_went_silent() {
    let r = relay_in(folder("takeover"), quick()).await;
    let p = people();
    let id = r.deposited(&p, &deposit_for(&p, 250)).await;
    let (feed, silent) = tokio::sync::mpsc::channel::<Result<Vec<u8>, std::io::Error>>(1);
    feed.send(Ok(sealed(250)[..100].to_vec())).await.unwrap();
    let stream = futures_util::stream::unfold(silent, |mut rx| async move { rx.recv().await.map(|piece| (piece, rx)) });
    let url = format!("{}{}?from=0&nonce={}", r.base, route_for(ROUTE_DEPOSIT_CHUNKS, &id), hex::encode(new_nonce()));
    let stalled = tokio::spawn(r.http.put(url).header(WRITING_HEADER, hex::encode(WITHDRAW)).body(reqwest::Body::wrap_stream(stream)).send());
    r.until(&id, |s| s.kept == 1).await;
    let from = r.status(&id).await.kept;
    let again = tokio::time::timeout(PATIENCE, r.put(&id, from, sealed(250)[100..].to_vec())).await.expect("the new upload waited for the silent one");
    assert!(again.status().is_success(), "a new upload was refused while an old one hung: {}", again.status());
    assert_eq!(r.status(&id).await.kept, 3);
    drop(feed);
    let _ = stalled.await;
    assert_eq!(r.collect(&p.receiver, &id, 0).await.bytes().await.unwrap().to_vec(), sealed(250));
}

#[tokio::test(flavor = "multi_thread")]
async fn the_relay_takes_deposits_and_keys_only_for_the_members_its_family_handed_it() {
    let r = relay_in(folder("family"), quick()).await;
    let p = people();
    let stranger = Identity::generate("stranger");
    let for_stranger = People { sender: Identity::generate("sender"), receiver: stranger.clone() };
    let url = format!("{}{}?nonce={}", r.base, route_for(ROUTE_DEPOSITS, &fingerprint(&stranger)), hex::encode(new_nonce()));
    assert_eq!(r.http.post(url).json(&deposit_for(&for_stranger, 10)).send().await.unwrap().status(), 403, "a deposit for a device no family handed was taken");
    let mut ring = Keyring::empty();
    ring.refresh(pombo_correio_net::keys::now());
    let key = PublishedKey { identity: stranger.public(), key: ring.newest(&stranger).unwrap() };
    assert_eq!(r.http.put(format!("{}{ROUTE_KEY}", r.base)).json(&key).send().await.unwrap().status(), 403, "a key of a device no family handed was kept");

    let older = r.family.handed(&[]);
    let current = r.family.handed(&[&p.sender, &p.receiver]);
    let elsewhere = common::Family::admitted_at(&folder("family-unadmitted"));
    let unadmitted = elsewhere.handed(&[&stranger]);
    let put_family = |f: &pombo_correio_net::relayed::FamilyAtRelay| r.http.put(format!("{}{}", r.base, pombo_correio_net::relayed::ROUTE_FAMILY)).json(f).send();
    assert_eq!(put_family(&unadmitted).await.unwrap().status(), 400, "a family the relay's owner never admitted was taken");
    assert!(put_family(&current).await.unwrap().status().is_success());
    r.deposited(&p, &deposit_for(&p, 10)).await;
    let mut forged = current.clone();
    forged.roster = forged.roster.replace(&fingerprint(&p.receiver), &fingerprint(&stranger));
    assert_eq!(put_family(&forged).await.unwrap().status(), 403, "an altered roster was taken");
    assert!(put_family(&older).await.unwrap().status().is_success());

    drop(r);
    let again = relay_in(folder_kept("family"), quick()).await;
    let pass = common::pass(&again.http, &again.base, &p.sender, &again.me).await;
    let url = format!("{}{}?nonce={}", again.base, route_for(ROUTE_DEPOSITS, &fingerprint(&p.receiver)), hex::encode(new_nonce()));
    assert!(again.http.post(url).header(PASS_HEADER, pass).json(&deposit_for(&p, 10)).send().await.unwrap().status().is_success(), "the roster did not survive a restart, or an older one replaced it");
}

#[tokio::test(flavor = "multi_thread")]
async fn rosters_and_keys_handed_at_once_are_all_saved() {
    let r = relay_in(folder("at-once"), quick()).await;
    let people: Vec<Identity> = (0..8).map(|n| Identity::generate(format!("device {n}"))).collect();
    let handed: Vec<_> = (1..=people.len()).map(|n| r.family.handed(&people[..n].iter().collect::<Vec<_>>())).collect();
    let sent = handed.iter().map(|f| r.http.put(format!("{}{}", r.base, pombo_correio_net::relayed::ROUTE_FAMILY)).json(f).send());
    for reply in futures_util::future::join_all(sent).await {
        assert!(reply.unwrap().status().is_success(), "a roster handed at the same time as another was not saved");
    }
    let keys = people.iter().map(|who| {
        let mut ring = Keyring::empty();
        ring.refresh(pombo_correio_net::keys::now());
        r.http.put(format!("{}{ROUTE_KEY}", r.base)).json(&PublishedKey { identity: who.public(), key: ring.newest(who).unwrap() }).send()
    });
    for reply in futures_util::future::join_all(keys).await {
        assert!(reply.unwrap().status().is_success(), "a key published at the same time as another was not saved");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn one_address_cannot_fill_the_whole_space_of_a_family() {
    let r = relay_in(folder("per-address"), Limits { per_address: 200, per_family: 400, ..quick() }).await;
    let p = people();
    let first = r.deposited(&p, &deposit_for(&p, 150)).await;
    assert_eq!(r.deposit(&p, &deposit_for(&p, 51)).await.status(), 507, "one address went over its share");
    r.deposited(&p, &deposit_for(&p, 50)).await;
    assert!(r.put(&first, 0, sealed(150)).await.status().is_success(), "a deposit already taken was cut off by the limit");
}

#[tokio::test(flavor = "multi_thread")]
async fn each_family_has_a_space_of_its_own() {
    let dir = folder("per-family");
    let other_family = common::Family::admitted_at(&dir);
    let r = relay_in(dir, Limits { per_family: 200, ..quick() }).await;
    let (p, other) = (people(), people());
    r.deposited(&p, &deposit_for(&p, 200)).await;
    assert_eq!(r.deposit(&p, &deposit_for(&p, 1)).await.status(), 507, "a family went over its space");
    other_family.admit(&r.http, &r.base, &[&other.receiver, &other.sender]).await;
    let pass = common::pass(&r.http, &r.base, &other.sender, &r.me).await;
    let url = format!("{}{}?nonce={}", r.base, route_for(ROUTE_DEPOSITS, &fingerprint(&other.receiver)), hex::encode(new_nonce()));
    let reply = r.http.post(url).header(PASS_HEADER, pass).json(&deposit_for(&other, 200)).send().await.unwrap();
    assert!(reply.status().is_success(), "one family filled the space of another: {}", reply.status());
}

#[tokio::test(flavor = "multi_thread")]
async fn tiny_deposits_and_deposits_at_once_count_against_the_space_too() {
    let r = relay_in(folder("tiny"), Limits { per_family: 400, least_charged: 100, ..quick() }).await;
    let p = people();
    r.family.admit(&r.http, &r.base, &[&p.receiver, &p.sender]).await;
    let pass = common::pass(&r.http, &r.base, &p.sender, &r.me).await;
    let asked = (0..8).map(|_| {
        let url = format!("{}{}?nonce={}", r.base, route_for(ROUTE_DEPOSITS, &fingerprint(&p.receiver)), hex::encode(new_nonce()));
        r.http.post(url).header(PASS_HEADER, &pass).json(&deposit_for(&p, 1)).send()
    });
    let taken = futures_util::future::join_all(asked).await.into_iter().filter(|reply| reply.as_ref().unwrap().status().is_success()).count();
    assert_eq!(taken, 4, "eight tiny deposits at once were not held to the space of four");
}

#[tokio::test(flavor = "multi_thread")]
async fn what_waits_for_a_revoked_device_is_deleted_with_its_key() {
    let r = relay_in(folder("revoked"), quick()).await;
    let (lost, kept) = (people(), people());
    let gone = r.deposited(&lost, &deposit_for(&lost, 100)).await;
    let stays = r.deposited(&kept, &deposit_for(&kept, 100)).await;
    common::publish_own_key(&r.http, &r.base, &lost.receiver).await;
    common::publish_own_key(&r.http, &r.base, &kept.receiver).await;
    let handed = r.family.revoking(&lost.receiver);
    let url = format!("{}{}", r.base, pombo_correio_net::relayed::ROUTE_FAMILY);
    assert!(r.http.put(url).json(&handed).send().await.unwrap().status().is_success());
    assert_eq!(r.status(&gone).await.state, DepositState::Gone, "a file still waits for a revoked device");
    assert_eq!(r.status(&stays).await.state, DepositState::Open);
    let keys = std::fs::read_to_string(r.dir.join("keys.json")).unwrap();
    assert!(!keys.contains(&fingerprint(&lost.receiver)) && keys.contains(&fingerprint(&kept.receiver)));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_damaged_record_of_the_families_is_said_and_never_written_over() {
    let dir = folder("damaged-families");
    let _ = common::Family::admitted_at(&dir);
    let path = dir.join("families.json");
    std::fs::write(&path, b"{ damaged").unwrap();
    assert!(pombo_relay::admit_family(&dir, [1; 32]).is_err());
    let started = pombo_relay::bind(dir, ([127, 0, 0, 1], 0).into(), quick()).await;
    assert!(started.err().is_some_and(|e| e.to_string().contains("damaged")), "the relay started as if it had never known a family");
    assert_eq!(std::fs::read(&path).unwrap(), b"{ damaged");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_slow_upload_counts_as_kept_as_time_passes_and_not_only_by_size() {
    let r = Arc::new(relay_in(folder("slow"), Limits { sync_every: u64::MAX, hold: Duration::ZERO, ..quick() }).await);
    let p = people();
    let id = r.deposited(&p, &deposit_for(&p, 250)).await;
    let (feed, slow) = tokio::sync::mpsc::channel::<Result<Vec<u8>, std::io::Error>>(1);
    feed.send(Ok(sealed(250)[..100].to_vec())).await.unwrap();
    let stream = futures_util::stream::unfold(slow, |mut rx| async move { rx.recv().await.map(|piece| (piece, rx)) });
    let url = format!("{}{}?from=0&nonce={}", r.base, route_for(ROUTE_DEPOSIT_CHUNKS, &id), hex::encode(new_nonce()));
    let uploading = tokio::spawn(r.http.put(url).header(WRITING_HEADER, hex::encode(WITHDRAW)).body(reqwest::Body::wrap_stream(stream)).send());
    r.until(&id, |s| s.kept == 1).await;
    feed.send(Ok(sealed(250)[100..].to_vec())).await.unwrap();
    drop(feed);
    assert!(uploading.await.unwrap().unwrap().status().is_success());
}

#[tokio::test(flavor = "multi_thread")]
async fn one_address_holds_only_so_many_connections_open_and_gets_a_place_back_when_one_closes() {
    use tokio::io::AsyncReadExt;
    let r = relay_in(folder("connections"), quick()).await;
    let address: std::net::SocketAddr = r.base.strip_prefix("https://").unwrap().parse().unwrap();
    let connect = || async { tokio::net::TcpStream::connect(address).await.unwrap() };
    let refused = |mut stream: tokio::net::TcpStream| async move {
        tokio::time::timeout(Duration::from_millis(500), stream.read(&mut [0u8; 1])).await.is_ok()
    };
    assert!(!refused(connect().await).await, "a connection within the limit was refused");
    let mut held = Vec::new();
    while held.len() < pombo_relay::tls::OPEN_PER_ADDRESS as usize {
        held.push(connect().await);
    }
    assert!(refused(connect().await).await, "a connection beyond the limit was served");
    held.clear();
    common::until("a place to be free again", || async { pombo_correio_net::send::relay_identity_at(address).await.ok() }).await;
}

async fn refusal(reply: reqwest::Response) -> pombo_correio_net::protocol::Rejection {
    assert!(!reply.status().is_success(), "it was taken");
    reply.json::<pombo_correio_net::protocol::RejectionBody>().await.unwrap().code
}

#[tokio::test(flavor = "multi_thread")]
async fn withdrawing_ends_the_collection_at_once_and_not_when_the_wait_runs_out() {
    let r = relay_in(folder("withdrawn-at-once"), Limits { hold: 10 * PATIENCE, ..quick() }).await;
    let p = people();
    let id = r.deposited(&p, &deposit_for(&p, 250)).await;
    assert!(r.put(&id, 0, sealed(100)).await.status().is_success());
    let collecting = r.collect(&p.receiver, &id, 0).await;
    let url = format!("{}{}", r.base, route_for(ROUTE_DEPOSIT, &id));
    assert_eq!(r.http.delete(&url).json(&Withdrawal { token: WITHDRAW }).send().await.unwrap().status(), 204);
    let got = tokio::time::timeout(PATIENCE, collecting.bytes()).await.expect("the collection waited for the hold");
    assert!(got.is_err() || got.unwrap().len() <= 100);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stranger_reserves_nothing_and_is_refused_before_a_byte_of_what_it_sends_is_read() {
    use pombo_correio_net::protocol::Rejection;
    let dir = folder("stranger");
    let other_family = common::Family::admitted_at(&dir);
    let r = relay_in(dir.clone(), quick()).await;
    let (p, elsewhere, stranger) = (people(), Identity::generate("elsewhere"), Identity::generate("stranger"));
    r.family.admit(&r.http, &r.base, &[&p.receiver, &p.sender]).await;
    other_family.admit(&r.http, &r.base, &[&elsewhere]).await;
    assert_eq!(refusal(common::asks_for_a_pass(&r.http, &r.base, &stranger, &r.me).await).await, Rejection::NotMember);

    let path = route_for(pombo_correio_net::relayed::ROUTE_PASS, &fingerprint(&p.sender));
    let proof = |who: &Identity| pombo_correio_net::relayed::Proof::header(who, &r.me.fingerprint(), &path, pombo_correio_net::keys::now());
    for (identity, proof) in [(p.sender.public(), proof(&stranger)), (stranger.public(), proof(&stranger))] {
        let asks = pombo_correio_net::relayed::AsksForAPass { identity, proof };
        let reply = r.http.post(format!("{}{path}", r.base)).json(&asks).send().await.unwrap();
        assert_eq!(refusal(reply).await, Rejection::InvalidSignature, "a pass was given to someone who only said who it was");
    }

    let of_another_family = common::pass(&r.http, &r.base, &elsewhere, &r.me).await;
    let url = format!("{}{}?nonce={}", r.base, route_for(ROUTE_DEPOSITS, &fingerprint(&p.receiver)), hex::encode(new_nonce()));
    for shown in [None, Some("no".to_string()), Some(hex::encode([0; 32])), Some(of_another_family)] {
        let never_ends = futures_util::stream::pending::<Result<Vec<u8>, std::io::Error>>();
        let asking = r.http.post(&url).header("content-type", "application/json").body(reqwest::Body::wrap_stream(never_ends));
        let asking = if let Some(shown) = &shown { asking.header(PASS_HEADER, shown) } else { asking };
        let reply = tokio::time::timeout(PATIENCE, asking.send()).await.expect("the relay waited for the body of a stranger").unwrap();
        assert_eq!(refusal(reply).await, Rejection::InvalidSignature, "{shown:?}");
    }
    assert_eq!(std::fs::read_dir(dir.join("deposits")).unwrap().count(), 0, "a stranger left something on the disk");
    let pass = common::pass(&r.http, &r.base, &p.sender, &r.me).await;
    assert_eq!(pass, common::pass(&r.http, &r.base, &p.receiver, &r.me).await, "a pass of its own would tell the relay who sends");
    assert!(r.http.post(&url).header(PASS_HEADER, pass).json(&deposit_for(&p, 10)).send().await.unwrap().status().is_success());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_revoked_device_is_left_with_a_pass_that_no_longer_opens() {
    use pombo_correio_net::protocol::Rejection;
    let r = relay_in(folder("old-pass"), quick()).await;
    let (p, lost) = (people(), Identity::generate("lost"));
    r.family.admit(&r.http, &r.base, &[&p.receiver, &p.sender, &lost]).await;
    let old = common::pass(&r.http, &r.base, &lost, &r.me).await;
    let revoking = r.family.revoking(&lost);
    let put = r.http.put(format!("{}{}", r.base, pombo_correio_net::relayed::ROUTE_FAMILY)).json(&revoking).send().await.unwrap();
    assert!(put.status().is_success());
    assert_eq!(refusal(common::asks_for_a_pass(&r.http, &r.base, &lost, &r.me).await).await, Rejection::NotMember);
    let new = common::pass(&r.http, &r.base, &p.sender, &r.me).await;
    let url = format!("{}{}?nonce={}", r.base, route_for(ROUTE_DEPOSITS, &fingerprint(&p.receiver)), hex::encode(new_nonce()));
    let leaving = |pass: &str| r.http.post(&url).header(PASS_HEADER, pass).json(&deposit_for(&p, 10)).send();
    assert_eq!(refusal(leaving(&old).await.unwrap()).await, Rejection::InvalidSignature);
    assert!(leaving(&new).await.unwrap().status().is_success());
}

#[tokio::test(flavor = "multi_thread")]
async fn what_a_family_keeps_in_memory_has_a_limit_and_what_ended_gives_it_back() {
    let r = relay_in(folder("described"), Limits { described: 30 << 10, ..quick() }).await;
    let p = people();
    let mut large = deposit_for(&p, 10);
    large.offer.sealed = vec![1; 12 << 10];
    let id = r.deposited(&p, &large).await;
    let mut another = deposit_for(&p, 10);
    another.offer.sealed = vec![2; 12 << 10];
    assert_eq!(r.deposit(&p, &another).await.status(), 507, "descriptions fill the memory while the declared size is tiny");
    assert!(r.delivered(&id, &p.receiver, &large.offer, 1).await.status().is_success());
    let on_disk = std::fs::metadata(r.dir.join("deposits").join(&id).join("meta.json")).unwrap().len();
    assert!(on_disk < 8 << 10, "what ended still carries its description: {on_disk}");
    assert!(r.deposit(&p, &another).await.status().is_success(), "what ended still counts");
}

#[tokio::test(flavor = "multi_thread")]
async fn anyone_sends_only_small_things_and_an_address_has_a_limit_of_requests_at_once() {
    use futures_util::stream::pending;
    let r = Arc::new(relay_in(folder("anyone"), Limits { requests_per_address: 16, ..quick() }).await);
    let large = vec![b' '; (64 << 10) + 1];
    for path in [ROUTE_KEY.to_string(), route_for(pombo_correio_net::relayed::ROUTE_PASS, "a"), route_for(ROUTE_DELIVERED, "a")] {
        let asking = if path == ROUTE_KEY { r.http.put(format!("{}{path}", r.base)) } else { r.http.post(format!("{}{path}", r.base)) };
        let reply = asking.header("content-type", "application/json").body(large.clone()).send().await.unwrap();
        assert_eq!(reply.status(), 413, "{path}");
    }
    let hanging: Vec<_> = (0..16)
        .map(|_| {
            let never_ends = reqwest::Body::wrap_stream(pending::<Result<Vec<u8>, std::io::Error>>());
            let asking = r.http.put(format!("{}{ROUTE_KEY}", r.base)).header("content-type", "application/json").body(never_ends);
            tokio::spawn(asking.send())
        })
        .collect();
    common::until("the address to reach its limit", || async {
        let reply = r.http.get(format!("{}{}", r.base, pombo_correio_net::relayed::ROUTE_LIMITS)).send().await.ok()?;
        (reply.status() == 423).then_some(())
    })
    .await;
    hanging.iter().for_each(tokio::task::JoinHandle::abort);
    common::until("the address to be served again", || async {
        let reply = r.http.get(format!("{}{}", r.base, pombo_correio_net::relayed::ROUTE_LIMITS)).send().await.ok()?;
        reply.status().is_success().then_some(())
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn only_who_made_the_deposit_writes_to_it() {
    let r = relay_in(folder("writing"), quick()).await;
    let p = people();
    let id = r.deposited(&p, &deposit_for(&p, 250)).await;
    let url = format!("{}{}?from=0&nonce={}", r.base, route_for(ROUTE_DEPOSIT_CHUNKS, &id), hex::encode(new_nonce()));
    let shown = [None, Some(hex::encode([8; 32])), Some(hex::encode(Withdrawal::hash(&WITHDRAW))), Some("no".into())];
    for token in shown {
        let put = r.http.put(&url).body(sealed(250));
        let put = if let Some(token) = &token { put.header(WRITING_HEADER, token) } else { put };
        assert_eq!(put.send().await.unwrap().status(), 403, "{token:?}");
    }
    assert_eq!(r.status(&id).await.kept, 0, "someone who only knows the id wrote to the deposit");
    assert!(r.put(&id, 0, sealed(250)).await.status().is_success());
}

#[tokio::test(flavor = "multi_thread")]
async fn the_same_deposit_asked_again_is_the_same_place_and_any_other_is_a_new_one() {
    let r = relay_in(folder("same-deposit"), quick()).await;
    let p = people();
    let d = deposit_for(&p, 250);
    let id = r.deposited(&p, &d).await;
    assert_eq!(r.deposited(&p, &d).await, id, "a lost answer made a second deposit");
    let another_offer = Deposit { offer: deposit_for(&p, 250).offer, ..d.clone() };
    let mut other_metadata = d.clone();
    other_metadata.offer.sealed = vec![1, 2, 3];
    let mut other_port = d.clone();
    other_port.offer.reply_port ^= 1;
    let changed = [
        another_offer,
        other_metadata,
        other_port,
        Deposit { withdraw: Withdrawal::hash(&[8; 32]), ..d.clone() },
        Deposit { sealed_len: 240, ..d.clone() },
        Deposit { chunk_len: 50, ..d.clone() },
        Deposit { first: 1, ..d.clone() },
    ];
    let mut ids = vec![id.clone()];
    for other in &changed {
        ids.push(r.deposited(&p, other).await);
    }
    let different: std::collections::BTreeSet<_> = ids.iter().collect();
    assert_eq!(different.len(), 8, "two different deposits share a place");
    assert!(r.delivered(&id, &p.receiver, &d.offer, 3).await.status().is_success());
    assert_ne!(r.deposited(&p, &d).await, id, "what already ended was given again");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_deposit_for_no_device_or_of_no_size_is_refused() {
    use pombo_correio_net::protocol::Rejection;
    let r = relay_in(folder("malformed"), quick()).await;
    let p = people();
    r.family.admit(&r.http, &r.base, &[&p.receiver, &p.sender]).await;
    let pass = common::pass(&r.http, &r.base, &p.sender, &r.me).await;
    let ask = |to: String, d: Deposit| r.http.post(format!("{}{}?nonce={}", r.base, route_for(ROUTE_DEPOSITS, &to), hex::encode(new_nonce()))).header(PASS_HEADER, &pass).json(&d).send();
    assert_eq!(refusal(ask("abcd".into(), deposit_for(&p, 10)).await.unwrap()).await, Rejection::NotMember);
    let sizeless = Deposit { chunk_len: 0, ..deposit_for(&p, 10) };
    assert_eq!(refusal(ask(fingerprint(&p.receiver), sizeless).await.unwrap()).await, Rejection::InvalidManifest);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_relay_full_of_keys_still_renews_the_ones_it_holds() {
    use pombo_correio_net::protocol::Rejection;
    let r = relay_in(folder("most-keys"), Limits { most_keys: 1, ..quick() }).await;
    let (first, second) = (Identity::generate("first"), Identity::generate("second"));
    r.family.admit(&r.http, &r.base, &[&first, &second]).await;
    let now = pombo_correio_net::keys::now();
    let put = |who: &Identity, at: &[u64]| {
        let mut ring = Keyring::empty();
        at.iter().for_each(|&at| { ring.refresh(at); });
        r.http.put(format!("{}{ROUTE_KEY}", r.base)).json(&PublishedKey { identity: who.public(), key: ring.newest(who).unwrap() }).send()
    };
    assert_eq!(put(&first, &[now]).await.unwrap().status(), 204);
    assert_eq!(refusal(put(&second, &[now]).await.unwrap()).await, Rejection::Full);
    assert_eq!(put(&first, &[now, now + 24 * 60 * 60]).await.unwrap().status(), 204, "a full relay refused a newer key of a device it holds");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_collection_starts_at_most_at_the_end() {
    use pombo_correio_net::protocol::Rejection;
    let r = relay_in(folder("from-the-end"), quick()).await;
    let p = people();
    let id = r.deposited(&p, &deposit_for(&p, 250)).await;
    assert!(r.put(&id, 0, sealed(250)).await.status().is_success());
    assert_eq!(r.collect(&p.receiver, &id, 2).await.bytes().await.unwrap().to_vec(), sealed(250)[200..]);
    let at_the_end = r.collect(&p.receiver, &id, 3).await;
    assert!(at_the_end.status().is_success() && at_the_end.bytes().await.unwrap().is_empty());
    assert_eq!(refusal(r.collect(&p.receiver, &id, 4).await).await, Rejection::OutOfOrder);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_part_is_confirmed_whole_or_declined_from_before_it_and_the_first_word_stands() {
    let r = relay_in(folder("confirmed-part"), quick()).await;
    let p = people();
    let d = Deposit { first: 4, ..deposit_for(&p, 250) };
    let id = r.deposited(&p, &d).await;
    assert_eq!(r.delivered(&id, &p.receiver, &d.offer, 4).await.status(), 403, "having exactly what came before is not a refusal of the part");
    assert_eq!(r.delivered(&id, &p.receiver, &d.offer, 7).await.status(), 204);
    assert_eq!(r.delivered(&id, &p.receiver, &d.offer, 3).await.status(), 204);
    let kept = r.status(&id).await;
    assert_eq!((kept.state, kept.has), (DepositState::Delivered, 7), "a later word replaced the confirmation");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_one_family_revoked_and_another_keeps_still_gets_its_files() {
    let dir = folder("two-families");
    let other_family = common::Family::admitted_at(&dir);
    let r = relay_in(dir, quick()).await;
    let p = people();
    let id = r.deposited(&p, &deposit_for(&p, 100)).await;
    other_family.admit(&r.http, &r.base, &[&p.receiver]).await;
    let url = format!("{}{}", r.base, pombo_correio_net::relayed::ROUTE_FAMILY);
    assert!(r.http.put(&url).json(&r.family.revoking(&p.receiver)).send().await.unwrap().status().is_success());
    assert_eq!(r.status(&id).await.state, DepositState::Open, "one family threw away what waits for the device of another");
    assert!(r.http.put(&url).json(&other_family.revoking(&p.receiver)).send().await.unwrap().status().is_success());
    assert_eq!(r.status(&id).await.state, DepositState::Gone);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_trickle_is_written_down_every_quarter_of_the_wait() {
    let hold = Duration::from_secs(4);
    let r = relay_in(folder("trickle"), Limits { sync_every: u64::MAX, hold, ..quick() }).await;
    let p = people();
    let id = r.deposited(&p, &deposit_for(&p, 1 << 20)).await;
    let (feed, trickle) = tokio::sync::mpsc::channel::<Result<Vec<u8>, std::io::Error>>(1);
    let stream = futures_util::stream::unfold(trickle, |mut rx| async move { rx.recv().await.map(|piece| (piece, rx)) });
    let url = format!("{}{}?from=0&nonce={}", r.base, route_for(ROUTE_DEPOSIT_CHUNKS, &id), hex::encode(new_nonce()));
    let uploading = tokio::spawn(r.http.put(url).header(WRITING_HEADER, hex::encode(WITHDRAW)).body(reqwest::Body::wrap_stream(stream)).send());
    let start = std::time::Instant::now();
    trickled(&r, &id, &feed).await;
    assert!(start.elapsed() < 4 * hold, "it took {:?}", start.elapsed());
    uploading.abort();
}

async fn trickled(r: &Relay, id: &str, feed: &tokio::sync::mpsc::Sender<Result<Vec<u8>, std::io::Error>>) {
    common::until("the trickle to count as kept", || async {
        feed.send(Ok(sealed(100))).await.unwrap();
        (r.status(id).await.kept > 0).then_some(())
    })
    .await;
}
