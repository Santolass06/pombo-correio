//! O que tem de ser verdade para **qualquer** entrada, e não só para os casos
//! que alguém se lembrou de escrever.

use pombo_correio_core::{
    chunk::{CHUNK_SIZE, ChunkHash, Manifest, merkle_root},
    crypto::{TransferKey, open_chunk, seal_chunk},
};
use proptest::prelude::*;

const BLOCO: u64 = CHUNK_SIZE as u64;

/// Bytes com o tamanho de um a três blocos, com as fronteiras bem servidas.
fn conteudo() -> impl Strategy<Value = Vec<u8>> {
    let tamanho = prop_oneof![
        0usize..2000,
        (CHUNK_SIZE - 3)..(CHUNK_SIZE + 3),
        (2 * CHUNK_SIZE - 3)..(2 * CHUNK_SIZE + 3),
        0..3 * CHUNK_SIZE,
    ];
    (tamanho, any::<u8>()).prop_map(|(n, s)| {
        // Misturado, para dois blocos nunca saírem iguais.
        (0..n).map(|i| ((i as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 56) as u8 ^ s).collect()
    })
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]

    #[test]
    fn manifesto_selagem_e_abertura_devolvem_o_original(dados in conteudo()) {
        let m = Manifest::from_bytes("f", &dados);
        prop_assert!(m.validate().is_ok());
        prop_assert_eq!(&m, &Manifest::from_reader("f", &dados[..]).unwrap());

        let chave = TransferKey::generate();
        let mut remontado = Vec::new();
        for (i, bloco) in dados.chunks(CHUNK_SIZE).enumerate() {
            let i = i as u32;
            prop_assert_eq!(m.plain_len(i), Some(bloco.len()));
            let aberto = open_chunk(&chave, i, &seal_chunk(&chave, i, bloco)).unwrap();
            prop_assert!(m.verify_chunk(i, &aberto).is_ok());
            remontado.extend(aberto);
        }
        prop_assert_eq!(m.plain_len(m.expected_chunks()), None);
        prop_assert!(remontado == dados);
    }

    #[test]
    fn qualquer_bit_alterado_ou_bloco_fora_de_sitio_e_recusado(
        dados in conteudo().prop_filter("com dados", |d| !d.is_empty()),
        onde in any::<proptest::sample::Index>(),
        bit in 0u8..8,
    ) {
        let m = Manifest::from_bytes("f", &dados);
        let chave = TransferKey::generate();
        let bloco = &dados[..dados.len().min(CHUNK_SIZE)];

        let mut alterado = bloco.to_vec();
        alterado[onde.index(bloco.len())] ^= 1 << bit;
        prop_assert!(m.verify_chunk(0, &alterado).is_err());

        let mut selado = seal_chunk(&chave, 0, bloco);
        let i = onde.index(selado.len());
        selado[i] ^= 1 << bit;
        prop_assert!(open_chunk(&chave, 0, &selado).is_err());

        let selado = seal_chunk(&chave, 0, bloco);
        prop_assert!(open_chunk(&chave, 1, &selado).is_err());
        prop_assert!(m.verify_chunk(1, bloco).is_err());
        prop_assert!(open_chunk(&chave, 0, &selado[..i]).is_err());
    }

    /// O que passa na validação é coerente: os tamanhos dos blocos somam o
    /// tamanho declarado. É deste número que saem o cartão e a memória gasta.
    #[test]
    fn manifesto_aceite_e_coerente(
        voltas in 0u64..4,
        resto in 0u64..(3 * BLOCO),
        quantos in 0usize..5,
    ) {
        // Inclui tamanhos que dão a volta a um contador de 32 bits de blocos.
        let size = (voltas << 52) + resto;
        let chunks = vec![ChunkHash([1; 32]); quantos];
        let m = Manifest {
            name: "f".into(),
            size,
            chunk_size: CHUNK_SIZE as u32,
            root: merkle_root(&chunks),
            chunks,
        };
        if m.validate().is_ok() {
            let soma: u64 = (0..m.chunks.len() as u32)
                .map(|i| m.plain_len(i).unwrap() as u64)
                .sum();
            prop_assert_eq!(soma, m.size);
        }
    }

    /// O que chega da rede pode ser qualquer coisa: ler e validar nunca rebenta.
    #[test]
    fn manifesto_ilegivel_nao_rebenta(bytes in proptest::collection::vec(any::<u8>(), 0..600)) {
        if let Ok(m) = serde_json::from_slice::<Manifest>(&bytes) {
            let _ = m.validate();
        }
    }
}
