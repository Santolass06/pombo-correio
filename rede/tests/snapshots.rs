//! Snapshots of everything this crate puts on the wire or on disk (S7b).
//!
//! The renaming sprint changes names inside the code without changing a byte
//! outside it, then changes the outside on purpose. These snapshots prove the
//! first part, and in the second their diff is the exact list of what
//! changed outside. Regenerate on purpose with
//! `POMBO_UPDATE_SNAPSHOTS=1 cargo test -p pombo-correio-rede --test snapshots`.
//!
//! Keys are test keys with known bytes and protect nothing.

use std::{net::SocketAddr, path::PathBuf, sync::Arc, time::Duration};

use pombo_correio_core::{
    familia::{Acao, ChaveDeFamilia, Lista},
    identity::Identity,
};
use pombo_correio_rede::{
    Metricas,
    familia::{Familia, Fundacao},
    protocolo::{Lado, ListaEntregue, Proposito, Recusa, Recusado, assinar_cancelamento},
    receber,
};
use serde_json::{Value, json};

/// Compares `value` with `snapshots/<name>.json`, or writes it when updating.
fn check(name: &str, value: &Value) {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/snapshots").join(format!("{name}.json"));
    let text = serde_json::to_string_pretty(value).unwrap() + "\n";
    if std::env::var_os("POMBO_UPDATE_SNAPSHOTS").is_some() {
        std::fs::write(&path, &text).unwrap();
        return;
    }
    let saved = std::fs::read_to_string(&path).unwrap_or_else(|_| panic!("missing snapshot {}", path.display()));
    assert_eq!(saved, text, "snapshot {name} changed");
}

/// The keys and value types of `value`, without the values: for messages
/// that carry random bytes.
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
    Identity::from_secret_bytes([4; 32], [5; 32], "Sender")
}

fn receiver() -> Identity {
    Identity::from_secret_bytes([6; 32], [7; 32], "Receiver")
}

/// A list with one entry of each action, signed by fixed keys at fixed times.
fn every_action() -> (Lista, ChaveDeFamilia) {
    let root = ChaveDeFamilia::de_bytes([8; 32]);
    let admin = ChaveDeFamilia::de_bytes([9; 32]);
    let other = ChaveDeFamilia::de_bytes([10; 32]);
    let device = receiver().public().fingerprint();
    let mut list = Lista::nova(root.publica());
    let appoint = |admin: &ChaveDeFamilia, nome: &str, aparelho| Acao::Nomear { admin: admin.publica(), nome: nome.into(), aparelho };
    list.assinar(&root, appoint(&admin, "A", Some(sender().public().fingerprint())), 1).unwrap();
    list.assinar(&root, appoint(&other, "B", None), 2).unwrap();
    list.assinar(&admin, Acao::Inscrever { impressao: device, nome: "Receiver".into() }, 3).unwrap();
    list.assinar(&admin, Acao::Validade { dias: Some(90) }, 4).unwrap();
    list.assinar(&admin, Acao::Presenca, 5).unwrap();
    let request = list
        .assinar(&admin, Acao::PedirRetirada { admin: other.publica(), nome: "B".into(), mantem: vec![] }, 6)
        .unwrap();
    list.assinar(&other, Acao::CancelarRetirada { pedido: request.id() }, 7).unwrap();
    list.assinar(&root, Acao::Retirar { admin: other.publica(), nome: "B".into(), mantem: vec![] }, 8).unwrap();
    list.assinar(&admin, Acao::Revogar { impressao: device, nome: "Receiver".into() }, 9).unwrap();
    (list, admin)
}

#[test]
fn rejection_codes() {
    use Recusa::*;
    let all = [
        VersaoDiferente, AssinaturaInvalida, NaoEParaMim, ManifestoInvalido, PorAceitar, Ocupado, Cheio,
        Desconhecida, Cancelado, NaoGravou, Mudou, NaoConfere, ForaDeOrdem, Caiu, Calou, Interno, Revogado,
        JaEmFamilia,
    ];
    let bodies: Vec<Value> = all.iter().map(|c| serde_json::to_value(Recusado { codigo: *c }).unwrap()).collect();
    check("rejections", &Value::Array(bodies));
}

#[test]
fn family_list_entries() {
    let (list, _) = every_action();
    check("family_list", &serde_json::to_value(list.exportar()).unwrap());
}

#[test]
fn delivered_and_encrypted_lists() {
    let (list, admin) = every_action();
    let text = serde_json::to_string(&list.exportar()).unwrap();
    let invitation = ListaEntregue::convite(&sender(), &admin, text.clone(), &receiver().public());
    let exchange = ListaEntregue::assinar(&sender(), Proposito::Troca, text, &receiver().public());
    check("invitation", &serde_json::to_value(&invitation).unwrap());
    check("exchange", &serde_json::to_value(&exchange).unwrap());
    let sealed = invitation.cifrar(&receiver().public()).unwrap();
    check("encrypted_list_shape", &shape(&serde_json::to_value(&sealed).unwrap()));
}

#[test]
fn cancellation() {
    let body = assinar_cancelamento(&sender(), Lado::Envio, "transfer-id", "session");
    check("cancellation", &serde_json::to_value(&body).unwrap());
}

/// The names a family leaves on disk, and the panel's shape (it goes to the
/// interface as JSON).
#[test]
fn family_on_disk_and_panel() {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("snapshots-disk-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let me = sender();
    let family = Familia::carregar(dir.join("familia.json"));
    family.criar(Fundacao::nova(&me.public()).unwrap(), &dir.join("administracao")).unwrap();
    let mut names: Vec<String> = walk(&dir).into_iter().map(|p| p.strip_prefix(&dir).unwrap().display().to_string()).collect();
    names.sort();
    check("family_disk", &json!(names));
    let panel = family.painel(&dir.join("administracao"), &me.public()).unwrap();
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

/// The routes the receiver serves: each answers something other than 404.
#[tokio::test(flavor = "multi_thread")]
async fn routes() {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("snapshots-routes-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let port = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap().local_addr().unwrap().port();
    tokio::spawn(receber::servir_em_familia(
        receiver(),
        dir.join("recebidos"),
        Arc::new(|_| Ok(pombo_correio_rede::aceites::Entrada::PorAceitar)),
        port,
        Arc::new(|_| {}),
        Default::default(),
        Metricas::no_diretorio(&dir),
        Arc::new(Familia::nenhuma()),
    ));
    let address: SocketAddr = ([127, 0, 0, 1], port).into();
    for _ in 0..100 {
        if tokio::net::TcpStream::connect(address).await.is_ok() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let routes = [
        ("GET", "/identidade"),
        ("POST", "/transferencia"),
        ("PUT", "/transferencia/x/blocos?sessao=s"),
        ("POST", "/cancelar/x?sessao=s"),
        ("POST", "/familia/convite"),
        ("POST", "/familia/troca"),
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
    let _ = std::fs::remove_dir_all(&dir);
}
