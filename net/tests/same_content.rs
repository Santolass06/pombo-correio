//! O mesmo conteúdo em várias transferências ao mesmo tempo: o identificador é o
//! mesmo em todas, e cancelar uma não pode tocar nas outras.
//!
//! Tudo em loopback. Os destinos de faz-de-conta só respondem ao envio quando o
//! teste os larga, para as transferências estarem mesmo em curso em simultâneo.

use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex, atomic::Ordering::Relaxed},
    time::Duration,
};

use axum::{
    Json, Router,
    body::Body,
    extract::DefaultBodyLimit,
    routing::{get, post, put},
};
use pombo_correio_core::{
    chunk::Manifest,
    crypto::{Envelope, TransferKey, seal_chunk, seal_manifest},
    identity::{Identity, PublicIdentity},
};
use pombo_correio_net::{
    Cancellables, Cancel, Event, Metrics, send, receive,
    protocol::{Acceptance, Side, Offer, VERSION, sign_cancellation},
};
use tokio::{sync::Notify, task::JoinHandle, time::sleep};

/// Os testes de transferência não são sobre aceitação: aceita-se toda a gente.
fn accept_all() -> receive::Gatekeeper {
    Arc::new(|_| Ok(pombo_correio_net::trusted::Admission::Acceptance { previous_name: None }))
}

const DATA_DIR: &[u8] = &[5u8; 4096];

/// Uma app: servidor de receção e registo partilhado com os envios.
struct App {
    root: PathBuf,
    port: u16,
    public: PublicIdentity,
    log: Cancellables,
    events: Arc<Mutex<Vec<Event>>>,
}

impl Drop for App {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

impl App {
    /// `recusa`: carrega em cancelar assim que lhe chega uma oferta.
    async fn new(name: &str, rejection: bool) -> Self {
        let root = Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("mesmo-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("recebidos")).unwrap();
        std::fs::write(root.join("origem.bin"), DATA_DIR).unwrap();

        let me = Identity::generate(name);
        let public = me.public();
        let log = Cancellables::default();
        let events: Arc<Mutex<Vec<Event>>> = Default::default();
        let (guard, button) = (events.clone(), log.clone());
        let port = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap().local_addr().unwrap().port();
        tokio::spawn(receive::serve(
            me,
            root.join("recebidos"),
            accept_all(),
            port,
            Arc::new(move |e| {
                if rejection && let Event::Offer { id, .. } = &e {
                    button.cancel_reception(id);
                }
                guard.lock().unwrap().push(e)
            }),
            log.clone(),
            Metrics::off(),
        ));
        let app = Self { root, port, public, log, events };
        assert!(wait(&app.events, |e| matches!(e, Event::Listening { .. })).await);
        app
    }

    /// Envia o ficheiro como a app o faz: com o ouvinte acompanhado pelo registo.
    fn send_to(&self, port: u16) -> Sending {
        let signal_value: Cancel = Default::default();
        let events: Arc<Mutex<Vec<Event>>> = Default::default();
        let guard = events.clone();
        let listener = self
            .log
            .follow_send(signal_value.clone(), Arc::new(move |e| guard.lock().unwrap().push(e)));
        let (source_path, reply_port, s) = (self.root.join("origem.bin"), self.port, signal_value.clone());
        let task = tokio::spawn(async move {
            send::send(
                &Identity::generate("emissor"),
                &source_path,
                ([127, 0, 0, 1], port).into(),
                listener,
                s,
                &Metrics::off(),
                reply_port,
                &|_| Ok(()),
            )
            .await
            .unwrap()
        });
        Sending { signal_value, events, task }
    }

    /// Um aviso de cancelamento a esta app, assinado por `quem`, do `lado` dele.
    async fn notify(&self, who: &Identity, side: Side, id: &str, session: &str) {
        let state = reqwest::Client::new()
            .post(format!("http://127.0.0.1:{}/cancelar/{id}?sessao={session}", self.port))
            .json(&sign_cancellation(who, side, id, session))
            .send()
            .await
            .unwrap()
            .status();
        assert!(state.is_success(), "aviso recusado: {state}");
    }
}

struct Sending {
    signal_value: Cancel,
    events: Arc<Mutex<Vec<Event>>>,
    task: JoinHandle<send::Outcome>,
}

impl Sending {
    async fn ends(self) -> send::Outcome {
        tokio::time::timeout(Duration::from_secs(15), self.task).await.expect("o envio ficou preso").unwrap()
    }
}

async fn wait(events: &Mutex<Vec<Event>>, wants: impl Fn(&Event) -> bool) -> bool {
    for _ in 0..200 {
        if events.lock().unwrap().iter().any(&wants) {
            return true;
        }
        sleep(Duration::from_millis(25)).await;
    }
    false
}

/// Um destino que aceita a oferta e fica com o envio pendurado até ser largado.
async fn stuck_destination(session: &'static str) -> (u16, Arc<Notify>, Identity) {
    let me = Identity::generate("preso");
    let public = me.public();
    let release = Arc::new(Notify::new());
    let trigger = release.clone();
    let id = hex::encode(Manifest::from_bytes("origem.bin", DATA_DIR).root);
    let routes = Router::new()
        .route("/identidade", get(move || async move { Json(public) }))
        .route(
            "/transferencia",
            post(move || async move {
                Json(Acceptance { version: VERSION, id, have: 0, session: session.into() })
            }),
        )
        .route(
            "/transferencia/{id}/blocos",
            put(move |body: Body| async move {
                trigger.notified().await;
                let _ = axum::body::to_bytes(body, usize::MAX).await;
                "ok"
            }),
        )
        .layer(DefaultBodyLimit::disable());
    let tcp_listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let port = tcp_listener.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(tcp_listener, routes).await });
    (port, release, me)
}

