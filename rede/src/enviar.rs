//! Lado de quem envia.

use anyhow::{Context, Result, bail};
use pombo_correio_core::{
    chunk::Manifest,
    crypto::{Envelope, TransferKey, seal_chunk, seal_manifest},
    identity::{Identity, PublicIdentity},
};
use tokio::io::{AsyncReadExt, AsyncSeekExt};

use std::{
    sync::{Arc, Mutex, atomic::Ordering::Relaxed},
    time::{Duration, Instant},
};

use crate::{
    Cancelar, Evento, Ouvinte, Prazos,
    protocolo::{Aceite, Oferta, Recusa, Recusado, VERSAO},
    textos,
};

/// Traduz um erro de rede numa frase que alguém sem conhecimentos técnicos
/// entenda. O erro cru do `reqwest` — "error sending request for url ..." — não
/// diz nada a quem só quer saber se o ficheiro chegou.
fn amigavel(e: &reqwest::Error) -> String {
    if e.is_connect() {
        textos::SEM_LIGACAO.into()
    } else if e.is_timeout() {
        textos::DEMOROU.into()
    } else {
        // A meio de um upload, a ligação a cair pode ser rede ou o outro lado a
        // cancelar — não há como distinguir por HTTP. A mensagem é neutra e
        // convida a retomar, que é seguro: o parcial ficou do outro lado.
        textos::LIGACAO_TERMINOU.into()
    }
}

/// O que o destino respondeu numa recusa: o código, se o trouxer; uma app antiga
/// só manda texto, e então é ele que se mostra.
async fn recusa_de(resposta: reqwest::Response) -> (Option<Recusa>, String) {
    ler_recusa(&resposta.text().await.unwrap_or_default())
}

fn ler_recusa(corpo: &str) -> (Option<Recusa>, String) {
    match serde_json::from_str::<Recusado>(corpo) {
        Ok(r) => (Some(r.codigo), textos::para_quem_envia(r.codigo).into()),
        Err(_) if corpo.trim().is_empty() => (None, textos::para_quem_envia(Recusa::Desconhecido).into()),
        Err(_) => (None, crate::legivel(corpo)),
    }
}

/// A proposta foi recusada por o destino ainda não aceitar este aparelho: pelo
/// código, ou pelo 401 sem código de uma app de antes dos códigos.
fn e_por_aceitar(estado: u16, codigo: Option<Recusa>) -> bool {
    codigo == Some(Recusa::PorAceitar) || (codigo.is_none() && estado == 401)
}

/// Um `Aceite` tem de bater certo com o que se ofereceu: a mesma raiz, não
/// mais blocos do que o ficheiro tem, e uma sessão que possa ir num URL. Senão
/// é um destino que mente ou uma resposta forjada, e dizer «enviado» seria
/// falso. Fica de fora o «já tenho tudo» legítimo, que só um recibo assinado
/// distingue de uma mentira (enviar-3).
fn conferir_aceite(aceite: &Aceite, manifesto: &Manifest) -> Result<()> {
    if aceite.versao != VERSAO {
        bail!(textos::para_quem_envia(Recusa::VersaoDiferente));
    }
    let sessao_boa = aceite.sessao.len() <= 64 && aceite.sessao.chars().all(|c| c.is_ascii_hexdigit());
    if aceite.id != hex::encode(manifesto.root) || aceite.tenho > manifesto.expected_chunks() || !sessao_boa {
        bail!(textos::ACEITE_INVALIDO);
    }
    Ok(())
}

#[cfg(test)]
mod testes_recusa {
    use super::*;

    #[test]
    fn um_401_sem_codigo_e_por_aceitar_como_nas_apps_antigas() {
        // Com o código novo, com o texto da versão anterior, sem corpo nenhum.
        assert!(e_por_aceitar(401, Some(Recusa::PorAceitar)));
        assert!(e_por_aceitar(401, ler_recusa("o destino ainda não aceitou este aparelho").0));
        assert!(e_por_aceitar(401, ler_recusa("").0));
        // Outro código manda, mesmo com 401; e outro estado sem código não é.
        assert!(!e_por_aceitar(401, Some(Recusa::Revogado)));
        assert!(!e_por_aceitar(403, None));
    }

