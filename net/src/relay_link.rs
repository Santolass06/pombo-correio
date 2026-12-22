use std::sync::{Arc, Mutex};

use anyhow::{Context, Result};
use pombo_correio_core::identity::PublicIdentity;
use rustls::{
    DigitallySignedStruct, SignatureScheme,
    client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
    crypto::CryptoProvider,
    pki_types::{CertificateDer, ServerName, UnixTime},
};

use crate::{
    relayed::{ROUTE_CERTIFICATE, ROUTE_IDENTITY, RelayAt, Signed},
    texts,
};

pub fn provider() -> CryptoProvider {
    CryptoProvider {
        kx_groups: vec![rustls::crypto::aws_lc_rs::kx_group::X25519MLKEM768],
        ..rustls::crypto::aws_lc_rs::default_provider()
    }
}

pub fn certificate_hash(der: &[u8]) -> [u8; 32] {
    let mut h = blake3::Hasher::new();
    h.update(b"pombo-relay-certificate-v1");
    h.update(der);
    *h.finalize().as_bytes()
}

#[derive(Debug)]
struct OnlyThis {
    expected: Option<[u8; 32]>,
    seen: Mutex<Option<[u8; 32]>>,
    provider: Arc<CryptoProvider>,
}

impl ServerCertVerifier for OnlyThis {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        let hash = certificate_hash(end_entity);
        *self.seen.lock().unwrap() = Some(hash);
        match self.expected {
            Some(expected) if expected != hash => {
                Err(rustls::Error::InvalidCertificate(rustls::CertificateError::ApplicationVerificationFailure))
            }
            _ => Ok(ServerCertVerified::assertion()),
        }
    }

    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _cert: &CertificateDer<'_>,
        _dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        Err(rustls::Error::PeerIncompatible(rustls::PeerIncompatible::Tls13RequiredForQuic))
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(message, cert, dss, &self.provider.signature_verification_algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider.signature_verification_algorithms.supported_schemes()
    }
}

fn client(verifier: Arc<OnlyThis>) -> Result<reqwest::Client> {
    let config = rustls::ClientConfig::builder_with_provider(verifier.provider.clone())
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .dangerous()
        .with_custom_certificate_verifier(verifier)
        .with_no_client_auth();
    Ok(reqwest::Client::builder()
        .tls_backend_preconfigured(config)
        .https_only(true)
        .connect_timeout(crate::Deadlines::default().link)
        .build()?)
}

fn verifier(expected: Option<[u8; 32]>) -> Arc<OnlyThis> {
    Arc::new(OnlyThis { expected, seen: Mutex::new(None), provider: Arc::new(provider()) })
}

#[derive(Clone)]
pub struct Link {
    pub client: reqwest::Client,
    pub base: String,
    pub identity: PublicIdentity,
}

pub async fn identity_at(address: std::net::SocketAddr) -> Result<PublicIdentity> {
    let probe = client(verifier(None))?;
    crate::read_identity(
        probe.get(format!("https://{address}{ROUTE_IDENTITY}")).timeout(crate::Deadlines::default().reply),
        "could not reach the relay",
    )
    .await
}

#[derive(Default, Clone)]
struct Elsewhere {
    last: Option<std::net::SocketAddr>,
    domain: Option<String>,
}

static ELSEWHERE: std::sync::LazyLock<Mutex<std::collections::HashMap<[u8; 32], Elsewhere>>> = std::sync::LazyLock::new(Mutex::default);

pub fn moved(relay: [u8; 32], address: std::net::SocketAddr) {
    ELSEWHERE.lock().unwrap().entry(relay).or_default().last = Some(address);
}

pub fn named(relay: [u8; 32], domain: Option<String>) {
    ELSEWHERE.lock().unwrap().entry(relay).or_default().domain = domain;
}

const ADDRESSES_OF_A_NAME: usize = 4;

async fn addresses_of(domain: &str) -> Vec<std::net::SocketAddr> {
    let looking = tokio::net::lookup_host(domain);
    let found = tokio::time::timeout(crate::Deadlines::default().reply, looking).await;
    found.ok().and_then(Result::ok).into_iter().flatten().take(ADDRESSES_OF_A_NAME).collect()
}