fn offered_offer(e: &Event) -> bool {
    matches!(e, Event::Offer { .. })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn cancel_to_one_destination_does_not_stop_the_send_to_another() {
    let a = App::new("a-dois", false).await;
    let b = App::new("b-dois", true).await;
    let (port_c, release_c, _) = stuck_destination("5e55c0").await;

    let to_c = a.send_to(port_c);
    assert!(wait(&to_c.events, offered_offer).await);
    // B recusa assim que a oferta lhe chega, e avisa A.
    let to_b = a.send_to(b.port);
    assert_eq!(to_b.ends().await, send::Outcome::Cancelled);

    sleep(Duration::from_millis(200)).await;
    assert!(!to_c.signal_value.load(Relaxed), "o cancelamento de B parou o envio para C");
    release_c.notify_one();
    assert_eq!(to_c.ends().await, send::Outcome::Sent);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_notice_reaches_the_right_send() {
    let a = App::new("a-aviso", false).await;
    let (port_b, _release_b, b) = stuck_destination("5e55b0").await;
    let (port_c, release_c, _) = stuck_destination("5e55c0").await;
    let to_b = a.send_to(port_b);
    assert!(wait(&to_b.events, offered_offer).await);
    let to_c = a.send_to(port_c);
    assert!(wait(&to_c.events, offered_offer).await);

    let id = hex::encode(Manifest::from_bytes("origem.bin", DATA_DIR).root);
    // Quem viu o identificador e a sessão no tráfego não para o envio.
    let fake = reqwest::Client::new()
        .post(format!("http://127.0.0.1:{}/cancelar/{id}?sessao=5e55b0", a.port))
        .json(&sign_cancellation(&Identity::generate("intruso"), Side::Reception, &id, "5e55b0"))
        .send()
        .await
        .unwrap();
    assert_eq!(fake.status().as_u16(), 403);
    sleep(Duration::from_millis(100)).await;
    assert!(!to_b.signal_value.load(Relaxed), "um aviso de um intruso parou o envio");

    a.notify(&b, Side::Reception, &id, "5e55b0").await;
    assert_eq!(to_b.ends().await, send::Outcome::Cancelled);
    assert!(!to_c.signal_value.load(Relaxed));
    release_c.notify_one();
    assert_eq!(to_c.ends().await, send::Outcome::Sent);
}

/// Uma oferta feita à mão a `app`: devolve a resposta, os blocos selados e quem
/// a fez.
async fn make_offer(app: &App) -> (Acceptance, Vec<u8>, Identity) {
    let me = Identity::generate("terceiro");
    let manifest = Manifest::from_bytes("origem.bin", DATA_DIR);
    let key = TransferKey::generate();
    let sealed_manifest = seal_manifest(&key, &serde_json::to_vec(&manifest).unwrap());
    let offer = Offer {
        version: VERSION,
        from: me.public(),
        envelope: Envelope::seal(&key, &app.public).unwrap(),
        signature: me.sign(&sealed_manifest),
        sealed_manifest,
        reply_port: 0,
    };
    let accepted = reqwest::Client::new()
        .post(format!("http://127.0.0.1:{}/transferencia", app.port))
        .json(&offer)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    (accepted, seal_chunk(&key, 0, DATA_DIR), me)
}

async fn send_it(app: &App, accepted: &Acceptance, chunks: Vec<u8>) -> u16 {
    reqwest::Client::new()
        .put(format!(
            "http://127.0.0.1:{}/transferencia/{}/blocos?de=0&sessao={}",
            app.port, accepted.id, accepted.session
        ))
        .body(chunks)
        .send()
        .await
        .unwrap()
        .status()
        .as_u16()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn sending_and_receiving_the_same_content_cancel_separately() {
    // Cancelar a receção não para o envio.
    let a = App::new("a-botao", false).await;
    let (port_c, release_c, _) = stuck_destination("5e55c0").await;
    let (accepted, chunks, _) = make_offer(&a).await;
    let to_c = a.send_to(port_c);
    assert!(wait(&to_c.events, offered_offer).await);
    a.log.cancel_reception(&accepted.id);
    assert!(!to_c.signal_value.load(Relaxed), "o botão da receção parou o envio");
    assert_eq!(send_it(&a, &accepted, chunks).await, 409);
    release_c.notify_one();
    assert_eq!(to_c.ends().await, send::Outcome::Sent);

    // Parar o envio não para a receção, e acabar o envio não a tira do registo.
    let b = App::new("a-aviso2", false).await;
    let (port_c, _release, c) = stuck_destination("5e55c0").await;
    let (accepted, chunks, _) = make_offer(&b).await;
    let to_c = b.send_to(port_c);
    assert!(wait(&to_c.events, offered_offer).await);
    // O aviso vale para o envio e chega ao `fechar_pendente`; é a guarda de
    // sessão dele que deixa a receção pendente (outra sessão) em paz.
    b.notify(&c, Side::Reception, &accepted.id, "5e55c0").await;
    assert_eq!(to_c.ends().await, send::Outcome::Cancelled);
    assert_eq!(send_it(&b, &accepted, chunks).await, 200);
    assert!(wait(&b.events, |e| matches!(e, Event::Received { .. })).await);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_notice_of_a_replaced_offer_does_not_close_the_new_one() {
    let a = App::new("a-subst", false).await;
    let (old, _, who_old) = make_offer(&a).await;
    let (new, chunks, _) = make_offer(&a).await;
    assert_ne!(old.session, new.session);

    a.notify(&who_old, Side::Sending, &old.id, &old.session).await;
    assert_eq!(send_it(&a, &new, chunks).await, 200);
    assert!(wait(&a.events, |e| matches!(e, Event::Received { .. })).await);
}
