//! Registo de métricas para diagnóstico.
//!
//! Existe porque validar entre dispositivos é difícil: quem desenvolve não vê a
//! placa ARM nem a rede de casa. Cada acontecimento relevante vai para um ficheiro
//! JSONL — uma linha JSON por acontecimento — que se pode ler, filtrar com
//! ferramentas de linha de comandos, ou colar para análise.
//!
//! A peça mais útil é o **tempo por fase** de cada transferência: ler da rede,
//! decifrar, verificar, escrever no disco. É isso que responde à pergunta "onde
//! se perde a velocidade?", que de outra forma só se responde por adivinhação.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

/// Escreve acontecimentos, ou não faz nada se estiver desligado.
///
/// Clonável de propósito: o servidor de receção e cada envio partilham o mesmo
/// ficheiro, e o `Mutex` partilhado serializa as escritas para que as linhas não
/// se entrelacem.
#[derive(Clone)]
pub struct Metricas(Option<Arc<Mutex<Registo>>>);

/// Acima disto, o registo passa a `eventos.1.jsonl` (que substitui o
/// anterior) e recomeça: no máximo duas vezes isto em disco, também num
/// recetor que corra meses num cartão SD.
const MAIOR_REGISTO: u64 = 5 << 20;

pub struct Registo {
    caminho: PathBuf,
    ficheiro: std::fs::File,
    tamanho: u64,
}

impl Registo {
    /// Só o dono lê: leva nomes de ficheiros e endereços de outros aparelhos.
    fn abrir(caminho: PathBuf) -> std::io::Result<Self> {
        let mut opcoes = std::fs::OpenOptions::new();
        opcoes.create(true).append(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut opcoes, 0o600);
        let ficheiro = opcoes.open(&caminho)?;
        // Um registo de antes, criado com o umask.
        #[cfg(unix)]
        ficheiro.set_permissions(std::os::unix::fs::PermissionsExt::from_mode(0o600))?;
        let tamanho = ficheiro.metadata()?.len();
        Ok(Self { caminho, ficheiro, tamanho })
    }

    fn escrever(&mut self, linha: &str) {
        if self.tamanho >= MAIOR_REGISTO {
            let antigo = self.caminho.with_extension("1.jsonl");
            if std::fs::rename(&self.caminho, antigo).is_ok()
                && let Ok(novo) = Self::abrir(self.caminho.clone())
            {
                *self = novo;
            }
        }
        if writeln!(self.ficheiro, "{linha}").is_ok() {
            self.tamanho += linha.len() as u64 + 1;
        }
        let _ = self.ficheiro.flush();
    }
}

impl Metricas {
    /// Abre `<dir>/metricas/eventos.jsonl` para acrescentar (pasta `0700`,
    /// ficheiro `0600`).
    ///
    /// Não é fatal falhar: sem métricas ainda se transfere. Um erro aqui vira
    /// registo desligado, não um erro que sobe.
    pub fn no_diretorio(dir: &Path) -> Self {
        let pasta = dir.join("metricas");
        let mut criar = std::fs::DirBuilder::new();
        criar.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
            criar.mode(0o700);
            let _ = criar.create(&pasta);
            let _ = std::fs::set_permissions(&pasta, std::fs::Permissions::from_mode(0o700));
        }
        #[cfg(not(unix))]
        let _ = criar.create(&pasta);
        let registo = Registo::abrir(pasta.join("eventos.jsonl")).ok();
        Self(registo.map(|r| Arc::new(Mutex::new(r))))
    }

    /// Um registo que deita tudo fora, para testes e para quem não quer medir.
    pub fn desligada() -> Self {
        Self(None)
    }

    /// Acrescenta um acontecimento. `dados` tem de ser um objeto JSON; as suas
    /// chaves juntam-se às de sempre (`ts`, `tipo`).
    pub fn registar(&self, tipo: &str, dados: Value) {
        let Some(bloqueio) = &self.0 else { return };

        let ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();

        let mut obj = json!({ "ts": ms, "tipo": tipo });
        if let (Some(base), Value::Object(extra)) = (obj.as_object_mut(), dados) {
            base.extend(extra);
        }

        // Um erro a escrever não pode derrubar uma transferência: o registo é
        // observação, não parte do trabalho.
        if let Ok(mut r) = bloqueio.lock() {
            r.escrever(&obj.to_string());
        }
    }
}

/// Acumula o tempo gasto em cada fase de uma transferência.
///
/// Os quatro campos somam (aproximadamente) o tempo total: se um domina, é o
/// gargalo. `rede` a dominar aponta para a ligação ou para o outro lado; `disco`
/// a dominar numa placa ARM aponta para o cartão SD.
#[derive(Default, Clone, Copy)]
pub struct Fases {
    pub rede: Duration,
    pub decifra: Duration,
    pub verifica: Duration,
    pub disco: Duration,
}

impl Fases {
    /// As fases como objeto JSON, em milissegundos.
    pub fn json(&self) -> Value {
        json!({
            "rede_ms": self.rede.as_millis(),
            "decifra_ms": self.decifra.as_millis(),
            "verifica_ms": self.verifica.as_millis(),
            "disco_ms": self.disco.as_millis(),
        })
    }
}

/// Mede quanto tempo um bloco demora e soma-o à fase indicada.
///
/// `let claro = cronometrar(&mut fases.decifra, || open_chunk(...))?;`
pub fn cronometrar<T>(fase: &mut Duration, f: impl FnOnce() -> T) -> T {
    let inicio = std::time::Instant::now();
    let r = f();
    *fase += inicio.elapsed();
    r
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn o_registo_e_so_do_dono_e_roda_por_tamanho() {
        let d = std::env::temp_dir().join(format!("pombo-metricas-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let caminho = d.join("metricas/eventos.jsonl");
        std::fs::create_dir_all(caminho.parent().unwrap()).unwrap();
        // Um registo de antes, legível por todos e já no limite.
        std::fs::write(&caminho, vec![b'x'; MAIOR_REGISTO as usize]).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&caminho, std::fs::Permissions::from_mode(0o644)).unwrap();
            std::fs::set_permissions(caminho.parent().unwrap(), std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let m = Metricas::no_diretorio(&d);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let modo = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
            assert_eq!(modo(&caminho), 0o600);
            assert_eq!(modo(caminho.parent().unwrap()), 0o700);
        }
        m.registar("teste", json!({}));
        assert_eq!(std::fs::metadata(caminho.with_extension("1.jsonl")).unwrap().len(), MAIOR_REGISTO);
        let novo = std::fs::read_to_string(&caminho).unwrap();
        assert_eq!(novo.lines().count(), 1, "recomeçou");
        let _ = std::fs::remove_dir_all(&d);
    }
}
