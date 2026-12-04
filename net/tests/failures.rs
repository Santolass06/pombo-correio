//! Falhas a meio de uma receção.
//!
//! Cada teste afirma o comportamento correto perante algo que corre mal: um
//! parcial estragado, uma ligação que cai, um lado que se cala, duas ligações
//! para o mesmo ficheiro.
//!
//! Tudo em loopback.

use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};

use axum::{
    Json, Router,
    body::Body,
    extract::DefaultBodyLimit,
    routing::{get, post, put},
};
use pombo_correio_core::{
    chunk::{CHUNK_SIZE, ChunkHash, Manifest, merkle_root},
    crypto::{Envelope, TransferKey, seal_chunk, seal_manifest},
    identity::{Identity, PublicIdentity},
};
use pombo_correio_net::{
    Event, PathSource, Metrics, Deadlines, send, receive, no_cancellation,
    protocol::{Acceptance, Cancellation, Side, Offer, VERSION, sign_cancellation},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
    time::{sleep, timeout},
};

/// Os testes de transferência não são sobre aceitação: aceita-se toda a gente.
fn accept_all() -> receive::Gatekeeper {
    Arc::new(|_| Ok(pombo_correio_net::trusted::Admission::Acceptance { previous_name: None }))
}

const CHUNK: usize = CHUNK_SIZE;

/// Um recetor a correr, com a sua pasta e os eventos que emitiu.
struct Receiver {
    root: PathBuf,
    port: u16,
    public: PublicIdentity,
    events: Arc<Mutex<Vec<Event>>>,
}

impl Drop for Receiver {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

impl Receiver {
    async fn new(name: &str) -> Self {
        Self::with_deadlines(name, Deadlines::default()).await
    }

    async fn with_deadlines(name: &str, deadlines: Deadlines) -> Self {
        Self::with(name, deadlines, false).await
    }

