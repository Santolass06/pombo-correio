//! Progresso de uma transferência, numa linha que se reescreve a si própria.

use std::{
    collections::HashMap,
    io::{IsTerminal, Write},
    sync::Mutex,
    time::{Duration, Instant},
};

/// Com que frequência se reescreve a linha. Mais depressa do que isto só serve
/// para gastar ciclos: o olho não acompanha e o terminal começa a piscar.
const CADENCIA: Duration = Duration::from_millis(100);

pub struct Progresso {
    total: u32,
    inicio: Instant,
    ultimo_desenho: Instant,
    bytes: u64,
    /// Fora de um terminal não se desenha nada. O `\r` só faz sentido num ecrã;
    /// num ficheiro de registo ou num tubo encheria tudo de lixo, e o teste de
    /// integração lê esta saída linha a linha.
    visivel: bool,
}

impl Progresso {
    pub fn novo(total: u32) -> Self {
        Self {
            total,
            inicio: Instant::now(),
            ultimo_desenho: Instant::now() - CADENCIA,
            bytes: 0,
            visivel: std::io::stdout().is_terminal(),
        }
    }

    /// Regista o estado atual. Ambos os valores são absolutos: `feitos` conta
    /// desde o início do ficheiro, para que uma transferência retomada mostre a
    /// percentagem do todo e não a do que falta, e `bytes` conta os movidos
    /// nesta sessão, que é o que dá um débito honesto depois de uma retoma.
    pub fn passo(&mut self, feitos: u32, bytes: u64) {
        self.bytes = bytes;

        // O último bloco desenha-se sempre, senão a linha ficaria parada nos
        // 99% quando a transferência já acabou.
        let ultimo = feitos >= self.total;
        if !self.visivel || (self.ultimo_desenho.elapsed() < CADENCIA && !ultimo) {
            return;
        }
        self.ultimo_desenho = Instant::now();

        let pct = feitos as f64 / self.total.max(1) as f64 * 100.0;
        print!(
            "\r  {pct:5.1}%  {feitos}/{} blocos · {:.1} MB/s        ",
            self.total,
            self.debito()
        );
        let _ = std::io::stdout().flush();
    }

    fn debito(&self) -> f64 {
        let s = self.inicio.elapsed().as_secs_f64();
        if s > 0.0 { self.bytes as f64 / s / 1e6 } else { 0.0 }
    }

    /// Fecha a linha do `\r` sem resumo: a transferência não acabou bem, e a
    /// mensagem seguinte não pode ficar colada à barra.
    pub fn largar(&mut self) {
        if self.visivel {
            println!();
        }
    }

    /// Fecha a linha do `\r` e resume.
    pub fn fim(&mut self) {
        if !self.visivel {
            return;
        }
        println!(
            "\r  {:.1} MB em {:.1}s · {:.1} MB/s média        ",
            self.bytes as f64 / 1e6,
            self.inicio.elapsed().as_secs_f64(),
            self.debito()
        );
    }
}

/// Uma barra por transferência: várias podem correr ao mesmo tempo. Cada
/// uma sai do mapa no fim, corra bem ou mal; um recetor de longa duração não
/// acumula as que falharam.
#[derive(Default)]
pub struct Barras(Mutex<HashMap<String, Progresso>>);

impl Barras {
    pub fn abrir(&self, id: String, total: u32) {
        self.0.lock().unwrap().insert(id, Progresso::novo(total));
    }

    pub fn passo(&self, id: String, feitos: u32, total: u32, bytes: u64) {
        self.0.lock().unwrap().entry(id).or_insert_with(|| Progresso::novo(total)).passo(feitos, bytes);
    }

    /// Acabou bem: fecha com o resumo.
    pub fn concluir(&self, id: &str) {
        if let Some(mut p) = self.0.lock().unwrap().remove(id) {
            p.fim();
        }
    }

    /// Falhou ou foi cancelada: fecha a linha, sem resumo.
    pub fn largar(&self, id: &str) {
        if let Some(mut p) = self.0.lock().unwrap().remove(id) {
            p.largar();
        }
    }

    #[cfg(test)]
    fn abertas(&self) -> usize {
        self.0.lock().unwrap().len()
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn uma_transferencia_que_falha_ou_cancela_larga_a_barra() {
        let b = Barras::default();
        b.abrir("a".into(), 10);
        b.passo("b".into(), 1, 10, 100);
        b.passo("c".into(), 1, 10, 100);
        assert_eq!(b.abertas(), 3);
        b.largar("a");
        b.largar("b");
        b.concluir("c");
        assert_eq!(b.abertas(), 0);
    }
}
