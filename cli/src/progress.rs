use std::{
    collections::HashMap,
    io::{IsTerminal, Write},
    sync::Mutex,
    time::{Duration, Instant},
};

const CADENCE: Duration = Duration::from_millis(100);

pub struct Progress {
    total: u32,
    start: Instant,
    last_draw: Instant,
    bytes: u64,
    visible: bool,
}

impl Progress {
    pub fn new(total: u32) -> Self {
        Self {
            total,
            start: Instant::now(),
            last_draw: Instant::now().checked_sub(CADENCE).unwrap(),
            bytes: 0,
            visible: std::io::stdout().is_terminal(),
        }
    }

    pub fn step(&mut self, done: u32, bytes: u64) {
        self.bytes = bytes;

        let last = done >= self.total;
        if !self.visible || (self.last_draw.elapsed() < CADENCE && !last) {
            return;
        }
        self.last_draw = Instant::now();

        let pct = f64::from(done) / f64::from(self.total.max(1)) * 100.0;
        print!(
            "\r  {pct:5.1}%  {done}/{} chunks · {:.1} MB/s        ",
            self.total,
            self.throughput()
        );
        let _ = std::io::stdout().flush();
    }

    fn throughput(&self) -> f64 {
        let s = self.start.elapsed().as_secs_f64();
        if s > 0.0 { self.bytes as f64 / s / 1e6 } else { 0.0 }
    }

    pub fn release(&self) {
        if self.visible {
            println!();
        }
    }

    pub fn end(&self) {
        if !self.visible {
            return;
        }
        println!(
            "\r  {:.1} MB in {:.1}s · {:.1} MB/s average        ",
            self.bytes as f64 / 1e6,
            self.start.elapsed().as_secs_f64(),
            self.throughput()
        );
    }
}

#[derive(Default)]
pub struct Bars(Mutex<HashMap<String, Progress>>);

impl Bars {
    pub fn open(&self, id: String, total: u32) {
        self.0.lock().unwrap().insert(id, Progress::new(total));
    }

    pub fn step(&self, id: String, done: u32, total: u32, bytes: u64) {
        self.0.lock().unwrap().entry(id).or_insert_with(|| Progress::new(total)).step(done, bytes);
    }

    pub fn finish(&self, id: &str) {
        let finished = self.0.lock().unwrap().remove(id);
        if let Some(p) = finished {
            p.end();
        }
    }

    pub fn release(&self, id: &str) {
        let released = self.0.lock().unwrap().remove(id);
        if let Some(p) = released {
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
