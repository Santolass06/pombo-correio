//! What was already written or sent must keep opening.
//!
//! The files in `vectors/` were generated once and are not generated again.
//! If this test fails, a change stopped understanding what an installed
//! version writes:
//!
//! - **`vectors/identity`** (the old format, without a checksum),
//!   **`vectors/identity-v2`** (with magic and checksum, until S7b) and
//!   **`vectors/identity-v3`** (today's) hold forever: losing
//!   the ability to read them is losing every device's identity.
//! - **`vectors/v<N>/`** holds for version `N` of the wire format. Changing
//!   the format requires bumping [`VERSION`] and generating the new folder
//!   with
//!   `POMBO_GENERATE_VECTORS=1 cargo test -p pombo-correio-net --test compatibility`.
//!   `v3` is only **frozen at the first real installation** (after S7c); until
//!   then, a fix that touches the format deletes the folder and generates it
//!   again.
//!
//! The keys are test keys, with known bytes: they protect nothing.
#![allow(clippy::disallowed_methods, reason = "os testes releem os ficheiros que eles próprios escreveram")]

use std::path::PathBuf;

use pombo_correio_core::{
    chunk::{CHUNK_SIZE, Manifest},
    crypto::{Envelope, TransferKey, open_chunk, open_manifest, seal_chunk, seal_manifest},
    identity::Identity,
};
use pombo_correio_net::protocol::{Acceptance, Offer, VERSION};

const CONTENT: &[u8] = b"conteudo fixo do vetor de compatibilidade\n";
const NAME: &str = "férias à beira-mar.txt";

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/vectors")
}

fn receiver() -> Identity {
    Identity::from_secret_bytes([2; 32], [3; 32], "Telemóvel azul")
}

/// Deterministic content of `n` bytes: the large vectors are stored only as
/// the manifest, and the content is rebuilt here.
fn content(n: usize) -> Vec<u8> {
    (0..n).map(|i| ((i * 31 + 7) % 251) as u8).collect()
}

/// The fixed manifests: empty, exact multiple of the chunk, and with a
/// partial last chunk.
const MANIFESTS: [(&str, usize); 3] =
    [("manifest-empty.json", 0), ("manifest-2mib.json", 2 * CHUNK_SIZE), ("manifest-2mib-7.json", 2 * CHUNK_SIZE + 7)];

/// Writes the missing vectors, one by one. Never replaces an existing one.
fn generate() {
    let writes = |path: PathBuf, bytes: &[u8]| {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        if !path.exists() {
            std::fs::write(path, bytes).unwrap();
        }
    };

    // The old format, by hand: today's `save` already writes the new one.
    let (s, e) = ([2u8; 32], [3u8; 32]);
    writes(root().join("identity"), &[&s[..], &e[..], receiver().label.as_bytes()].concat());
    if !root().join("identity-v3").exists() {
        receiver().save(&root().join("identity-v3")).unwrap();
    }

    let dir = root().join(format!("v{VERSION}"));
    for (file, n) in MANIFESTS {
        writes(dir.join(file), &serde_json::to_vec_pretty(&Manifest::from_bytes(NAME, &content(n))).unwrap());
    }
    // With the offer's key already written, if there is one: opened with the
    // receiver's test key.
    let key = match std::fs::read(dir.join("offer.json")) {
        Ok(bytes) => serde_json::from_slice::<Offer>(&bytes).unwrap().envelope.open(&receiver()).unwrap(),
        Err(_) => TransferKey::generate(),
    };
    writes(dir.join("chunk-2-of-2mib-7"), &seal_chunk(&key, 2, &content(2 * CHUNK_SIZE + 7)[2 * CHUNK_SIZE..]));
    if dir.join("offer.json").exists() {
        return;
    }
    let sender = Identity::from_secret_bytes([4; 32], [5; 32], "Portátil");
    let manifest = Manifest::from_bytes(NAME, CONTENT);
    let sealed = seal_manifest(&key, &serde_json::to_vec(&manifest).unwrap());
    let offer = Offer {
        version: VERSION,
        from: sender.public(),
        envelope: Envelope::seal(&key, &receiver().public()).unwrap(),
        signature: sender.sign(&sealed),
        sealed_manifest: sealed,
        reply_port: 53318,
    };
    let accepted = Acceptance {
        version: VERSION,
        id: hex::encode(manifest.root),
        have: 0,
        session: hex::encode(&offer.signature[..16]),
    };
    writes(dir.join("offer.json"), &serde_json::to_vec_pretty(&offer).unwrap());
    writes(dir.join("acceptance.json"), &serde_json::to_vec_pretty(&accepted).unwrap());
    writes(dir.join("chunk-0"), &seal_chunk(&key, 0, CONTENT));
}

