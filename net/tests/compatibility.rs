#![allow(clippy::disallowed_methods, reason = "tests read back the files they wrote themselves")]

use std::path::PathBuf;

use pombo_correio_core::{
    chunk::{CHUNK_SIZE, Manifest},
    crypto::{Context, Envelope, TransferKey, open_chunk, open_manifest, seal_chunk, seal_manifest},
    identity::Identity,
};
use pombo_correio_net::protocol::{Acceptance, Offer, VERSION};

const CONTENT: &[u8] = b"fixed content of the compatibility vector\n";
const NAME: &str = "holidays by the sea.txt";

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/vectors")
}

fn receiver() -> Identity {
    Identity::from_secret_bytes([2; 32], [3; 32], "Blue phone")
}

fn content(n: usize) -> Vec<u8> {
    (0..n).map(|i| ((i * 31 + 7) % 251) as u8).collect()
}

const MANIFESTS: [(&str, usize); 3] =
    [("manifest-empty.json", 0), ("manifest-2mib.json", 2 * CHUNK_SIZE), ("manifest-2mib-7.json", 2 * CHUNK_SIZE + 7)];

fn generate() {
    let writes = |path: PathBuf, bytes: &[u8]| {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        if !path.exists() {
            std::fs::write(path, bytes).unwrap();
        }
    };

    if !root().join("identity-v4").exists() {
        receiver().save(&root().join("identity-v4")).unwrap();
    }

    let dir = root().join(format!("v{VERSION}"));
    for (file, n) in MANIFESTS {
        writes(dir.join(file), &serde_json::to_vec_pretty(&Manifest::from_bytes(NAME, &content(n))).unwrap());
    }
    let key = match std::fs::read(dir.join("offer.json")) {
        Ok(bytes) => serde_json::from_slice::<Offer>(&bytes).unwrap().envelope.open(&receiver(), Context::File).unwrap(),
        Err(_) => TransferKey::generate(),
    };
    writes(dir.join("chunk-2-of-2mib-7"), &seal_chunk(&key, 2, &content(2 * CHUNK_SIZE + 7)[2 * CHUNK_SIZE..]));
    if let Ok(bytes) = std::fs::read(dir.join("offer.json")) {
        let offer: Offer = serde_json::from_slice(&bytes).unwrap();
        let manifest = Manifest::from_bytes(NAME, CONTENT);
        let session = hex::encode(&offer.signature[..16]);
        let accepted = Acceptance::signed(&receiver(), &offer, hex::encode(manifest.root), 0, session);
        writes(dir.join("acceptance.json"), &serde_json::to_vec_pretty(&accepted).unwrap());
        return;
    }
    let sender = Identity::from_secret_bytes([4; 32], [5; 32], "Laptop");
    let manifest = Manifest::from_bytes(NAME, CONTENT);
    let sealed = seal_manifest(&key, &serde_json::to_vec(&manifest).unwrap());
    let envelope = Envelope::seal(&key, &receiver().public(), Context::File);
    let offer = Offer::signed(&sender, &receiver().public().encrypting, envelope, sealed, 53318);
    let session = hex::encode(&offer.signature[..16]);
    let accepted = Acceptance::signed(&receiver(), &offer, hex::encode(manifest.root), 0, session);
    writes(dir.join("offer.json"), &serde_json::to_vec_pretty(&offer).unwrap());
    writes(dir.join("acceptance.json"), &serde_json::to_vec_pretty(&accepted).unwrap());
    writes(dir.join("chunk-0"), &seal_chunk(&key, 0, CONTENT));
}