    /// `recusa`: carrega em cancelar assim que a oferta chega, como na app.
    async fn with(name: &str, deadlines: Deadlines, rejection: bool) -> Self {
        let root = Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("falhas-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("recebidos")).unwrap();

        let me = Identity::generate("recetor");
        let public = me.public();
        let events: Arc<Mutex<Vec<Event>>> = Default::default();
        let guard = events.clone();

        let port = {
            let s = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
            s.local_addr().unwrap().port()
        };
        let cancellables: pombo_correio_net::Cancellables = Default::default();
        let button = cancellables.clone();
        tokio::spawn(receive::serve_with_deadlines(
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
            cancellables,
            Metrics::in_dir(&root),
            deadlines,
            Arc::new(pombo_correio_net::family::Family::none()),
        ));

        let r = Self { root, port, public, events };
        assert!(
            r.wait(|e| matches!(e, Event::Listening { .. }), 5).await,
            "o recetor não arrancou"
        );
        r
    }

    async fn wait(&self, wants: impl Fn(&Event) -> bool, seconds: u64) -> bool {
        for _ in 0..seconds * 20 {
            if self.events.lock().unwrap().iter().any(&wants) {
                return true;
            }
            sleep(Duration::from_millis(50)).await;
        }
        false
    }

    /// Quantas vezes o recetor releu um parcial com blocos bons.
    #[cfg(unix)]
    fn checks(&self) -> usize {
        std::fs::read_to_string(self.root.join("metricas/eventos.jsonl"))
            .unwrap_or_default()
            .lines()
            .filter(|l| l.contains("parcial_verificado"))
            .count()
    }

    fn dir(&self) -> PathBuf {
        self.root.join("recebidos")
    }

    /// O parcial que o recetor usaria para este conteúdo.
    fn partial(&self, name: &str, data_dir: &[u8]) -> PathBuf {
        let root = Manifest::from_bytes(name, data_dir).root;
        self.dir().join(format!("{}.parcial", hex::encode(root)))
    }

    /// Envia 100 bytes e devolve o desfecho de quem envia.
    async fn outcome(&self, name: &str) -> anyhow::Result<send::Outcome> {
        let source_path = self.root.join(name);
        std::fs::write(&source_path, [9u8; 100]).unwrap();
        send::send(
            &Identity::generate("emissor"),
            &source_path,
            ([127, 0, 0, 1], self.port).into(),
            pombo_correio_net::silence(),
            no_cancellation(),
            &Metrics::off(),
            0,
            &|_| Ok(()),
        )
        .await
    }

    /// Envia pelo caminho de produção e exige que quem envia o dê por enviado:
    /// se o ficheiro depois faltar, foi um falso sucesso.
    async fn send(&self, name: &str, data_dir: &[u8]) {
        let source_path = self.root.join("origem");
        std::fs::create_dir_all(&source_path).unwrap();
        std::fs::write(source_path.join(name), data_dir).unwrap();
        let seen_devices: Arc<Mutex<Vec<Event>>> = Default::default();
        let guard = seen_devices.clone();
        send::send(
            &Identity::generate("emissor"),
            &source_path.join(name),
            ([127, 0, 0, 1], self.port).into(),
            Arc::new(move |e| guard.lock().unwrap().push(e)),
            no_cancellation(),
            &Metrics::off(),
            0,
            &|_| Ok(()),
        )
        .await
        .unwrap();
        assert!(
            seen_devices.lock().unwrap().iter().any(|e| matches!(e, Event::Sent { .. })),
            "quem envia não deu o ficheiro por enviado"
        );
        sleep(Duration::from_millis(200)).await;
    }

    async fn make_offer(&self, offer: &Offer) -> reqwest::Response {
        reqwest::Client::new()
            .post(format!("http://127.0.0.1:{}/transferencia", self.port))
            .json(offer)
            .send()
            .await
            .unwrap()
    }

    /// Faz uma oferta e devolve quantos blocos o recetor diz que já tem.
    #[cfg(unix)]
    async fn have(&self, name: &str, data_dir: &[u8]) -> u32 {
        let (target, _) = self.propose(name, data_dir).await;
        let from = target.split("de=").nth(1).unwrap();
        from.split('&').next().unwrap().parse().unwrap()
    }

    /// Faz só a oferta e devolve o caminho do `PUT` e os blocos já selados, para
    /// o teste o controlar à mão.
    async fn propose(&self, name: &str, data_dir: &[u8]) -> (String, Vec<Vec<u8>>) {
        self.propose_from(&Identity::generate("emissor"), name, data_dir).await
    }

    async fn propose_from(&self, me: &Identity, name: &str, data_dir: &[u8]) -> (String, Vec<Vec<u8>>) {
        let manifest = Manifest::from_bytes(name, data_dir);
        let key = TransferKey::generate();
        let sealed = seal_manifest(&key, &serde_json::to_vec(&manifest).unwrap());
        let reply = self.make_offer(&offer(me, &key, &self.public, sealed)).await;
        let accepted: Acceptance = reply.json().await.unwrap();
        let chunks = data_dir
            .chunks(CHUNK)
            .enumerate()
            .map(|(i, b)| seal_chunk(&key, i as u32, b))
            .collect();
        let target = format!("{}/blocos?de={}&sessao={}", accepted.id, accepted.have, accepted.session);
        (target, chunks)
    }

    /// Abre um `PUT` cru, com o tamanho anunciado e ainda sem corpo.
    async fn open_put(&self, target: &str, size: usize) -> TcpStream {
        let mut s = TcpStream::connect(("127.0.0.1", self.port)).await.unwrap();
        s.write_all(
            format!(
                "PUT /transferencia/{target} HTTP/1.1\r\nHost: x\r\n\
                 Content-Length: {size}\r\nConnection: close\r\n\r\n"
            )
            .as_bytes(),
        )
        .await
        .unwrap();
        s
    }
}

fn offer(me: &Identity, key: &TransferKey, to: &PublicIdentity, sealed: Vec<u8>) -> Offer {
    Offer {
        version: VERSION,
        from: me.public(),
        envelope: Envelope::seal(key, to).unwrap(),
        signature: me.sign(&sealed),
        sealed_manifest: sealed,
        reply_port: 0,
    }
}

/// Bytes que não se repetem de bloco para bloco, para um deslocamento se notar.
fn data_dir(size: usize, seed: u64) -> Vec<u8> {
    let mut x = seed | 1;
    (0..size)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x as u8
        })
        .collect()
}

fn equal(path: &Path, expected: &[u8]) {
    let parsed = std::fs::read(path)
        .unwrap_or_else(|e| panic!("{} não existe: {e}", path.display()));
    assert!(
        parsed == expected,
        "conteúdo diferente: {} bytes em disco, esperados {}",
        parsed.len(),
        expected.len()
    );
}

fn failed(e: &Event) -> bool {
    matches!(e, Event::Failed { .. })
}

// --- Controlos: têm de passar -----------------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn partial_with_another_files_content_does_not_contaminate() {
    let r = Receiver::new("alheio").await;
    let d = data_dir(2 * CHUNK + 100, 20);
    // Maior do que o ficheiro, e sem um único bloco que sirva.
    std::fs::write(r.partial("f.bin", &d), data_dir(4 * CHUNK, 21)).unwrap();
    r.send("f.bin", &d).await;
    equal(&r.dir().join("f.bin"), &d);
}

#[tokio::test(flavor = "multi_thread")]
async fn exact_multiple_of_the_chunk_arrives_identical() {
    let r = Receiver::new("multiplo").await;
    let d = data_dir(3 * CHUNK, 1);
    r.send("exato.bin", &d).await;
    equal(&r.dir().join("exato.bin"), &d);
}

#[tokio::test(flavor = "multi_thread")]
async fn resume_from_aligned_partial_arrives_identical() {
    let r = Receiver::new("alinhado").await;
    let d = data_dir(2 * CHUNK + 100, 2);
    std::fs::write(r.partial("f.bin", &d), &d[..CHUNK]).unwrap();
    r.send("f.bin", &d).await;
    equal(&r.dir().join("f.bin"), &d);
}

