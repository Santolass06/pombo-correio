#![allow(clippy::disallowed_methods, reason = "tests read back the files they wrote themselves")]

mod common;
use std::{net::SocketAddr, path::PathBuf, sync::Arc};

use pombo_correio_core::{
    family::{Action, FamilyKey, List, RelayPlace},
    identity::Identity,
};
use pombo_correio_net::{
    Metrics,
    family::{Family, Founding},
    protocol::{Side, DeliveredList, Purpose, Rejection, RejectionBody, sign_cancellation},
    receive, texts,
};
use serde_json::{Value, json};

fn hedged(value: &Value) -> Value {
    match value {
        Value::Object(m) => Value::Object(
            m.iter()
                .map(|(k, v)| {
                    let signature = k.ends_with("signature")
                        && v.as_str().and_then(pombo_correio_core::b64::decode).is_some_and(|b| b.len() == pombo_correio_core::hybrid::SIGNATURE_LEN);
                    (k.clone(), if signature { json!("hybrid signature, different every time") } else { hedged(v) })
                })
                .collect(),
        ),
        Value::Array(a) => Value::Array(a.iter().map(hedged).collect()),
        Value::String(text) => match serde_json::from_str::<Value>(text) {
            Ok(inner @ (Value::Object(_) | Value::Array(_))) => Value::String(hedged(&inner).to_string()),
            _ => value.clone(),
        },
        other => other.clone(),
    }
}

fn check(name: &str, value: &Value) {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/snapshots").join(format!("{name}.json"));
    let text = serde_json::to_string_pretty(&hedged(value)).unwrap() + "\n";
    if std::env::var_os("POMBO_UPDATE_SNAPSHOTS").is_some() {
        std::fs::write(&path, &text).unwrap();
        return;
    }
    let saved = std::fs::read_to_string(&path).unwrap_or_else(|_| panic!("missing snapshot {}", path.display()));
    assert_eq!(saved, text, "snapshot {name} changed");
}

fn shape(value: &Value) -> Value {
    match value {
        Value::Object(m) => Value::Object(m.iter().map(|(k, v)| (k.clone(), shape(v))).collect()),
        Value::Array(a) => Value::Array(a.first().map(shape).into_iter().collect()),
        Value::String(_) => json!("string"),
        Value::Number(_) => json!("number"),
        Value::Bool(_) => json!("bool"),
        Value::Null => json!(null),
    }
}

fn sender() -> Identity {
    Identity::from_master(&[4; 32], "Sender")
}

fn receiver() -> Identity {
    Identity::from_master(&[6; 32], "Receiver")
}

fn every_action() -> (List, FamilyKey) {
    let root = FamilyKey::from_bytes([8; 32]);
    let admin = FamilyKey::from_bytes([9; 32]);
    let other = FamilyKey::from_bytes([10; 32]);
    let device = receiver().public().fingerprint();
    let mut list = List::new(root.public_key());
    let appoint = |admin: &FamilyKey, name: &str, device| Action::Appoint { admin: admin.public(), name: name.into(), device };
    list.sign(&root, appoint(&admin, "A", Some(sender().public().fingerprint())), 1).unwrap();
    list.sign(&root, appoint(&other, "B", None), 2).unwrap();
    list.sign(&admin, Action::Enroll { fingerprint: device, name: "Receiver".into() }, 3).unwrap();
    list.sign(&admin, Action::Validity { days: Some(90) }, 4).unwrap();
    list.sign(&admin, Action::Presence, 5).unwrap();
    let request = list
        .sign(&admin, Action::RequestRemoval { admin: other.public(), name: "B".into(), keep: vec![] }, 6)
        .unwrap();
    list.sign(&other, Action::CancelRemoval { request: request.id() }, 7).unwrap();
    list.sign(&root, Action::Remove { admin: other.public(), name: "B".into(), keep: vec![] }, 8).unwrap();
    list.sign(&admin, Action::Revoke { fingerprint: device, name: "Receiver".into() }, 9).unwrap();
    let place = RelayPlace { fingerprint: [11; 32], address: "192.168.1.5:53912".into(), domain: None };
    list.sign(&admin, Action::Relay { relay: Some(place) }, 10).unwrap();
    (list, admin)
}

