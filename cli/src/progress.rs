//! Progresso de uma transferência, numa linha que se reescreve a si própria.

use std::{
    collections::HashMap,
    io::{IsTerminal, Write},
    sync::Mutex,
    time::{Duration, Instant},
};

/// Com que frequência se reescreve a linha. Mais depressa do que isto só serve
/// para gastar ciclos: o olho não acompanha e o terminal começa a piscar.
const CADENCE: Duration = Duration::from_millis(100);

pub struct Progress {
    total: u32,
    start: Instant,
    last_draw: Instant,
    bytes: u64,
    /// Fora de um terminal não se desenha nada. O `\r` só faz sentido num ecrã;
    /// num ficheiro de registo ou num tubo encheria tudo de lixo, e o teste de
    /// integração lê esta saída linha a linha.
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

    /// Regista o estado atual. Ambos os valores são absolutos: `feitos` conta
    /// desde o início do ficheiro, para que uma transferência retomada mostre a
    /// percentagem do todo e não a do que falta, e `bytes` conta os movidos
    /// nesta sessão, que é o que dá um débito honesto depois de uma retoma.
    pub fn step(&mut self, done: u32, bytes: u64) {
        self.bytes = bytes;

        // O último bloco desenha-se sempre, senão a linha ficaria parada nos
        // 99% quando a transferência já acabou.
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

    /// Fecha a linha do `\r` sem resumo: a transferência não acabou bem, e a
    /// mensagem seguinte não pode ficar colada à barra.
    pub fn release(&mut self) {
        if self.visible {
            println!();
        }
    }

    /// Fecha a linha do `\r` e resume.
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

/// Uma barra por transferência: várias podem correr ao mesmo tempo. Cada
/// uma sai do mapa no fim, corra bem ou mal; um recetor de longa duração não
/// acumula as que falharam.
#[derive(Default)]
pub struct Bars(Mutex<HashMap<String, Progress>>);

impl Bars {
    pub fn open(&self, id: String, total: u32) {
        self.0.lock().unwrap().insert(id, Progress::new(total));
    }

    pub fn step(&self, id: String, done: u32, total: u32, bytes: u64) {
        self.0.lock().unwrap().entry(id).or_insert_with(|| Progress::new(total)).step(done, bytes);
    }

    /// Acabou bem: fecha com o resumo.
    pub fn finish(&self, id: &str) {
        if let Some(mut p) = self.0.lock().unwrap().remove(id) {
            p.end();
        }
    }

    /// Falhou ou foi cancelada: fecha a linha, sem resumo.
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
