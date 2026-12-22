use std::{net::SocketAddr, path::Path, sync::Arc, time::Duration};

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

pub struct Listener {
    pub address: SocketAddr,
    ready: tokio::sync::mpsc::Receiver<(tokio_rustls::server::TlsStream<tokio::net::TcpStream>, SocketAddr)>,
}

impl Listener {
    pub async fn bind(address: SocketAddr, tls: Identity) -> anyhow::Result<Self> {
        let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(server_config(tls)?));
        let tcp = tokio::net::TcpListener::bind(address).await?;
        let address = tcp.local_addr()?;
        let (done, ready) = tokio::sync::mpsc::channel(WAITING_HANDSHAKES);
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
                let (acceptor, handing) = (acceptor.clone(), done.clone());
                tokio::spawn(async move {
                    if let Ok(Ok(tls)) = tokio::time::timeout(HANDSHAKE_WITHIN, acceptor.accept(stream)).await {
                        let _ = handing.send((tls, from)).await;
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
    type Addr = SocketAddr;

    async fn accept(&mut self) -> (Self::Io, Self::Addr) {
        match self.ready.recv().await {
            Some(ready) => ready,
            None => std::future::pending().await,
        }
    }

    fn local_addr(&self) -> std::io::Result<Self::Addr> {
        Ok(self.address)
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Caller(pub std::net::IpAddr);

impl axum::extract::connect_info::Connected<axum::serve::IncomingStream<'_, Listener>> for Caller {
    fn connect_info(stream: axum::serve::IncomingStream<'_, Listener>) -> Self {
        Self(pombo_correio_net::limit::network(stream.remote_addr().ip()))
    }
}
