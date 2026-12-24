#![allow(dead_code)]

use std::{future::Future, time::Duration};

pub const PATIENCE: Duration = Duration::from_secs(120);

pub async fn until<T, F, Fut>(what: &str, mut probe: F) -> T
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Option<T>>,
{
    let wait = async {
        let mut tick = tokio::time::interval(Duration::from_millis(5));
        loop {
            if let Some(found) = probe().await {
                return found;
            }
            tick.tick().await;
        }
    };
    tokio::time::timeout(PATIENCE, wait).await.unwrap_or_else(|_| panic!("waited {PATIENCE:?} for {what}"))
}

pub async fn serve_tls(app: axum::Router, signer: pombo_correio_core::identity::Identity) -> std::net::SocketAddr {
    use pombo_correio_net::relayed::{Asked, Certificate, ROUTE_CERTIFICATE, Signed};
    let tls = pombo_relay::tls::made().unwrap();
    let hash = pombo_relay::tls::hash(&tls);
    let app = app.route(
        ROUTE_CERTIFICATE,
        axum::routing::get(move |axum::extract::Query(asked): axum::extract::Query<Asked>| {
            let signer = signer.clone();
            async move { axum::Json(Signed::sign(&signer, &asked.bytes().unwrap(), Certificate { hash })) }
        }),
    );
    let app = app.route(
        pombo_correio_net::relayed::ROUTE_PASS,
        axum::routing::post(async || axum::Json(pombo_correio_net::relayed::Pass { pass: [6; 32] })),
    );
    let listener = pombo_relay::tls::Listener::bind(([127, 0, 0, 1], 0).into(), tls).await.unwrap();
    let address = listener.address;
    tokio::spawn(async move { axum::serve(listener, app).await });
    address
}

pub struct Family {
    admin: pombo_correio_core::family::FamilyKey,
    list: std::sync::Mutex<pombo_correio_core::family::List>,
}

impl Family {
    pub fn admitted_at(dir: &std::path::Path) -> Self {
        use pombo_correio_core::family::{Action, FamilyKey, List};
        let (root, admin) = (FamilyKey::generate(), FamilyKey::generate());
        let mut list = List::new(root.public_key());
        list.sign(&root, Action::Appoint { admin: admin.public(), name: "admin".into(), device: None }, 1).unwrap();
        pombo_relay::admit_family(dir, list.root()).unwrap();
        Self { admin, list: std::sync::Mutex::new(list) }
    }

    pub fn handed(&self, members: &[&pombo_correio_core::identity::Identity]) -> pombo_correio_net::relayed::FamilyAtRelay {
        use pombo_correio_core::family::{Action, Membership};
        let mut list = self.list.lock().unwrap();
        for who in members {
            let fingerprint = who.public().fingerprint();
            if !matches!(list.membership(&fingerprint, &Default::default()), Membership::Member { .. }) {
                list.sign(&self.admin, Action::Enroll { fingerprint, name: who.label() }, 2).unwrap();
            }
        }
        pombo_correio_net::relayed::FamilyAtRelay::new(&list, &Default::default(), &self.admin, 3)
    }

    pub fn revoking(&self, who: &pombo_correio_core::identity::Identity) -> pombo_correio_net::relayed::FamilyAtRelay {
        let act = pombo_correio_core::family::Action::Revoke { fingerprint: who.public().fingerprint(), name: who.label() };
        self.list.lock().unwrap().sign(&self.admin, act, 4).unwrap();
        self.handed(&[])
    }

    pub async fn admit(&self, http: &reqwest::Client, base: &str, members: &[&pombo_correio_core::identity::Identity]) {
        let handed = self.handed(members);
        let reply = http.put(format!("{base}{}", pombo_correio_net::relayed::ROUTE_FAMILY)).json(&handed).send().await.unwrap();
        assert!(reply.status().is_success(), "the relay refused the family: {}", reply.status());
    }

    pub async fn admit_at(&self, address: std::net::SocketAddr, members: &[&pombo_correio_core::identity::Identity]) {
        let l = link(address).await;
        self.admit(&l.client, &l.base, members).await;
    }
}

pub async fn link(address: std::net::SocketAddr) -> pombo_correio_net::relay_link::Link {
    let me = pombo_correio_net::relay_link::identity_at(address).await.unwrap();
    pombo_correio_net::relay_link::link(&pombo_correio_net::relayed::RelayAt { address, fingerprint: me.fingerprint() }).await.unwrap()
}

pub fn proven(
    asking: reqwest::RequestBuilder,
    who: &pombo_correio_core::identity::Identity,
    relay: &pombo_correio_core::identity::PublicIdentity,
    path: &str,
) -> reqwest::RequestBuilder {
    let header = pombo_correio_net::relayed::Proof::header(who, &relay.fingerprint(), path, pombo_correio_net::keys::now());
    asking.header(pombo_correio_net::relayed::PROOF_HEADER, header)
}

pub async fn asks_for_a_pass(
    http: &reqwest::Client,
    base: &str,
    who: &pombo_correio_core::identity::Identity,
    relay: &pombo_correio_core::identity::PublicIdentity,
) -> reqwest::Response {
    let path = pombo_correio_net::protocol::route_for(pombo_correio_net::relayed::ROUTE_PASS, &hex::encode(who.public().fingerprint()));
    let proof = pombo_correio_net::relayed::Proof::header(who, &relay.fingerprint(), &path, pombo_correio_net::keys::now());
    http.post(format!("{base}{path}")).json(&pombo_correio_net::relayed::AsksForAPass { identity: who.public(), proof }).send().await.unwrap()
}

