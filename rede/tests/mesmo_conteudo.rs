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
use pombo_correio_rede::{
    Cancelaveis, Cancelar, Evento, Metricas, enviar, receber,
    protocolo::{Aceite, Lado, Oferta, VERSAO, assinar_cancelamento},
};
use tokio::{sync::Notify, task::JoinHandle, time::sleep};

/// Os testes de transferência não são sobre aceitação: aceita-se toda a gente.
fn aceita_todos() -> receber::Porteiro {
    Arc::new(|_| Ok(pombo_correio_rede::aceites::Entrada::Aceite { nome_anterior: None }))
}

const DADOS: &[u8] = &[5u8; 4096];

/// Uma app: servidor de receção e registo partilhado com os envios.
struct App {
    raiz: PathBuf,
    porta: u16,
    publica: PublicIdentity,
    registo: Cancelaveis,
    eventos: Arc<Mutex<Vec<Evento>>>,
}

impl Drop for App {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.raiz);
    }
}

impl App {
    /// `recusa`: carrega em cancelar assim que lhe chega uma oferta.
    async fn nova(nome: &str, recusa: bool) -> Self {
        let raiz = Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("mesmo-{nome}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&raiz);
        std::fs::create_dir_all(raiz.join("recebidos")).unwrap();
        std::fs::write(raiz.join("origem.bin"), DADOS).unwrap();

        let eu = Identity::generate(nome);
        let publica = eu.public();
        let registo = Cancelaveis::default();
        let eventos: Arc<Mutex<Vec<Evento>>> = Default::default();
        let (guarda, botao) = (eventos.clone(), registo.clone());
        let porta = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap().local_addr().unwrap().port();
        tokio::spawn(receber::servir(
            eu,
            raiz.join("recebidos"),
            aceita_todos(),
            porta,
            Arc::new(move |e| {
                if recusa && let Evento::Oferta { id, .. } = &e {
                    botao.cancelar_rececao(id);
                }
                guarda.lock().unwrap().push(e)
            }),
            registo.clone(),
            Metricas::desligada(),
        ));
        let app = Self { raiz, porta, publica, registo, eventos };
        assert!(espera(&app.eventos, |e| matches!(e, Evento::AEscutar { .. })).await);
        app
    }

    /// Envia o ficheiro como a app o faz: com o ouvinte acompanhado pelo registo.
    fn enviar_para(&self, porta: u16) -> Envio {
        let sinal: Cancelar = Default::default();
        let eventos: Arc<Mutex<Vec<Evento>>> = Default::default();
        let guarda = eventos.clone();
        let ouvinte = self
            .registo
            .acompanhar_envio(sinal.clone(), Arc::new(move |e| guarda.lock().unwrap().push(e)));
        let (origem, porta_resposta, s) = (self.raiz.join("origem.bin"), self.porta, sinal.clone());
        let tarefa = tokio::spawn(async move {
            enviar::enviar(
                &Identity::generate("emissor"),
                &origem,
                ([127, 0, 0, 1], porta).into(),
                ouvinte,
                s,
                &Metricas::desligada(),
                porta_resposta,
                &|_| Ok(()),
            )
            .await
            .unwrap()
        });
        Envio { sinal, eventos, tarefa }
    }

    /// Um aviso de cancelamento a esta app, assinado por `quem`, do `lado` dele.
    async fn avisar(&self, quem: &Identity, lado: Lado, id: &str, sessao: &str) {
        let estado = reqwest::Client::new()
            .post(format!("http://127.0.0.1:{}/cancelar/{id}?sessao={sessao}", self.porta))
            .json(&assinar_cancelamento(quem, lado, id, sessao))
            .send()
            .await
            .unwrap()
            .status();
        assert!(estado.is_success(), "aviso recusado: {estado}");
    }
}

struct Envio {
    sinal: Cancelar,
    eventos: Arc<Mutex<Vec<Evento>>>,
    tarefa: JoinHandle<enviar::Desfecho>,
}

impl Envio {
    async fn acaba(self) -> enviar::Desfecho {
        tokio::time::timeout(Duration::from_secs(15), self.tarefa).await.expect("o envio ficou preso").unwrap()
    }
}

async fn espera(eventos: &Mutex<Vec<Evento>>, quer: impl Fn(&Evento) -> bool) -> bool {
    for _ in 0..200 {
        if eventos.lock().unwrap().iter().any(&quer) {
            return true;
        }
        sleep(Duration::from_millis(25)).await;
    }
    false
}

/// Um destino que aceita a oferta e fica com o envio pendurado até ser largado.
async fn destino_preso(sessao: &'static str) -> (u16, Arc<Notify>, Identity) {
    let eu = Identity::generate("preso");
    let publica = eu.public();
    let largar = Arc::new(Notify::new());
    let gatilho = largar.clone();
    let id = hex::encode(Manifest::from_bytes("origem.bin", DADOS).root);
    let rotas = Router::new()
        .route("/identidade", get(move || async move { Json(publica) }))
        .route(
            "/transferencia",
            post(move || async move {
                Json(Aceite { versao: VERSAO, id, tenho: 0, sessao: sessao.into() })
            }),
        )
        .route(
            "/transferencia/{id}/blocos",
            put(move |corpo: Body| async move {
                gatilho.notified().await;
                let _ = axum::body::to_bytes(corpo, usize::MAX).await;
                "ok"
            }),
        )
        .layer(DefaultBodyLimit::disable());
    let escuta = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let porta = escuta.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(escuta, rotas).await });
    (porta, largar, eu)
}

