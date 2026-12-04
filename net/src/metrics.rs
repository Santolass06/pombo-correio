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
pub struct Metrics(Option<Arc<Mutex<Log>>>);

/// Acima disto, o registo passa a `eventos.1.jsonl` (que substitui o
/// anterior) e recomeça: no máximo duas vezes isto em disco, também num
/// recetor que corra meses num cartão SD.
const MAX_LOG: u64 = 5 << 20;

pub struct Log {
    path: PathBuf,
    file: std::fs::File,
    size: u64,
}

impl Log {
    /// Só o dono lê: leva nomes de ficheiros e endereços de outros aparelhos.
    fn open(path: PathBuf) -> std::io::Result<Self> {
        let mut options = std::fs::OpenOptions::new();
        options.create(true).append(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let file = options.open(&path)?;
        // Um registo de antes, criado com o umask.
        #[cfg(unix)]
        file.set_permissions(std::os::unix::fs::PermissionsExt::from_mode(0o600))?;
        let size = file.metadata()?.len();
        Ok(Self { path, file, size })
    }

    fn write(&mut self, line: &str) {
        if self.size >= MAX_LOG {
            let old = self.path.with_extension("1.jsonl");
            if std::fs::rename(&self.path, old).is_ok()
                && let Ok(new) = Self::open(self.path.clone())
            {
                *self = new;
            }
        }
        if writeln!(self.file, "{line}").is_ok() {
            self.size += line.len() as u64 + 1;
        }
        let _ = self.file.flush();
    }
}

impl Metrics {
    /// Abre `<dir>/metricas/eventos.jsonl` para acrescentar (pasta `0700`,
    /// ficheiro `0600`).
    ///
    /// Não é fatal falhar: sem métricas ainda se transfere. Um erro aqui vira
    /// registo desligado, não um erro que sobe.
    pub fn in_dir(dir: &Path) -> Self {
        let dir = dir.join("metricas");
        let mut create = std::fs::DirBuilder::new();
        create.recursive(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
            create.mode(0o700);
            let _ = create.create(&dir);
            let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
        }
        #[cfg(not(unix))]
        let _ = create.create(&dir);
        let log = Log::open(dir.join("eventos.jsonl")).ok();
        Self(log.map(|r| Arc::new(Mutex::new(r))))
    }

    /// Um registo que deita tudo fora, para testes e para quem não quer medir.
    pub fn off() -> Self {
        Self(None)
    }

    /// Acrescenta um acontecimento. `dados` tem de ser um objeto JSON; as suas
    /// chaves juntam-se às de sempre (`ts`, `tipo`).
    pub fn register_it(&self, kind: &str, data_dir: Value) {
        let Some(blocking) = &self.0 else { return };

        let ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();

        let mut obj = json!({ "ts": ms, "tipo": kind });
        if let (Some(base), Value::Object(extra)) = (obj.as_object_mut(), data_dir) {
            base.extend(extra);
        }

        // Um erro a escrever não pode derrubar uma transferência: o registo é
        // observação, não parte do trabalho.
        if let Ok(mut r) = blocking.lock() {
            r.write(&obj.to_string());
        }
    }
}

/// Acumula o tempo gasto em cada fase de uma transferência.
///
/// Os quatro campos somam (aproximadamente) o tempo total: se um domina, é o
/// gargalo. `rede` a dominar aponta para a ligação ou para o outro lado; `disco`
/// a dominar numa placa ARM aponta para o cartão SD.
#[derive(Default, Clone, Copy)]
pub struct Phases {
    pub network: Duration,
    pub decrypts: Duration,
    pub verifies: Duration,
    pub disk: Duration,
}

impl Phases {
    /// As fases como objeto JSON, em milissegundos.
    pub fn json(&self) -> Value {
        json!({
            "rede_ms": self.network.as_millis(),
            "decifra_ms": self.decrypts.as_millis(),
            "verifica_ms": self.verifies.as_millis(),
            "disco_ms": self.disk.as_millis(),
        })
    }
}

/// Mede quanto tempo um bloco demora e soma-o à fase indicada.
///
/// `let claro = cronometrar(&mut fases.decifra, || open_chunk(...))?;`
pub fn time_it<T>(phase: &mut Duration, f: impl FnOnce() -> T) -> T {
    let start = std::time::Instant::now();
    let r = f();
    *phase += start.elapsed();
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_log_is_owner_only_and_rotates_by_size() {
        let d = std::env::temp_dir().join(format!("pombo-metricas-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let path = d.join("metricas/eventos.jsonl");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        // Um registo de antes, legível por todos e já no limite.
        std::fs::write(&path, vec![b'x'; MAX_LOG as usize]).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
            std::fs::set_permissions(path.parent().unwrap(), std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let m = Metrics::in_dir(&d);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode(&path), 0o600);
            assert_eq!(mode(path.parent().unwrap()), 0o700);
        }
        m.register_it("teste", json!({}));
        assert_eq!(std::fs::metadata(path.with_extension("1.jsonl")).unwrap().len(), MAX_LOG);
        let new = std::fs::read_to_string(&path).unwrap();
        assert_eq!(new.lines().count(), 1, "recomeçou");
        let _ = std::fs::remove_dir_all(&d);
    }
}
