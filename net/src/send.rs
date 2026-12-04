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
    Cancel, Event, Listener, Deadlines,
    protocol::{Acceptance, Offer, Rejection, RejectionBody, VERSION},
    texts,
};

/// Traduz um erro de rede numa frase que alguém sem conhecimentos técnicos
/// entenda. O erro cru do `reqwest` — "error sending request for url ..." — não
/// diz nada a quem só quer saber se o ficheiro chegou.
fn friendly(e: &reqwest::Error) -> String {
    if e.is_connect() {
        texts::NO_CONNECTION.into()
    } else if e.is_timeout() {
        texts::TOOK.into()
    } else {
        // A meio de um upload, a ligação a cair pode ser rede ou o outro lado a
        // cancelar — não há como distinguir por HTTP. A mensagem é neutra e
        // convida a retomar, que é seguro: o parcial ficou do outro lado.
        texts::CONNECTION_ENDED.into()
    }
}

/// O que o destino respondeu numa recusa: o código, se o trouxer; uma app antiga
/// só manda texto, e então é ele que se mostra.
async fn rejection_of(reply: reqwest::Response) -> (Option<Rejection>, String) {
    read_rejection(&reply.text().await.unwrap_or_default())
}

fn read_rejection(body: &str) -> (Option<Rejection>, String) {
    match serde_json::from_str::<RejectionBody>(body) {
        Ok(r) => (Some(r.code), texts::for_sender(r.code).into()),
        Err(_) if body.trim().is_empty() => (None, texts::for_sender(Rejection::UnknownCode).into()),
        Err(_) => (None, crate::readable(body)),
    }
}

/// A proposta foi recusada por o destino ainda não aceitar este aparelho: pelo
/// código, ou pelo 401 sem código de uma app de antes dos códigos.
fn is_awaiting_acceptance(state: u16, code: Option<Rejection>) -> bool {
    code == Some(Rejection::NotYetAccepted) || (code.is_none() && state == 401)
}

/// Um `Aceite` tem de bater certo com o que se ofereceu: a mesma raiz, não
/// mais blocos do que o ficheiro tem, e uma sessão que possa ir num URL. Senão
/// é um destino que mente ou uma resposta forjada, e dizer «enviado» seria
/// falso. Fica de fora o «já tenho tudo» legítimo, que só um recibo assinado
/// distingue de uma mentira (enviar-3).
fn verify_acceptance(accepted: &Acceptance, manifest: &Manifest) -> Result<()> {
    if accepted.version != VERSION {
        bail!(texts::for_sender(Rejection::DifferentVersion));
    }
    let good_session = accepted.session.len() <= 64 && accepted.session.chars().all(|c| c.is_ascii_hexdigit());
    if accepted.id != hex::encode(manifest.root) || accepted.have > manifest.expected_chunks() || !good_session {
        bail!(texts::INVALID_ACCEPTANCE);
    }
    Ok(())
}

#[cfg(test)]
mod rejection_tests {
    use super::*;

    #[test]
    fn a_401_without_a_code_is_awaiting_acceptance_as_in_old_apps() {
        // Com o código novo, com o texto da versão anterior, sem corpo nenhum.
        assert!(is_awaiting_acceptance(401, Some(Rejection::NotYetAccepted)));
        assert!(is_awaiting_acceptance(401, read_rejection("o destino ainda não aceitou este aparelho").0));
        assert!(is_awaiting_acceptance(401, read_rejection("").0));
        // Outro código manda, mesmo com 401; e outro estado sem código não é.
        assert!(!is_awaiting_acceptance(401, Some(Rejection::Revoked)));
        assert!(!is_awaiting_acceptance(403, None));
    }

    /// Arame: o 401 é dívida de compatibilidade (o RFC 9110 guarda-o para
    /// credenciais e exige `WWW-Authenticate`). Vive só até à reinstalação
    /// única, que muda a versão do protocolo. Quando este teste falhar, tira-se
    /// o 401 (passa a 403, com o código) e este teste com ele.
    #[test]
    fn the_old_401_goes_at_the_reinstall() {
        assert_eq!(VERSION, 2, "mudou a versão: é a reinstalação; tira o 401 «por aceitar» (PLANO, Transição)");
    }