    /// Arame: o 401 é dívida de compatibilidade (o RFC 9110 guarda-o para
    /// credenciais e exige `WWW-Authenticate`). Vive só até à reinstalação
    /// única, que muda a versão do protocolo. Quando este teste falhar, tira-se
    /// o 401 (passa a 403, com o código) e este teste com ele.
    #[test]
    fn o_401_antigo_sai_na_reinstalacao() {
        assert_eq!(VERSAO, 2, "mudou a versão: é a reinstalação; tira o 401 «por aceitar» (PLANO, Transição)");
    }

    #[test]
    fn um_aceite_que_nao_bate_com_a_oferta_e_recusado() {
        let manifesto = Manifest::from_reader("f", std::io::Cursor::new(vec![1u8; 3 << 20])).unwrap();
        let bom = Aceite {
            versao: VERSAO,
            id: hex::encode(manifesto.root),
            tenho: 1,
            sessao: "ab".repeat(16),
        };
        conferir_aceite(&bom, &manifesto).unwrap();
        // «Já tenho tudo» passa (sem recibo, não se distingue de uma mentira).
        let total = manifesto.expected_chunks();
        conferir_aceite(&Aceite { tenho: total, sessao: String::new(), ..bom.clone() }, &manifesto).unwrap();
        for mau in [
            Aceite { tenho: total + 1, ..bom.clone() },
            Aceite { id: "nao-e-a-raiz".into(), ..bom.clone() },
            Aceite { sessao: "../../x".into(), ..bom.clone() },
            Aceite { versao: VERSAO + 1, ..bom.clone() },
        ] {
            assert!(conferir_aceite(&mau, &manifesto).is_err(), "passou: {mau:?}");
        }
    }

    #[test]
    fn mostra_o_texto_do_codigo_e_aguenta_apps_antigas_e_novas() {
        let (c, t) = ler_recusa(r#"{"codigo":"ocupado","detalhe":"x"}"#);
        assert_eq!((c, t.as_str()), (Some(Recusa::Ocupado), textos::para_quem_envia(Recusa::Ocupado)));
        // Mais nova: código que esta não conhece.
        assert_eq!(ler_recusa(r#"{"codigo":"de_amanha"}"#).0, Some(Recusa::Desconhecido));
        // Mais antiga: só texto, que se mostra limpo.
        assert_eq!(ler_recusa("assinatura inválida\u{1b}[2J"), (None, "assinatura inválida?[2J".into()));
        assert_eq!(ler_recusa("").1, textos::para_quem_envia(Recusa::Desconhecido));
    }
}

/// Como acabou uma transferência que chegou a ser proposta. Os erros anteriores
/// à proposta (ligar, abrir o ficheiro, ser recusado) vêm como `Err`.
///
/// Quem tem interface fica a saber pelos eventos; isto é para quem precisa de
/// um resultado, como o código de saída do terminal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Desfecho {
    Enviado,
    Cancelado,
    Falhou,
}

/// Lê de `dentro` até `cancelar` ficar ligado; daí em diante, dá erro.
struct LeitorCancelavel<R> {
    dentro: R,
    cancelar: Cancelar,
}

impl<R: std::io::Read> std::io::Read for LeitorCancelavel<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.cancelar.load(Relaxed) {
            return Err(std::io::Error::other("cancelado"));
        }
        self.dentro.read(buf)
    }
}

/// Decide se se pode cifrar para a identidade que o destino apresentou. Em
/// produção é [`crate::destinos::Destinos::conferir`]; um `Err` para o envio
/// antes de sair o que quer que seja.
pub type Porteiro<'a> = &'a (dyn Fn(&PublicIdentity) -> Result<()> + Sync);

/// O destino ainda não aceitou este aparelho. Nada saiu; quando o aceitar,
/// repete-se o envio.
#[derive(Debug, Clone)]
pub struct PorAceitar {
    pub destino: PublicIdentity,
}

impl std::fmt::Display for PorAceitar {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "«{}» ainda não aceitou este aparelho", crate::mostravel(&self.destino.label))
    }
}