#[test]
fn rejection_codes() {
    let bodies: Vec<Value> = Rejection::ALL.iter().map(|c| serde_json::to_value(RejectionBody { code: *c }).unwrap()).collect();
    check("rejections", &Value::Array(bodies));
    let texts: Vec<Value> = Rejection::ALL
        .iter()
        .map(|c| json!({ "code": c, "receiver": texts::for_receiver(*c), "sender": texts::for_sender(*c) }))
        .collect();
    check("rejection_texts", &Value::Array(texts));
}

#[test]
fn family_list_entries() {
    let (list, _) = every_action();
    check("family_list", &serde_json::to_value(list.export()).unwrap());
}

#[test]
fn delivered_and_encrypted_lists() {
    let (list, admin) = every_action();
    let text = serde_json::to_string(&list.export()).unwrap();
    let invitation = DeliveredList::invitation(&sender(), &admin, text.clone(), &receiver().public());
    let exchange = DeliveredList::sign(&sender(), Purpose::Exchange, text, &receiver().public());
    check("invitation", &serde_json::to_value(&invitation).unwrap());
    check("exchange", &serde_json::to_value(&exchange).unwrap());
    let sealed = invitation.encrypt(&sender(), &receiver().public());
    check("encrypted_list_shape", &shape(&serde_json::to_value(&sealed).unwrap()));
}

#[test]
fn cancellation() {
    let body = sign_cancellation(&sender(), Side::Sending, "session");
    check("cancellation", &serde_json::to_value(&body).unwrap());
}

#[test]
fn family_on_disk_and_panel() {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("snapshots-disk-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let me = sender();
    let family = Family::load(dir.join("family.json"));
    family.create(Founding::new(&me.public()).unwrap(), &dir.join("admin-key")).unwrap();
    let mut names: Vec<String> = walk(&dir).into_iter().map(|p| p.strip_prefix(&dir).unwrap().display().to_string()).collect();
    names.sort();
    check("family_disk", &json!(names));
    let panel = family.panel(&dir.join("admin-key"), &me.public()).unwrap();
    check("panel_shape", &shape(&serde_json::to_value(&panel).unwrap()));
    let _ = std::fs::remove_dir_all(&dir);
}

fn walk(dir: &std::path::Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap().flatten() {
        let path = entry.path();
        if path.is_dir() {
            out.extend(walk(&path));
        }
        out.push(path);
    }
    out
}

#[tokio::test(flavor = "multi_thread")]
async fn routes() {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("snapshots-routes-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let events = common::Events::new();
    tokio::spawn(receive::serve_in_family(
        receiver(),
        dir.join("received"),
        Arc::new(|_| Ok(pombo_correio_net::trusted::Admission::NotYetAccepted)),
        0,
        events.listener(),
        Default::default(),
        Metrics::in_dir(&dir),
        Arc::new(Family::none()),
    ));
    let address: SocketAddr = ([127, 0, 0, 1], events.port().await).into();
    let routes = [
        ("GET", pombo_correio_net::protocol::ROUTE_IDENTITY),
        ("POST", "/transfer"),
        ("PUT", "/transfer/s/chunks?from=0"),
        ("POST", "/cancel/s"),
        ("POST", "/family/invitation"),
        ("POST", "/family/exchange"),
    ];
    let client = reqwest::Client::new();
    for (method, path) in routes {
        let r = client
            .request(method.parse().unwrap(), format!("http://{address}{path}"))
            .header("content-type", "application/json")
            .body("{}")
            .send()
            .await
            .unwrap();
        assert!(![404, 405].contains(&r.status().as_u16()), "{method} {path}: {}", r.status());
    }
    let r = client.get(format!("http://{address}/does-not-exist")).send().await.unwrap();
    assert_eq!(r.status(), 404);
    check("routes", &json!(routes.iter().map(|(m, p)| format!("{m} {p}")).collect::<Vec<_>>()));
    check("version", &json!(pombo_correio_net::protocol::VERSION));
    let _ = std::fs::remove_dir_all(&dir);
}
