use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

#[derive(Clone)]
pub struct Metrics(Option<Arc<Mutex<Log>>>);

const MAX_LOG: u64 = 5 << 20;

pub struct Log {
    path: PathBuf,
    file: std::fs::File,
    size: u64,
}

impl Log {
    fn open(path: PathBuf) -> std::io::Result<Self> {
        let mut options = std::fs::OpenOptions::new();
        options.create(true).append(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let file = pombo_correio_core::regular::open_with(&path, &options)?;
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
    pub fn in_dir(dir: &Path) -> Self {
        let dir = dir.join("metrics");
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
        let log = Log::open(dir.join("events.jsonl")).ok();
        Self(log.map(|r| Arc::new(Mutex::new(r))))
    }

    pub fn off() -> Self {
        Self(None)
    }

    pub fn register_it(&self, kind: &str, data: Value) {
        let Some(blocking) = &self.0 else { return };

        let ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();

        let mut obj = json!({ "ts": ms, "kind": kind });
        if let (Some(base), Value::Object(extra)) = (obj.as_object_mut(), data) {
            base.extend(extra);
        }

        if let Ok(mut r) = blocking.lock() {
            r.write(&obj.to_string());
        }
    }
}

#[derive(Default, Clone, Copy)]
pub struct Phases {
    pub network: Duration,
    pub decrypts: Duration,
    pub verifies: Duration,
    pub disk: Duration,
}

impl Phases {
    pub fn json(&self) -> Value {
        json!({
            "network_ms": self.network.as_millis(),
            "decrypt_ms": self.decrypts.as_millis(),
            "verify_ms": self.verifies.as_millis(),
            "disk_ms": self.disk.as_millis(),
        })
    }
}

pub(crate) struct Every {
    period: Duration,
    last: Instant,
}

impl Every {
    pub(crate) fn new(period: Duration, now: Instant) -> Self {
        Self { period, last: now }
    }

    pub(crate) fn due(&mut self, now: Instant, at_once: bool) -> Option<Duration> {
        let passed = now.duration_since(self.last);
        (at_once || passed >= self.period).then(|| {
            self.last = now;
            passed
        })
    }
}

pub(crate) struct Pace {
    turn: Every,
    moved: u64,
}

impl Pace {
    pub(crate) fn new(now: Instant) -> Self {
        Self { turn: Every::new(Duration::from_millis(100), now), moved: 0 }
    }

    pub(crate) fn bytes_per_sec(&mut self, now: Instant, moved: u64, finished: bool) -> Option<f64> {
        let passed = self.turn.due(now, finished)?.as_secs_f64();
        let since = moved - std::mem::replace(&mut self.moved, moved);
        Some(if passed > 0.0 { since as f64 / passed } else { 0.0 })
    }
}

pub fn time_it<T>(phase: &mut Duration, f: impl FnOnce() -> T) -> T {
    let start = Instant::now();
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
        let path = d.join("metrics/events.jsonl");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, vec![b'x'; usize::try_from(MAX_LOG).unwrap()]).unwrap();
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
        m.register_it("test", json!({}));
        assert_eq!(std::fs::metadata(path.with_extension("1.jsonl")).unwrap().len(), MAX_LOG);
        let new = std::fs::read_to_string(&path).unwrap();
        assert_eq!(new.lines().count(), 1, "started over");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn progress_is_told_every_tenth_of_a_second_with_the_speed_since_the_last_one() {
        let t0 = Instant::now();
        let at = |ms| t0 + Duration::from_millis(ms);
        let mut pace = Pace::new(t0);
        assert_eq!(pace.bytes_per_sec(at(99), 500, false), None, "told before its time");
        assert_eq!(pace.bytes_per_sec(at(125), 1_000, false), Some(8_000.0));
        assert_eq!(pace.bytes_per_sec(at(224), 1_100, false), None, "the period did not restart");
        assert_eq!(pace.bytes_per_sec(at(225), 1_500, false), Some(5_000.0), "the speed counts bytes already told");
        assert_eq!(pace.bytes_per_sec(at(225), 1_600, true), Some(0.0), "no time passed and the speed was not 0");
        assert_eq!(pace.bytes_per_sec(at(475), 1_850, true), Some(1_000.0), "the last one waited for its turn");
    }

    #[test]
    fn the_phases_are_written_in_whole_milliseconds_under_their_names() {
        let ms = Duration::from_millis;
        let phases = Phases { network: ms(1), decrypts: ms(2), verifies: ms(3), disk: Duration::from_micros(4999) };
        assert_eq!(phases.json(), json!({ "network_ms": 1, "decrypt_ms": 2, "verify_ms": 3, "disk_ms": 4 }));
    }

    #[test]
    fn the_log_counts_every_byte_it_writes_and_rotates_at_the_limit() {
        let d = std::env::temp_dir().join(format!("pombo-metrics-count-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let path = d.join("events.jsonl");
        std::fs::write(&path, vec![b'x'; usize::try_from(MAX_LOG - 10).unwrap()]).unwrap();
        let mut log = Log::open(path.clone()).unwrap();
        log.write("12345678");
        log.write("x");
        assert!(!path.with_extension("1.jsonl").exists(), "rotated one byte before the limit");
        assert_eq!(std::fs::metadata(&path).unwrap().len(), MAX_LOG + 1);
        log.write("y");
        assert_eq!(std::fs::metadata(path.with_extension("1.jsonl")).unwrap().len(), MAX_LOG + 1);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "y\n");
        let _ = std::fs::remove_dir_all(&d);
    }
}
