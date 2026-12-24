use pombo_correio_core::family::{Action, FamilyKey, List, MAX_WITHOUT_THE_ROOT, Rigor, Transport};
use std::time::{Duration, Instant};

fn median(mut runs: Vec<Duration>) -> f64 {
    runs.sort();
    runs[runs.len() / 2].as_secs_f64() * 1000.0
}

fn timed<T>(rounds: usize, mut work: impl FnMut() -> T) -> f64 {
    median(
        (0..rounds)
            .map(|_| {
                let start = Instant::now();
                std::hint::black_box(work());
                start.elapsed()
            })
            .collect(),
    )
}

fn main() {
    let root = FamilyKey::generate();
    let admin = FamilyKey::generate();
    let mut list = List::new(root.public_key());
    list.sign(&root, Action::Appoint { admin: admin.public(), name: "A".into(), device: None }, 1).unwrap();
    let start = Instant::now();
    for i in 1..u32::try_from(MAX_WITHOUT_THE_ROOT).unwrap() {
        let mut fingerprint = [0u8; 32];
        fingerprint[..4].copy_from_slice(&i.to_be_bytes());
        list.sign(&admin, Action::Revoke { fingerprint, name: format!("n{i}") }, 1).unwrap();
    }
    let signing_each = start.elapsed().as_secs_f64() * 1000.0 / (MAX_WITHOUT_THE_ROOT - 1) as f64;
    let wire = serde_json::to_string(&list.export()).unwrap();
    let read = || serde_json::from_str::<Transport>(&wire).unwrap();
    println!("acts: {}, on the wire: {} KiB", MAX_WITHOUT_THE_ROOT, wire.len() / 1024);
    println!("signing one act: {signing_each:.2} ms");
    println!("a full list from outside, every signature checked: {:.0} ms", timed(5, || List::import(read(), Rigor::All).unwrap()));
    println!("a full list, only what counts checked: {:.0} ms", timed(5, || List::import(read(), Rigor::WhatCounts).unwrap()));
    println!("merging a full list into itself: {:.0} ms", timed(5, || list.clone().merge(&list).unwrap()));
}
