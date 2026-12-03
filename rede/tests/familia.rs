//! A lista da família nas duas portas: um membro passa sem pergunta, um
//! revogado nunca, mesmo aceite ou confirmado à mão. Em loopback.

use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};

use pombo_correio_core::{
    familia::{Acao, ChaveDeFamilia, Lista},
    identity::{Identity, PublicIdentity},
};
use pombo_correio_rede::{
    Evento, Metricas,
    aceites::Aceites,
    destinos::{Destinos, Revogado},
    enviar::{self, PorAceitar},
    familia::Familia,
    receber, sem_cancelamento,
};

/// Uma família com um administrador.
struct Casa {
    admin: ChaveDeFamilia,
    lista: Lista,
}

impl Casa {
    fn nova() -> Self {
        let raiz = ChaveDeFamilia::gerar();
        let admin = ChaveDeFamilia::gerar();
        let mut lista = Lista::nova(raiz.publica());
        lista
            .assinar(
                &raiz,
                Acao::Nomear {
                    admin: admin.publica(),
                    nome: "A".into(),
                    aparelho: None,
                },
                0,
            )
            .unwrap();
        Self { admin, lista }
    }

    fn inscrever(&mut self, quem: &PublicIdentity) {
        let acao = Acao::Inscrever { impressao: quem.fingerprint(), nome: quem.label.clone() };
        self.lista.assinar(&self.admin, acao, 0).unwrap();
    }

    fn revogar(&mut self, quem: &PublicIdentity) {
        let acao = Acao::Revogar { impressao: quem.fingerprint(), nome: quem.label.clone() };
        self.lista.assinar(&self.admin, acao, 0).unwrap();
    }

    fn familia(&self) -> Arc<Familia> {
        let f = Familia::nenhuma();
        f.seguir(self.lista.clone()).unwrap();
        Arc::new(f)
    }
}

struct Recetor {
    raiz: PathBuf,
    porta: u16,
    eu: PublicIdentity,
    eventos: Arc<Mutex<Vec<Evento>>>,
}

impl Drop for Recetor {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.raiz);
    }
}

impl Recetor {
    async fn novo(nome: &str, eu: Identity, aceites: Aceites) -> Self {
        let raiz = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("familia-{nome}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&raiz);
        std::fs::create_dir_all(&raiz).unwrap();
        let aceites = Arc::new(aceites);
        let eventos: Arc<Mutex<Vec<Evento>>> = Default::default();
        let guarda = eventos.clone();
        let porta = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap().local_addr().unwrap().port();
        let publica = eu.public();
        tokio::spawn(receber::servir(
            eu,
            raiz.join("recebidos"),
            Arc::new(move |quem| aceites.entrada(quem)),
            porta,
            Arc::new(move |e| guarda.lock().unwrap().push(e)),
            Default::default(),
            Metricas::desligada(),
        ));
        for _ in 0..100 {
            if eventos.lock().unwrap().iter().any(|e| matches!(e, Evento::AEscutar { .. })) {
                return Self { raiz, porta, eu: publica, eventos };
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("o recetor não arrancou");
    }

    fn houve_pedido(&self) -> bool {
        self.eventos.lock().unwrap().iter().any(|e| matches!(e, Evento::PorAceitar { .. }))
    }

    fn recebidos(&self) -> usize {
        std::fs::read_dir(self.raiz.join("recebidos")).map_or(0, |d| d.count())
    }
}

async fn enviar_de(
    eu: &Identity,
    r: &Recetor,
    destinos: &Destinos,
    confirmar: Option<&str>,
) -> anyhow::Result<enviar::Desfecho> {
    let origem = r.raiz.join(format!("de-{}.bin", eu.label));
    std::fs::write(&origem, [5u8; 500]).unwrap();
    enviar::enviar(
        eu,
        &origem,
        ([127, 0, 0, 1], r.porta).into(),
        pombo_correio_rede::silencio(),
        sem_cancelamento(),
        &Metricas::desligada(),
        0,
        &|quem| destinos.conferir(quem, confirmar),
    )
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn um_membro_passa_sem_pergunta_nem_comparacao() {
    let mut casa = Casa::nova();
    let (telemovel, tablet) = (Identity::generate("Telemóvel"), Identity::generate("Tablet"));
    casa.inscrever(&telemovel.public());
    casa.inscrever(&tablet.public());

    let r = Recetor::novo("membro", tablet, Aceites::em_memoria().com_familia(casa.familia())).await;
    // Quem envia não confirmou o tablet à mão; quem recebe não aceitou o telemóvel.
    let destinos = Destinos::em_memoria().com_familia(casa.familia());
    assert_eq!(enviar_de(&telemovel, &r, &destinos, None).await.unwrap(), enviar::Desfecho::Enviado);
    assert!(!r.houve_pedido());
    assert_eq!(r.recebidos(), 1);

    // Quem não está na lista continua a ser perguntado.
    let visita = Identity::generate("Visita");
    let erro = enviar_de(&visita, &r, &Destinos::em_memoria(), Some(&r.eu.safety_number())).await.unwrap_err();
    assert!(erro.downcast_ref::<PorAceitar>().is_some(), "{erro:#}");
}

#[tokio::test(flavor = "multi_thread")]
async fn um_revogado_nao_entrega_mesmo_aceite_a_mao() {
    let mut casa = Casa::nova();
    let (roubado, tablet) = (Identity::generate("Roubado"), Identity::generate("Tablet"));
    casa.inscrever(&roubado.public());
    casa.revogar(&roubado.public());

    let aceites = Aceites::em_memoria().com_familia(casa.familia());
    aceites.aceitar(&roubado.public()).unwrap();
    let r = Recetor::novo("revogado", tablet, aceites).await;

    let erro = enviar_de(&roubado, &r, &Destinos::em_memoria(), Some(&r.eu.safety_number()))
        .await
        .expect_err("o revogado entregou");
    assert!(erro.to_string().contains("revogado pela família"), "{erro:#}");
    // Nem cartão para quem recebe, nem nada em disco.
    assert!(!r.houve_pedido());
    assert_eq!(r.recebidos(), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn nao_se_cifra_para_um_destino_revogado_mesmo_confirmado() {
    let mut casa = Casa::nova();
    // O revogado escolhe o próprio nome: uma marca de direção que o faria
    // parecer outra coisa.
    let (telemovel, roubado) = (Identity::generate("Telemóvel"), Identity::generate("Roubado\u{202e}gnp.exe"));
    casa.revogar(&roubado.public());
    let r = Recetor::novo("destino-revogado", roubado, Aceites::em_memoria()).await;

    let destinos = Destinos::em_memoria().com_familia(casa.familia());
    let erro = enviar_de(&telemovel, &r, &destinos, Some(&r.eu.safety_number())).await.unwrap_err();
    assert!(erro.downcast_ref::<Revogado>().is_some(), "{erro:#}");
    assert!(erro.to_string().contains("«Roubado?gnp.exe»"), "o nome chegou cru: {erro}");
    // O destino não chegou a ver oferta nenhuma.
    assert!(!r.eventos.lock().unwrap().iter().any(|e| matches!(e, Evento::PorAceitar { .. } | Evento::Oferta { .. })));
    assert_eq!(r.recebidos(), 0);
}