pub async fn pass(
    http: &reqwest::Client,
    base: &str,
    who: &pombo_correio_core::identity::Identity,
    relay: &pombo_correio_core::identity::PublicIdentity,
) -> String {
    let reply = asks_for_a_pass(http, base, who, relay).await;
    assert!(reply.status().is_success(), "no pass: {}", reply.status());
    hex::encode(reply.json::<pombo_correio_net::relayed::Pass>().await.unwrap().pass)
}

pub async fn publish_own_key(http: &reqwest::Client, base: &str, who: &pombo_correio_core::identity::Identity) {
    let mut ring = pombo_correio_core::keyring::Keyring::empty();
    ring.refresh(pombo_correio_net::keys::now());
    let body = pombo_correio_net::relayed::PublishedKey { identity: who.public(), key: ring.newest(who).unwrap() };
    let reply = http.put(format!("{base}{}", pombo_correio_net::relayed::ROUTE_KEY)).json(&body).send().await.unwrap();
    assert!(reply.status().is_success(), "{}", reply.status());
}

pub async fn waiting(
    http: &reqwest::Client,
    base: &str,
    who: &pombo_correio_core::identity::Identity,
    relay: &pombo_correio_core::identity::PublicIdentity,
) -> Vec<pombo_correio_net::relayed::Waiting> {
    let path = pombo_correio_net::protocol::route_for(pombo_correio_net::relayed::ROUTE_WAITING, &hex::encode(who.public().fingerprint()));
    let reply = proven(http.get(format!("{base}{path}")), who, relay, &path).send().await.unwrap();
    assert!(reply.status().is_success(), "{}", reply.status());
    reply.json().await.unwrap()
}

pub async fn chunks(
    http: &reqwest::Client,
    base: &str,
    who: &pombo_correio_core::identity::Identity,
    relay: &pombo_correio_core::identity::PublicIdentity,
    id: &str,
    from: u32,
) -> reqwest::Response {
    let path = pombo_correio_net::protocol::route_for(pombo_correio_net::relayed::ROUTE_DEPOSIT_CHUNKS, id);
    proven(http.get(format!("{base}{path}?from={from}")), who, relay, &path).send().await.unwrap()
}

#[derive(Clone, Copy, Debug)]
pub enum Toward {
    Relay,
    Device,
}

pub async fn cutting_once(upstream: std::net::SocketAddr, toward: Toward, after: u64) -> std::net::SocketAddr {
    use std::sync::atomic::{AtomicU64, Ordering};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    async fn copy(
        mut from: tokio::net::tcp::OwnedReadHalf,
        mut to: tokio::net::tcp::OwnedWriteHalf,
        left: Option<std::sync::Arc<AtomicU64>>,
    ) {
        let mut buf = vec![0u8; 16 << 10];
        loop {
            let n = from.read(&mut buf).await.unwrap_or(0);
            if n == 0 {
                let _ = to.shutdown().await;
                return;
            }
            let mut pass = n;
            if let Some(left) = &left {
                let had = left.load(Ordering::SeqCst);
                if had != u64::MAX {
                    let now = had.saturating_sub(n as u64);
                    left.store(if now == 0 { u64::MAX } else { now }, Ordering::SeqCst);
                    if now == 0 {
                        pass = usize::try_from(had).unwrap();
                        let _ = to.write_all(&buf[..pass]).await;
                        return;
                    }
                }
            }
            if to.write_all(&buf[..pass]).await.is_err() {
                return;
            }
        }
    }
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let address = listener.local_addr().unwrap();
    let left = std::sync::Arc::new(AtomicU64::new(after));
    tokio::spawn(async move {
        while let Ok((device, _)) = listener.accept().await {
            let Ok(relay) = tokio::net::TcpStream::connect(upstream).await else { continue };
            let left = left.clone();
            tokio::spawn(async move {
                let (device_in, device_out) = device.into_split();
                let (relay_in, relay_out) = relay.into_split();
                let (up, down) = match toward {
                    Toward::Relay => (Some(left), None),
                    Toward::Device => (None, Some(left)),
                };
                let mut up = tokio::spawn(copy(device_in, relay_out, up));
                let mut down = tokio::spawn(copy(relay_in, device_out, down));
                tokio::select! {
                    _ = &mut up => down.abort(),
                    _ = &mut down => up.abort(),
                }
            });
        }
    });
    address
}

pub async fn gated(upstream: std::net::SocketAddr, open: tokio::sync::watch::Receiver<bool>) -> std::net::SocketAddr {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((mut near, _)) = listener.accept().await {
            let mut open = open.clone();
            if !*open.borrow_and_update() {
                continue;
            }
            tokio::spawn(async move {
                let Ok(mut far) = tokio::net::TcpStream::connect(upstream).await else { return };
                tokio::select! {
                    _ = tokio::io::copy_bidirectional(&mut near, &mut far) => {}
                    _ = open.wait_for(|open| !open) => {}
                }
            });
        }
    });
    address
}
