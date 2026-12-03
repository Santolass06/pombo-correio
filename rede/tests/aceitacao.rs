//! Aceitação na receção: um aparelho só entrega ficheiros depois de quem recebe
//! o aceitar. Em loopback.

use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};

use pombo_correio_core::identity::{Identity, PublicIdentity};
use pombo_correio_rede::{
    Evento, Metricas,
    aceites::Aceites,
    enviar::{self, PorAceitar},
    receber, sem_cancelamento,
};

struct Recetor {
    raiz: PathBuf,
    porta: u16,
    aceites: Arc<Aceites>,
    eventos: Arc<Mutex<Vec<Evento>>>,
}

impl Drop for Recetor {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.raiz);
    }
}

impl Recetor {
    async fn novo(nome: &str) -> Self {
        let raiz = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("aceitacao-{nome}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&raiz);
        let aceites = Arc::new(Aceites::carregar(raiz.join("aceites.json")));
        let decide = aceites.clone();
        let eventos: Arc<Mutex<Vec<Evento>>> = Default::default();
        let guarda = eventos.clone();
        let porta = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap().local_addr().unwrap().port();
        tokio::spawn(receber::servir(
            Identity::generate("recetor"),
            raiz.join("recebidos"),
            Arc::new(move |quem| decide.entrada(quem)),
            porta,
            Arc::new(move |e| guarda.lock().unwrap().push(e)),
            Default::default(),
            Metricas::desligada(),
        ));
        for _ in 0..100 {
            if eventos.lock().unwrap().iter().any(|e| matches!(e, Evento::AEscutar { .. })) {
                return Self { raiz, porta, aceites, eventos };
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("o recetor não arrancou");
    }

    fn pedidos(&self) -> Vec<(PublicIdentity, String, u64)> {
        let eventos = self.eventos.lock().unwrap();
        eventos
            .iter()
            .filter_map(|e| match e {
                Evento::PorAceitar { de, ficheiro, tamanho } => Some((de.clone(), ficheiro.clone(), *tamanho)),
                _ => None,
            })
            .collect()
    }

    fn ofertas(&self) -> Vec<Option<String>> {
        let eventos = self.eventos.lock().unwrap();
        eventos
            .iter()
            .filter_map(|e| match e {
                Evento::Oferta { nome_anterior, .. } => Some(nome_anterior.clone()),
                _ => None,
            })
            .collect()
    }
}

async fn enviar_de(eu: &Identity, r: &Recetor, origem: &Path) -> anyhow::Result<enviar::Desfecho> {
    enviar::enviar(
        eu,
        origem,
        ([127, 0, 0, 1], r.porta).into(),
        pombo_correio_rede::silencio(),
        sem_cancelamento(),
        &Metricas::desligada(),
        0,
        &|_| Ok(()),
    )
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn desconhecido_e_recusado_ate_ser_aceite() {
    let r = Recetor::novo("novo").await;
    let origem = r.raiz.join("foto.jpg");
    std::fs::create_dir_all(&r.raiz).unwrap();
    std::fs::write(&origem, [3u8; 1234]).unwrap();
    let telemovel = Identity::generate("Telemóvel");

    let erro = enviar_de(&telemovel, &r, &origem).await.expect_err("devia ser recusado");
    assert!(erro.downcast_ref::<PorAceitar>().is_some(), "não foi recusado por aceitar: {erro:#}");
    // Quem recebe vê o pedido, com o ficheiro, e nada ficou em disco.
    assert_eq!(r.pedidos(), [(telemovel.public(), "foto.jpg".to_string(), 1234)]);
    assert!(r.ofertas().is_empty());
    assert!(!r.raiz.join("recebidos/foto.jpg").exists());
    assert!(std::fs::read_dir(r.raiz.join("recebidos")).unwrap().next().is_none(), "ficou um parcial");

    // Aceite, a repetição passa.
    r.aceites.aceitar(&telemovel.public()).unwrap();
    assert_eq!(enviar_de(&telemovel, &r, &origem).await.unwrap(), enviar::Desfecho::Enviado);
    assert_eq!(std::fs::read(r.raiz.join("recebidos/foto.jpg")).unwrap(), [3u8; 1234]);

    // Outro aparelho com o mesmo nome não herda a aceitação.
    let impostor = Identity::generate("Telemóvel");
    let erro = enviar_de(&impostor, &r, &origem).await.expect_err("o impostor passou");
    assert!(erro.downcast_ref::<PorAceitar>().is_some());
}

#[tokio::test(flavor = "multi_thread")]
async fn aceite_que_muda_de_nome_passa_e_diz_como_se_chamava() {
    let r = Recetor::novo("nome").await;
    std::fs::create_dir_all(&r.raiz).unwrap();
    let s = Identity::generate("x").secret_bytes();
    let antes = Identity::from_secret_bytes(s.0, s.1, "Portátil");
    r.aceites.aceitar(&antes.public()).unwrap();

    for (n, nome) in ["Portátil", "Portátil da sala"].iter().enumerate() {
        let origem = r.raiz.join(format!("f{n}.bin"));
        std::fs::write(&origem, [n as u8; 100]).unwrap();
        let eu = Identity::from_secret_bytes(s.0, s.1, *nome);
        enviar_de(&eu, &r, &origem).await.unwrap();
    }
    assert_eq!(r.ofertas(), [None, Some("Portátil".to_string())]);
}

/// Limite por endereço: dez recusas seguidas e o pedido seguinte leva «cheio»
/// à entrada, sem cartão novo; uma oferta aceite não gasta.
#[tokio::test(flavor = "multi_thread")]
async fn recusas_a_mais_do_mesmo_endereco_esperam() {
    let r = Recetor::novo("limite").await;
    let origem = r.raiz.join("x.bin");
    std::fs::create_dir_all(&r.raiz).unwrap();
    std::fs::write(&origem, [1u8; 10]).unwrap();
    let aceite = Identity::generate("Aceite");
    r.aceites.aceitar(&aceite.public()).unwrap();
    for _ in 0..3 {
        assert_eq!(enviar_de(&aceite, &r, &origem).await.unwrap(), enviar::Desfecho::Enviado);
    }
    let estranho = Identity::generate("Estranho");
    for _ in 0..10 {
        let erro = enviar_de(&estranho, &r, &origem).await.unwrap_err();
        assert!(erro.downcast_ref::<PorAceitar>().is_some(), "{erro:#}");
    }
    let erro = enviar_de(&estranho, &r, &origem).await.unwrap_err();
    assert!(erro.downcast_ref::<PorAceitar>().is_none(), "não esperou: {erro:#}");
    assert!(format!("{erro:#}").contains("ocupado"), "{erro:#}");
    assert_eq!(r.pedidos().len(), 10, "o 11.º não chegou à janela");
}