    #[test]
    fn an_acceptance_that_does_not_match_the_offer_is_rejected() {
        let manifest = Manifest::from_reader("f", std::io::Cursor::new(vec![1u8; 3 << 20])).unwrap();
        let good = Acceptance {
            version: VERSION,
            id: hex::encode(manifest.root),
            have: 1,
            session: "ab".repeat(16),
        };
        verify_acceptance(&good, &manifest).unwrap();
        // «Já tenho tudo» passa (sem recibo, não se distingue de uma mentira).
        let total = manifest.expected_chunks();
        verify_acceptance(&Acceptance { have: total, session: String::new(), ..good.clone() }, &manifest).unwrap();
        for bad in [
            Acceptance { have: total + 1, ..good.clone() },
            Acceptance { id: "nao-e-a-raiz".into(), ..good.clone() },
            Acceptance { session: "../../x".into(), ..good.clone() },
            Acceptance { version: VERSION + 1, ..good.clone() },
        ] {
            assert!(verify_acceptance(&bad, &manifest).is_err(), "passou: {bad:?}");
        }
    }

    #[test]
    fn shows_the_codes_text_and_copes_with_old_and_new_apps() {
        let (c, t) = read_rejection(r#"{"codigo":"ocupado","detalhe":"x"}"#);
        assert_eq!((c, t.as_str()), (Some(Rejection::Busy), texts::for_sender(Rejection::Busy)));
        // Mais nova: código que esta não conhece.
        assert_eq!(read_rejection(r#"{"codigo":"de_amanha"}"#).0, Some(Rejection::UnknownCode));
        // Mais antiga: só texto, que se mostra limpo.
        assert_eq!(read_rejection("assinatura inválida\u{1b}[2J"), (None, "assinatura inválida?[2J".into()));
        assert_eq!(read_rejection("").1, texts::for_sender(Rejection::UnknownCode));
    }
}

/// Como acabou uma transferência que chegou a ser proposta. Os erros anteriores
/// à proposta (ligar, abrir o ficheiro, ser recusado) vêm como `Err`.
///
/// Quem tem interface fica a saber pelos eventos; isto é para quem precisa de
/// um resultado, como o código de saída do terminal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Sent,
    Cancelled,
    Failed,
}

/// Lê de `dentro` até `cancelar` ficar ligado; daí em diante, dá erro.
struct CancellableReader<R> {
    inside: R,
    cancel: Cancel,
}

impl<R: std::io::Read> std::io::Read for CancellableReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.cancel.load(Relaxed) {
            return Err(std::io::Error::other("cancelado"));
        }
        self.inside.read(buf)
    }
}

/// Decide se se pode cifrar para a identidade que o destino apresentou. Em
/// produção é [`crate::destinations::Destinos::conferir`]; um `Err` para o envio
/// antes de sair o que quer que seja.
pub type Gatekeeper<'a> = &'a (dyn Fn(&PublicIdentity) -> Result<()> + Sync);

/// O destino ainda não aceitou este aparelho. Nada saiu; quando o aceitar,
/// repete-se o envio.
#[derive(Debug, Clone)]
pub struct NotYetAccepted {
    pub destination: PublicIdentity,
}

impl std::fmt::Display for NotYetAccepted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "«{}» ainda não aceitou este aparelho", crate::displayable(&self.destination.label))
    }
}

impl std::error::Error for NotYetAccepted {}

/// Quando é que o envio andou pela última vez.
struct Pulse {
    last: Instant,
    /// Já saiu tudo: o que falta é a resposta.
    all_left: bool,
}

/// Só volta quando se deve desistir do envio: nada anda há demasiado tempo, ou
/// foi cancelado e o pedido continua preso.
async fn no_progress(
    pulse: &Mutex<Pulse>,
    cancel: &Cancel,
    sending: Duration,
    at_end: Duration,
    after_cancel: Duration,
) {
    let slice = Duration::from_millis(100).min(sending / 4);
    let mut cancelled_since = None;
    loop {
        tokio::time::sleep(slice).await;
        {
            let p = pulse.lock().unwrap();
            let limit = if p.all_left { at_end } else { sending };
            if p.last.elapsed() >= limit {
                return;
            }
        }
        if cancel.load(Relaxed)
            && cancelled_since.get_or_insert_with(Instant::now).elapsed() >= after_cancel
        {
            return;
        }
    }
}

/// Fixa o tipo do fluxo produzido pela macro.
///
/// `try_stream!` não permite anotar os tipos e o `wrap_stream` é genérico
/// demais para os inferir. Uma identidade tipada resolve-o sem custo.
fn type_it<S: futures_util::Stream<Item = std::io::Result<bytes::Bytes>>>(s: S) -> S {
    s
}

