//! Progress of a transfer, on a line that rewrites itself.

use std::{
    collections::HashMap,
    io::{IsTerminal, Write},
    sync::Mutex,
    time::{Duration, Instant},
};

/// How often the line is rewritten. Faster than this only burns cycles: the
/// eye cannot follow and the terminal starts to flicker.
const CADENCE: Duration = Duration::from_millis(100);

pub struct Progress {
    total: u32,
    start: Instant,
    last_draw: Instant,
    bytes: u64,
    /// Outside a terminal nothing is drawn. `\r` only makes sense on a screen;
    /// in a log file or a pipe it would fill everything with garbage, and the
    /// integration test reads this output line by line.
    visible: bool,
}

impl Progress {
    pub fn new(total: u32) -> Self {
        Self {
            total,
            start: Instant::now(),
            last_draw: Instant::now() - CADENCE,
            bytes: 0,
            visible: std::io::stdout().is_terminal(),
        }
    }

    /// Records the current state. Both values are absolute: `done` counts from
    /// the start of the file, so a resumed transfer shows the percentage of the
    /// whole and not of what is left, and `bytes` counts those moved in this
    /// session, which is what gives an honest throughput after a resume.
    pub fn step(&mut self, done: u32, bytes: u64) {
        self.bytes = bytes;

        // The last chunk is always drawn, or the line would stay stuck at 99% when
        // the transfer has already ended.
        let last = done >= self.total;
        if !self.visible || (self.last_draw.elapsed() < CADENCE && !last) {
            return;
        }
        self.last_draw = Instant::now();

        let pct = done as f64 / self.total.max(1) as f64 * 100.0;
        print!(
            "\r  {pct:5.1}%  {done}/{} blocos · {:.1} MB/s        ",
            self.total,
            self.throughput()
        );
        let _ = std::io::stdout().flush();
    }

    fn throughput(&self) -> f64 {
        let s = self.start.elapsed().as_secs_f64();
        if s > 0.0 { self.bytes as f64 / s / 1e6 } else { 0.0 }
    }

    /// Closes the `\r` line without a summary: the transfer did not end well,
    /// and the next message must not stick to the bar.
    pub fn release(&mut self) {
        if self.visible {
            println!();
        }
    }

    /// Closes the `\r` line and summarizes.
    pub fn end(&mut self) {
        if !self.visible {
            return;
        }
        println!(
            "\r  {:.1} MB em {:.1}s · {:.1} MB/s média        ",
            self.bytes as f64 / 1e6,
            self.start.elapsed().as_secs_f64(),
            self.throughput()
        );
    }
}

/// One bar per transfer: several can run at once. Each one leaves the map at
/// the end, whether it went well or badly; a long-running receiver does not
/// pile up the failed ones.
#[derive(Default)]
pub struct Bars(Mutex<HashMap<String, Progress>>);

impl Bars {
    pub fn open(&self, id: String, total: u32) {
        self.0.lock().unwrap().insert(id, Progress::new(total));
    }

    pub fn step(&self, id: String, done: u32, total: u32, bytes: u64) {
        self.0.lock().unwrap().entry(id).or_insert_with(|| Progress::new(total)).step(done, bytes);
    }

    /// Ended well: closes with the summary.
    pub fn finish(&self, id: &str) {
        if let Some(mut p) = self.0.lock().unwrap().remove(id) {
            p.end();
        }
    }

    /// Failed or was cancelled: closes the line, without a summary.
    pub fn release(&self, id: &str) {
        if let Some(mut p) = self.0.lock().unwrap().remove(id) {
            p.release();
        }
    }

    #[cfg(test)]
    fn open_ones(&self) -> usize {
        self.0.lock().unwrap().len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_transfer_that_fails_or_cancels_releases_the_bar() {
        let b = Bars::default();
        b.open("a".into(), 10);
        b.step("b".into(), 1, 10, 100);
        b.step("c".into(), 1, 10, 100);
        assert_eq!(b.open_ones(), 3);
        b.release("a");
        b.release("b");
        b.finish("c");
        assert_eq!(b.open_ones(), 0);
    }
}
