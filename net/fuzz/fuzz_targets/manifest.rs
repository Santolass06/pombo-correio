//! Um manifesto de um remetente mal-intencionado, já decifrado: o que passa na
//! validação não rebenta nem se contradiz em nenhuma das contas que dele saem.
#![no_main]

use libfuzzer_sys::fuzz_target;
use pombo_correio_core::chunk::{CHUNK_SIZE, Manifest, merkle_root};

fuzz_target!(|bytes: &[u8]| {
    let Ok(mut m) = serde_json::from_slice::<Manifest>(bytes) else { return };
    // O remetente calcula a raiz que quiser; sem isto o fuzz quase nunca
    // passaria da validação.
    m.root = merkle_root(&m.chunks);
    if m.validate().is_err() {
        return;
    }
    let mut checksum = 0u64;
    for i in 0..m.expected_chunks() {
        let n = m.plain_len(i).expect("índice dentro do total");
        assert!(n <= CHUNK_SIZE);
        checksum += n as u64;
    }
    assert_eq!(checksum, m.size);
    assert!(m.plain_len(m.expected_chunks()).is_none());
    let _ = m.verify_chunk(0, b"x");
});