/// Lê um bloco inteiro, insistindo até o encher.
///
/// O mesmo cuidado do manifesto: `read` pode devolver menos do que foi pedido
/// sem estar no fim. Sem isto, os blocos sairiam com tamanhos que não batem
/// certo com o manifesto e nada abriria do outro lado.
async fn read_chunk<R: AsyncReadExt + Unpin>(r: &mut R, buf: &mut [u8]) -> std::io::Result<usize> {
    let mut full = 0;
    while full < buf.len() {
        match r.read(&mut buf[full..]).await? {
            0 => break,
            n => full += n,
        }
    }
    Ok(full)
}

/// Envia um ficheiro identificado por um caminho no disco (desktop, CLI).
///
/// Fino invólucro sobre [`enviar_fonte`]: só embrulha o caminho numa
/// [`crate::FonteCaminho`]. Existe para os chamadores de sempre não mudarem.
#[allow(clippy::too_many_arguments)]
pub async fn send(
    me: &Identity,
    file: &std::path::Path,
    destination: std::net::SocketAddr,
    listener: Listener,
    cancel: Cancel,
    metrics: &crate::Metrics,
    reply_port: u16,
    gatekeeper: Gatekeeper<'_>,
) -> Result<Outcome> {
    let source = crate::PathSource(file.to_owned());
    send_source(me, &source, destination, listener, cancel, metrics, reply_port, gatekeeper).await
}

/// Envia o que quer que uma [`crate::Fonte`] descreva — no Android, um URI
/// `content://`; no desktop, um caminho.
#[allow(clippy::too_many_arguments)]
pub async fn send_source(
    me: &Identity,
    source: &dyn crate::Source,
    destination: std::net::SocketAddr,
    listener: Listener,
    cancel: Cancel,
    metrics: &crate::Metrics,
    reply_port: u16,
    gatekeeper: Gatekeeper<'_>,
) -> Result<Outcome> {
    let deadlines = Deadlines::default();
    send_source_with_deadlines(me, source, destination, listener, cancel, metrics, reply_port, gatekeeper, deadlines).await
}

