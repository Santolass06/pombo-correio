//! Transferência pela rede: descoberta, envio, receção.
//!
//! Separada do `cli` porque a interface gráfica precisa exatamente da mesma
//! lógica. O que muda entre as duas é apenas o que se faz com os
//! acontecimentos — o CLI imprime-os, a interface desenha-os.
//!
//! Por isso esta camada **não escreve no terminal**. Comunica por [`Event`],
//! entregue a um fecho que quem chama fornece.

pub mod trusted;
pub mod discovery;
pub mod limit;
pub mod destinations;
mod disk;
pub mod send;
pub mod family;
pub mod panel;
pub mod exchange;
pub mod metrics;
pub mod device_name;
pub mod protocol;
pub mod receive;
pub mod texts;
mod registry;

pub use metrics::Metrics;
pub use registry::Cancellables;

use std::{sync::Arc, time::Duration};

use pombo_correio_core::identity::PublicIdentity;

/// Quanto se espera antes de dar o outro lado por perdido. Os valores por
/// omissão servem a rede de casa; os testes encurtam-nos.
#[derive(Debug, Clone, Copy)]
pub struct Deadlines {
    /// Quem envia: quanto espera por uma ligação ao destino.
    pub link: Duration,
    /// Quem envia: quanto espera por uma resposta curta do destino.
    pub reply: Duration,
    /// Quanto tempo uma receção aguenta sem chegarem bytes. Quem envia aguenta o
    /// dobro, para a explicação de quem recebe chegar primeiro.
    pub inactivity: Duration,
    /// Quanto tempo uma oferta aceite espera pelo envio dos blocos.
    pub pending_offer: Duration,
}

impl Default for Deadlines {
    fn default() -> Self {
        Self {
            link: Duration::from_secs(5),
            reply: Duration::from_secs(10),
            inactivity: Duration::from_secs(30),
            pending_offer: Duration::from_secs(60),
        }
    }
}

impl Deadlines {
    /// Folga para o outro lado ler ou sincronizar `bytes` em disco, no pior caso
    /// razoável (um cartão lento, a 20 MB/s).
    fn disk_slack(&self, bytes: u64) -> Duration {
        Duration::from_secs(bytes / 20_000_000)
    }
}

/// Tudo o que acontece durante uma transferência.
///
/// Um só tipo para os dois lados: a interface junta-os no mesmo painel, e
/// separá-los obrigaria a duplicar o encaminhamento sem nada em troca.
#[derive(Debug, Clone)]
pub enum Event {
    /// O servidor está de pé. `anunciado` é falso se o mDNS falhou — não
    /// impede receber, mas obriga a escrever o endereço à mão.
    Listening { port: u16, announced: bool },

    /// Chegou uma proposta de transferência.
    Offer {
        id: String,
        /// Distingue esta transferência de outra do mesmo conteúdo. Vazia quando
        /// já não há blocos a mandar.
        session: String,
        from: PublicIdentity,
        file: String,
        size: u64,
        /// Nome anterior, se o dispositivo foi aceite com outro nome.
        previous_name: Option<String>,
        /// Blocos já em disco de uma tentativa anterior.
        resume: u32,
        total: u32,
    },

    /// Para quem recebe: um aparelho ainda por aceitar quis enviar. A oferta
    /// foi recusada; se a pessoa o aceitar, quem envia repete.
    NotYetAccepted { from: PublicIdentity, file: String, size: u64 },

    /// Para quem envia: com quem se está a falar.
    Destination { who: PublicIdentity },

    /// Blocos concluídos até agora, bytes movidos nesta sessão, e a velocidade
    /// em bytes por segundo.
    ///
    /// A velocidade é medida **aqui**, dentro do ciclo de transferência, onde o
    /// tempo é exato. A interface não a pode calcular a partir da chegada dos
    /// eventos: eles atravessam o IPC aos solavancos, e o tempo entre chegadas
    /// não é o tempo real da transferência.
    Progress {
        id: String,
        done: u32,
        total: u32,
        bytes: u64,
        bytes_per_sec: f64,
    },

    /// Ficheiro completo e verificado.
    Received { id: String, path: std::path::PathBuf },

    /// Envio completo.
    Sent { id: String },

    /// Cancelado por quem enviava. O que já chegou fica em disco, por isso
    /// retomar continua a valer — cancelar não é perder o trabalho feito.
    Cancelled { id: String },

    /// Correu mal. A transferência pode ser retomada.
    Failed { id: String, error: String },

    /// Para quem recebe: um administrador convidou este aparelho para a
    /// família, e o convite confere. Aceitar é da pessoa
    /// ([`exchange::accept`]), depois de comparar o número de quem convida.
    Invitation(exchange::Invitation),
}

/// Origem de um ficheiro a enviar.
///
/// Mantém o `enviar` agnóstico à plataforma: no desktop e no CLI a origem é um
/// caminho no disco; no Android é um URI `content://` do seletor, que não é um
/// caminho mas que o plugin resolve num `std::fs::File`. O `enviar` só precisa
/// de saber o nome e de abrir um leitor fresco — abre duas vezes, uma para o
/// manifesto e outra para o streaming — por isso `abrir` dá sempre um handle
/// novo, posicionado no início.
pub trait Source: Send + Sync {
    fn name(&self) -> String;
    fn open(&self) -> std::io::Result<std::fs::File>;
}