#[test]
fn what_was_already_written_still_opens() {
    if std::env::var_os("POMBO_GENERATE_VECTORS").is_some() {
        generate();
    }

    // The identity on disk, in both formats, and the safety number read out
    // loud.
    let me = Identity::load(&root().join("identity")).expect("the identity no longer reads");
    assert_eq!(me.label, "Telemóvel azul");
    assert_eq!(me.public(), receiver().public());
    assert_eq!(me.public().safety_number(), SAFETY_NUMBER);
    let v2 = std::fs::read(root().join("identity-v2")).expect("the identity-v2 vector is missing");
    assert!(v2.starts_with(b"POMBO-ID"));
    let read_back = Identity::load(&root().join("identity-v2")).expect("the v2 identity no longer reads");
    assert_eq!((read_back.public(), read_back.label), (receiver().public(), me.label.clone()));
    let v3 = std::fs::read(root().join("identity-v3")).expect("the identity-v3 vector is missing");
    assert_eq!(&v3[..9], b"POMBO-ID\x03");
    let read_back = Identity::load(&root().join("identity-v3")).expect("the v3 identity no longer reads");
    assert_eq!((read_back.public(), read_back.label), (receiver().public(), me.label.clone()));

    let dir = root().join(format!("v{VERSION}"));
    let read_file = |name: &str| {
        std::fs::read(dir.join(name))
            .unwrap_or_else(|e| panic!("the vector v{VERSION}/{name} is missing: {e}"))
    };
    let json = |bytes: &[u8]| serde_json::from_slice::<serde_json::Value>(bytes).unwrap();

    let offer: Offer = serde_json::from_slice(&read_file("offer.json")).unwrap();
    assert_eq!(offer.version, VERSION);
    offer.from.verify(&offer.sealed_manifest, &offer.signature).unwrap();
    // What is sent has the same fields and the same shape.
    assert_eq!(serde_json::to_value(&offer).unwrap(), json(&read_file("offer.json")));

    let key = offer.envelope.open(&me).unwrap();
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

    // Empty, exact multiple and with a remainder: the chunk hashes, the root and
    // each chunk's size do not change.
    for (file, n) in MANIFESTS {
        let written: Manifest = serde_json::from_slice(&read_file(file)).unwrap();
        written.validate().unwrap();
        assert_eq!(written, Manifest::from_bytes(NAME, &content(n)), "the manifest of {file} changed");
        assert_eq!(serde_json::to_value(&written).unwrap(), json(&read_file(file)));
    }
    let rest = content(2 * CHUNK_SIZE + 7);
    assert_eq!(open_chunk(&key, 2, &read_file("chunk-2-of-2mib-7")).unwrap(), &rest[2 * CHUNK_SIZE..]);
}

const SAFETY_NUMBER: &str = "39523 50173 18110 10981 56032 57379";

/// A device of another version answers 404 to today's routes (they changed
/// in S7b). Whoever sends or invites has to read "another version", not a
/// JSON error.
#[tokio::test(flavor = "multi_thread")]
async fn another_version_404_says_so() {
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let address = listener.local_addr().unwrap();
    // Nothing is routed: every path is a 404, as on a device of another version.
    tokio::spawn(async move { axum::serve(listener, axum::Router::new()).await });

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
