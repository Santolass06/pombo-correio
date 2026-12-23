#![allow(clippy::disallowed_methods, reason = "tests read back the files they wrote themselves")]

mod common;
use std::path::PathBuf;

use pombo_correio_core::{
    chunk::{Manifest, SMALL_FILE_CHUNK as CHUNK_SIZE},
    crypto::{Context, Envelope, TransferKey, open_chunk, seal_chunk},
    family::{Action, FamilyKey, List, Rigor, Transport},
    identity::Identity,
    root,
};
use pombo_correio_net::protocol::{Acceptance, Offer, VERSION};

const CONTENT: &[u8] = b"fixed content of the compatibility vector\n";
const NAME: &str = "holidays by the sea.txt";

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/vectors")
}

fn receiver() -> Identity {
    Identity::from_master(&[2; 32], "Blue phone")
}

fn content(n: usize) -> Vec<u8> {
    (0..n).map(|i| u8::try_from((i * 31 + 7) % 251).unwrap()).collect()
}

const ROOT_PASSWORD: &str = "fixed password of the compatibility vector";

fn family_root() -> FamilyKey {
    FamilyKey::from_bytes([5; 32])
}

fn family_admin() -> FamilyKey {
    FamilyKey::from_bytes([6; 32])
}

fn family_list() -> List {
    let (root, admin) = (family_root(), family_admin());
    let mut list = List::new(root.public_key());
    let appoint = Action::Appoint { admin: admin.public(), name: "Parent".into(), device: Some(receiver().public().fingerprint()) };
    list.sign(&root, appoint, 1).unwrap();
    list.sign(&admin, Action::Enroll { fingerprint: [9; 32], name: "Kitchen tablet".into() }, 2).unwrap();
    list.sign(&admin, Action::Validity { days: Some(90) }, 3).unwrap();
    list
}

const MANIFESTS: [(&str, usize); 3] =
    [("manifest-empty.json", 0), ("manifest-two-chunks.json", 2 * CHUNK_SIZE), ("manifest-two-chunks-7.json", 2 * CHUNK_SIZE + 7)];

fn generate() {
    let writes = |path: PathBuf, bytes: &[u8]| {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        if !path.exists() {
            std::fs::write(path, bytes).unwrap();
        }
    };

    if !root().join("identity-v5").exists() {
        receiver().save(&root().join("identity-v5")).unwrap();
    }

    let dir = root().join(format!("v{VERSION}"));
    for (file, n) in MANIFESTS {
        writes(dir.join(file), &serde_json::to_vec_pretty(&Manifest::from_bytes(NAME, &content(n))).unwrap());
    }
    let key = match std::fs::read(dir.join("offer.json")) {
        Ok(bytes) => serde_json::from_slice::<Offer>(&bytes).unwrap().envelope.open(&receiver(), Context::File).unwrap(),
        Err(_) => TransferKey::generate(),
    };
    writes(dir.join("list.json"), &serde_json::to_vec_pretty(&family_list().export()).unwrap());
    writes(dir.join("paper.txt"), root::to_paper(&family_root()).join(" ").as_bytes());
    if !dir.join("root-file.json").exists() {
        writes(dir.join("root-file.json"), &root::encrypt(&family_root(), ROOT_PASSWORD));
    }
    writes(dir.join("chunk-2-of-two-chunks-7"), &seal_chunk(&key, 2, &content(2 * CHUNK_SIZE + 7)[2 * CHUNK_SIZE..]));
    if let Ok(bytes) = std::fs::read(dir.join("offer.json")) {
        let offer: Offer = serde_json::from_slice(&bytes).unwrap();
        let accepted = Acceptance::signed(&receiver(), &offer, 0, offer.session());
        writes(dir.join("acceptance.json"), &serde_json::to_vec_pretty(&accepted).unwrap());
        return;
    }
    let sender = Identity::from_master(&[4; 32], "Laptop");
    let manifest = Manifest::from_bytes(NAME, CONTENT);
    let envelope = Envelope::seal(&key, &receiver().public(), Context::File);
    let offer = Offer::signed(&sender, &key, &receiver().public().encrypting, envelope, &serde_json::to_vec(&manifest).unwrap(), 53318);
    let accepted = Acceptance::signed(&receiver(), &offer, 0, offer.session());
    writes(dir.join("offer.json"), &serde_json::to_vec_pretty(&offer).unwrap());
    writes(dir.join("acceptance.json"), &serde_json::to_vec_pretty(&accepted).unwrap());
    writes(dir.join("chunk-0"), &seal_chunk(&key, 0, CONTENT));
}