pub struct Found {
    pub at: RelayAt,
    pub domain: Option<String>,
    pub identity: PublicIdentity,
}

pub async fn who_is_at(place: &str) -> Result<Found> {
    let place = place.trim();
    let (addresses, domain) = match place.parse() {
        Ok(address) => (vec![address], None),
        Err(_) if pombo_correio_core::family::is_domain(place) => (addresses_of(place).await, Some(place.to_string())),
        Err(_) => anyhow::bail!("the relay's address is like 192.168.1.5:53912, or relay.example.org:53912"),
    };
    anyhow::ensure!(!addresses.is_empty(), "no address was found for {place}");
    let asking = addresses.into_iter().map(|address| Box::pin(async move { Ok::<_, anyhow::Error>((address, identity_at(address).await?)) }));
    let ((address, identity), _) = futures_util::future::select_ok(asking).await?;
    Ok(Found { at: RelayAt { address, fingerprint: identity.fingerprint() }, domain, identity })
}

pub async fn link(pinned: &RelayAt) -> Result<Link> {
    let Elsewhere { last, domain } = ELSEWHERE.lock().unwrap().get(&pinned.fingerprint).cloned().unwrap_or_default();
    let known = async move |address| link_at(&RelayAt { address, ..*pinned }).await;
    let by_name = async {
        let addresses = addresses_of(&domain.context("the relay has no domain")?).await;
        anyhow::ensure!(!addresses.is_empty(), "the relay's domain has no address");
        Ok(futures_util::future::select_ok(addresses.into_iter().map(|a| Box::pin(known(a)))).await?.0)
    };
    let by_address = async {
        let addresses = std::iter::once(pinned.address).chain(last.filter(|last| *last != pinned.address));
        Ok(futures_util::future::select_ok(addresses.map(|a| Box::pin(known(a)))).await?.0)
    };
    tokio::pin!(by_name, by_address);
    match futures_util::future::select(by_address, by_name).await {
        futures_util::future::Either::Left((Err(e), by_name)) => by_name.await.map_err(|_| e),
        futures_util::future::Either::Right((Err(_), by_address)) => by_address.await,
        futures_util::future::Either::Left((link, _)) | futures_util::future::Either::Right((link, _)) => link,
    }
}

pub async fn link_at(pinned: &RelayAt) -> Result<Link> {
    let base = format!("https://{}", pinned.address);
    let recording = verifier(None);
    let probe = client(recording.clone())?;
    let identity = crate::read_identity(
        probe.get(format!("{base}{ROUTE_IDENTITY}")).timeout(crate::Deadlines::default().reply),
        "could not reach the relay",
    )
    .await?;
    anyhow::ensure!(identity.fingerprint() == pinned.fingerprint, "{}", texts::RELAY_NOT_PROVEN);
    let nonce = crate::relayed::new_nonce();
    let reply = probe
        .get(format!("{base}{ROUTE_CERTIFICATE}?nonce={}", hex::encode(nonce)))
        .timeout(crate::Deadlines::default().reply)
        .send()
        .await
        .map_err(|e| anyhow::anyhow!(crate::send::friendly(&e)))?;
    let signed: Signed<crate::relayed::Certificate> =
        crate::json_within(reply, crate::ANSWER_LIMIT).await.map_err(|e| crate::unless_cut(e, texts::RELAY_NOT_PROVEN))?;
    let proven = signed.open(&identity, &nonce).map(|c| c.hash);
    let seen = *recording.seen.lock().unwrap();
    let Some(hash) = proven.filter(|h| Some(*h) == seen) else {
        anyhow::bail!("{}", texts::RELAY_NOT_PROVEN);
    };
    Ok(Link { client: client(verifier(Some(hash)))?, base, identity })
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_link_to_the_relay_offers_only_the_hybrid_post_quantum_exchange() {
        let groups: Vec<_> = super::provider().kx_groups.iter().map(|g| g.name()).collect();
        assert_eq!(groups, [rustls::NamedGroup::X25519MLKEM768]);
    }
}
