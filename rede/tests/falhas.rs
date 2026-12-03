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
use pombo_correio_rede::{
    Evento, FonteCaminho, Metricas, Prazos, enviar, receber, sem_cancelamento,
    protocolo::{Aceite, Cancelamento, Lado, Oferta, VERSAO, assinar_cancelamento},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
    time::{sleep, timeout},
};

/// Os testes de transferência não são sobre aceitação: aceita-se toda a gente.
fn aceita_todos() -> receber::Porteiro {
    Arc::new(|_| Ok(pombo_correio_rede::aceites::Entrada::Aceite { nome_anterior: None }))
}

const BLOCO: usize = CHUNK_SIZE;

/// Um recetor a correr, com a sua pasta e os eventos que emitiu.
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
    async fn novo(nome: &str) -> Self {
        Self::com_prazos(nome, Prazos::default()).await
    }

    async fn com_prazos(nome: &str, prazos: Prazos) -> Self {
        Self::com(nome, prazos, false).await
    }

    /// `recusa`: carrega em cancelar assim que a oferta chega, como na app.
    async fn com(nome: &str, prazos: Prazos, recusa: bool) -> Self {
        let raiz = Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("falhas-{nome}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&raiz);
        std::fs::create_dir_all(raiz.join("recebidos")).unwrap();

        let eu = Identity::generate("recetor");
        let publica = eu.public();
        let eventos: Arc<Mutex<Vec<Evento>>> = Default::default();
        let guarda = eventos.clone();

        let porta = {
            let s = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
            s.local_addr().unwrap().port()
        };
        let cancelaveis: pombo_correio_rede::Cancelaveis = Default::default();
        let botao = cancelaveis.clone();
        tokio::spawn(receber::servir_com_prazos(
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
            cancelaveis,
            Metricas::no_diretorio(&raiz),
            prazos,
            Arc::new(pombo_correio_rede::familia::Familia::nenhuma()),
        ));

        let r = Self { raiz, porta, publica, eventos };
        assert!(
            r.espera(|e| matches!(e, Evento::AEscutar { .. }), 5).await,
            "o recetor não arrancou"
        );
        r
    }

    async fn espera(&self, quer: impl Fn(&Evento) -> bool, segundos: u64) -> bool {
        for _ in 0..segundos * 20 {
            if self.eventos.lock().unwrap().iter().any(&quer) {
                return true;
            }
            sleep(Duration::from_millis(50)).await;
        }
        false
    }

    /// Quantas vezes o recetor releu um parcial com blocos bons.
    #[cfg(unix)]
    fn verificacoes(&self) -> usize {
        std::fs::read_to_string(self.raiz.join("metricas/eventos.jsonl"))
            .unwrap_or_default()
            .lines()
            .filter(|l| l.contains("parcial_verificado"))
            .count()
    }

    fn pasta(&self) -> PathBuf {
        self.raiz.join("recebidos")
    }

    /// O parcial que o recetor usaria para este conteúdo.
    fn parcial(&self, nome: &str, dados: &[u8]) -> PathBuf {
        let raiz = Manifest::from_bytes(nome, dados).root;
        self.pasta().join(format!("{}.parcial", hex::encode(raiz)))
    }

    /// Envia 100 bytes e devolve o desfecho de quem envia.
    async fn desfecho(&self, nome: &str) -> anyhow::Result<enviar::Desfecho> {
        let origem = self.raiz.join(nome);
        std::fs::write(&origem, [9u8; 100]).unwrap();
        enviar::enviar(
            &Identity::generate("emissor"),
            &origem,
            ([127, 0, 0, 1], self.porta).into(),
            pombo_correio_rede::silencio(),
            sem_cancelamento(),
            &Metricas::desligada(),
            0,
            &|_| Ok(()),
        )
        .await
    }

    /// Envia pelo caminho de produção e exige que quem envia o dê por enviado:
    /// se o ficheiro depois faltar, foi um falso sucesso.
    async fn enviar(&self, nome: &str, dados: &[u8]) {
        let origem = self.raiz.join("origem");
        std::fs::create_dir_all(&origem).unwrap();
        std::fs::write(origem.join(nome), dados).unwrap();
        let vistos: Arc<Mutex<Vec<Evento>>> = Default::default();
        let guarda = vistos.clone();
        enviar::enviar(
            &Identity::generate("emissor"),
            &origem.join(nome),
            ([127, 0, 0, 1], self.porta).into(),
            Arc::new(move |e| guarda.lock().unwrap().push(e)),
            sem_cancelamento(),
            &Metricas::desligada(),
            0,
            &|_| Ok(()),
        )
        .await
        .unwrap();
        assert!(
            vistos.lock().unwrap().iter().any(|e| matches!(e, Evento::Enviado { .. })),
            "quem envia não deu o ficheiro por enviado"
        );
        sleep(Duration::from_millis(200)).await;
    }

    async fn oferecer(&self, oferta: &Oferta) -> reqwest::Response {
        reqwest::Client::new()
            .post(format!("http://127.0.0.1:{}/transferencia", self.porta))
            .json(oferta)
            .send()
            .await
            .unwrap()
    }

    /// Faz uma oferta e devolve quantos blocos o recetor diz que já tem.
    #[cfg(unix)]
    async fn tenho(&self, nome: &str, dados: &[u8]) -> u32 {
        let (alvo, _) = self.propor(nome, dados).await;
        let de = alvo.split("de=").nth(1).unwrap();
        de.split('&').next().unwrap().parse().unwrap()
    }

    /// Faz só a oferta e devolve o caminho do `PUT` e os blocos já selados, para
    /// o teste o controlar à mão.
    async fn propor(&self, nome: &str, dados: &[u8]) -> (String, Vec<Vec<u8>>) {
        self.propor_de(&Identity::generate("emissor"), nome, dados).await
    }

    async fn propor_de(&self, eu: &Identity, nome: &str, dados: &[u8]) -> (String, Vec<Vec<u8>>) {
        let manifesto = Manifest::from_bytes(nome, dados);
        let chave = TransferKey::generate();
        let selado = seal_manifest(&chave, &serde_json::to_vec(&manifesto).unwrap());
        let resposta = self.oferecer(&oferta(eu, &chave, &self.publica, selado)).await;
        let aceite: Aceite = resposta.json().await.unwrap();
        let blocos = dados
            .chunks(BLOCO)
            .enumerate()
            .map(|(i, b)| seal_chunk(&chave, i as u32, b))
            .collect();
        let alvo = format!("{}/blocos?de={}&sessao={}", aceite.id, aceite.tenho, aceite.sessao);
        (alvo, blocos)
    }

    /// Abre um `PUT` cru, com o tamanho anunciado e ainda sem corpo.
    async fn abrir_put(&self, alvo: &str, tamanho: usize) -> TcpStream {
        let mut s = TcpStream::connect(("127.0.0.1", self.porta)).await.unwrap();
        s.write_all(
            format!(
                "PUT /transferencia/{alvo} HTTP/1.1\r\nHost: x\r\n\
                 Content-Length: {tamanho}\r\nConnection: close\r\n\r\n"
            )
            .as_bytes(),
        )
        .await
        .unwrap();
        s
    }
}