impl std::error::Error for PorAceitar {}

/// Quando é que o envio andou pela última vez.
struct Pulso {
    ultimo: Instant,
    /// Já saiu tudo: o que falta é a resposta.
    tudo_saiu: bool,
}

/// Só volta quando se deve desistir do envio: nada anda há demasiado tempo, ou
/// foi cancelado e o pedido continua preso.
async fn sem_andamento(
    pulso: &Mutex<Pulso>,
    cancelar: &Cancelar,
    a_enviar: Duration,
    no_fim: Duration,
    apos_cancelar: Duration,
) {
    let fatia = Duration::from_millis(100).min(a_enviar / 4);
    let mut cancelado_desde = None;
    loop {
        tokio::time::sleep(fatia).await;
        {
            let p = pulso.lock().unwrap();
            let limite = if p.tudo_saiu { no_fim } else { a_enviar };
            if p.ultimo.elapsed() >= limite {
                return;
            }
        }
        if cancelar.load(Relaxed)
            && cancelado_desde.get_or_insert_with(Instant::now).elapsed() >= apos_cancelar
        {
            return;
        }
    }
}

/// Fixa o tipo do fluxo produzido pela macro.
///
/// `try_stream!` não permite anotar os tipos e o `wrap_stream` é genérico
/// demais para os inferir. Uma identidade tipada resolve-o sem custo.
fn tipar<S: futures_util::Stream<Item = std::io::Result<bytes::Bytes>>>(s: S) -> S {
    s
}

/// Lê um bloco inteiro, insistindo até o encher.
///
/// O mesmo cuidado do manifesto: `read` pode devolver menos do que foi pedido
/// sem estar no fim. Sem isto, os blocos sairiam com tamanhos que não batem
/// certo com o manifesto e nada abriria do outro lado.
async fn ler_bloco<R: AsyncReadExt + Unpin>(r: &mut R, buf: &mut [u8]) -> std::io::Result<usize> {
    let mut cheio = 0;
    while cheio < buf.len() {
        match r.read(&mut buf[cheio..]).await? {
            0 => break,
            n => cheio += n,
        }
    }
    Ok(cheio)
}

/// Envia um ficheiro identificado por um caminho no disco (desktop, CLI).
///
/// Fino invólucro sobre [`enviar_fonte`]: só embrulha o caminho numa
/// [`crate::FonteCaminho`]. Existe para os chamadores de sempre não mudarem.
#[allow(clippy::too_many_arguments)]
pub async fn enviar(
    eu: &Identity,
    ficheiro: &std::path::Path,
    destino: std::net::SocketAddr,
    ouvinte: Ouvinte,
    cancelar: Cancelar,
    metricas: &crate::Metricas,
    porta_resposta: u16,
    porteiro: Porteiro<'_>,
) -> Result<Desfecho> {
    let fonte = crate::FonteCaminho(ficheiro.to_owned());
    enviar_fonte(eu, &fonte, destino, ouvinte, cancelar, metricas, porta_resposta, porteiro).await
}

/// Envia o que quer que uma [`crate::Fonte`] descreva — no Android, um URI
/// `content://`; no desktop, um caminho.
#[allow(clippy::too_many_arguments)]
pub async fn enviar_fonte(
    eu: &Identity,
    fonte: &dyn crate::Fonte,
    destino: std::net::SocketAddr,
    ouvinte: Ouvinte,
    cancelar: Cancelar,
    metricas: &crate::Metricas,
    porta_resposta: u16,
    porteiro: Porteiro<'_>,
) -> Result<Desfecho> {
    let prazos = Prazos::default();
    enviar_fonte_com_prazos(eu, fonte, destino, ouvinte, cancelar, metricas, porta_resposta, porteiro, prazos).await
}