/// Como [`enviar_fonte`], com os prazos escolhidos por quem chama.
#[allow(clippy::too_many_arguments)]
pub async fn send_source_with_deadlines(
    me: &Identity,
    source: &dyn crate::Source,
    destination: std::net::SocketAddr,
    listener: Listener,
    cancel: Cancel,
    metrics: &crate::Metrics,
    reply_port: u16,
    gatekeeper: Gatekeeper<'_>,
    deadlines: Deadlines,
) -> Result<Outcome> {
    // O `Display` de um endereço IPv6 já traz os parênteses retos que o URL
    // exige, por isso não é preciso tratá-lo à parte.
    let base = format!("http://{destination}");

    // Sem prazo total: um ficheiro grande demora o que demorar. Os prazos são
    // por fase.
    let client = reqwest::Client::builder()
        .connect_timeout(deadlines.link)
        .build()?;

    // Quem recebe publica a sua chave pública; é para ela que a chave da
    // transferência vai embrulhada.
    let theirs: PublicIdentity = client
        .get(format!("{base}/identidade"))
        .timeout(deadlines.reply)
        .send()
        .await
        .context("não consegui falar com o destino")?
        .json()
        .await?;

    // Antes de selar o que quer que seja, e sobre esta mesma identidade: é para
    // ela que a chave vai embrulhada. Recusado aqui, o destino não viu mais do
    // que o pedido da identidade.
    gatekeeper(&theirs)?;
    listener(Event::Destination { who: theirs.clone() });

    // Só agora se lê o ficheiro inteiro para o manifesto, que não depende do
    // destino: num ficheiro grande, ler antes atrasava o pedido de confirmação.
    let name = source.name();
    let opened = source.open().context("não consegui abrir o ficheiro a enviar")?;
    // Um ficheiro grande demais diz-se já, sem o ler todo.
    if opened.metadata().is_ok_and(|m| !Manifest::fits(m.len())) {
        bail!("o ficheiro tem mais de 128 GiB: não se envia");
    }
    // O resumo lê o ficheiro inteiro: fora do executor, e a parar se se
    // cancelar (ainda não há cartão, mas o envio já pode cancelar-se).
    let reader = CancellableReader { inside: opened, cancel: cancel.clone() };
    let n = name.clone();
    let summary = tokio::task::spawn_blocking(move || Manifest::from_reader(&n, reader)).await?;
    if cancel.load(Relaxed) {
        listener(Event::Cancelled { id: String::new() });
        return Ok(Outcome::Cancelled);
    }
    let manifest = summary?;

    let key = TransferKey::generate();
    let sealed_manifest = seal_manifest(&key, &serde_json::to_vec(&manifest)?);

    let offer = Offer {
        version: VERSION,
        from: me.public(),
        envelope: Envelope::seal(&key, &theirs)?,
        signature: me.sign(&sealed_manifest),
        sealed_manifest,
        reply_port,
    };

    // Antes de responder, quem recebe verifica o que já tem deste ficheiro.
    let reply = client
        .post(format!("{base}/transferencia"))
        .timeout(deadlines.reply + deadlines.disk_slack(manifest.size))
        .json(&offer)
        .send()
        .await
        .map_err(|e| anyhow::anyhow!(friendly(&e)))?;

    if !reply.status().is_success() {
        let state = reply.status().as_u16();
        let (code, text) = rejection_of(reply).await;
        if is_awaiting_acceptance(state, code) {
            return Err(NotYetAccepted { destination: theirs }.into());
        }
        bail!("{text}");
    }
    let accepted: Acceptance = reply.json().await?;
    verify_acceptance(&accepted, &manifest)?;

    let total = manifest.expected_chunks();
    // Abre-se a fonte de novo (handle fresco) e envolve-se no I/O assíncrono.
    // Antes de anunciar a transferência: se falhar, não fica nada por fechar.
    let mut source_path = tokio::fs::File::from_std(source.open()?);
    source_path
        .seek(std::io::SeekFrom::Start(
            accepted.have as u64 * manifest.chunk_size as u64,
        ))
        .await?;

    listener(Event::Offer {
        id: accepted.id.clone(),
        session: accepted.session.clone(),
        from: me.public(),
        file: name.clone(),
        size: manifest.size,
        previous_name: None,
        resume: accepted.have,
        total,
    });

    if accepted.have >= total {
        listener(Event::Sent { id: accepted.id.clone() });
        return Ok(Outcome::Sent);
    }

    metrics.register_it(
        "envio_inicio",
        serde_json::json!({ "id": accepted.id, "ficheiro": name, "tamanho": manifest.size, "de_bloco": accepted.have, "total_blocos": total, "destino": destination.to_string() }),
    );
    let beginning = std::time::Instant::now();

    // Um pedido só, com os blocos a sair em fluxo. Um pedido por bloco daria
    // um ida-e-volta por MiB e limitaria o débito à latência da ligação.

    // Vigia à parte: espera que o cancelamento seja acionado e avisa quem recebe
    // por uma ligação nova, no instante em que acontece — em paralelo com o
    // envio, sem depender do timing do fluxo. Enquanto quem recebe ainda processa
    // os blocos em curso, o aviso chega e ele para pela verificação no topo do
    // ciclo. Abortada assim que o envio termina.
    let watch = {
        let cancel = cancel.clone();
        let base = base.clone();
        let id = accepted.id.clone();
        let session = accepted.session.clone();
        // Assinado já: a identidade não vai para dentro da tarefa.
        let notice = crate::protocol::sign_cancellation(me, crate::protocol::Side::Sending, &id, &session);
        tokio::spawn(async move {
            loop {
                if cancel.load(Relaxed) {
                    crate::notify_cancellation(&base, &id, &session, &notice).await;
                    return;
                }
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
    };

    let pulse = Arc::new(Mutex::new(Pulse { last: Instant::now(), all_left: false }));
    let pulse_stream = pulse.clone();

    let m = manifest.clone();
    let stream_listener = listener.clone();
    let stream_id = accepted.id.clone();
    let cancel_stream = cancel.clone();
    let stream = type_it(async_stream::try_stream! {
        let mut buf = vec![0u8; m.chunk_size as usize];
        let mut moved: u64 = 0;
        // Um evento por bloco inundaria o IPC do Tauri a mais de cem por segundo,
        // e os eventos acumulavam-se ao ponto de o débito mostrado ficar preso
        // muito abaixo do real. Uma cadência de 100 ms chega ao olho e mantém o
        // canal livre; o último bloco desenha-se sempre, para a barra fechar.
        let mut last_event = std::time::Instant::now();
        let mut bytes_at_last_event: u64 = 0;

        for index in accepted.have..total {
            // Só se chega aqui quando a ligação pede mais: é sinal de que anda.
            pulse_stream.lock().unwrap().last = Instant::now();
            // Parar antes de ler o bloco seguinte: o que já saiu fica em disco do
            // outro lado, por isso cancelar não deita fora o trabalho feito.
            if cancel_stream.load(Relaxed) {
                // Para de enviar. O aviso a quem recebe é dado por uma tarefa
                // vigia à parte (ver abaixo), para não depender do timing deste
                // fluxo.
                break;
            }

            let expected = m.plain_len(index).expect("índice dentro do total");
            let parsed = read_chunk(&mut source_path, &mut buf[..expected]).await?;
            if parsed != expected {
                Err(std::io::Error::other(format!(
                    "o ficheiro mudou de tamanho a meio: esperava {expected} bytes no bloco {index}, li {parsed}"
                )))?;
            }
            yield bytes::Bytes::from(seal_chunk(&key, index, &buf[..expected]));

            // Depois do `yield`: o fluxo é preguiçoso e só chega aqui quando o
            // bloco anterior saiu mesmo pela ligação. Contar antes mostraria o
            // ritmo a que se lê do disco, não o que está a ir para a rede.
            moved += expected as u64;
            let done = index + 1;
            if done >= total || last_event.elapsed().as_millis() >= 100 {
                let dt = last_event.elapsed().as_secs_f64();
                let bytes_per_sec = if dt > 0.0 { (moved - bytes_at_last_event) as f64 / dt } else { 0.0 };
                last_event = std::time::Instant::now();
                bytes_at_last_event = moved;
                stream_listener(Event::Progress { id: stream_id.clone(), done, total, bytes: moved, bytes_per_sec });
            }
        }
        *pulse_stream.lock().unwrap() = Pulse { last: Instant::now(), all_left: true };
    });

    let request = client
        .put(format!(
            "{base}/transferencia/{}/blocos?de={}&sessao={}",
            accepted.id, accepted.have, accepted.session
        ))
        .body(reqwest::Body::wrap_stream(stream))
        .send();
    let stalled = deadlines.inactivity * 2;
    // `None` = desistiu-se; largar o pedido corta a ligação.
    let outgoing = tokio::select! {
        r = request => Some(r),
        _ = no_progress(
            &pulse,
            &cancel,
            stalled,
            // No fim, quem recebe ainda sincroniza e publica o ficheiro.
            stalled + deadlines.disk_slack(manifest.size),
            deadlines.reply,
        ) => None,
    };

    // O envio acabou (de que maneira for): a vigia já não é precisa. Se cancelou,
    // ela já disparou o aviso; se não, estava só à espera.
    watch.abort();

    // O cancelamento vem primeiro: interromper o fluxo deixa o servidor a
    // receber menos do que esperava, o que ele reporta como erro — mas isso é a
    // consequência do cancelamento, não uma falha a mostrar como tal.
    if cancel.load(Relaxed) {
        metrics.register_it("envio_cancelado", serde_json::json!({ "id": accepted.id }));
        // O aviso a quem recebe foi dado pela vigia, no instante do cancelamento.
        listener(Event::Cancelled { id: accepted.id });
        return Ok(Outcome::Cancelled);
    }

    let s = beginning.elapsed().as_secs_f64();
    let sent = manifest.size - accepted.have as u64 * manifest.chunk_size as u64;

    // A partir daqui os erros já não sobem: há um cartão de transferência que
    // precisa de ser fechado, e deixar o erro propagar deixava-o preso para
    // sempre. Reporta-se pelo evento e pelo desfecho.
    let failed = |id: String, error: String| {
        listener(Event::Failed { id, error });
        Ok(Outcome::Failed)
    };
    let Some(outgoing) = outgoing else {
        metrics.register_it("envio_falhou", serde_json::json!({ "id": accepted.id, "erro": "sem andamento" }));
        return failed(accepted.id, texts::STOPPED.into());
    };
    match outgoing {
        Err(e) => {
            metrics.register_it("envio_falhou", serde_json::json!({ "id": accepted.id, "erro": e.to_string() }));
            failed(accepted.id, friendly(&e))
        }
        // 409: foi o outro lado a cancelar. É um cancelamento, não uma falha —
        // os dois lados mostram o mesmo estado.
        Ok(r) if r.status() == reqwest::StatusCode::CONFLICT => {
            metrics.register_it("envio_cancelado_pelo_destino", serde_json::json!({ "id": accepted.id }));
            listener(Event::Cancelled { id: accepted.id });
            Ok(Outcome::Cancelled)
        }
        Ok(r) if !r.status().is_success() => {
            let (_, error) = rejection_of(r).await;
            metrics.register_it("envio_falhou", serde_json::json!({ "id": accepted.id, "erro": error }));
            failed(accepted.id, error)
        }
        Ok(_) => {
            metrics.register_it(
                "envio_fim",
                serde_json::json!({ "id": accepted.id, "bytes": sent, "segundos": s, "mb_por_s": sent as f64 / 1e6 / s.max(1e-9) }),
            );
            listener(Event::Sent { id: accepted.id });
            Ok(Outcome::Sent)
        }
    }
}
