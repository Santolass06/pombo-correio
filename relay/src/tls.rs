use std::{
    net::{IpAddr, SocketAddr},
    path::Path,
    sync::Arc,
    time::Duration,
};

use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};

pub const FILE: &str = "tls";

const HANDSHAKE_WITHIN: Duration = Duration::from_secs(10);
const WAITING_HANDSHAKES: usize = 64;

pub struct Identity {
    certificate: Vec<u8>,
    key: Vec<u8>,
}

pub fn hash(tls: &Identity) -> [u8; 32] {
    pombo_correio_net::relay_link::certificate_hash(&tls.certificate)
}

fn encode(tls: &Identity) -> Vec<u8> {
    let mut bytes = u32::try_from(tls.certificate.len()).unwrap_or(u32::MAX).to_le_bytes().to_vec();
    bytes.extend_from_slice(&tls.certificate);
    bytes.extend_from_slice(&tls.key);
    bytes
}

fn decode(bytes: &[u8]) -> Option<Identity> {
    let len = usize::try_from(u32::from_le_bytes(bytes.get(..4)?.try_into().ok()?)).ok()?;
    let certificate = bytes.get(4..4 + len)?.to_vec();
    let key = bytes.get(4 + len..)?.to_vec();
    (!key.is_empty()).then_some(Identity { certificate, key })
}

pub fn made() -> anyhow::Result<Identity> {
    let key = rcgen::KeyPair::generate()?;
    let certificate = rcgen::CertificateParams::new(vec!["relay.pombo".to_string()])?.self_signed(&key)?;
    Ok(Identity { certificate: certificate.der().to_vec(), key: key.serialize_der() })
}

pub fn load_or_create(path: &Path) -> anyhow::Result<Identity> {
    if std::fs::symlink_metadata(path).is_ok() {
        let bytes = pombo_correio_core::regular::read(path, 1 << 16)?;
        return decode(&bytes).ok_or_else(|| anyhow::anyhow!("the relay's TLS file {} is damaged; move it aside to make a new one", path.display()));
    }
    let made = made()?;
    pombo_correio_core::regular::save_new(path, &encode(&made))?;
    Ok(made)
}

fn server_config(tls: Identity) -> anyhow::Result<rustls::ServerConfig> {
    let provider = Arc::new(pombo_correio_net::relay_link::provider());
    let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(tls.key));
    let mut config = rustls::ServerConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .with_no_client_auth()
        .with_single_cert(vec![CertificateDer::from(tls.certificate)], key)?;
    config.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
    Ok(config)
}

pub const OPEN_PER_ADDRESS: u32 = 64;

pub(crate) type Open = Arc<std::sync::Mutex<std::collections::HashMap<IpAddr, u32>>>;

#[derive(Debug)]
pub(crate) struct Place {
    open: Open,
    network: IpAddr,
}

impl Place {
    pub(crate) fn take(open: &Open, network: IpAddr, most: u32) -> Option<Self> {
        let mut held = open.lock().unwrap();
        let count = held.entry(network).or_default();
        if *count >= most {
            return None;
        }
        *count += 1;
        Some(Self { open: open.clone(), network })
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let mut held = self.open.lock().unwrap();
        if let Some(count) = held.get_mut(&self.network) {
            *count -= 1;
            if *count == 0 {
                held.remove(&self.network);
            }
        }
    }
}

#[derive(Debug, Clone)]
pub struct Peer {
    network: IpAddr,
    place: Option<Arc<Place>>,
}

pub struct Listener {
    pub address: SocketAddr,
    ready: tokio::sync::mpsc::Receiver<(tokio_rustls::server::TlsStream<tokio::net::TcpStream>, Peer)>,
}

impl Listener {
    pub async fn bind(address: SocketAddr, tls: Identity) -> anyhow::Result<Self> {
        let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(server_config(tls)?));
        let tcp = tokio::net::TcpListener::bind(address).await?;
        let address = tcp.local_addr()?;
        let (done, ready) = tokio::sync::mpsc::channel(WAITING_HANDSHAKES);
        let open = Open::default();
        tokio::spawn(async move {
            loop {
                let (stream, from) = match tcp.accept().await {
                    Ok(accepted) => accepted,
                    Err(_) => {
                        #[expect(clippy::disallowed_methods, reason = "out of descriptors: give the open connections a moment to close")]
                        tokio::time::sleep(Duration::from_millis(100)).await;
                        continue;
                    }
                };
                let network = pombo_correio_net::limit::network(from.ip());
                let Some(place) = Place::take(&open, network, OPEN_PER_ADDRESS) else { continue };
                let peer = Peer { network, place: Some(Arc::new(place)) };
                let (acceptor, handing) = (acceptor.clone(), done.clone());
                tokio::spawn(async move {
                    if let Ok(Ok(tls)) = tokio::time::timeout(HANDSHAKE_WITHIN, acceptor.accept(stream)).await {
                        let _ = handing.send((tls, peer)).await;
                    }
                });
                if done.is_closed() {
                    break;
                }
            }
        });
        Ok(Self { address, ready })
    }
}

impl axum::serve::Listener for Listener {
    type Io = tokio_rustls::server::TlsStream<tokio::net::TcpStream>;
    type Addr = Peer;

    async fn accept(&mut self) -> (Self::Io, Self::Addr) {
        match self.ready.recv().await {
            Some(ready) => ready,
            None => std::future::pending().await,
        }
    }

    fn local_addr(&self) -> std::io::Result<Self::Addr> {
        Ok(Peer { network: self.address.ip(), place: None })
    }
}

#[derive(Debug, Clone)]
pub struct Caller {
    pub network: IpAddr,
    _place: Option<Arc<Place>>,
}

impl axum::extract::connect_info::Connected<axum::serve::IncomingStream<'_, Listener>> for Caller {
    fn connect_info(stream: axum::serve::IncomingStream<'_, Listener>) -> Self {
        let peer = stream.remote_addr();
        Self { network: peer.network, _place: peer.place.clone() }
    }
}