#[tokio::test(flavor = "multi_thread")]
async fn offer_of_a_20_gib_file_is_accepted() {
    // Só a oferta: o manifesto de um ficheiro grande tem de caber no pedido.
    let r = Receiver::new("grande").await;
    let me = Identity::generate("emissor");
    let chunks = vec![ChunkHash([7; 32]); 20 * 1024];
    let manifest = Manifest {
        name: "filme.mkv".into(),
        size: chunks.len() as u64 * CHUNK as u64,
        chunk_size: CHUNK as u32,
        root: merkle_root(&chunks),
        chunks,
    };
    let key = TransferKey::generate();
    let sealed = seal_manifest(&key, &serde_json::to_vec(&manifest).unwrap());
    let reply = r.make_offer(&offer(&me, &key, &r.public, sealed)).await;
    assert_eq!(reply.status(), 200, "{}", reply.text().await.unwrap());
}

#[tokio::test(flavor = "multi_thread")]
async fn offer_from_another_version_is_rejected_without_a_card() {
    let r = Receiver::new("versao").await;
    let me = Identity::generate("emissor");
    let key = TransferKey::generate();
    let manifest = Manifest::from_bytes("f.bin", b"ola");
    let sealed = seal_manifest(&key, &serde_json::to_vec(&manifest).unwrap());
    for version in [0, VERSION + 1] {
        let mut o = offer(&me, &key, &r.public, sealed.clone());
        o.version = version;
        let reply = r.make_offer(&o).await;
        assert_eq!(reply.status(), 426);
        // Recusa por código, para cada lado a mostrar na sua língua.
        let body: pombo_correio_net::protocol::RejectionBody = reply.json().await.unwrap();
        assert_eq!(body.code, pombo_correio_net::protocol::Rejection::DifferentVersion);
    }
    let events = r.events.lock().unwrap();
    assert!(!events.iter().any(|e| matches!(e, Event::Offer { .. })));
}

// --- Falhas -----------------------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn partial_with_half_a_chunk_extra_arrives_identical() {
    // O que fica depois de disco cheio ou falta de energia a meio de um bloco.
    let r = Receiver::new("meio").await;
    let d = data_dir(3 * CHUNK, 3);
    std::fs::write(r.partial("f.bin", &d), &d[..CHUNK + CHUNK / 2]).unwrap();
    r.send("f.bin", &d).await;
    equal(&r.dir().join("f.bin"), &d);
}

#[tokio::test(flavor = "multi_thread")]
async fn complete_partial_not_yet_renamed_arrives_identical() {
    let r = Receiver::new("completo").await;
    let d = data_dir(2 * CHUNK + 100, 4);
    std::fs::write(r.partial("f.bin", &d), &d).unwrap();
    r.send("f.bin", &d).await;
    equal(&r.dir().join("f.bin"), &d);
}

#[tokio::test(flavor = "multi_thread")]
async fn complete_partial_of_exact_size_is_published() {
    let r = Receiver::new("completo-exato").await;
    let d = data_dir(2 * CHUNK, 5);
    std::fs::write(r.partial("f.bin", &d), &d).unwrap();
    r.send("f.bin", &d).await;
    equal(&r.dir().join("f.bin"), &d);
}

#[tokio::test(flavor = "multi_thread")]
async fn altered_byte_in_partial_does_not_reach_the_file() {
    let r = Receiver::new("alterado").await;
    let d = data_dir(2 * CHUNK + 100, 6);
    let mut broken = d[..CHUNK].to_vec();
    broken[1000] ^= 1;
    std::fs::write(r.partial("f.bin", &d), broken).unwrap();
    r.send("f.bin", &d).await;
    equal(&r.dir().join("f.bin"), &d);
}

/// Repetir a oferta custa pouco a quem a faz; reler o parcial a cada uma
/// custava muito a quem a recebe.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn repeated_offers_do_not_reread_an_unchanged_partial() {
    let r = Receiver::new("releitura").await;
    let d = data_dir(2 * CHUNK + 100, 31);
    std::fs::write(r.partial("f.bin", &d), &d[..CHUNK]).unwrap();
    // As horas do sistema de ficheiros têm poucos milissegundos de resolução.
    sleep(Duration::from_millis(50)).await;
    for _ in 0..5 {
        assert_eq!(r.have("f.bin", &d).await, 1);
    }
    assert_eq!(r.checks(), 1);
    // E o que se lembra continua a servir para receber o resto.
    r.send("f.bin", &d).await;
    equal(&r.dir().join("f.bin"), &d);
    assert_eq!(r.checks(), 1);
}

/// A hora de alteração repõe-se; a de mudança de estado não.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_partial_altered_with_its_time_restored_is_read_again() {
    let r = Receiver::new("hora").await;
    let d = data_dir(2 * CHUNK + 100, 32);
    let partial = r.partial("f.bin", &d);
    std::fs::write(&partial, &d[..CHUNK]).unwrap();
    sleep(Duration::from_millis(50)).await;
    assert_eq!(r.have("f.bin", &d).await, 1);

    let hour = std::fs::metadata(&partial).unwrap().modified().unwrap();
    sleep(Duration::from_millis(50)).await;
    let mut broken = d[..CHUNK].to_vec();
    broken[1000] ^= 1;
    std::fs::write(&partial, broken).unwrap();
    std::fs::File::options().write(true).open(&partial).unwrap().set_modified(hour).unwrap();

    assert_eq!(r.have("f.bin", &d).await, 0, "aceitou um bloco que já não confere");
    r.send("f.bin", &d).await;
    equal(&r.dir().join("f.bin"), &d);
}

