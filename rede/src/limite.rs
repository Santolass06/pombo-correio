//! Limite por endereço para pedidos que não chegam a trabalho aceite (ver
//! «Arrumações» e «Revisão de `arrumacoes`» no PLANO): um balde por endereço.
//! Cada pedido **reserva** uma ficha à entrada, antes de ler o corpo; devolve-a
//! se acabar em trabalho aceite. Uma rajada concorrente não passa toda.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Quantos pedidos recusados seguidos um endereço tem.
const CAPACIDADE: f64 = 10.0;
/// De quanto em quanto tempo volta um.
const REPOE: Duration = Duration::from_secs(6);
/// Quantos endereços se lembram.
const MAXIMO: usize = 1024;

#[derive(Clone, Copy)]
struct Balde {
    fichas: f64,
    quando: Instant,
}

impl Balde {
    fn agora(self, agora: Instant) -> f64 {
        let ganhas = agora.saturating_duration_since(self.quando).as_secs_f64() / REPOE.as_secs_f64();
        (self.fichas + ganhas).min(CAPACIDADE)
    }
}

#[derive(Default)]
pub struct Limite(Mutex<HashMap<IpAddr, Balde>>);

/// O endereço que conta: no IPv6, a rede /64 (mudar de endereço dentro dela é
/// de graça para quem ataca).
fn chave(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => IpAddr::V4(v4),
            None => {
                let s = v6.segments();
                IpAddr::V6(std::net::Ipv6Addr::new(s[0], s[1], s[2], s[3], 0, 0, 0, 0))
            }
        },
        v4 => v4,
    }
}

impl Limite {
    /// Tira uma ficha a este endereço, se houver: `false` recusa-se já.
    pub fn reservar(&self, ip: IpAddr) -> bool {
        self.reservar_em(ip, Instant::now())
    }

    /// O pedido acabou em trabalho aceite: a ficha volta.
    pub fn devolver(&self, ip: IpAddr) {
        let agora = Instant::now();
        if let Some(b) = self.0.lock().unwrap().get_mut(&chave(ip)) {
            *b = Balde { fichas: (b.agora(agora) + 1.0).min(CAPACIDADE), quando: agora };
        }
    }

    /// Ver e gastar sob o mesmo trinco: dois pedidos ao mesmo tempo não veem
    /// os dois a última ficha.
    fn reservar_em(&self, ip: IpAddr, agora: Instant) -> bool {
        let mut baldes = self.0.lock().unwrap();
        if baldes.get(&chave(ip)).is_some_and(|b| b.agora(agora) < 1.0) {
            return false;
        }
        Self::gastar_com(&mut baldes, ip, agora);
        true
    }

    #[cfg(test)]
    fn pode_em(&self, ip: IpAddr, agora: Instant) -> bool {
        self.0.lock().unwrap().get(&chave(ip)).is_none_or(|b| b.agora(agora) >= 1.0)
    }

    #[cfg(test)]
    fn gastar_em(&self, ip: IpAddr, agora: Instant) {
        Self::gastar_com(&mut self.0.lock().unwrap(), ip, agora);
    }

    fn gastar_com(baldes: &mut HashMap<IpAddr, Balde>, ip: IpAddr, agora: Instant) {
        let k = chave(ip);
        if !baldes.contains_key(&k) && baldes.len() >= MAXIMO {
            // Primeiro os cheios, que não guardam nada; senão, o mais antigo.
            baldes.retain(|_, b| b.agora(agora) < CAPACIDADE);
            if baldes.len() >= MAXIMO
                && let Some(antigo) = baldes.iter().min_by_key(|(_, b)| b.quando).map(|(k, _)| *k)
            {
                baldes.remove(&antigo);
            }
        }
        let fichas = baldes.get(&k).map_or(CAPACIDADE, |b| b.agora(agora));
        baldes.insert(k, Balde { fichas: (fichas - 1.0).max(0.0), quando: agora });
    }

    #[cfg(test)]
    fn lembrados(&self) -> usize {
        self.0.lock().unwrap().len()
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn dez_recusas_esgotam_e_o_tempo_repoe() {
        let l = Limite::default();
        let t0 = Instant::now();
        let ip: IpAddr = "192.168.1.9".parse().unwrap();
        let outro: IpAddr = "192.168.1.10".parse().unwrap();
        for _ in 0..10 {
            assert!(l.pode_em(ip, t0));
            l.gastar_em(ip, t0);
        }
        assert!(!l.pode_em(ip, t0));
        assert!(l.pode_em(outro, t0), "cada endereço tem o seu");
        assert!(!l.pode_em(ip, t0 + Duration::from_secs(5)));
        assert!(l.pode_em(ip, t0 + REPOE));
    }

    /// Uma rajada de 64 pedidos ao mesmo tempo: passam 10. Devolver repõe uma.
    #[test]
    fn uma_rajada_concorrente_so_passa_dez() {
        let l = std::sync::Arc::new(Limite::default());
        let ip: IpAddr = "192.168.1.9".parse().unwrap();
        let passaram: usize = (0..64)
            .map(|_| {
                let l = l.clone();
                std::thread::spawn(move || l.reservar(ip) as usize)
            })
            .collect::<Vec<_>>()
            .into_iter()
            .map(|t| t.join().unwrap())
            .sum();
        assert_eq!(passaram, 10);
        l.devolver(ip);
        assert!(l.reservar(ip));
        assert!(!l.reservar(ip));
    }

    #[test]
    fn no_ipv6_conta_a_rede_e_um_ipv4_mapeado_e_o_ipv4() {
        let l = Limite::default();
        let t0 = Instant::now();
        for i in 0..10u16 {
            let ip = IpAddr::V6(std::net::Ipv6Addr::new(0x2001, 0xdb8, 1, 2, i, i, i, i + 1));
            l.gastar_em(ip, t0);
        }
        assert!(!l.pode_em("2001:db8:1:2::ffff".parse().unwrap(), t0));
        assert!(l.pode_em("2001:db8:1:3::1".parse().unwrap(), t0));
        l.gastar_em("::ffff:10.0.0.1".parse().unwrap(), t0);
        assert_eq!(l.0.lock().unwrap().keys().filter(|k| k.is_ipv4()).count(), 1);
    }

    #[test]
    fn a_memoria_tem_teto_e_esquece_primeiro_os_cheios() {
        let l = Limite::default();
        let t0 = Instant::now();
        let ip = |i: u32| IpAddr::V4(std::net::Ipv4Addr::from(0x0a00_0000 + i));
        // O primeiro esgota-se; os outros gastam um, e voltam a cheios.
        for _ in 0..10 {
            l.gastar_em(ip(0), t0);
        }
        for i in 1..MAXIMO as u32 {
            l.gastar_em(ip(i), t0);
        }
        assert_eq!(l.lembrados(), MAXIMO);
        let depois = t0 + REPOE * 2;
        l.gastar_em(ip(5000), depois);
        assert!(l.lembrados() <= MAXIMO);
        assert!(!l.pode_em(ip(0), t0 + REPOE / 2), "o esgotado não se esqueceu");
    }
}