/// Texto vindo de outra máquina, pronto a mostrar: sem caracteres de controlo
/// (um nome com sequências de escape manda no terminal) nem os que invertem o
/// sentido da leitura (fazem `fdp.exe` parecer um PDF).
pub fn readable(text: &str) -> String {
    text
        .chars()
        .map(|c| match c {
            '\u{200e}' | '\u{200f}' | '\u{061c}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' => '?',
            c if c.is_control() => '?',
            c => c,
        })
        .collect()
}

/// Maior nome (de aparelho ou de ficheiro) que se mostra.
pub const MAX_NAME: usize = 120;

/// Só os algarismos de um número de segurança contam: pode chegar com
/// espaços, hífenes ou sem nada pelo meio, conforme quem o escreveu.
pub fn digits(number: &str) -> String {
    number.chars().filter(char::is_ascii_digit).collect()
}

/// Um nome vindo da rede, pronto a mostrar: [`readable`] e com limite, para um
/// nome enorme não arrastar a janela nem o terminal.
pub fn displayable(name: &str) -> String {
    let clean = readable(name);
    if clean.chars().count() <= MAX_NAME {
        return clean;
    }
    clean.chars().take(MAX_NAME - 1).chain(std::iter::once('…')).collect()
}

/// A origem mais comum: um caminho no disco (desktop, CLI).
pub struct PathSource(pub std::path::PathBuf);

impl Source for PathSource {
    fn name(&self) -> String {
        self.0
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "ficheiro".into())
    }
    fn open(&self) -> std::io::Result<std::fs::File> {
        std::fs::File::open(&self.0)
    }
}

/// Sinal de cancelamento partilhado entre quem envia e quem manda parar.
pub type Cancel = std::sync::Arc<std::sync::atomic::AtomicBool>;

/// Um sinal que nunca dispara, para quem não precisa de cancelar — o CLI
/// interrompe-se com Ctrl+C, que mata o processo.
pub fn no_cancellation() -> Cancel {
    Default::default()
}

/// Porta em que todos os dispositivos escutam. Fora dos intervalos reservados e
/// fácil de decorar.
pub const DEFAULT_PORT: u16 = 53318;

/// Avisa o outro lado de que uma transferência foi cancelada.
///
/// Numa **ligação nova**, de propósito: o cancelamento não pode viajar pela
/// ligação da transferência, que está precisamente a ser cortada — o aviso
/// morreria com ela. Cada dispositivo corre um servidor, por isso quem cancela
/// bate à porta do outro para lho dizer.
///
/// É best-effort: se o outro lado não tiver servidor (o CLI a enviar, por
/// exemplo) ou já tiver desligado, não há nada a fazer e não é erro.
///
/// Leva a sessão, para o outro lado parar só esta transferência e não outra do
/// mesmo conteúdo, e a assinatura de quem cancela, sem a qual o outro lado não
/// para.
pub(crate) async fn notify_cancellation(base: &str, id: &str, session: &str, notice: &protocol::Cancellation) {
    let client = reqwest::Client::new();
    let url = format!("{base}/cancelar/{id}?sessao={session}");
    // Tenta mais do que uma vez: o aviso tem de chegar antes de o outro lado
    // desistir do fluxo cortado, e um único POST pode falhar ou atrasar-se se o
    // servidor do outro lado estiver ocupado a receber. Best-effort — se nenhuma
    // tentativa passar, não é erro (o outro lado pode nem ter servidor).
    for _ in 0..3 {
        if client
            .post(&url)
            .json(notice)
            .timeout(std::time::Duration::from_secs(2))
            .send()
            .await
            .is_ok_and(|r| r.status().is_success())
        {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
}

/// Para onde vão os acontecimentos.
pub type Listener = Arc<dyn Fn(Event) + Send + Sync>;

/// Um ouvinte que deita tudo fora, para testes e para quem não quer saber.
pub fn silence() -> Listener {
    Arc::new(|_| {})
}

#[cfg(test)]
mod readable_tests {
    #[test]
    fn strips_what_controls_the_terminal_and_keeps_the_rest() {
        assert_eq!(super::readable("a\u{1b}[2Jb\rc\nd\u{202e}e"), "a?[2Jb?c?d?e");
        assert_eq!(super::readable("férias — praia (1).jpg 📷"), "férias — praia (1).jpg 📷");
        let long = super::displayable(&"x".repeat(10_000));
        assert_eq!(long.chars().count(), super::MAX_NAME);
        assert!(long.ends_with('…'));
    }
}

#[cfg(test)]
mod contract {
    /// Esta camada não escreve no terminal: comunica por `Evento`. Um
    /// `println!` aqui partia a app sem consola, e com o `stdout` fechado
    /// (`| head`) o `std` entra em pânico (já pago duas vezes).
    #[test]
    fn the_net_crate_does_not_write_to_the_terminal() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        for item in std::fs::read_dir(&dir).unwrap() {
            let path = item.unwrap().path();
            let code = std::fs::read_to_string(&path).unwrap();
            for forbidden in ["println!", "print!(", "eprintln!", "eprint!(", "dbg!("] {
                let found = code.lines().filter(|l| l.contains(forbidden) && !l.trim_start().starts_with("//")).count();
                // Esta função nomeia-os, e é a única exceção.
                let here = path.ends_with("lib.rs") as usize;
                assert!(found <= here, "{} usa {forbidden}", path.display());
            }
        }
    }
}
