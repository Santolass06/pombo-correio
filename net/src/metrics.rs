//! Metrics log for diagnosis.
//!
//! It exists because validating across devices is hard: whoever develops does
//! not see the ARM board or the home network. Each relevant event goes into a
//! JSONL file (one JSON line per event) that can be read, filtered with
//! command-line tools, or pasted for analysis.
//!
//! The most useful piece is the **time per phase** of each transfer: reading
//! from the network, decrypting, verifying, writing to disk. That answers the
//! question "where is the speed lost?", which otherwise is only answered by
//! guessing.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

/// Writes events, or does nothing if switched off.
///
/// Clonable on purpose: the reception server and each send share the same
/// file, and the shared `Mutex` serializes the writes so lines do not
/// interleave.
#[derive(Clone)]
pub struct Metrics(Option<Arc<Mutex<Log>>>);

/// Above this, the log moves to `eventos.1.jsonl` (replacing the previous
/// one) and starts again: at most twice this on disk, even on a receiver that
/// runs for months on an SD card.
const MAX_LOG: u64 = 5 << 20;

pub struct Log {
    path: PathBuf,
    file: std::fs::File,
    size: u64,
}

impl Log {
    /// Only the owner reads it: it carries file names and other devices'
    /// addresses.
    fn open(path: PathBuf) -> std::io::Result<Self> {
        let mut options = std::fs::OpenOptions::new();
        options.create(true).append(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let file = options.open(&path)?;
        // An older log, created with the umask.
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
    /// Opens `<dir>/metricas/eventos.jsonl` for appending (folder `0700`, file
    /// `0600`).
    ///
    /// Failing is not fatal: without metrics, transfers still work. An error here
    /// becomes a switched-off log, not an error that propagates.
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

    /// A log that throws everything away, for tests and for those who do not
    /// want to measure.
    pub fn off() -> Self {
        Self(None)
    }

    /// Appends an event. `data` must be a JSON object; its keys are added to the
    /// usual ones (`ts`, `tipo`).
    pub fn register_it(&self, kind: &str, data: Value) {
        let Some(blocking) = &self.0 else { return };

        let ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();

        let mut obj = json!({ "ts": ms, "tipo": kind });
        if let (Some(base), Value::Object(extra)) = (obj.as_object_mut(), data) {
            base.extend(extra);
        }

        // A write error must not bring down a transfer: the log is observation, not
        // part of the work.
        if let Ok(mut r) = blocking.lock() {
            r.write(&obj.to_string());
        }
    }
}

/// Accumulates the time spent in each phase of a transfer.
///
/// The four fields add up (roughly) to the total time: if one dominates, it is
/// the bottleneck. `network` dominating points to the connection or the other
/// side; `disk` dominating on an ARM board points to the SD card.
#[derive(Default, Clone, Copy)]
pub struct Phases {
    pub network: Duration,
    pub decrypts: Duration,
    pub verifies: Duration,
    pub disk: Duration,
}

impl Phases {
    /// The phases as a JSON object, in milliseconds.
    pub fn json(&self) -> Value {
        json!({
            "rede_ms": self.network.as_millis(),
            "decifra_ms": self.decrypts.as_millis(),
            "verifica_ms": self.verifies.as_millis(),
            "disco_ms": self.disk.as_millis(),
        })
    }
}

/// Measures how long a chunk takes and adds it to the given phase.
///
/// `let plain = time_it(&mut phases.decrypts, || open_chunk(...))?;`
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
        // An older log, world-readable and already at the limit.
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
        assert_eq!(new.lines().count(), 1, "started over");
        let _ = std::fs::remove_dir_all(&d);
    }
}