fn oferta_oferecida(e: &Evento) -> bool {
    matches!(e, Evento::Oferta { .. })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn cancelar_num_destino_nao_para_o_envio_para_outro() {
    let a = App::nova("a-dois", false).await;
    let b = App::nova("b-dois", true).await;
    let (porta_c, largar_c, _) = destino_preso("5e55c0").await;

    let para_c = a.enviar_para(porta_c);
    assert!(espera(&para_c.eventos, oferta_oferecida).await);
    // B recusa assim que a oferta lhe chega, e avisa A.
    let para_b = a.enviar_para(b.porta);
    assert_eq!(para_b.acaba().await, enviar::Desfecho::Cancelado);

    sleep(Duration::from_millis(200)).await;
    assert!(!para_c.sinal.load(Relaxed), "o cancelamento de B parou o envio para C");
    largar_c.notify_one();
    assert_eq!(para_c.acaba().await, enviar::Desfecho::Enviado);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn o_aviso_chega_ao_envio_certo() {
    let a = App::nova("a-aviso", false).await;
    let (porta_b, _largar_b, b) = destino_preso("5e55b0").await;
    let (porta_c, largar_c, _) = destino_preso("5e55c0").await;
    let para_b = a.enviar_para(porta_b);
    assert!(espera(&para_b.eventos, oferta_oferecida).await);
    let para_c = a.enviar_para(porta_c);
    assert!(espera(&para_c.eventos, oferta_oferecida).await);

    let id = hex::encode(Manifest::from_bytes("origem.bin", DADOS).root);
    // Quem viu o identificador e a sessão no tráfego não para o envio.
    let falso = reqwest::Client::new()
        .post(format!("http://127.0.0.1:{}/cancelar/{id}?sessao=5e55b0", a.porta))
        .json(&assinar_cancelamento(&Identity::generate("intruso"), Lado::Rececao, &id, "5e55b0"))
        .send()
        .await
        .unwrap();
    assert_eq!(falso.status().as_u16(), 403);
    sleep(Duration::from_millis(100)).await;
    assert!(!para_b.sinal.load(Relaxed), "um aviso de um intruso parou o envio");

    a.avisar(&b, Lado::Rececao, &id, "5e55b0").await;
    assert_eq!(para_b.acaba().await, enviar::Desfecho::Cancelado);
    assert!(!para_c.sinal.load(Relaxed));
    largar_c.notify_one();
    assert_eq!(para_c.acaba().await, enviar::Desfecho::Enviado);
}

/// Uma oferta feita à mão a `app`: devolve a resposta, os blocos selados e quem
/// a fez.
async fn oferecer(app: &App) -> (Aceite, Vec<u8>, Identity) {
    let eu = Identity::generate("terceiro");
    let manifesto = Manifest::from_bytes("origem.bin", DADOS);
    let chave = TransferKey::generate();
    let manifesto_selado = seal_manifest(&chave, &serde_json::to_vec(&manifesto).unwrap());
    let oferta = Oferta {
        versao: VERSAO,
        de: eu.public(),
        envelope: Envelope::seal(&chave, &app.publica).unwrap(),
        assinatura: eu.sign(&manifesto_selado),
        manifesto_selado,
        porta_resposta: 0,
    };
    let aceite = reqwest::Client::new()
        .post(format!("http://127.0.0.1:{}/transferencia", app.porta))
        .json(&oferta)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    (aceite, seal_chunk(&chave, 0, DADOS), eu)
}

async fn mandar(app: &App, aceite: &Aceite, blocos: Vec<u8>) -> u16 {
    reqwest::Client::new()
        .put(format!(
            "http://127.0.0.1:{}/transferencia/{}/blocos?de=0&sessao={}",
            app.porta, aceite.id, aceite.sessao
        ))
        .body(blocos)
        .send()
        .await
        .unwrap()
        .status()
        .as_u16()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn enviar_e_receber_o_mesmo_conteudo_cancelam_se_a_parte() {
    // Cancelar a receção não para o envio.
    let a = App::nova("a-botao", false).await;
    let (porta_c, largar_c, _) = destino_preso("5e55c0").await;
    let (aceite, blocos, _) = oferecer(&a).await;
    let para_c = a.enviar_para(porta_c);
    assert!(espera(&para_c.eventos, oferta_oferecida).await);
    a.registo.cancelar_rececao(&aceite.id);
    assert!(!para_c.sinal.load(Relaxed), "o botão da receção parou o envio");
    assert_eq!(mandar(&a, &aceite, blocos).await, 409);
    largar_c.notify_one();
    assert_eq!(para_c.acaba().await, enviar::Desfecho::Enviado);

    // Parar o envio não para a receção, e acabar o envio não a tira do registo.
    let b = App::nova("a-aviso2", false).await;
    let (porta_c, _largar, c) = destino_preso("5e55c0").await;
    let (aceite, blocos, _) = oferecer(&b).await;
    let para_c = b.enviar_para(porta_c);
    assert!(espera(&para_c.eventos, oferta_oferecida).await);
    // O aviso vale para o envio e chega ao `fechar_pendente`; é a guarda de
    // sessão dele que deixa a receção pendente (outra sessão) em paz.
    b.avisar(&c, Lado::Rececao, &aceite.id, "5e55c0").await;
    assert_eq!(para_c.acaba().await, enviar::Desfecho::Cancelado);
    assert_eq!(mandar(&b, &aceite, blocos).await, 200);
    assert!(espera(&b.eventos, |e| matches!(e, Evento::Recebido { .. })).await);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn o_aviso_de_uma_oferta_substituida_nao_fecha_a_nova() {
    let a = App::nova("a-subst", false).await;
    let (antiga, _, quem_antiga) = oferecer(&a).await;
    let (nova, blocos, _) = oferecer(&a).await;
    assert_ne!(antiga.sessao, nova.sessao);

    a.avisar(&quem_antiga, Lado::Envio, &antiga.id, &antiga.sessao).await;
    assert_eq!(mandar(&a, &nova, blocos).await, 200);
    assert!(espera(&a.eventos, |e| matches!(e, Evento::Recebido { .. })).await);
}