#[test]
fn what_was_already_written_still_opens() {
    if std::env::var_os("POMBO_GENERATE_VECTORS").is_some() {
        generate();
    }

    let v4 = std::fs::read(root().join("identity-v4")).expect("the identity-v4 vector is missing");
    assert_eq!(&v4[..9], b"POMBO-ID\x04");
    let me = Identity::load(&root().join("identity-v4")).expect("the identity no longer reads");
    assert_eq!(me.label, "Blue phone");
    assert_eq!(me.public(), receiver().public());
    assert_eq!(me.public().safety_number(), SAFETY_NUMBER);

    let dir = root().join(format!("v{VERSION}"));
    let read_file = |name: &str| {
        std::fs::read(dir.join(name))
            .unwrap_or_else(|e| panic!("the vector v{VERSION}/{name} is missing: {e}"))
    };
    let json = |bytes: &[u8]| serde_json::from_slice::<serde_json::Value>(bytes).unwrap();

    let offer: Offer = serde_json::from_slice(&read_file("offer.json")).unwrap();
    assert_eq!(offer.version, VERSION);
    assert!(offer.is_for(me.encrypting()) && offer.verify(me.encrypting()));
    assert_eq!(serde_json::to_value(&offer).unwrap(), json(&read_file("offer.json")));

    let key = offer.envelope.open(&me, Context::File).unwrap();
    let manifest: Manifest =
        serde_json::from_slice(&open_manifest(&key, &offer.sealed_manifest).unwrap()).unwrap();
    manifest.validate().unwrap();
    assert_eq!(manifest.name, NAME);
    assert_eq!(manifest, Manifest::from_bytes(NAME, CONTENT), "the chunk hashes changed");
    assert_eq!(open_chunk(&key, 0, &read_file("chunk-0")).unwrap(), CONTENT);

    let accepted: Acceptance = serde_json::from_slice(&read_file("acceptance.json")).unwrap();
    assert_eq!(serde_json::to_value(&accepted).unwrap(), json(&read_file("acceptance.json")));
    assert_eq!(accepted.id, hex::encode(manifest.root));
    assert_eq!(accepted.session, hex::encode(&offer.signature[..16]), "the session is the start of the signature");
    assert!(accepted.verify(&me.public(), &offer), "the acceptance no longer verifies");

    for (file, n) in MANIFESTS {
        let written: Manifest = serde_json::from_slice(&read_file(file)).unwrap();
        written.validate().unwrap();
        assert_eq!(written, Manifest::from_bytes(NAME, &content(n)), "the manifest of {file} changed");
        assert_eq!(serde_json::to_value(&written).unwrap(), json(&read_file(file)));
    }
    let rest = content(2 * CHUNK_SIZE + 7);
    assert_eq!(open_chunk(&key, 2, &read_file("chunk-2-of-2mib-7")).unwrap(), &rest[2 * CHUNK_SIZE..]);
}

const SAFETY_NUMBER: &str = "77284 34838 88591 44842 82224 47029";

#[tokio::test(flavor = "multi_thread")]
async fn another_version_404_says_so() {
    assert!(pombo_correio_net::protocol::ROUTE_IDENTITY.starts_with(&format!("/v{VERSION}/")), "the identity route names the version");
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let address = listener.local_addr().unwrap();
    let older = axum::Router::new().route(
        "/identity",
        axum::routing::get(|| async { axum::Json(serde_json::json!({"verifying": [1, 2, 3], "encrypting": [0, 0], "label": "Old"})) }),
    );
    tokio::spawn(async move { axum::serve(listener, older).await });

    let expected = pombo_correio_net::texts::for_sender(pombo_correio_net::protocol::Rejection::DifferentVersion);
    let err = pombo_correio_net::exchange::identity_at(address).await.unwrap_err();
    assert_eq!(format!("{err:#}"), expected);

    let dir = std::env::temp_dir().join(format!("pombo-404-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("f.txt");
    std::fs::write(&file, b"x").unwrap();
    let err = pombo_correio_net::send::send(
        &receiver(),
        &file,
        address,
        pombo_correio_net::silence(),
        Default::default(),
        &pombo_correio_net::Metrics::off(),
        0,
        &|_| Ok(()),
    )
    .await
    .unwrap_err();
    assert_eq!(format!("{err:#}"), expected);
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_endless_answer_is_cut_at_the_limit() {
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let address = listener.local_addr().unwrap();
    let huge = axum::Router::new()
        .route(pombo_correio_net::protocol::ROUTE_IDENTITY, axum::routing::get(|| async { vec![b' '; 8 << 20] }));
    tokio::spawn(async move { axum::serve(listener, huge).await });
    let err = pombo_correio_net::exchange::identity_at(address).await.unwrap_err();
    assert!(format!("{err:#}").contains("larger than"), "{err:#}");
}
