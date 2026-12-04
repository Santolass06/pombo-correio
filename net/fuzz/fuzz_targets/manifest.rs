//! A manifest from a malicious sender, already decrypted: whatever passes
//! validation does not crash or contradict itself in any of the sums derived
//! from it.
#![no_main]

use libfuzzer_sys::fuzz_target;
use pombo_correio_core::chunk::{CHUNK_SIZE, Manifest, merkle_root};

fuzz_target!(|bytes: &[u8]| {
    let Ok(mut m) = serde_json::from_slice::<Manifest>(bytes) else { return };
    // The sender computes whatever root it wants; without this the fuzzer would
    // almost never get past validation.
    m.root = merkle_root(&m.chunks);
    if m.validate().is_err() {
        return;
    }
    let mut checksum = 0u64;
    for i in 0..m.expected_chunks() {
        let n = m.plain_len(i).expect("index within the total");
        assert!(n <= CHUNK_SIZE);
        checksum += n as u64;
    }
    assert_eq!(checksum, m.size);
    assert!(m.plain_len(m.expected_chunks()).is_none());
    let _ = m.verify_chunk(0, b"x");
});