#[test]
fn what_was_already_written_still_opens() {
    if std::env::var_os("POMBO_GENERATE_VECTORS").is_some() {
        generate();
    }

    let v5 = std::fs::read(root().join("identity-v5")).expect("the identity-v5 vector is missing");
    assert_eq!(&v5[..9], b"POMBO-ID\x05");
    let me = Identity::load(&root().join("identity-v5")).expect("the identity no longer reads");
    assert_eq!(me.label(), "Blue phone");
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
    assert!(offer.is_for(me.encrypting()));
    assert_eq!(serde_json::to_value(&offer).unwrap(), json(&read_file("offer.json")));

    let key = offer.envelope.open(&me, Context::File).unwrap();
    let opened = offer.open(&key, me.encrypting()).expect("the offer no longer opens");
    assert_eq!(opened.from.label, "Laptop");
    let manifest: Manifest = serde_json::from_slice(&opened.manifest).unwrap();
    manifest.validate().unwrap();
    assert_eq!(manifest.name, NAME);
    assert_eq!(manifest, Manifest::from_bytes(NAME, CONTENT), "the chunk hashes changed");
    assert_eq!(open_chunk(&key, 0, &read_file("chunk-0")).unwrap(), CONTENT);

    let accepted: Acceptance = serde_json::from_slice(&read_file("acceptance.json")).unwrap();
    assert_eq!(serde_json::to_value(&accepted).unwrap(), json(&read_file("acceptance.json")));
    assert_eq!(accepted.session, offer.session(), "the session is the nonce the offer signs");
    assert!(accepted.verify(&me.public(), &offer), "the acceptance no longer verifies");
    let root = hex::encode(manifest.root);
    assert!(!String::from_utf8_lossy(&read_file("acceptance.json")).contains(&root), "the acceptance carries the file's root");

    for (file, n) in MANIFESTS {
        let written: Manifest = serde_json::from_slice(&read_file(file)).unwrap();
        written.validate().unwrap();
        assert_eq!(written, Manifest::from_bytes(NAME, &content(n)), "the manifest of {file} changed");
        assert_eq!(serde_json::to_value(&written).unwrap(), json(&read_file(file)));
    }
    let transport: Transport = serde_json::from_slice(&read_file("list.json")).unwrap();
    assert_eq!(serde_json::to_value(&transport).unwrap(), json(&read_file("list.json")));
    let (list, discarded) = List::import_counting(transport, Rigor::All).expect("the list no longer reads");
    assert_eq!(discarded, 0);
    assert_eq!(list.ids(), family_list().ids(), "the act ids changed");
    assert_eq!(list.root(), family_root().public());

    let paper = String::from_utf8(read_file("paper.txt")).unwrap();
    assert_eq!(root::to_paper(&family_root()).join(" "), paper, "the paper code of a fixed key changed");
    assert_eq!(root::from_paper(&paper).unwrap().public(), family_root().public());

    let file = read_file("root-file.json");
    assert_eq!(root::root_from_file(&file).unwrap(), family_root().public());
    assert_eq!(root::decrypt(&file, ROOT_PASSWORD).unwrap().public(), family_root().public());

    let rest = content(2 * CHUNK_SIZE + 7);
    assert_eq!(open_chunk(&key, 2, &read_file("chunk-2-of-two-chunks-7")).unwrap(), &rest[2 * CHUNK_SIZE..]);
}

const SAFETY_NUMBER: &str = "52999 24692 64074 33400 69026 11652";

#[tokio::test(flavor = "multi_thread")]
async fn another_version_404_says_so() {
    assert!(pombo_correio_net::protocol::ROUTE_IDENTITY.starts_with(&format!("/v{VERSION}/")), "the identity route names the version");
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let address = listener.local_addr().unwrap();
    let older = axum::Router::new().route(
        "/identity",
        axum::routing::get(|| async { axum::Json(serde_json::json!({"verifying": [1, 2, 3], "encrypting": "00", "label": "Old"})) }),
    );
    tokio::spawn(async move { axum::serve(listener, older).await });

    let expected = pombo_correio_net::texts::THEY_ARE_OLDER;
    let err = pombo_correio_net::exchange::identity_at(address).await.unwrap_err();
    assert_eq!(format!("{err:#}"), expected);

    let dir = std::env::temp_dir().join(format!("pombo-404-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("f.txt");
    std::fs::write(&file, b"x").unwrap();
    let err = common::send_patiently(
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
async fn the_side_that_is_behind_is_named_whichever_it_is() {
    use pombo_correio_net::{protocol::{ROUTE_VERSIONS, Rejection, SPOKEN, Versions}, texts};
    let asked = |theirs: Versions| async move {
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let address = listener.local_addr().unwrap();
        let app = axum::Router::new().route(ROUTE_VERSIONS, axum::routing::get(move || async move { axum::Json(theirs) }));
        tokio::spawn(async move { axum::serve(listener, app).await });
        format!("{:#}", pombo_correio_net::exchange::identity_at(address).await.unwrap_err())
    };
    assert_eq!(asked(Versions { oldest: SPOKEN.newest + 1, newest: SPOKEN.newest + 2 }).await, texts::THIS_ONE_IS_OLDER);
    assert_eq!(asked(Versions { oldest: 1, newest: SPOKEN.oldest - 1 }).await, texts::THEY_ARE_OLDER);
    assert_eq!(asked(Versions { oldest: SPOKEN.oldest - 1, newest: SPOKEN.oldest }).await, texts::for_sender(Rejection::DifferentVersion));
    assert_eq!(asked(Versions { oldest: SPOKEN.newest, newest: SPOKEN.newest + 1 }).await, texts::for_sender(Rejection::DifferentVersion));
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
