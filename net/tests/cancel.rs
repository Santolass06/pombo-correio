//! Cancelar um envio a meio, e o que fica depois.
//!
//! O que importa provar: cancelar pára mesmo, é reportado como cancelamento e
//! não como falha, e o que já passou fica em disco — retomar tem de continuar a
//! valer.

use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering::Relaxed},
};
use std::time::Duration;

use pombo_correio_core::identity::Identity;
use pombo_correio_net::{Event, Metrics, receive, send};

/// Diretório temporário que se limpa sozinho.
/// Os testes de transferência não são sobre aceitação: aceita-se toda a gente.
fn accept_all() -> receive::Gatekeeper {
    Arc::new(|_| Ok(pombo_correio_net::trusted::Admission::Acceptance { previous_name: None }))
}

struct Temp(std::path::PathBuf);
impl Temp {
    fn new(n: &str) -> Self {
        let d = std::env::temp_dir().join(format!("pombo-cancel-{n}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        Self(d)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Recolhe os eventos por tipo, para o teste os poder interrogar.
#[derive(Default)]
struct Log {
    kinds: Mutex<Vec<String>>,
}
impl Log {
    fn listener(self: &Arc<Self>) -> pombo_correio_net::Listener {
        let me = self.clone();
        Arc::new(move |e: Event| {
            if let Event::Failed { error, .. } = &e {
                me.kinds.lock().unwrap().push(format!("falhou: {error}"));
            }
            let name = match e {
                Event::Listening { .. } => "a_escutar",
                Event::Offer { .. } => "oferta",
                Event::NotYetAccepted { .. } => "por_aceitar",
                Event::Destination { .. } => "destino",
                Event::Progress { .. } => "progresso",
                Event::Received { .. } => "recebido",
                Event::Sent { .. } => "enviado",
                Event::Cancelled { .. } => "cancelado",
                Event::Failed { .. } => "falhou",
                Event::Invitation(_) => "convite",
            };
            me.kinds.lock().unwrap().push(name.into());
        })
    }
    fn saw(&self, kind: &str) -> bool {
        self.kinds.lock().unwrap().iter().any(|t| t == kind)
    }
}

// Várias threads, e mais do que as mínimas: emissor e recetor partilham aqui um
// runtime (na vida real são máquinas separadas, com cores próprios), e a
// transferência satura-o com criptografia. Sem folga, a vigia e o handler do
// /cancelar ficavam esfomeados e o aviso chegava tarde — contenção que só
// existe no teste.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn cancel_stops_and_keeps_what_already_arrived() {
    let dir = Temp::new("meio");
    let receiver = Identity::generate("recetor");
    let reg_r = Arc::new(Log::default());
    let reg_e = Arc::new(Log::default());

    // Servidor numa porta escolhida pelo sistema.
    let tcp_listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let port = tcp_listener.local_addr().unwrap().port();
    drop(tcp_listener);

    let destination_dir = dir.0.join("recebidos");
    let listener_r = reg_r.listener();
    tokio::spawn(async move {
        let _ = receive::serve(
            receiver,
            destination_dir,
            accept_all(),
            port,
            listener_r,
            Default::default(),
            pombo_correio_net::Metrics::off(),
        )
        .await;
    });
    tokio::time::sleep(Duration::from_millis(300)).await;

    // Grande o suficiente para durar bem mais do que a reação ao primeiro bloco
    // — senão, em loopback, acabava antes.
    let source_path = dir.0.join("grande.bin");
    std::fs::write(&source_path, vec![7u8; 150_000_000]).unwrap();

    let sender = Identity::generate("emissor");
    let cancel = Arc::new(AtomicBool::new(false));

    // Dispara o cancelamento assim que o primeiro bloco está em disco do outro
    // lado. Um prazo fixo não chegava: com a máquina ocupada disparava antes de
    // haver envio, e aí não há parcial nenhum para guardar.
    let trigger = cancel.clone();
    let received = dir.0.join("recebidos");
    tokio::spawn(async move {
        loop {
            let already_passed = std::fs::read_dir(&received).is_ok_and(|d| {
                // Pergunta-se ao próprio ficheiro: no Windows, o tamanho que a
                // listagem da pasta traz atrasa-se enquanto ele está aberto.
                d.filter_map(Result::ok)
                    .any(|e| std::fs::metadata(e.path()).is_ok_and(|m| m.len() >= 1 << 20))
            });
            if already_passed {
                break;
            }
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        trigger.store(true, Relaxed);
    });

    let addr = format!("127.0.0.1:{port}").parse().unwrap();
    send::send(&sender, &source_path, addr, reg_e.listener(), cancel, &Metrics::off(), 0, &|_| Ok(()))
        .await
        .unwrap();

    // Foi reportado como cancelamento, e não como falha nem como sucesso.
    assert!(reg_e.saw("cancelado"), "não reportou cancelamento");
    assert!(!reg_e.saw("enviado"), "reportou envio completo apesar do cancelamento");
    assert!(!reg_e.saw("falhou"), "reportou falha em vez de cancelamento");

    // O ficheiro final não existe — foi interrompido — mas o parcial ficou, o
    // que é o que torna a retoma possível.
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(
        !dir.0.join("recebidos/grande.bin").exists(),
        "o ficheiro apareceu completo apesar de cancelado"
    );
    let has_partial = std::fs::read_dir(dir.0.join("recebidos"))
        .map(|d| d.filter_map(Result::ok).any(|e| e.path().extension().is_some_and(|x| x == "parcial")))
        .unwrap_or(false);
    assert!(has_partial, "não guardou o que já tinha passado — retomar deixa de valer");

    // E — o buraco que faltava — quem RECEBE deu por isso. O aviso do emissor
    // chegou-lhe por uma ligação nova enquanto ele ainda esperava pelo fluxo, e
    // mostra cancelamento em vez de uma falha por truncagem. É este o sentido
    // que estava partido: o emissor cancelava, o recetor continuava a receber.
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(
        reg_r.saw("cancelado"),
        "quem recebe não deu por o cancelamento do emissor — continuou a receber"
    );
    assert!(!reg_r.saw("recebido"), "quem recebe deu o ficheiro por completo apesar do cancelamento");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cancel_on_the_receiver_stops_the_sender() {
    // O buraco encontrado a testar na placa ARM: cancelar do lado de quem recebe não
    // parava quem enviava. Agora o recetor regista um sinal por transferência,
    // e accioná-lo fecha a ligação, o que faz o envio terminar.
    let dir = Temp::new("recetor");
    let receiver = Identity::generate("recetor");
    let reg_e = Arc::new(Log::default());

    // Registo de canceláveis partilhado com o servidor, como faz a app.
    let cancellables: pombo_correio_net::Cancellables = Default::default();

    let tcp_listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let port = tcp_listener.local_addr().unwrap().port();
    drop(tcp_listener);

    let dd = dir.0.join("recebidos");
    // Assim que a transferência aparece, aciona o cancelamento — é o que o
    // botão da app faz, pelo identificador.
    let button = cancellables.clone();
    let listener: pombo_correio_net::Listener = Arc::new(move |e: Event| {
        if let Event::Offer { id, .. } = &e {
            button.cancel_reception(id);
        }
    });
    let canc_server = cancellables.clone();
    tokio::spawn(async move {
        let _ = receive::serve(
            receiver,
            dd,
            accept_all(),
            port,
            listener,
            canc_server,
            Metrics::off(),
        )
        .await;
    });
    tokio::time::sleep(Duration::from_millis(300)).await;

    // Grande o suficiente para a transferência durar bem mais do que a latência
    // do cancelamento — senão, em loopback, acabava antes de o vigia disparar.
    let source_path = dir.0.join("grande.bin");
    std::fs::write(&source_path, vec![3u8; 200_000_000]).unwrap();


    let addr = format!("127.0.0.1:{port}").parse().unwrap();
    // O envio tem de TERMINAR — é o que falhava, ficava preso a comunicar.
    let r = tokio::time::timeout(
        Duration::from_secs(10),
        send::send(&Identity::generate("e"), &source_path, addr, reg_e.listener(), Default::default(), &Metrics::off(), 0, &|_| Ok(())),
    )
    .await;
    assert!(r.is_ok(), "o envio não terminou — ficou preso apesar do cancelamento no recetor");

    // O importante: não ficou preso (já provado pelo timeout) e não reportou
    // sucesso. Quem envia chega a um estado terminal — cancelado, se o 409 do
    // recetor lhe chegou, ou falhou, se a ligação caiu antes (o comum a meio de
    // um upload grande). Ambos são aceitáveis; ficar pendurado ou dar por
    // enviado não são.
    assert!(!reg_e.saw("enviado"), "reportou envio completo apesar de cancelado no recetor");
    assert!(
        reg_e.saw("cancelado") || reg_e.saw("falhou"),
        "quem envia não chegou a nenhum estado terminal"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn cancel_reaches_both_sides_through_the_channel() {
    // O cenário que o utilizador descreveu: cancelar num lado não aparecia no
    // outro, porque o aviso ia pela ligação da transferência, que estava a ser
    // cortada. Agora quem cancela abre uma ligação NOVA ao servidor do outro
    // (/cancelar). Aqui os dois lados correm servidor, como a app: A envia para
    // B, B cancela, e A tem de dar por isso.
    let dir = Temp::new("canal");

    // Servidor de B (quem recebe).
    let b = Identity::generate("B");
    let canc_b: pombo_correio_net::Cancellables = Default::default();
    let tcp_listener_b = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let port_b = tcp_listener_b.local_addr().unwrap().port();
    drop(tcp_listener_b);
    let dd_b = dir.0.join("b/recebidos");
    let canc_b_srv = canc_b.clone();
    // B cancela assim que vê a transferência.
    let button_b = canc_b.clone();
    let listener_b: pombo_correio_net::Listener = Arc::new(move |e: Event| {
        if let Event::Offer { id, .. } = &e {
            button_b.cancel_reception(id);
        }
    });
    tokio::spawn(async move {
        let _ = receive::serve(b, dd_b, accept_all(), port_b, listener_b, canc_b_srv, Metrics::off()).await;
    });

    // Servidor de A (quem envia — mas também corre servidor, para poder ser
    // avisado). O registo partilhado liga o /cancelar recebido ao token do
    // envio, tal como na app.
    let a = Identity::generate("A");
    let canc_a: pombo_correio_net::Cancellables = Default::default();
    let tcp_listener_a = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let port_a = tcp_listener_a.local_addr().unwrap().port();
    drop(tcp_listener_a);
    let dd_a = dir.0.join("a/recebidos");
    let canc_a_srv = canc_a.clone();
    tokio::spawn(async move {
        let _ = receive::serve(a, dd_a, accept_all(), port_a, pombo_correio_net::silence(), canc_a_srv, Metrics::off()).await;
    });
    tokio::time::sleep(Duration::from_millis(400)).await;

    let source_path = dir.0.join("grande.bin");
    std::fs::write(&source_path, vec![9u8; 200_000_000]).unwrap();

    // Ouvinte de A que, como a app, inscreve o envio no registo de A.
    let reg_a = Arc::new(Log::default());
    let token_a = Arc::new(AtomicBool::new(false));
    let listener_a = canc_a.follow_send(token_a.clone(), reg_a.listener());

    let addr_b = format!("127.0.0.1:{port_b}").parse().unwrap();
    let a_id = Identity::generate("A-envio");
    // A envia para B, anunciando a SUA porta de servidor para B a poder avisar.
    let r = tokio::time::timeout(
        Duration::from_secs(15),
        send::send(&a_id, &source_path, addr_b, listener_a, token_a, &Metrics::off(), port_a, &|_| Ok(())),
    )
    .await;
    assert!(r.is_ok(), "o envio ficou preso");

    // O essencial: A soube que foi cancelado — pelo canal à parte, não pela
    // ligação cortada. É exatamente o que faltava.
    assert!(reg_a.saw("cancelado"), "quem envia não deu por o cancelamento do outro lado: {:?}", reg_a.kinds.lock().unwrap());
    assert!(!reg_a.saw("enviado"), "quem envia deu por concluído apesar de cancelado");
}

#[tokio::test]
async fn cancel_before_start_does_not_crash() {
    // Cancelar com o sinal já ligado não deve estoirar nem enviar nada.
    let dir = Temp::new("cedo");
    let receiver = Identity::generate("r");
    let reg = Arc::new(Log::default());

    let tcp_listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let port = tcp_listener.local_addr().unwrap().port();
    drop(tcp_listener);
    let dd = dir.0.join("recebidos");
    tokio::spawn(async move {
        let _ = receive::serve(
            receiver,
            dd,
            accept_all(),
            port,
            pombo_correio_net::silence(),
            Default::default(),
            Metrics::off(),
        )
        .await;
    });
    tokio::time::sleep(Duration::from_millis(300)).await;

    let source_path = dir.0.join("f.bin");
    std::fs::write(&source_path, vec![7u8; 5_000_000]).unwrap();

    let addr = format!("127.0.0.1:{port}").parse().unwrap();
    let already = Arc::new(AtomicBool::new(true));
    send::send(&Identity::generate("e"), &source_path, addr, reg.listener(), already, &Metrics::off(), 0, &|_| Ok(()))
        .await
        .unwrap();

    assert!(reg.saw("cancelado"));
    assert!(!reg.saw("enviado"));
    // Parou no resumo do ficheiro: a oferta nem saiu.
    assert!(!reg.saw("oferta"), "a oferta saiu depois de cancelar");
}
