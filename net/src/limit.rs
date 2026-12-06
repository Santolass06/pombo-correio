//! Per-address limit for requests that do not end in accepted work (see
//! plan/sprints/s07/tidying.md and tidying-review.md): one bucket per
//! address. Each request **reserves** a token on entry, before reading the
//! body; it refunds it if it ends in accepted work. A concurrent burst does
//! not all get through.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// How many rejected requests in a row an address has.
const CAPACITY: f64 = 10.0;
/// How often one comes back.
const REFILL: Duration = Duration::from_secs(6);
/// How many addresses are remembered.
const MAX: usize = 1024;

#[derive(Clone, Copy)]
struct Bucket {
    tokens: f64,
    when: Instant,
}

impl Bucket {
    fn now(self, now: Instant) -> f64 {
        let wins = now.saturating_duration_since(self.when).as_secs_f64() / REFILL.as_secs_f64();
        (self.tokens + wins).min(CAPACITY)
    }
}

#[derive(Default)]
pub struct Limit(Mutex<HashMap<IpAddr, Bucket>>);

pub(crate) struct AcceptedWork(());

impl AcceptedWork {
    pub(crate) fn offer(_reserved: &crate::receive::Standby) -> Self {
        Self(())
    }

    pub(crate) fn exchange(_reply: &crate::protocol::EncryptedList) -> Self {
        Self(())
    }
}

/// The address that counts: on IPv6, the /64 network (changing address
/// inside it is free for an attacker).
fn key(ip: IpAddr) -> IpAddr {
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

impl Limit {
    /// Takes a token from this address, if there is one: `false` is rejected at
    /// once.
    pub fn reserve(&self, ip: IpAddr) -> bool {
        self.reserve_at(ip, Instant::now())
    }

    pub(crate) fn refund(&self, ip: IpAddr, _proof: AcceptedWork) {
        let now = Instant::now();
        if let Some(b) = self.0.lock().unwrap().get_mut(&key(ip)) {
            *b = Bucket { tokens: (b.now(now) + 1.0).min(CAPACITY), when: now };
        }
    }

    /// Check and spend under the same lock: two requests at once do not both see
    /// the last token.
    fn reserve_at(&self, ip: IpAddr, now: Instant) -> bool {
        let mut buckets = self.0.lock().unwrap();
        if buckets.get(&key(ip)).is_some_and(|b| b.now(now) < 1.0) {
            return false;
        }
        Self::spend_with(&mut buckets, ip, now);
        true
    }

    #[cfg(test)]
    fn may_at(&self, ip: IpAddr, now: Instant) -> bool {
        self.0.lock().unwrap().get(&key(ip)).is_none_or(|b| b.now(now) >= 1.0)
    }

    #[cfg(test)]
    fn spend_at(&self, ip: IpAddr, now: Instant) {
        Self::spend_with(&mut self.0.lock().unwrap(), ip, now);
    }

    fn spend_with(buckets: &mut HashMap<IpAddr, Bucket>, ip: IpAddr, now: Instant) {
        let k = key(ip);
        if !buckets.contains_key(&k) && buckets.len() >= MAX {
            // Full ones first, which hold nothing; otherwise, the oldest.
            buckets.retain(|_, b| b.now(now) < CAPACITY);
            if buckets.len() >= MAX
                && let Some(old) = buckets.iter().min_by_key(|(_, b)| b.when).map(|(k, _)| *k)
            {
                buckets.remove(&old);
            }
        }
        let tokens = buckets.get(&k).map_or(CAPACITY, |b| b.now(now));
        buckets.insert(k, Bucket { tokens: (tokens - 1.0).max(0.0), when: now });
    }

    #[cfg(test)]
    fn remembered(&self) -> usize {
        self.0.lock().unwrap().len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ten_rejections_exhaust_and_time_refills() {
        let l = Limit::default();
        let t0 = Instant::now();
        let ip: IpAddr = "192.168.1.9".parse().unwrap();
        let other: IpAddr = "192.168.1.10".parse().unwrap();
        for _ in 0..10 {
            assert!(l.may_at(ip, t0));
            l.spend_at(ip, t0);
        }
        assert!(!l.may_at(ip, t0));
        assert!(l.may_at(other, t0), "each address has its own");
        assert!(!l.may_at(ip, t0 + Duration::from_secs(5)));
        assert!(l.may_at(ip, t0 + REFILL));
    }

    /// A burst of 64 requests at once: 10 get through. Refunding restores one.
    #[test]
    fn a_concurrent_burst_lets_only_ten_through() {
        let l = std::sync::Arc::new(Limit::default());
        let ip: IpAddr = "192.168.1.9".parse().unwrap();
        let passed: usize = (0..64)
            .map(|_| {
                let l = l.clone();
                std::thread::spawn(move || l.reserve(ip) as usize)
            })
            .collect::<Vec<_>>()
            .into_iter()
            .map(|t| t.join().unwrap())
            .sum();
        assert_eq!(passed, 10);
        l.refund(ip, AcceptedWork(()));
        assert!(l.reserve(ip));
        assert!(!l.reserve(ip));
    }

    #[test]
    fn on_ipv6_the_network_counts_and_a_mapped_ipv4_is_the_ipv4() {
        let l = Limit::default();
        let t0 = Instant::now();
        for i in 0..10u16 {
            let ip = IpAddr::V6(std::net::Ipv6Addr::new(0x2001, 0xdb8, 1, 2, i, i, i, i + 1));
            l.spend_at(ip, t0);
        }
        assert!(!l.may_at("2001:db8:1:2::ffff".parse().unwrap(), t0));
        assert!(l.may_at("2001:db8:1:3::1".parse().unwrap(), t0));
        l.spend_at("::ffff:10.0.0.1".parse().unwrap(), t0);
        assert_eq!(l.0.lock().unwrap().keys().filter(|k| k.is_ipv4()).count(), 1);
    }

    #[test]
    fn memory_is_capped_and_forgets_full_buckets_first() {
        let l = Limit::default();
        let t0 = Instant::now();
        let ip = |i: u32| IpAddr::V4(std::net::Ipv4Addr::from(0x0a00_0000 + i));
        // The first runs out; the others spend one, and go back to full.
        for _ in 0..10 {
            l.spend_at(ip(0), t0);
        }
        for i in 1..MAX as u32 {
            l.spend_at(ip(i), t0);
        }
        assert_eq!(l.remembered(), MAX);
        let after = t0 + REFILL * 2;
        l.spend_at(ip(5000), after);
        assert!(l.remembered() <= MAX);
        assert!(!l.may_at(ip(0), t0 + REFILL / 2), "the exhausted one was not forgotten");
    }
}
