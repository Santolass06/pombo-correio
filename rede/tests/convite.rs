//! Convite e troca de listas entre dois servidores a sério, em loopback.

use std::{
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};

use pombo_correio_core::{familia::Acao, identity::Identity};
use pombo_correio_rede::{
    Evento, Metricas,
    familia::{Familia, Fundacao},
    receber,
    troca::{self, Convidado, Convite},
};

struct Aparelho {
    pasta: PathBuf,
    eu: Identity,
    familia: Arc<Familia>,
    endereco: SocketAddr,
    convites: Arc<Mutex<Vec<Convite>>>,
}

impl Drop for Aparelho {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.pasta);
    }
}

impl Aparelho {
    async fn novo(nome: &str) -> Self {
        let pasta = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("convite-{nome}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&pasta);
        std::fs::create_dir_all(&pasta).unwrap();
        let eu = Identity::generate(nome);
        let familia = Arc::new(Familia::carregar(pasta.join("familia.json")));
        let convites: Arc<Mutex<Vec<Convite>>> = Default::default();
        let porta = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap().local_addr().unwrap().port();
        let guarda = convites.clone();
        tokio::spawn(receber::servir_em_familia(
            Identity::from_secret_bytes(eu.secret_bytes().0, eu.secret_bytes().1, eu.label.clone()),
            pasta.join("recebidos"),
            Arc::new(|_| Ok(pombo_correio_rede::aceites::Entrada::Aceite { nome_anterior: None })),
            porta,
            Arc::new(move |e| {
                if let Evento::Convite(c) = e {
                    guarda.lock().unwrap().push(c);
                }
            }),
            Default::default(),
            Metricas::no_diretorio(&pasta),
            familia.clone(),
        ));
        let endereco: SocketAddr = ([127, 0, 0, 1], porta).into();
        for _ in 0..100 {
            if tokio::net::TcpStream::connect(endereco).await.is_ok() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        Self { pasta, eu, familia, endereco, convites }
    }

    fn admin(&self) -> PathBuf {
        self.pasta.join("administracao")
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn convidar_aceitar_e_trocar_listas() {
    let a = Aparelho::novo("a").await;
    let n = Aparelho::novo("n").await;
    a.familia.criar(Fundacao::nova(&a.eu.public()).unwrap(), &a.admin()).unwrap();

    // O número compara-se pela identidade que o destino apresenta.
    let quem = troca::identidade_em(n.endereco).await.unwrap();
    assert_eq!(quem, n.eu.public());

    // A convida; N vê o convite, mas não entra sozinho.
    assert_eq!(troca::convidar(&a.eu, &a.familia, &a.admin(), n.endereco, &quem).await.unwrap(), Convidado::Entregue);
    let convite = n.convites.lock().unwrap().pop().expect("o convite não chegou");
    assert_eq!(convite.de, a.eu.public());
    assert!(n.familia.lista().is_none());
    troca::aceitar(&n.familia, convite).unwrap();
    assert!(n.pasta.join("familia-raiz").exists(), "a raiz não ficou fixada");

    // Já dentro, outro convite diz que já está numa família (e não assina
    // outra inscrição).
    let atos = a.familia.lista().unwrap().ids().len();
    assert_eq!(troca::convidar(&a.eu, &a.familia, &a.admin(), n.endereco, &quem).await.unwrap(), Convidado::JaEmFamilia);
    assert_eq!(a.familia.lista().unwrap().ids().len(), atos);

    // A muda a validade; N sabe-o na troca seguinte, nos dois sentidos.
    let chave = a.familia.minha_chave(&a.admin()).unwrap();
    a.familia.assinar(&chave, Acao::Validade { dias: Some(30) }).unwrap();
    assert_eq!(troca::trocar(&n.eu, &n.familia, &n.admin(), a.endereco, &a.eu.public()).await.unwrap(), 1);
    assert_eq!(n.familia.lista(), a.familia.lista());
    a.familia.assinar(&chave, Acao::Validade { dias: Some(90) }).unwrap();
    // De A para N: A não aprende nada, N junta o que A lhe mandou.
    assert_eq!(troca::trocar(&a.eu, &a.familia, &a.admin(), n.endereco, &n.eu.public()).await.unwrap(), 0);
    assert_eq!(n.familia.lista(), a.familia.lista());

    // Revogado, N já não troca com A: nem recebe a lista, nem lhe entrega nada.
    a.familia.assinar(&chave, Acao::Revogar { impressao: n.eu.public().fingerprint(), nome: "n".into() }).unwrap();
    let antes = a.familia.lista();
    let erro = troca::trocar(&n.eu, &n.familia, &n.admin(), a.endereco, &a.eu.public())
        .await
        .unwrap_err();
    assert!(
        erro.to_string().contains("revogado"),
        "o 403 diz-se: {erro:#}"
    );
    assert_eq!(a.familia.lista(), antes);
}

#[tokio::test(flavor = "multi_thread")]
async fn um_convite_de_outra_identidade_que_nao_a_do_destino_nao_entra() {
    let a = Aparelho::novo("a2").await;
    let n = Aparelho::novo("n2").await;
    a.familia.criar(Fundacao::nova(&a.eu.public()).unwrap(), &a.admin()).unwrap();
    // A inscreve e convida outro aparelho, mas manda para o endereço de N.
    let outro = Identity::generate("outro").public();
    let antes = a.familia.lista();
    assert!(
        troca::convidar(&a.eu, &a.familia, &a.admin(), n.endereco, &outro)
            .await
            .is_err()
    );
    assert!(n.convites.lock().unwrap().is_empty());
    assert_eq!(
        a.familia.lista(),
        antes,
        "a inscrição só se grava com o «sim»"
    );
}

/// Convidar um aparelho que já está noutra família não o deixa inscrito na
/// lista de quem convidou (membro fantasma, que só uma revogação tirava).
#[tokio::test(flavor = "multi_thread")]
async fn um_convite_para_quem_ja_tem_familia_nao_deixa_rasto() {
    let a = Aparelho::novo("a3").await;
    let n = Aparelho::novo("n3").await;
    a.familia
        .criar(Fundacao::nova(&a.eu.public()).unwrap(), &a.admin())
        .unwrap();
    n.familia
        .criar(Fundacao::nova(&n.eu.public()).unwrap(), &n.admin())
        .unwrap();
    let antes = a.familia.lista();
    let quem = troca::identidade_em(n.endereco).await.unwrap();
    assert_eq!(
        troca::convidar(&a.eu, &a.familia, &a.admin(), n.endereco, &quem)
            .await
            .unwrap(),
        Convidado::JaEmFamilia
    );
    assert_eq!(a.familia.lista(), antes);
    assert_eq!(
        a.familia.pertenca(&quem),
        pombo_correio_core::familia::Pertenca::Fora
    );
    // Sem ninguém a responder, também nada muda.
    let fechado: SocketAddr = ([127, 0, 0, 1], 1).into();
    assert!(
        troca::convidar(&a.eu, &a.familia, &a.admin(), fechado, &quem)
            .await
            .is_err()
    );
    assert_eq!(a.familia.lista(), antes);
}

/// Um ex-administrador (retirado), com uma cópia da lista que já inscrevia N,
/// já não põe um cartão em N: a chave dele não está em funções.
#[tokio::test(flavor = "multi_thread")]
async fn um_retirado_com_uma_copia_nao_convida() {
    let a = Aparelho::novo("a4").await;
    let n = Aparelho::novo("n4").await;
    let fundacao = Fundacao::nova(&a.eu.public()).unwrap();
    let raiz = pombo_correio_core::familia::ChaveDeFamilia::de_bytes(fundacao.raiz().bytes());
    a.familia.criar(fundacao, &a.admin()).unwrap();
    let antiga = pombo_correio_core::familia::ChaveDeFamilia::gerar();
    a.familia
        .assinar(
            &raiz,
            Acao::Nomear {
                admin: antiga.publica(),
                nome: "Antigo".into(),
                aparelho: None,
            },
        )
        .unwrap();
    a.familia
        .assinar(
            &antiga,
            Acao::Inscrever {
                impressao: n.eu.public().fingerprint(),
                nome: "n".into(),
            },
        )
        .unwrap();
    a.familia
        .assinar(
            &raiz,
            Acao::Retirar {
                admin: antiga.publica(),
                nome: "Antigo".into(),
                mantem: vec![],
            },
        )
        .unwrap();
    let lista = serde_json::to_string(&a.familia.lista().unwrap().exportar()).unwrap();
    let corpo = pombo_correio_rede::protocolo::ListaEntregue::convite(
        &a.eu,
        &antiga,
        lista,
        &n.eu.public(),
    );
    let r = reqwest::Client::new()
        .post(format!("http://{}/familia/convite", n.endereco))
        .json(&corpo)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 403);
    assert!(n.convites.lock().unwrap().is_empty());
}

/// A troca periódica só troca com quem apresenta a identidade que o anúncio
/// diz: um anúncio com a impressão de um membro, à frente de outro aparelho,
/// não recebe a lista.
#[tokio::test(flavor = "multi_thread")]
async fn a_troca_periodica_confere_a_impressao_do_anuncio() {
    use pombo_correio_rede::descoberta::{Descoberto, impressao_curta};
    let a = Aparelho::novo("a5").await;
    let n = Aparelho::novo("n5").await;
    let intruso = Aparelho::novo("i5").await;
    a.familia
        .criar(Fundacao::nova(&a.eu.public()).unwrap(), &a.admin())
        .unwrap();
    let quem = troca::identidade_em(n.endereco).await.unwrap();
    troca::convidar(&a.eu, &a.familia, &a.admin(), n.endereco, &quem)
        .await
        .unwrap();
    troca::aceitar(&n.familia, n.convites.lock().unwrap().pop().unwrap()).unwrap();
    let chave = a.familia.minha_chave(&a.admin()).unwrap();
    a.familia
        .assinar(&chave, Acao::Validade { dias: Some(30) })
        .unwrap();
    let visto = |endereco, impressao: &Identity| Descoberto {
        nome: "x".into(),
        endereco,
        impressao: Some(impressao_curta(&impressao.public())),
    };
    // Um anúncio com a impressão de outro aparelho, à frente de N (que é
    // membro): A não troca, porque quem responde não é quem se anunciou.
    let vistos = vec![visto(n.endereco, &intruso.eu)];
    assert_eq!(troca::trocar_com_os_vistos(&a.eu, &a.familia, &a.admin(), vistos).await, 0);
    assert_ne!(n.familia.lista(), a.familia.lista(), "N não devia ter recebido a lista");
    // Com o anúncio certo de A, N aprende a validade nova.
    let vistos = vec![visto(a.endereco, &a.eu)];
    assert_eq!(troca::trocar_com_os_vistos(&n.eu, &n.familia, &n.admin(), vistos).await, 1);
    assert_eq!(n.familia.lista(), a.familia.lista());
}
