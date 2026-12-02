//! Destino confirmado: quem envia só cifra para um destino cujo número de
//! segurança foi comparado. Em loopback.

use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};

use pombo_correio_core::identity::{Identity, PublicIdentity};
use pombo_correio_rede::{
    Evento, Metricas,
    destinos::{Destinos, PorConfirmar},
    enviar, receber, sem_cancelamento,
};

/// Os testes de transferência não são sobre aceitação: aceita-se toda a gente.
fn aceita_todos() -> receber::Porteiro {
    Arc::new(|_| Ok(pombo_correio_rede::aceites::Entrada::Aceite { nome_anterior: None }))
}

struct Recetor {
    raiz: PathBuf,
    porta: u16,
    publica: PublicIdentity,
    eventos: Arc<Mutex<Vec<Evento>>>,
}

impl Drop for Recetor {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.raiz);
    }
}

impl Recetor {
    async fn novo(nome: &str, rotulo: &str) -> Self {
        let raiz = Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("destino-{nome}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&raiz);
        std::fs::create_dir_all(raiz.join("recebidos")).unwrap();
        let eu = Identity::generate(rotulo);
        let publica = eu.public();
        let eventos: Arc<Mutex<Vec<Evento>>> = Default::default();
        let guarda = eventos.clone();
        let porta = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap().local_addr().unwrap().port();
        tokio::spawn(receber::servir(
            eu,
            raiz.join("recebidos"),
            aceita_todos(),
            porta,
            Arc::new(move |e| guarda.lock().unwrap().push(e)),
            Default::default(),
            Metricas::desligada(),
        ));
        for _ in 0..100 {
            if eventos.lock().unwrap().iter().any(|e| matches!(e, Evento::AEscutar { .. })) {
                return Self { raiz, porta, publica, eventos };
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("o recetor não arrancou");
    }

    /// Não viu oferta nenhuma nem guardou nada.
    fn intocado(&self) -> bool {
        !self.eventos.lock().unwrap().iter().any(|e| matches!(e, Evento::Oferta { .. }))
            && std::fs::read_dir(self.raiz.join("recebidos")).unwrap().next().is_none()
    }
}

async fn enviar_para(r: &Recetor, origem: &Path, destinos: &Destinos, confirmar: Option<&str>) -> anyhow::Result<enviar::Desfecho> {
    enviar::enviar(
        &Identity::generate("emissor"),
        origem,
        ([127, 0, 0, 1], r.porta).into(),
        pombo_correio_rede::silencio(),
        sem_cancelamento(),
        &Metricas::desligada(),
        0,
        &|quem| destinos.conferir(quem, confirmar),
    )
    .await
}

fn por_confirmar(r: anyhow::Result<enviar::Desfecho>) -> PorConfirmar {
    r.expect_err("devia parar antes de enviar").downcast::<PorConfirmar>().expect("devia pedir confirmação")
}

#[tokio::test(flavor = "multi_thread")]
async fn destino_desconhecido_nao_recebe_nada_ate_ser_confirmado() {
    let r = Recetor::novo("novo", "Tablet").await;
    let origem = r.raiz.join("origem.bin");
    std::fs::write(&origem, [5u8; 1000]).unwrap();
    let destinos = Destinos::em_memoria();

    let p = por_confirmar(enviar_para(&r, &origem, &destinos, None).await);
    assert_eq!(p.quem, r.publica);
    assert!(!p.mudou);
    assert!(r.intocado(), "o destino por confirmar recebeu uma oferta");

    // Com o número de outro aparelho continua parado.
    let outro = Identity::generate("Outro").public().safety_number();
    por_confirmar(enviar_para(&r, &origem, &destinos, Some(&outro)).await);
    assert!(r.intocado());

    // Com o número dele, envia; daí em diante já não o pede.
    let numero = r.publica.safety_number();
    assert_eq!(enviar_para(&r, &origem, &destinos, Some(&numero)).await.unwrap(), enviar::Desfecho::Enviado);
    assert_eq!(enviar_para(&r, &origem, &destinos, None).await.unwrap(), enviar::Desfecho::Enviado);
}

#[tokio::test(flavor = "multi_thread")]
async fn outro_aparelho_com_o_mesmo_nome_nao_herda_a_confirmacao() {
    let verdadeiro = Recetor::novo("verdadeiro", "PC").await;
    let origem = verdadeiro.raiz.join("origem.bin");
    std::fs::write(&origem, [6u8; 1000]).unwrap();
    let destinos = Destinos::em_memoria();
    let numero = verdadeiro.publica.safety_number();
    enviar_para(&verdadeiro, &origem, &destinos, Some(&numero)).await.unwrap();

    // Um impostor com o mesmo nome, ou a app reinstalada: aviso, e nada sai.
    let impostor = Recetor::novo("impostor", "PC").await;
    let p = por_confirmar(enviar_para(&impostor, &origem, &destinos, None).await);
    assert!(p.mudou);
    assert!(impostor.intocado(), "o impostor recebeu uma oferta");
    // Nem com o número do verdadeiro, que é o que alguém distraído repetiria.
    por_confirmar(enviar_para(&impostor, &origem, &destinos, Some(&numero)).await);
    assert!(impostor.intocado());
}

/// Conta as vezes que o ficheiro foi aberto.
struct Contada(PathBuf, Arc<std::sync::atomic::AtomicUsize>);

impl pombo_correio_rede::Fonte for Contada {
    fn nome(&self) -> String {
        "contada.bin".into()
    }
    fn abrir(&self) -> std::io::Result<std::fs::File> {
        self.1.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        std::fs::File::open(&self.0)
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn o_ficheiro_so_se_le_depois_de_o_destino_passar() {
    let r = Recetor::novo("leitura", "Tablet").await;
    let origem = r.raiz.join("origem.bin");
    std::fs::write(&origem, [7u8; 1000]).unwrap();
    let aberturas: Arc<std::sync::atomic::AtomicUsize> = Default::default();
    let destinos = Destinos::em_memoria();
    let envio = enviar::enviar_fonte(
        &Identity::generate("emissor"),
        &Contada(origem, aberturas.clone()),
        ([127, 0, 0, 1], r.porta).into(),
        pombo_correio_rede::silencio(),
        sem_cancelamento(),
        &Metricas::desligada(),
        0,
        &|quem| destinos.conferir(quem, None),
    )
    .await;
    por_confirmar(envio);
    // Num ficheiro grande, lê-lo antes atrasava o cartão de confirmação.
    assert_eq!(aberturas.load(std::sync::atomic::Ordering::Relaxed), 0);
}