fn oferta(eu: &Identity, chave: &TransferKey, para: &PublicIdentity, selado: Vec<u8>) -> Oferta {
    Oferta {
        versao: VERSAO,
        de: eu.public(),
        envelope: Envelope::seal(chave, para).unwrap(),
        assinatura: eu.sign(&selado),
        manifesto_selado: selado,
        porta_resposta: 0,
    }
}

/// Bytes que não se repetem de bloco para bloco, para um deslocamento se notar.
fn dados(tamanho: usize, semente: u64) -> Vec<u8> {
    let mut x = semente | 1;
    (0..tamanho)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x as u8
        })
        .collect()
}

fn igual(caminho: &Path, esperado: &[u8]) {
    let lido = std::fs::read(caminho)
        .unwrap_or_else(|e| panic!("{} não existe: {e}", caminho.display()));
    assert!(
        lido == esperado,
        "conteúdo diferente: {} bytes em disco, esperados {}",
        lido.len(),
        esperado.len()
    );
}

fn falhou(e: &Evento) -> bool {
    matches!(e, Evento::Falhou { .. })
}

// --- Controlos: têm de passar -----------------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn parcial_com_o_conteudo_de_outro_ficheiro_nao_contamina() {
    let r = Recetor::novo("alheio").await;
    let d = dados(2 * BLOCO + 100, 20);
    // Maior do que o ficheiro, e sem um único bloco que sirva.
    std::fs::write(r.parcial("f.bin", &d), dados(4 * BLOCO, 21)).unwrap();
    r.enviar("f.bin", &d).await;
    igual(&r.pasta().join("f.bin"), &d);
}

#[tokio::test(flavor = "multi_thread")]
async fn multiplo_exato_do_bloco_chega_igual() {
    let r = Recetor::novo("multiplo").await;
    let d = dados(3 * BLOCO, 1);
    r.enviar("exato.bin", &d).await;
    igual(&r.pasta().join("exato.bin"), &d);
}

#[tokio::test(flavor = "multi_thread")]
async fn retoma_de_parcial_alinhado_chega_igual() {
    let r = Recetor::novo("alinhado").await;
    let d = dados(2 * BLOCO + 100, 2);
    std::fs::write(r.parcial("f.bin", &d), &d[..BLOCO]).unwrap();
    r.enviar("f.bin", &d).await;
    igual(&r.pasta().join("f.bin"), &d);
}

#[tokio::test(flavor = "multi_thread")]
async fn oferta_de_um_ficheiro_de_20_gib_e_aceite() {
    // Só a oferta: o manifesto de um ficheiro grande tem de caber no pedido.
    let r = Recetor::novo("grande").await;
    let eu = Identity::generate("emissor");
    let chunks = vec![ChunkHash([7; 32]); 20 * 1024];
    let manifesto = Manifest {
        name: "filme.mkv".into(),
        size: chunks.len() as u64 * BLOCO as u64,
        chunk_size: BLOCO as u32,
        root: merkle_root(&chunks),
        chunks,
    };
    let chave = TransferKey::generate();
    let selado = seal_manifest(&chave, &serde_json::to_vec(&manifesto).unwrap());
    let resposta = r.oferecer(&oferta(&eu, &chave, &r.publica, selado)).await;
    assert_eq!(resposta.status(), 200, "{}", resposta.text().await.unwrap());
}