#[tokio::test(flavor = "multi_thread")]
async fn same_name_with_other_content_does_not_erase_the_previous() {
    let r = Receiver::new("nome").await;
    let (a, b) = (data_dir(1000, 7), data_dir(1000, 8));
    r.send("foto.jpg", &a).await;
    r.send("foto.jpg", &b).await;
    let saved: Vec<Vec<u8>> = std::fs::read_dir(r.dir())
        .unwrap()
        .map(|f| std::fs::read(f.unwrap().path()).unwrap())
        .collect();
    assert!(saved.contains(&b), "o segundo não chegou");
    assert!(saved.contains(&a), "o primeiro foi apagado");
    // Repetir um deles não cria um terceiro.
    r.send("foto.jpg", &b).await;
    r.send("foto.jpg", &a).await;
    assert_eq!(std::fs::read_dir(r.dir()).unwrap().count(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn empty_file_arrives() {
    let r = Receiver::new("vazio").await;
    r.send("vazio.txt", &[]).await;
    equal(&r.dir().join("vazio.txt"), &[]);
}

#[tokio::test(flavor = "multi_thread")]
async fn connection_cut_midway_emits_failed() {
    let r = Receiver::new("corte").await;
    let d = data_dir(3 * CHUNK, 9);
    let (target, chunks) = r.propose("f.bin", &d).await;
    let total: usize = chunks.iter().map(Vec::len).sum();
    let mut put = r.open_put(&target, total).await;
    put.write_all(&chunks[0]).await.unwrap();
    // O corte só vale depois de o primeiro bloco estar em disco.
    let partial = r.partial("f.bin", &d);
    timeout(Duration::from_secs(5), async {
        while std::fs::metadata(&partial).map_or(0, |m| m.len()) < CHUNK as u64 {
            sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("o primeiro bloco não chegou ao disco");
    drop(put);
    assert!(r.wait(failed, 5).await, "o cartão ficaria preso em «a passar»");
}

#[tokio::test(flavor = "multi_thread")]
async fn tampered_chunk_emits_failed() {
    let r = Receiver::new("adulterado").await;
    let d = data_dir(CHUNK, 10);
    let (target, mut chunks) = r.propose("f.bin", &d).await;
    *chunks[0].last_mut().unwrap() ^= 1;
    let mut put = r.open_put(&target, chunks[0].len()).await;
    put.write_all(&chunks[0]).await.unwrap();
    let mut reply = [0u8; 12];
    put.read_exact(&mut reply).await.unwrap();
    assert_eq!(&reply, b"HTTP/1.1 400");
    assert!(r.wait(failed, 5).await, "o cartão ficaria preso em «a passar»");
}

#[tokio::test(flavor = "multi_thread")]
async fn two_simultaneous_sends_do_not_corrupt() {
    let r = Receiver::new("duplo").await;
    let d = data_dir(3 * CHUNK, 11);
    let (target, chunks) = r.propose("f.bin", &d).await;
    let total: usize = chunks.iter().map(Vec::len).sum();
    // Os dois abrem com o parcial vazio, por isso ambos passam a verificação.
    let mut a = r.open_put(&target, total).await;
    let mut b = r.open_put(&target, total).await;
    // Um recetor correto recusa logo um deles; continua-se com o outro. Espera-se
    // pela recusa, e não um tempo fixo: com a máquina ocupada chega mais tarde.
    let a_rejected = timeout(Duration::from_secs(5), async {
        tokio::select! { _ = a.readable() => true, _ = b.readable() => false }
    })
    .await
    .expect("nenhuma das duas ligações foi recusada");
    if a_rejected {
        std::mem::swap(&mut a, &mut b);
    }
    a.write_all(&chunks[0]).await.unwrap();
    sleep(Duration::from_millis(200)).await;
    // Um recetor correto recusa o segundo e pode fechar-lhe a ligação.
    let _ = b.write_all(&chunks[0]).await;
    sleep(Duration::from_millis(200)).await;
    a.write_all(&chunks[1]).await.unwrap();
    a.write_all(&chunks[2]).await.unwrap();
    assert!(r.wait(|e| matches!(e, Event::Received { .. }), 5).await);
    equal(&r.dir().join("f.bin"), &d);
}

#[tokio::test(flavor = "multi_thread")]
async fn stalled_sender_frees_the_receiver() {
    let deadlines = Deadlines { inactivity: Duration::from_secs(1), ..Default::default() };
    let r = Receiver::with_deadlines("parado", deadlines).await;
    let d = data_dir(2 * CHUNK, 12);
    let (target, chunks) = r.propose("f.bin", &d).await;
    let mut put = r.open_put(&target, chunks.iter().map(Vec::len).sum()).await;
    put.write_all(&chunks[0]).await.unwrap();
    assert!(r.wait(failed, 5).await, "o recetor esperou para sempre");
    drop(put);
}

fn cancelled(e: &Event) -> bool {
    matches!(e, Event::Cancelled { .. })
}

#[tokio::test(flavor = "multi_thread")]
async fn offer_without_chunks_expires() {
    let deadlines = Deadlines { pending_offer: Duration::from_millis(500), ..Default::default() };
    let r = Receiver::with_deadlines("expira", deadlines).await;
    let (target, chunks) = r.propose("f.bin", &data_dir(100, 13)).await;
    assert!(r.wait(failed, 5).await, "o cartão ficaria à espera para sempre");
    // Chegar tarde já não vale.
    let mut put = r.open_put(&target, chunks[0].len()).await;
    let mut reply = [0u8; 12];
    put.read_exact(&mut reply).await.unwrap();
    assert_eq!(&reply, b"HTTP/1.1 400");
}

/// Manda um aviso de cancelamento; devolve o estado HTTP.
async fn notify(r: &Receiver, id: &str, session: &str, notice: Option<&Cancellation>) -> u16 {
    let request = reqwest::Client::new().post(format!("http://127.0.0.1:{}/cancelar/{id}?sessao={session}", r.port));
    let request = match notice {
        Some(a) => request.json(a),
        None => request,
    };
    request.send().await.unwrap().status().as_u16()
}

#[tokio::test(flavor = "multi_thread")]
async fn only_the_sender_cancels_the_offer_and_by_signing() {
    let r = Receiver::new("pendente").await;
    let sender = Identity::generate("emissor");
    let (target, _) = r.propose_from(&sender, "f.bin", &data_dir(100, 14)).await;
    let id = target.split('/').next().unwrap();
    let session = target.split("sessao=").nth(1).unwrap();

    // Sem assinatura, ou assinado por quem viu o identificador e a sessão.
    assert_ne!(notify(&r, id, session, None).await, 200);
    let intruder = sign_cancellation(&Identity::generate("intruso"), Side::Sending, id, session);
    assert_eq!(notify(&r, id, session, Some(&intruder)).await, 403);
    // Um aviso de quem recebe não serve como se viesse de quem envia.
    let reversed = sign_cancellation(&sender, Side::Reception, id, session);
    assert_eq!(notify(&r, id, session, Some(&reversed)).await, 403);
    // De quem enviou, mas para outra sessão: não há nada a parar.
    let other = sign_cancellation(&sender, Side::Sending, id, "00");
    assert_eq!(notify(&r, id, "00", Some(&other)).await, 200);
    sleep(Duration::from_millis(100)).await;
    assert!(!r.events.lock().unwrap().iter().any(cancelled), "um aviso falso fechou a oferta");

    let right = sign_cancellation(&sender, Side::Sending, id, session);
    assert_eq!(notify(&r, id, session, Some(&right)).await, 200);
    assert!(r.wait(cancelled, 5).await);
}

/// O botão de quem recebe numa oferta que ainda não tem blocos fecha o cartão
/// logo, não só no fim do prazo da oferta (60 s).
#[tokio::test(flavor = "multi_thread")]
async fn the_button_on_a_pending_offer_closes_at_once() {
    let r = Receiver::with("botao-pendente", Deadlines::default(), true).await;
    let (target, chunks) = r.propose_from(&Identity::generate("emissor"), "f.bin", &data_dir(100, 16)).await;
    assert!(r.wait(cancelled, 2).await, "o cartão ficou à espera do prazo");
    // Se o aviso se perdeu, o `PUT` que ainda vier leva 409, que quem envia
    // lê como cancelamento; e o cartão não ganha um segundo «cancelado».
    assert_eq!(send_it(&r, &target, &chunks).await.as_deref(), Some("HTTP/1.1 409"));
    sleep(Duration::from_millis(200)).await;
    assert_eq!(r.events.lock().unwrap().iter().filter(|e| cancelled(e)).count(), 1);
    assert!(!r.dir().join("f.bin").exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_second_offer_during_reception_does_not_spoil_it() {
    let r = Receiver::new("ocupado").await;
    let d = data_dir(2 * CHUNK, 15);
    let (target, chunks) = r.propose("f.bin", &d).await;
    let mut put = r.open_put(&target, chunks.iter().map(Vec::len).sum()).await;
    put.write_all(&chunks[0]).await.unwrap();
    sleep(Duration::from_millis(200)).await;

    let me = Identity::generate("outro");
    let key = TransferKey::generate();
    let manifest = serde_json::to_vec(&Manifest::from_bytes("f.bin", &d)).unwrap();
    let o = offer(&me, &key, &r.public, seal_manifest(&key, &manifest));
    assert_eq!(r.make_offer(&o).await.status(), 423);

    put.write_all(&chunks[1]).await.unwrap();
    assert!(r.wait(|e| matches!(e, Event::Received { .. }), 5).await);
    equal(&r.dir().join("f.bin"), &d);
    assert!(!r.events.lock().unwrap().iter().any(failed));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_larger_file_with_the_same_beginning_does_not_count_as_equal() {
    let r = Receiver::new("principio").await;
    let d = data_dir(1000, 31);
    let largest = [&d[..], b"mais"].concat();
    std::fs::write(r.dir().join("foto.jpg"), &largest).unwrap();
    r.send("foto.jpg", &d).await;
    equal(&r.dir().join("foto.jpg"), &largest);
    equal(&r.dir().join("foto (1).jpg"), &d);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_last_progress_covers_the_whole_file() {
    let r = Receiver::new("progresso").await;
    let d = data_dir(3 * CHUNK + 7, 32);
    r.send("f.bin", &d).await;
    let events = r.events.lock().unwrap();
    let last = events.iter().rev().find_map(|e| match e {
        Event::Progress { done, total, bytes, bytes_per_sec, .. } => {
            Some((*done, *total, *bytes, *bytes_per_sec))
        }
        _ => None,
    });
    let (done, total, bytes, pace) = last.expect("sem progresso");
    assert_eq!((done, total, bytes), (4, 4, d.len() as u64));
    assert!(pace.is_finite() && pace > 0.0, "débito {pace}");
}

#[tokio::test(flavor = "multi_thread")]
async fn wrong_session_does_not_touch_the_offer() {
    let r = Receiver::new("sessao").await;
    let d = data_dir(100, 30);
    let (target, chunks) = r.propose("f.bin", &d).await;
    let fake = target.replace("sessao=", "sessao=00");
    let mut intruder = r.open_put(&fake, chunks[0].len()).await;
    let mut reply = [0u8; 12];
    intruder.read_exact(&mut reply).await.unwrap();
    assert_eq!(&reply, b"HTTP/1.1 423");
    // A oferta continua de pé para quem a fez.
    let mut put = r.open_put(&target, chunks[0].len()).await;
    put.write_all(&chunks[0]).await.unwrap();
    assert!(r.wait(|e| matches!(e, Event::Received { .. }), 5).await);
    equal(&r.dir().join("f.bin"), &d);
}

#[tokio::test(flavor = "multi_thread")]
async fn cancel_by_the_receiver_arrives_as_cancellation_not_failure() {
    let r = Receiver::with("cancela", Deadlines::default(), true).await;
    assert_eq!(r.outcome("f.bin").await.unwrap(), send::Outcome::Cancelled);
    assert!(r.wait(cancelled, 5).await);
}

#[tokio::test(flavor = "multi_thread")]
async fn closed_port_is_explained_in_portuguese() {
    let port = {
        let s = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        s.local_addr().unwrap().port()
    };
    let mut r = Receiver::new("fechada").await;
    r.port = port;
    let error = r.outcome("f.bin").await.unwrap_err();
    assert!(error.to_string().contains("não consegui falar com o destino"), "{error}");
}

#[tokio::test(flavor = "multi_thread")]
async fn cancel_with_a_stuck_destination_does_not_wait_for_the_deadline() {
    let addr = destination_that_stalls(64 * CHUNK).await;
    let source_path = Path::new(env!("CARGO_TARGET_TMPDIR")).join("falhas-encravado.bin");
    std::fs::write(&source_path, vec![1u8; 64 * CHUNK]).unwrap();
    let cancel = no_cancellation();
    let trigger = cancel.clone();
    tokio::spawn(async move {
        sleep(Duration::from_millis(500)).await;
        trigger.store(true, std::sync::atomic::Ordering::Relaxed);
    });
    let me = Identity::generate("emissor");
    let source = PathSource(source_path.clone());
    let metrics = Metrics::off();
    let outgoing = send::send_source_with_deadlines(
        &me,
        &source,
        addr,
        pombo_correio_net::silence(),
        cancel,
        &metrics,
        0,
        &|_| Ok(()),
        Deadlines { reply: Duration::from_secs(1), ..Default::default() },
    );
    let outcome = timeout(Duration::from_secs(10), outgoing).await;
    let _ = std::fs::remove_file(&source_path);
    assert_eq!(outcome.expect("ficou preso").unwrap(), send::Outcome::Cancelled);
}

/// Envia `tamanho` bytes a `addr` com prazos curtos, e diz o que se viu.
async fn short_send(name: &str, addr: std::net::SocketAddr, size: usize) -> (bool, Vec<Event>) {
    let source_path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("falhas-{name}.bin"));
    std::fs::write(&source_path, vec![1u8; size]).unwrap();
    let seen_devices: Arc<Mutex<Vec<Event>>> = Default::default();
    let guard = seen_devices.clone();
    let me = Identity::generate("emissor");
    let source = PathSource(source_path.clone());
    let metrics = Metrics::off();
    let outgoing = send::send_source_with_deadlines(
        &me,
        &source,
        addr,
        Arc::new(move |e| guard.lock().unwrap().push(e)),
        no_cancellation(),
        &metrics,
        0,
        &|_| Ok(()),
        Deadlines {
            reply: Duration::from_secs(1),
            inactivity: Duration::from_millis(500),
            ..Default::default()
        },
    );
    let finished = timeout(Duration::from_secs(10), outgoing).await.is_ok();
    let _ = std::fs::remove_file(&source_path);
    let seen_devices = seen_devices.lock().unwrap().clone();
    (finished, seen_devices)
}

#[tokio::test(flavor = "multi_thread")]
async fn silent_destination_does_not_hold_the_sender() {
    // Aceita a ligação e nunca responde.
    let tcp_listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let addr = tcp_listener.local_addr().unwrap();
    tokio::spawn(async move {
        let _opened = tcp_listener.accept().await;
        sleep(Duration::from_secs(600)).await;
    });
    let (finished, _) = short_send("mudo", addr, 1).await;
    assert!(finished, "quem envia ficou preso");
}

/// Um destino que aceita a oferta e depois ignora os blocos. Aceita com a raiz
/// certa — a de um ficheiro de `tamanho` bytes a 1, o que os testes enviam —,
/// senão quem envia recusa o `Aceite` antes de mandar o que quer que seja.
async fn destination_that_stalls(size: usize) -> std::net::SocketAddr {
    let public = Identity::generate("encravado").public();
    let id = hex::encode(Manifest::from_bytes("f", &vec![1u8; size]).root);
    let app = Router::new()
        .route("/identidade", get(move || async move { Json(public) }))
        .route(
            "/transferencia",
            post(move || async move { Json(Acceptance { version: VERSION, id, have: 0, session: "ab".into() }) })
            .layer(DefaultBodyLimit::disable()),
        )
        .route(
            "/transferencia/{id}/blocos",
            put(|body: Body| async move {
                sleep(Duration::from_secs(600)).await;
                drop(body);
            }),
        );
    let tcp_listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let addr = tcp_listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(tcp_listener, app).await });
    addr
}

#[tokio::test(flavor = "multi_thread")]
async fn destination_that_stops_reading_or_answering_ends_in_failed() {
    // Pequeno: sai tudo e a resposta não vem. Grande: encrava a meio.
    for (name, size) in [("sem-resposta", 100), ("sem-ler", 64 * CHUNK)] {
        let start = std::time::Instant::now();
        let (finished, seen_devices) = short_send(name, destination_that_stalls(size).await, size).await;
        assert!(finished, "{name}: quem envia ficou preso");
        // Quem envia aguenta o dobro do prazo de quem recebe (aqui 500 ms), para
        // a explicação do outro lado chegar primeiro.
        assert!(start.elapsed() >= Duration::from_millis(950), "{name}: desistiu cedo demais");
        assert!(seen_devices.iter().any(failed), "{name}: sem evento de falha");
    }
}

// --- O parcial muda debaixo dos pés do recetor ------------------------------

/// Manda os blocos de uma só vez e devolve a linha de estado da resposta, se
/// chegar: o recetor recusa sem ler o corpo, e no Windows isso corta a ligação
/// antes de a resposta se ler.
async fn send_it(r: &Receiver, target: &str, chunks: &[Vec<u8>]) -> Option<String> {
    let body = chunks.concat();
    let mut put = r.open_put(target, body.len()).await;
    // O recetor pode recusar e fechar antes de o corpo sair todo.
    let _ = put.write_all(&body).await;
    let mut state = [0u8; 12];
    put.read_exact(&mut state).await.ok()?;
    Some(String::from_utf8_lossy(&state).into_owned())
}

/// Há um bloco bom em disco, a oferta conta com ele, e `estraga` mexe no
/// parcial antes de chegarem os restantes. Nada pode ser publicado.
async fn partial_touched_after_the_offer(name: &str, breaks: impl Fn(&Path)) {
    let r = Receiver::new(name).await;
    let d = data_dir(3 * CHUNK + 100, 31);
    let partial = r.partial("f.bin", &d);
    std::fs::write(&partial, &d[..CHUNK]).unwrap();
    let (target, chunks) = r.propose("f.bin", &d).await;
    assert!(target.contains("de=1&"), "a oferta devia contar com o bloco em disco");
    // Para a data de alteração poder mudar em qualquer sistema de ficheiros.
    sleep(Duration::from_millis(50)).await;
    breaks(&partial);
    if let Some(state) = send_it(&r, &target, &chunks[1..]).await {
        assert_eq!(state, "HTTP/1.1 400");
    }
    assert!(r.wait(failed, 5).await);
    assert!(!r.dir().join("f.bin").exists(), "publicou um ficheiro errado");
}

#[tokio::test(flavor = "multi_thread")]
async fn partial_deleted_after_the_offer_is_not_published() {
    partial_touched_after_the_offer("apagado", |p| std::fs::remove_file(p).unwrap()).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn partial_rewritten_after_the_offer_is_not_published() {
    partial_touched_after_the_offer("reescrito", |p| std::fs::write(p, vec![0u8; CHUNK]).unwrap()).await;
}

/// Troca o parcial por outro ficheiro, de `tamanho` bytes, já com blocos a
/// chegar.
async fn partial_swapped_during_reception(name: &str, size: usize) {
    let r = Receiver::new(name).await;
    let d = data_dir(3 * CHUNK, 32);
    let (target, chunks) = r.propose("f.bin", &d).await;
    let mut put = r.open_put(&target, chunks.iter().map(Vec::len).sum()).await;
    put.write_all(&chunks[0]).await.unwrap();
    let partial = r.partial("f.bin", &d);
    timeout(Duration::from_secs(5), async {
        while std::fs::metadata(&partial).map_or(0, |m| m.len()) < CHUNK as u64 {
            sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("o primeiro bloco não chegou ao disco");
    std::fs::rename(&partial, r.root.join("levado")).unwrap();
    std::fs::write(&partial, vec![0u8; size]).unwrap();
    put.write_all(&chunks[1]).await.unwrap();
    put.write_all(&chunks[2]).await.unwrap();
    assert!(r.wait(failed, 5).await, "deu por recebido um ficheiro que não é o que escreveu");
    assert!(!r.dir().join("f.bin").exists(), "publicou um ficheiro errado");
}

#[tokio::test(flavor = "multi_thread")]
async fn partial_swapped_midway_for_a_shorter_one_is_not_published() {
    partial_swapped_during_reception("trocado-curto", CHUNK).await;
}

// No Windows só o tamanho denuncia a troca.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn partial_swapped_midway_for_one_of_the_same_size_is_not_published() {
    partial_swapped_during_reception("trocado-igual", 3 * CHUNK).await;
}

/// Quem envia escolhe o nome, e pode escolher o de um parcial: o seu (o
/// ficheiro era apagado e dado por recebido) ou o de outra transferência.
#[tokio::test(flavor = "multi_thread")]
async fn a_partials_name_is_not_a_received_file_name() {
    let r = Receiver::new("nome-parcial").await;
    let d = data_dir(CHUNK + 100, 33);
    let own = r.partial("", &d);
    let name = own.file_name().unwrap().to_str().unwrap().to_string();
    r.send(&name, &d).await;
    assert!(!own.exists(), "ficou um ficheiro com nome de parcial");
    equal(&r.dir().join(format!("{name}_")), &d);
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn symlink_in_place_of_the_partial_does_not_touch_the_target() {
    let r = Receiver::new("ligacao").await;
    let d = data_dir(CHUNK + 100, 34);
    let foreign = r.root.join("alheio");
    std::fs::write(&foreign, b"nao mexer").unwrap();
    std::os::unix::fs::symlink(&foreign, r.partial("f.bin", &d)).unwrap();
    r.send("f.bin", &d).await;
    equal(&foreign, b"nao mexer");
    equal(&r.dir().join("f.bin"), &d);
}

/// Abre uma vez (para o manifesto) e falha quando se vai enviar.
struct OpensOnce(PathBuf, std::sync::atomic::AtomicBool);

impl pombo_correio_net::Source for OpensOnce {
    fn name(&self) -> String {
        "some.bin".into()
    }
    fn open(&self) -> std::io::Result<std::fs::File> {
        if self.1.swap(true, std::sync::atomic::Ordering::Relaxed) {
            return Err(std::io::ErrorKind::NotFound.into());
        }
        std::fs::File::open(&self.0)
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn file_that_vanishes_before_leaving_does_not_leave_the_send_open() {
    let r = Receiver::new("some").await;
    let source_path = r.root.join("some.bin");
    std::fs::write(&source_path, [1u8; 100]).unwrap();
    let seen_devices: Arc<Mutex<Vec<Event>>> = Default::default();
    let guard = seen_devices.clone();
    let outcome = send::send_source(
        &Identity::generate("emissor"),
        &OpensOnce(source_path, Default::default()),
        ([127, 0, 0, 1], r.port).into(),
        Arc::new(move |e| guard.lock().unwrap().push(e)),
        no_cancellation(),
        &Metrics::off(),
        0,
        &|_| Ok(()),
    )
    .await;
    assert!(outcome.is_err());
    // Um cartão aberto pela oferta tinha de ser fechado; sem oferta não há cartão.
    let seen_devices = seen_devices.lock().unwrap();
    assert!(!seen_devices.iter().any(|e| matches!(e, Event::Offer { .. })), "ficou um envio «a passar»");
}

#[tokio::test(flavor = "multi_thread")]
async fn offers_without_chunks_have_a_limit() {
    let r = Receiver::new("limite").await;
    let me = Identity::generate("emissor");
    let make_offer = async |n: u64| {
        let manifest = Manifest::from_bytes("f.bin", &data_dir(64, 1001 + 2 * n)); // sementes ímpares: dados diferentes
        let key = TransferKey::generate();
        let sealed = seal_manifest(&key, &serde_json::to_vec(&manifest).unwrap());
        r.make_offer(&offer(&me, &key, &r.public, sealed)).await.status().as_u16()
    };
    for n in 0..32 {
        assert_eq!(make_offer(n).await, 200, "oferta {n}");
    }
    assert_eq!(make_offer(32).await, 503);
    // Repetir uma que já está à espera não conta como nova.
    assert_eq!(make_offer(0).await, 200);
}