/// Como [`enviar_fonte`], com os prazos escolhidos por quem chama.
#[allow(clippy::too_many_arguments)]
pub async fn enviar_fonte_com_prazos(
    eu: &Identity,
    fonte: &dyn crate::Fonte,
    destino: std::net::SocketAddr,
    ouvinte: Ouvinte,
    cancelar: Cancelar,
    metricas: &crate::Metricas,
    porta_resposta: u16,
    porteiro: Porteiro<'_>,
    prazos: Prazos,
) -> Result<Desfecho> {
    // O `Display` de um endereço IPv6 já traz os parênteses retos que o URL
    // exige, por isso não é preciso tratá-lo à parte.
    let base = format!("http://{destino}");

    // Sem prazo total: um ficheiro grande demora o que demorar. Os prazos são
    // por fase.
    let cliente = reqwest::Client::builder()
        .connect_timeout(prazos.ligacao)
        .build()?;

    // Quem recebe publica a sua chave pública; é para ela que a chave da
    // transferência vai embrulhada.
    let deles: PublicIdentity = cliente
        .get(format!("{base}/identidade"))
        .timeout(prazos.resposta)
        .send()
        .await
        .context("não consegui falar com o destino")?
        .json()
        .await?;

    // Antes de selar o que quer que seja, e sobre esta mesma identidade: é para
    // ela que a chave vai embrulhada. Recusado aqui, o destino não viu mais do
    // que o pedido da identidade.
    porteiro(&deles)?;
    ouvinte(Evento::Destino { quem: deles.clone() });

    // Só agora se lê o ficheiro inteiro para o manifesto, que não depende do
    // destino: num ficheiro grande, ler antes atrasava o pedido de confirmação.
    let nome = fonte.nome();
    let aberto = fonte.abrir().context("não consegui abrir o ficheiro a enviar")?;
    // Um ficheiro grande demais diz-se já, sem o ler todo.
    if aberto.metadata().is_ok_and(|m| !Manifest::cabe(m.len())) {
        bail!("o ficheiro tem mais de 128 GiB: não se envia");
    }
    // O resumo lê o ficheiro inteiro: fora do executor, e a parar se se
    // cancelar (ainda não há cartão, mas o envio já pode cancelar-se).
    let leitor = LeitorCancelavel { dentro: aberto, cancelar: cancelar.clone() };
    let n = nome.clone();
    let resumo = tokio::task::spawn_blocking(move || Manifest::from_reader(&n, leitor)).await?;
    if cancelar.load(Relaxed) {
        ouvinte(Evento::Cancelado { id: String::new() });
        return Ok(Desfecho::Cancelado);
    }
    let manifesto = resumo?;

    let chave = TransferKey::generate();
    let manifesto_selado = seal_manifest(&chave, &serde_json::to_vec(&manifesto)?);

    let oferta = Oferta {
        versao: VERSAO,
        de: eu.public(),
        envelope: Envelope::seal(&chave, &deles)?,
        assinatura: eu.sign(&manifesto_selado),
        manifesto_selado,
        porta_resposta,
    };

    // Antes de responder, quem recebe verifica o que já tem deste ficheiro.
    let resposta = cliente
        .post(format!("{base}/transferencia"))
        .timeout(prazos.resposta + prazos.para_disco(manifesto.size))
        .json(&oferta)
        .send()
        .await
        .map_err(|e| anyhow::anyhow!(amigavel(&e)))?;

    if !resposta.status().is_success() {
        let estado = resposta.status().as_u16();
        let (codigo, texto) = recusa_de(resposta).await;
        if e_por_aceitar(estado, codigo) {
            return Err(PorAceitar { destino: deles }.into());
        }
        bail!("{texto}");
    }
    let aceite: Aceite = resposta.json().await?;
    conferir_aceite(&aceite, &manifesto)?;

    let total = manifesto.expected_chunks();
    // Abre-se a fonte de novo (handle fresco) e envolve-se no I/O assíncrono.
    // Antes de anunciar a transferência: se falhar, não fica nada por fechar.
    let mut origem = tokio::fs::File::from_std(fonte.abrir()?);
    origem
        .seek(std::io::SeekFrom::Start(
            aceite.tenho as u64 * manifesto.chunk_size as u64,
        ))
        .await?;

    ouvinte(Evento::Oferta {
        id: aceite.id.clone(),
        sessao: aceite.sessao.clone(),
        de: eu.public(),
        ficheiro: nome.clone(),
        tamanho: manifesto.size,
        nome_anterior: None,
        retoma: aceite.tenho,
        total,
    });

    if aceite.tenho >= total {
        ouvinte(Evento::Enviado { id: aceite.id.clone() });
        return Ok(Desfecho::Enviado);
    }

    metricas.registar(
        "envio_inicio",
        serde_json::json!({ "id": aceite.id, "ficheiro": nome, "tamanho": manifesto.size, "de_bloco": aceite.tenho, "total_blocos": total, "destino": destino.to_string() }),
    );
    let comeco = std::time::Instant::now();

    // Um pedido só, com os blocos a sair em fluxo. Um pedido por bloco daria
    // um ida-e-volta por MiB e limitaria o débito à latência da ligação.

    // Vigia à parte: espera que o cancelamento seja acionado e avisa quem recebe
    // por uma ligação nova, no instante em que acontece — em paralelo com o
    // envio, sem depender do timing do fluxo. Enquanto quem recebe ainda processa
    // os blocos em curso, o aviso chega e ele para pela verificação no topo do
    // ciclo. Abortada assim que o envio termina.
    let vigia = {
        let cancelar = cancelar.clone();
        let base = base.clone();
        let id = aceite.id.clone();
        let sessao = aceite.sessao.clone();
        // Assinado já: a identidade não vai para dentro da tarefa.
        let aviso = crate::protocolo::assinar_cancelamento(eu, crate::protocolo::Lado::Envio, &id, &sessao);
        tokio::spawn(async move {
            loop {
                if cancelar.load(Relaxed) {
                    crate::avisar_cancelamento(&base, &id, &sessao, &aviso).await;
                    return;
                }
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
    };

    let pulso = Arc::new(Mutex::new(Pulso { ultimo: Instant::now(), tudo_saiu: false }));
    let pulso_fluxo = pulso.clone();

    let m = manifesto.clone();
    let ouvinte_fluxo = ouvinte.clone();
    let id_fluxo = aceite.id.clone();
    let cancelar_fluxo = cancelar.clone();
    let fluxo = tipar(async_stream::try_stream! {
        let mut buf = vec![0u8; m.chunk_size as usize];
        let mut movidos: u64 = 0;
        // Um evento por bloco inundaria o IPC do Tauri a mais de cem por segundo,
        // e os eventos acumulavam-se ao ponto de o débito mostrado ficar preso
        // muito abaixo do real. Uma cadência de 100 ms chega ao olho e mantém o
        // canal livre; o último bloco desenha-se sempre, para a barra fechar.
        let mut ultimo_evento = std::time::Instant::now();
        let mut bytes_no_ultimo_evento: u64 = 0;

        for indice in aceite.tenho..total {
            // Só se chega aqui quando a ligação pede mais: é sinal de que anda.
            pulso_fluxo.lock().unwrap().ultimo = Instant::now();
            // Parar antes de ler o bloco seguinte: o que já saiu fica em disco do
            // outro lado, por isso cancelar não deita fora o trabalho feito.
            if cancelar_fluxo.load(Relaxed) {
                // Para de enviar. O aviso a quem recebe é dado por uma tarefa
                // vigia à parte (ver abaixo), para não depender do timing deste
                // fluxo.
                break;
            }

            let esperado = m.plain_len(indice).expect("índice dentro do total");
            let lido = ler_bloco(&mut origem, &mut buf[..esperado]).await?;
            if lido != esperado {
                Err(std::io::Error::other(format!(
                    "o ficheiro mudou de tamanho a meio: esperava {esperado} bytes no bloco {indice}, li {lido}"
                )))?;
            }
            yield bytes::Bytes::from(seal_chunk(&chave, indice, &buf[..esperado]));

            // Depois do `yield`: o fluxo é preguiçoso e só chega aqui quando o
            // bloco anterior saiu mesmo pela ligação. Contar antes mostraria o
            // ritmo a que se lê do disco, não o que está a ir para a rede.
            movidos += esperado as u64;
            let feitos = indice + 1;
            if feitos >= total || ultimo_evento.elapsed().as_millis() >= 100 {
                let dt = ultimo_evento.elapsed().as_secs_f64();
                let bytes_por_seg = if dt > 0.0 { (movidos - bytes_no_ultimo_evento) as f64 / dt } else { 0.0 };
                ultimo_evento = std::time::Instant::now();
                bytes_no_ultimo_evento = movidos;
                ouvinte_fluxo(Evento::Progresso { id: id_fluxo.clone(), feitos, total, bytes: movidos, bytes_por_seg });
            }
        }
        *pulso_fluxo.lock().unwrap() = Pulso { ultimo: Instant::now(), tudo_saiu: true };
    });

    let pedido = cliente
        .put(format!(
            "{base}/transferencia/{}/blocos?de={}&sessao={}",
            aceite.id, aceite.tenho, aceite.sessao
        ))
        .body(reqwest::Body::wrap_stream(fluxo))
        .send();
    let parado = prazos.inatividade * 2;
    // `None` = desistiu-se; largar o pedido corta a ligação.
    let envio = tokio::select! {
        r = pedido => Some(r),
        _ = sem_andamento(
            &pulso,
            &cancelar,
            parado,
            // No fim, quem recebe ainda sincroniza e publica o ficheiro.
            parado + prazos.para_disco(manifesto.size),
            prazos.resposta,
        ) => None,
    };

    // O envio acabou (de que maneira for): a vigia já não é precisa. Se cancelou,
    // ela já disparou o aviso; se não, estava só à espera.
    vigia.abort();

    // O cancelamento vem primeiro: interromper o fluxo deixa o servidor a
    // receber menos do que esperava, o que ele reporta como erro — mas isso é a
    // consequência do cancelamento, não uma falha a mostrar como tal.
    if cancelar.load(Relaxed) {
        metricas.registar("envio_cancelado", serde_json::json!({ "id": aceite.id }));
        // O aviso a quem recebe foi dado pela vigia, no instante do cancelamento.
        ouvinte(Evento::Cancelado { id: aceite.id });
        return Ok(Desfecho::Cancelado);
    }

    let s = comeco.elapsed().as_secs_f64();
    let enviados = manifesto.size - aceite.tenho as u64 * manifesto.chunk_size as u64;

    // A partir daqui os erros já não sobem: há um cartão de transferência que
    // precisa de ser fechado, e deixar o erro propagar deixava-o preso para
    // sempre. Reporta-se pelo evento e pelo desfecho.
    let falhou = |id: String, erro: String| {
        ouvinte(Evento::Falhou { id, erro });
        Ok(Desfecho::Falhou)
    };
    let Some(envio) = envio else {
        metricas.registar("envio_falhou", serde_json::json!({ "id": aceite.id, "erro": "sem andamento" }));
        return falhou(aceite.id, textos::PAROU.into());
    };
    match envio {
        Err(e) => {
            metricas.registar("envio_falhou", serde_json::json!({ "id": aceite.id, "erro": e.to_string() }));
            falhou(aceite.id, amigavel(&e))
        }
        // 409: foi o outro lado a cancelar. É um cancelamento, não uma falha —
        // os dois lados mostram o mesmo estado.
        Ok(r) if r.status() == reqwest::StatusCode::CONFLICT => {
            metricas.registar("envio_cancelado_pelo_destino", serde_json::json!({ "id": aceite.id }));
            ouvinte(Evento::Cancelado { id: aceite.id });
            Ok(Desfecho::Cancelado)
        }
        Ok(r) if !r.status().is_success() => {
            let (_, erro) = recusa_de(r).await;
            metricas.registar("envio_falhou", serde_json::json!({ "id": aceite.id, "erro": erro }));
            falhou(aceite.id, erro)
        }
        Ok(_) => {
            metricas.registar(
                "envio_fim",
                serde_json::json!({ "id": aceite.id, "bytes": enviados, "segundos": s, "mb_por_s": enviados as f64 / 1e6 / s.max(1e-9) }),
            );
            ouvinte(Evento::Enviado { id: aceite.id });
            Ok(Desfecho::Enviado)
        }
    }
}