#[tokio::test(flavor = "multi_thread")]
async fn oferta_de_outra_versao_e_recusada_sem_criar_cartao() {
    let r = Recetor::novo("versao").await;
    let eu = Identity::generate("emissor");
    let chave = TransferKey::generate();
    let manifesto = Manifest::from_bytes("f.bin", b"ola");
    let selado = seal_manifest(&chave, &serde_json::to_vec(&manifesto).unwrap());
    for versao in [0, VERSAO + 1] {
        let mut o = oferta(&eu, &chave, &r.publica, selado.clone());
        o.versao = versao;
        let resposta = r.oferecer(&o).await;
        assert_eq!(resposta.status(), 426);
        // Recusa por código, para cada lado a mostrar na sua língua.
        let corpo: pombo_correio_rede::protocolo::Recusado = resposta.json().await.unwrap();
        assert_eq!(corpo.codigo, pombo_correio_rede::protocolo::Recusa::VersaoDiferente);
    }
    let eventos = r.eventos.lock().unwrap();
    assert!(!eventos.iter().any(|e| matches!(e, Evento::Oferta { .. })));
}

// --- Falhas -----------------------------------------------------------------

#[tokio::test(flavor = "multi_thread")]
async fn parcial_com_meio_bloco_a_mais_chega_igual() {
    // O que fica depois de disco cheio ou falta de energia a meio de um bloco.
    let r = Recetor::novo("meio").await;
    let d = dados(3 * BLOCO, 3);
    std::fs::write(r.parcial("f.bin", &d), &d[..BLOCO + BLOCO / 2]).unwrap();
    r.enviar("f.bin", &d).await;
    igual(&r.pasta().join("f.bin"), &d);
}

#[tokio::test(flavor = "multi_thread")]
async fn parcial_completo_por_renomear_chega_igual() {
    let r = Recetor::novo("completo").await;
    let d = dados(2 * BLOCO + 100, 4);
    std::fs::write(r.parcial("f.bin", &d), &d).unwrap();
    r.enviar("f.bin", &d).await;
    igual(&r.pasta().join("f.bin"), &d);
}

#[tokio::test(flavor = "multi_thread")]
async fn parcial_completo_de_tamanho_exato_e_publicado() {
    let r = Recetor::novo("completo-exato").await;
    let d = dados(2 * BLOCO, 5);
    std::fs::write(r.parcial("f.bin", &d), &d).unwrap();
    r.enviar("f.bin", &d).await;
    igual(&r.pasta().join("f.bin"), &d);
}

#[tokio::test(flavor = "multi_thread")]
async fn byte_alterado_no_parcial_nao_chega_ao_ficheiro() {
    let r = Recetor::novo("alterado").await;
    let d = dados(2 * BLOCO + 100, 6);
    let mut estragado = d[..BLOCO].to_vec();
    estragado[1000] ^= 1;
    std::fs::write(r.parcial("f.bin", &d), estragado).unwrap();
    r.enviar("f.bin", &d).await;
    igual(&r.pasta().join("f.bin"), &d);
}

/// Repetir a oferta custa pouco a quem a faz; reler o parcial a cada uma
/// custava muito a quem a recebe.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn ofertas_repetidas_nao_releem_um_parcial_que_nao_mudou() {
    let r = Recetor::novo("releitura").await;
    let d = dados(2 * BLOCO + 100, 31);
    std::fs::write(r.parcial("f.bin", &d), &d[..BLOCO]).unwrap();
    // As horas do sistema de ficheiros têm poucos milissegundos de resolução.
    sleep(Duration::from_millis(50)).await;
    for _ in 0..5 {
        assert_eq!(r.tenho("f.bin", &d).await, 1);
    }
    assert_eq!(r.verificacoes(), 1);
    // E o que se lembra continua a servir para receber o resto.
    r.enviar("f.bin", &d).await;
    igual(&r.pasta().join("f.bin"), &d);
    assert_eq!(r.verificacoes(), 1);
}

/// A hora de alteração repõe-se; a de mudança de estado não.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn um_parcial_alterado_com_a_hora_reposta_volta_a_ser_lido() {
    let r = Recetor::novo("hora").await;
    let d = dados(2 * BLOCO + 100, 32);
    let parcial = r.parcial("f.bin", &d);
    std::fs::write(&parcial, &d[..BLOCO]).unwrap();
    sleep(Duration::from_millis(50)).await;
    assert_eq!(r.tenho("f.bin", &d).await, 1);

    let hora = std::fs::metadata(&parcial).unwrap().modified().unwrap();
    sleep(Duration::from_millis(50)).await;
    let mut estragado = d[..BLOCO].to_vec();
    estragado[1000] ^= 1;
    std::fs::write(&parcial, estragado).unwrap();
    std::fs::File::options().write(true).open(&parcial).unwrap().set_modified(hora).unwrap();

    assert_eq!(r.tenho("f.bin", &d).await, 0, "aceitou um bloco que já não confere");
    r.enviar("f.bin", &d).await;
    igual(&r.pasta().join("f.bin"), &d);
}

