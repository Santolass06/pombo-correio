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
    assert_eq!(troca::trocar(&n.eu, &n.familia, &n.admin(), a.endereco, &a.eu.public()).await.unwrap(), 0);
    assert_eq!(a.familia.lista(), antes);
}

#[tokio::test(flavor = "multi_thread")]
async fn um_convite_de_outra_identidade_que_nao_a_do_destino_nao_entra() {
    let a = Aparelho::novo("a2").await;
    let n = Aparelho::novo("n2").await;
    a.familia.criar(Fundacao::nova(&a.eu.public()).unwrap(), &a.admin()).unwrap();
    // A inscreve e convida outro aparelho, mas manda para o endereço de N.
    let outro = Identity::generate("outro").public();
    assert!(troca::convidar(&a.eu, &a.familia, &a.admin(), n.endereco, &outro).await.is_err());
    assert!(n.convites.lock().unwrap().is_empty());
}