#[tokio::test(flavor = "multi_thread")]
async fn mesmo_nome_com_outro_conteudo_nao_apaga_o_anterior() {
    let r = Recetor::novo("nome").await;
    let (a, b) = (dados(1000, 7), dados(1000, 8));
    r.enviar("foto.jpg", &a).await;
    r.enviar("foto.jpg", &b).await;
    let guardados: Vec<Vec<u8>> = std::fs::read_dir(r.pasta())
        .unwrap()
        .map(|f| std::fs::read(f.unwrap().path()).unwrap())
        .collect();
    assert!(guardados.contains(&b), "o segundo não chegou");
    assert!(guardados.contains(&a), "o primeiro foi apagado");
    // Repetir um deles não cria um terceiro.
    r.enviar("foto.jpg", &b).await;
    r.enviar("foto.jpg", &a).await;
    assert_eq!(std::fs::read_dir(r.pasta()).unwrap().count(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn ficheiro_vazio_chega() {
    let r = Recetor::novo("vazio").await;
    r.enviar("vazio.txt", &[]).await;
    igual(&r.pasta().join("vazio.txt"), &[]);
}

#[tokio::test(flavor = "multi_thread")]
async fn ligacao_cortada_a_meio_emite_falhou() {
    let r = Recetor::novo("corte").await;
    let d = dados(3 * BLOCO, 9);
    let (alvo, blocos) = r.propor("f.bin", &d).await;
    let total: usize = blocos.iter().map(Vec::len).sum();
    let mut put = r.abrir_put(&alvo, total).await;
    put.write_all(&blocos[0]).await.unwrap();
    // O corte só vale depois de o primeiro bloco estar em disco.
    let parcial = r.parcial("f.bin", &d);
    timeout(Duration::from_secs(5), async {
        while std::fs::metadata(&parcial).map_or(0, |m| m.len()) < BLOCO as u64 {
            sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("o primeiro bloco não chegou ao disco");
    drop(put);
    assert!(r.espera(falhou, 5).await, "o cartão ficaria preso em «a passar»");
}

#[tokio::test(flavor = "multi_thread")]
async fn bloco_adulterado_emite_falhou() {
    let r = Recetor::novo("adulterado").await;
    let d = dados(BLOCO, 10);
    let (alvo, mut blocos) = r.propor("f.bin", &d).await;
    *blocos[0].last_mut().unwrap() ^= 1;
    let mut put = r.abrir_put(&alvo, blocos[0].len()).await;
    put.write_all(&blocos[0]).await.unwrap();
    let mut resposta = [0u8; 12];
    put.read_exact(&mut resposta).await.unwrap();
    assert_eq!(&resposta, b"HTTP/1.1 400");
    assert!(r.espera(falhou, 5).await, "o cartão ficaria preso em «a passar»");
}

#[tokio::test(flavor = "multi_thread")]
async fn dois_envios_em_simultaneo_nao_corrompem() {
    let r = Recetor::novo("duplo").await;
    let d = dados(3 * BLOCO, 11);
    let (alvo, blocos) = r.propor("f.bin", &d).await;
    let total: usize = blocos.iter().map(Vec::len).sum();
    // Os dois abrem com o parcial vazio, por isso ambos passam a verificação.
    let mut a = r.abrir_put(&alvo, total).await;
    let mut b = r.abrir_put(&alvo, total).await;
    // Um recetor correto recusa logo um deles; continua-se com o outro. Espera-se
    // pela recusa, e não um tempo fixo: com a máquina ocupada chega mais tarde.
    let a_recusado = timeout(Duration::from_secs(5), async {
        tokio::select! { _ = a.readable() => true, _ = b.readable() => false }
    })
    .await
    .expect("nenhuma das duas ligações foi recusada");
    if a_recusado {
        std::mem::swap(&mut a, &mut b);
    }
    a.write_all(&blocos[0]).await.unwrap();
    sleep(Duration::from_millis(200)).await;
    // Um recetor correto recusa o segundo e pode fechar-lhe a ligação.
    let _ = b.write_all(&blocos[0]).await;
    sleep(Duration::from_millis(200)).await;
    a.write_all(&blocos[1]).await.unwrap();
    a.write_all(&blocos[2]).await.unwrap();
    assert!(r.espera(|e| matches!(e, Evento::Recebido { .. }), 5).await);
    igual(&r.pasta().join("f.bin"), &d);
}

#[tokio::test(flavor = "multi_thread")]
async fn emissor_parado_liberta_o_recetor() {
    let prazos = Prazos { inatividade: Duration::from_secs(1), ..Default::default() };
    let r = Recetor::com_prazos("parado", prazos).await;
    let d = dados(2 * BLOCO, 12);
    let (alvo, blocos) = r.propor("f.bin", &d).await;
    let mut put = r.abrir_put(&alvo, blocos.iter().map(Vec::len).sum()).await;
    put.write_all(&blocos[0]).await.unwrap();
    assert!(r.espera(falhou, 5).await, "o recetor esperou para sempre");
    drop(put);
}

fn cancelado(e: &Evento) -> bool {
    matches!(e, Evento::Cancelado { .. })
}

#[tokio::test(flavor = "multi_thread")]
async fn oferta_sem_blocos_expira() {
    let prazos = Prazos { oferta_pendente: Duration::from_millis(500), ..Default::default() };
    let r = Recetor::com_prazos("expira", prazos).await;
    let (alvo, blocos) = r.propor("f.bin", &dados(100, 13)).await;
    assert!(r.espera(falhou, 5).await, "o cartão ficaria à espera para sempre");
    // Chegar tarde já não vale.
    let mut put = r.abrir_put(&alvo, blocos[0].len()).await;
    let mut resposta = [0u8; 12];
    put.read_exact(&mut resposta).await.unwrap();
    assert_eq!(&resposta, b"HTTP/1.1 400");
}

/// Manda um aviso de cancelamento; devolve o estado HTTP.
async fn avisar(r: &Recetor, id: &str, sessao: &str, aviso: Option<&Cancelamento>) -> u16 {
    let pedido = reqwest::Client::new().post(format!("http://127.0.0.1:{}/cancelar/{id}?sessao={sessao}", r.porta));
    let pedido = match aviso {
        Some(a) => pedido.json(a),
        None => pedido,
    };
    pedido.send().await.unwrap().status().as_u16()
}

#[tokio::test(flavor = "multi_thread")]
async fn so_quem_enviou_cancela_a_oferta_e_assinando() {
    let r = Recetor::novo("pendente").await;
    let emissor = Identity::generate("emissor");
    let (alvo, _) = r.propor_de(&emissor, "f.bin", &dados(100, 14)).await;
    let id = alvo.split('/').next().unwrap();
    let sessao = alvo.split("sessao=").nth(1).unwrap();

    // Sem assinatura, ou assinado por quem viu o identificador e a sessão.
    assert_ne!(avisar(&r, id, sessao, None).await, 200);
    let intruso = assinar_cancelamento(&Identity::generate("intruso"), Lado::Envio, id, sessao);
    assert_eq!(avisar(&r, id, sessao, Some(&intruso)).await, 403);
    // Um aviso de quem recebe não serve como se viesse de quem envia.
    let ao_contrario = assinar_cancelamento(&emissor, Lado::Rececao, id, sessao);
    assert_eq!(avisar(&r, id, sessao, Some(&ao_contrario)).await, 403);
    // De quem enviou, mas para outra sessão: não há nada a parar.
    let outra = assinar_cancelamento(&emissor, Lado::Envio, id, "00");
    assert_eq!(avisar(&r, id, "00", Some(&outra)).await, 200);
    sleep(Duration::from_millis(100)).await;
    assert!(!r.eventos.lock().unwrap().iter().any(cancelado), "um aviso falso fechou a oferta");

    let certo = assinar_cancelamento(&emissor, Lado::Envio, id, sessao);
    assert_eq!(avisar(&r, id, sessao, Some(&certo)).await, 200);
    assert!(r.espera(cancelado, 5).await);
}

/// O botão de quem recebe numa oferta que ainda não tem blocos fecha o cartão
/// logo, não só no fim do prazo da oferta (60 s).
#[tokio::test(flavor = "multi_thread")]
async fn o_botao_numa_oferta_pendente_fecha_logo() {
    let r = Recetor::com("botao-pendente", Prazos::default(), true).await;
    let (alvo, blocos) = r.propor_de(&Identity::generate("emissor"), "f.bin", &dados(100, 16)).await;
    assert!(r.espera(cancelado, 2).await, "o cartão ficou à espera do prazo");
    // Se o aviso se perdeu, o `PUT` que ainda vier leva 409, que quem envia
    // lê como cancelamento; e o cartão não ganha um segundo «cancelado».
    assert_eq!(mandar(&r, &alvo, &blocos).await.as_deref(), Some("HTTP/1.1 409"));
    sleep(Duration::from_millis(200)).await;
    assert_eq!(r.eventos.lock().unwrap().iter().filter(|e| cancelado(e)).count(), 1);
    assert!(!r.pasta().join("f.bin").exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn segunda_oferta_durante_a_rececao_nao_a_estraga() {
    let r = Recetor::novo("ocupado").await;
    let d = dados(2 * BLOCO, 15);
    let (alvo, blocos) = r.propor("f.bin", &d).await;
    let mut put = r.abrir_put(&alvo, blocos.iter().map(Vec::len).sum()).await;
    put.write_all(&blocos[0]).await.unwrap();
    sleep(Duration::from_millis(200)).await;

    let eu = Identity::generate("outro");
    let chave = TransferKey::generate();
    let manifesto = serde_json::to_vec(&Manifest::from_bytes("f.bin", &d)).unwrap();
    let o = oferta(&eu, &chave, &r.publica, seal_manifest(&chave, &manifesto));
    assert_eq!(r.oferecer(&o).await.status(), 423);

    put.write_all(&blocos[1]).await.unwrap();
    assert!(r.espera(|e| matches!(e, Evento::Recebido { .. }), 5).await);
    igual(&r.pasta().join("f.bin"), &d);
    assert!(!r.eventos.lock().unwrap().iter().any(falhou));
}

#[tokio::test(flavor = "multi_thread")]
async fn um_ficheiro_maior_com_o_mesmo_principio_nao_conta_como_igual() {
    let r = Recetor::novo("principio").await;
    let d = dados(1000, 31);
    let maior = [&d[..], b"mais"].concat();
    std::fs::write(r.pasta().join("foto.jpg"), &maior).unwrap();
    r.enviar("foto.jpg", &d).await;
    igual(&r.pasta().join("foto.jpg"), &maior);
    igual(&r.pasta().join("foto (1).jpg"), &d);
}

#[tokio::test(flavor = "multi_thread")]
async fn o_ultimo_progresso_da_o_ficheiro_por_inteiro() {
    let r = Recetor::novo("progresso").await;
    let d = dados(3 * BLOCO + 7, 32);
    r.enviar("f.bin", &d).await;
    let eventos = r.eventos.lock().unwrap();
    let ultimo = eventos.iter().rev().find_map(|e| match e {
        Evento::Progresso { feitos, total, bytes, bytes_por_seg, .. } => {
            Some((*feitos, *total, *bytes, *bytes_por_seg))
        }
        _ => None,
    });
    let (feitos, total, bytes, ritmo) = ultimo.expect("sem progresso");
    assert_eq!((feitos, total, bytes), (4, 4, d.len() as u64));
    assert!(ritmo.is_finite() && ritmo > 0.0, "débito {ritmo}");
}

#[tokio::test(flavor = "multi_thread")]
async fn sessao_errada_nao_toca_na_oferta() {
    let r = Recetor::novo("sessao").await;
    let d = dados(100, 30);
    let (alvo, blocos) = r.propor("f.bin", &d).await;
    let falso = alvo.replace("sessao=", "sessao=00");
    let mut intruso = r.abrir_put(&falso, blocos[0].len()).await;
    let mut resposta = [0u8; 12];
    intruso.read_exact(&mut resposta).await.unwrap();
    assert_eq!(&resposta, b"HTTP/1.1 423");
    // A oferta continua de pé para quem a fez.
    let mut put = r.abrir_put(&alvo, blocos[0].len()).await;
    put.write_all(&blocos[0]).await.unwrap();
    assert!(r.espera(|e| matches!(e, Evento::Recebido { .. }), 5).await);
    igual(&r.pasta().join("f.bin"), &d);
}

#[tokio::test(flavor = "multi_thread")]
async fn cancelar_de_quem_recebe_chega_como_cancelamento_e_nao_como_falha() {
    let r = Recetor::com("cancela", Prazos::default(), true).await;
    assert_eq!(r.desfecho("f.bin").await.unwrap(), enviar::Desfecho::Cancelado);
    assert!(r.espera(cancelado, 5).await);
}

#[tokio::test(flavor = "multi_thread")]
async fn porta_fechada_explica_se_em_portugues() {
    let porta = {
        let s = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        s.local_addr().unwrap().port()
    };
    let mut r = Recetor::novo("fechada").await;
    r.porta = porta;
    let erro = r.desfecho("f.bin").await.unwrap_err();
    assert!(erro.to_string().contains("não consegui falar com o destino"), "{erro}");
}

#[tokio::test(flavor = "multi_thread")]
async fn cancelar_com_o_destino_encravado_nao_fica_a_espera_do_prazo() {
    let addr = destino_que_encrava(64 * BLOCO).await;
    let origem = Path::new(env!("CARGO_TARGET_TMPDIR")).join("falhas-encravado.bin");
    std::fs::write(&origem, vec![1u8; 64 * BLOCO]).unwrap();
    let cancelar = sem_cancelamento();
    let gatilho = cancelar.clone();
    tokio::spawn(async move {
        sleep(Duration::from_millis(500)).await;
        gatilho.store(true, std::sync::atomic::Ordering::Relaxed);
    });
    let eu = Identity::generate("emissor");
    let fonte = FonteCaminho(origem.clone());
    let metricas = Metricas::desligada();
    let envio = enviar::enviar_fonte_com_prazos(
        &eu,
        &fonte,
        addr,
        pombo_correio_rede::silencio(),
        cancelar,
        &metricas,
        0,
        &|_| Ok(()),
        Prazos { resposta: Duration::from_secs(1), ..Default::default() },
    );
    let desfecho = timeout(Duration::from_secs(10), envio).await;
    let _ = std::fs::remove_file(&origem);
    assert_eq!(desfecho.expect("ficou preso").unwrap(), enviar::Desfecho::Cancelado);
}

/// Envia `tamanho` bytes a `addr` com prazos curtos, e diz o que se viu.
async fn envio_curto(nome: &str, addr: std::net::SocketAddr, tamanho: usize) -> (bool, Vec<Evento>) {
    let origem = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("falhas-{nome}.bin"));
    std::fs::write(&origem, vec![1u8; tamanho]).unwrap();
    let vistos: Arc<Mutex<Vec<Evento>>> = Default::default();
    let guarda = vistos.clone();
    let eu = Identity::generate("emissor");
    let fonte = FonteCaminho(origem.clone());
    let metricas = Metricas::desligada();
    let envio = enviar::enviar_fonte_com_prazos(
        &eu,
        &fonte,
        addr,
        Arc::new(move |e| guarda.lock().unwrap().push(e)),
        sem_cancelamento(),
        &metricas,
        0,
        &|_| Ok(()),
        Prazos {
            resposta: Duration::from_secs(1),
            inatividade: Duration::from_millis(500),
            ..Default::default()
        },
    );
    let acabou = timeout(Duration::from_secs(10), envio).await.is_ok();
    let _ = std::fs::remove_file(&origem);
    let vistos = vistos.lock().unwrap().clone();
    (acabou, vistos)
}

#[tokio::test(flavor = "multi_thread")]
async fn destino_mudo_nao_prende_quem_envia() {
    // Aceita a ligação e nunca responde.
    let escuta = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let addr = escuta.local_addr().unwrap();
    tokio::spawn(async move {
        let _aberta = escuta.accept().await;
        sleep(Duration::from_secs(600)).await;
    });
    let (acabou, _) = envio_curto("mudo", addr, 1).await;
    assert!(acabou, "quem envia ficou preso");
}

/// Um destino que aceita a oferta e depois ignora os blocos. Aceita com a raiz
/// certa — a de um ficheiro de `tamanho` bytes a 1, o que os testes enviam —,
/// senão quem envia recusa o `Aceite` antes de mandar o que quer que seja.
async fn destino_que_encrava(tamanho: usize) -> std::net::SocketAddr {
    let publica = Identity::generate("encravado").public();
    let id = hex::encode(Manifest::from_bytes("f", &vec![1u8; tamanho]).root);
    let app = Router::new()
        .route("/identidade", get(move || async move { Json(publica) }))
        .route(
            "/transferencia",
            post(move || async move { Json(Aceite { versao: VERSAO, id, tenho: 0, sessao: "ab".into() }) })
            .layer(DefaultBodyLimit::disable()),
        )
        .route(
            "/transferencia/{id}/blocos",
            put(|corpo: Body| async move {
                sleep(Duration::from_secs(600)).await;
                drop(corpo);
            }),
        );
    let escuta = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let addr = escuta.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(escuta, app).await });
    addr
}

#[tokio::test(flavor = "multi_thread")]
async fn destino_que_para_de_ler_ou_de_responder_acaba_em_falhou() {
    // Pequeno: sai tudo e a resposta não vem. Grande: encrava a meio.
    for (nome, tamanho) in [("sem-resposta", 100), ("sem-ler", 64 * BLOCO)] {
        let inicio = std::time::Instant::now();
        let (acabou, vistos) = envio_curto(nome, destino_que_encrava(tamanho).await, tamanho).await;
        assert!(acabou, "{nome}: quem envia ficou preso");
        // Quem envia aguenta o dobro do prazo de quem recebe (aqui 500 ms), para
        // a explicação do outro lado chegar primeiro.
        assert!(inicio.elapsed() >= Duration::from_millis(950), "{nome}: desistiu cedo demais");
        assert!(vistos.iter().any(falhou), "{nome}: sem evento de falha");
    }
}

// --- O parcial muda debaixo dos pés do recetor ------------------------------

/// Manda os blocos de uma só vez e devolve a linha de estado da resposta, se
/// chegar: o recetor recusa sem ler o corpo, e no Windows isso corta a ligação
/// antes de a resposta se ler.
async fn mandar(r: &Recetor, alvo: &str, blocos: &[Vec<u8>]) -> Option<String> {
    let corpo = blocos.concat();
    let mut put = r.abrir_put(alvo, corpo.len()).await;
    // O recetor pode recusar e fechar antes de o corpo sair todo.
    let _ = put.write_all(&corpo).await;
    let mut estado = [0u8; 12];
    put.read_exact(&mut estado).await.ok()?;
    Some(String::from_utf8_lossy(&estado).into_owned())
}

/// Há um bloco bom em disco, a oferta conta com ele, e `estraga` mexe no
/// parcial antes de chegarem os restantes. Nada pode ser publicado.
async fn parcial_mexido_depois_da_oferta(nome: &str, estraga: impl Fn(&Path)) {
    let r = Recetor::novo(nome).await;
    let d = dados(3 * BLOCO + 100, 31);
    let parcial = r.parcial("f.bin", &d);
    std::fs::write(&parcial, &d[..BLOCO]).unwrap();
    let (alvo, blocos) = r.propor("f.bin", &d).await;
    assert!(alvo.contains("de=1&"), "a oferta devia contar com o bloco em disco");
    // Para a data de alteração poder mudar em qualquer sistema de ficheiros.
    sleep(Duration::from_millis(50)).await;
    estraga(&parcial);
    if let Some(estado) = mandar(&r, &alvo, &blocos[1..]).await {
        assert_eq!(estado, "HTTP/1.1 400");
    }
    assert!(r.espera(falhou, 5).await);
    assert!(!r.pasta().join("f.bin").exists(), "publicou um ficheiro errado");
}

#[tokio::test(flavor = "multi_thread")]
async fn parcial_apagado_depois_da_oferta_nao_e_publicado() {
    parcial_mexido_depois_da_oferta("apagado", |p| std::fs::remove_file(p).unwrap()).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn parcial_reescrito_depois_da_oferta_nao_e_publicado() {
    parcial_mexido_depois_da_oferta("reescrito", |p| std::fs::write(p, vec![0u8; BLOCO]).unwrap()).await;
}

/// Troca o parcial por outro ficheiro, de `tamanho` bytes, já com blocos a
/// chegar.
async fn parcial_trocado_durante_a_rececao(nome: &str, tamanho: usize) {
    let r = Recetor::novo(nome).await;
    let d = dados(3 * BLOCO, 32);
    let (alvo, blocos) = r.propor("f.bin", &d).await;
    let mut put = r.abrir_put(&alvo, blocos.iter().map(Vec::len).sum()).await;
    put.write_all(&blocos[0]).await.unwrap();
    let parcial = r.parcial("f.bin", &d);
    timeout(Duration::from_secs(5), async {
        while std::fs::metadata(&parcial).map_or(0, |m| m.len()) < BLOCO as u64 {
            sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("o primeiro bloco não chegou ao disco");
    std::fs::rename(&parcial, r.raiz.join("levado")).unwrap();
    std::fs::write(&parcial, vec![0u8; tamanho]).unwrap();
    put.write_all(&blocos[1]).await.unwrap();
    put.write_all(&blocos[2]).await.unwrap();
    assert!(r.espera(falhou, 5).await, "deu por recebido um ficheiro que não é o que escreveu");
    assert!(!r.pasta().join("f.bin").exists(), "publicou um ficheiro errado");
}

#[tokio::test(flavor = "multi_thread")]
async fn parcial_trocado_a_meio_por_um_mais_curto_nao_e_publicado() {
    parcial_trocado_durante_a_rececao("trocado-curto", BLOCO).await;
}

// No Windows só o tamanho denuncia a troca.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn parcial_trocado_a_meio_por_um_do_mesmo_tamanho_nao_e_publicado() {
    parcial_trocado_durante_a_rececao("trocado-igual", 3 * BLOCO).await;
}

/// Quem envia escolhe o nome, e pode escolher o de um parcial: o seu (o
/// ficheiro era apagado e dado por recebido) ou o de outra transferência.
#[tokio::test(flavor = "multi_thread")]
async fn nome_de_um_parcial_nao_e_nome_de_ficheiro_recebido() {
    let r = Recetor::novo("nome-parcial").await;
    let d = dados(BLOCO + 100, 33);
    let proprio = r.parcial("", &d);
    let nome = proprio.file_name().unwrap().to_str().unwrap().to_string();
    r.enviar(&nome, &d).await;
    assert!(!proprio.exists(), "ficou um ficheiro com nome de parcial");
    igual(&r.pasta().join(format!("{nome}_")), &d);
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn ligacao_simbolica_no_lugar_do_parcial_nao_toca_no_alvo() {
    let r = Recetor::novo("ligacao").await;
    let d = dados(BLOCO + 100, 34);
    let alheio = r.raiz.join("alheio");
    std::fs::write(&alheio, b"nao mexer").unwrap();
    std::os::unix::fs::symlink(&alheio, r.parcial("f.bin", &d)).unwrap();
    r.enviar("f.bin", &d).await;
    igual(&alheio, b"nao mexer");
    igual(&r.pasta().join("f.bin"), &d);
}

/// Abre uma vez (para o manifesto) e falha quando se vai enviar.
struct SoAbreUmaVez(PathBuf, std::sync::atomic::AtomicBool);

impl pombo_correio_rede::Fonte for SoAbreUmaVez {
    fn nome(&self) -> String {
        "some.bin".into()
    }
    fn abrir(&self) -> std::io::Result<std::fs::File> {
        if self.1.swap(true, std::sync::atomic::Ordering::Relaxed) {
            return Err(std::io::ErrorKind::NotFound.into());
        }
        std::fs::File::open(&self.0)
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ficheiro_que_desaparece_antes_de_sair_nao_deixa_o_envio_aberto() {
    let r = Recetor::novo("some").await;
    let origem = r.raiz.join("some.bin");
    std::fs::write(&origem, [1u8; 100]).unwrap();
    let vistos: Arc<Mutex<Vec<Evento>>> = Default::default();
    let guarda = vistos.clone();
    let desfecho = enviar::enviar_fonte(
        &Identity::generate("emissor"),
        &SoAbreUmaVez(origem, Default::default()),
        ([127, 0, 0, 1], r.porta).into(),
        Arc::new(move |e| guarda.lock().unwrap().push(e)),
        sem_cancelamento(),
        &Metricas::desligada(),
        0,
        &|_| Ok(()),
    )
    .await;
    assert!(desfecho.is_err());
    // Um cartão aberto pela oferta tinha de ser fechado; sem oferta não há cartão.
    let vistos = vistos.lock().unwrap();
    assert!(!vistos.iter().any(|e| matches!(e, Evento::Oferta { .. })), "ficou um envio «a passar»");
}

#[tokio::test(flavor = "multi_thread")]
async fn ofertas_sem_blocos_tem_um_limite() {
    let r = Recetor::novo("limite").await;
    let eu = Identity::generate("emissor");
    let oferecer = async |n: u64| {
        let manifesto = Manifest::from_bytes("f.bin", &dados(64, 1001 + 2 * n)); // sementes ímpares: dados diferentes
        let chave = TransferKey::generate();
        let selado = seal_manifest(&chave, &serde_json::to_vec(&manifesto).unwrap());
        r.oferecer(&oferta(&eu, &chave, &r.publica, selado)).await.status().as_u16()
    };
    for n in 0..32 {
        assert_eq!(oferecer(n).await, 200, "oferta {n}");
    }
    assert_eq!(oferecer(32).await, 503);
    // Repetir uma que já está à espera não conta como nova.
    assert_eq!(oferecer(0).await, 200);
}
