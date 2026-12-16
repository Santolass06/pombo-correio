use pombo_correio_core::{
    chunk::{ChunkHash, Manifest, SMALL_FILE_CHUNK as CHUNK_SIZE, chunk_size_for, merkle_root},
    crypto::{TransferKey, open_chunk, seal_chunk},
};
use proptest::prelude::*;

const CHUNK: u64 = CHUNK_SIZE as u64;

fn content() -> impl Strategy<Value = Vec<u8>> {
    let size = prop_oneof![
        0usize..2000,
        (CHUNK_SIZE - 3)..(CHUNK_SIZE + 3),
        (2 * CHUNK_SIZE - 3)..(2 * CHUNK_SIZE + 3),
        0..3 * CHUNK_SIZE,
    ];
    (size, any::<u8>()).prop_map(|(n, s)| {
        (0..n).map(|i| ((i as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 56) as u8 ^ s).collect()
    })
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]

    #[test]
    fn manifest_seal_and_open_return_the_original(data in content()) {
        let m = Manifest::from_bytes("f", &data);
        prop_assert!(m.validate().is_ok());
        prop_assert_eq!(&m, &Manifest::from_reader("f", data.len() as u64, &data[..]).unwrap());

        let key = TransferKey::generate();
        let mut reassembled = Vec::new();
        for (i, chunk) in data.chunks(CHUNK_SIZE).enumerate() {
            let i = u32::try_from(i).unwrap();
            prop_assert_eq!(m.plain_len(i), Some(chunk.len()));
            let opened = open_chunk(&key, i, &seal_chunk(&key, i, chunk)).unwrap();
            prop_assert!(m.verify_chunk(i, &opened).is_ok());
            reassembled.extend(opened);
        }
        prop_assert_eq!(m.plain_len(m.expected_chunks()), None);
        prop_assert!(reassembled == data);
    }

    #[test]
    fn any_altered_bit_or_misplaced_chunk_is_rejected(
        data in content().prop_filter("with data", |d| !d.is_empty()),
        spot in any::<proptest::sample::Index>(),
        bit in 0u8..8,
    ) {
        let m = Manifest::from_bytes("f", &data);
        let key = TransferKey::generate();
        let chunk = &data[..data.len().min(CHUNK_SIZE)];

        let mut altered = chunk.to_vec();
        altered[spot.index(chunk.len())] ^= 1 << bit;
        prop_assert!(m.verify_chunk(0, &altered).is_err());

        let mut sealed = seal_chunk(&key, 0, chunk);
        let i = spot.index(sealed.len());
        sealed[i] ^= 1 << bit;
        prop_assert!(open_chunk(&key, 0, &sealed).is_err());

        let sealed = seal_chunk(&key, 0, chunk);
        prop_assert!(open_chunk(&key, 1, &sealed).is_err());
        prop_assert!(m.verify_chunk(1, chunk).is_err());
        prop_assert!(open_chunk(&key, 0, &sealed[..i]).is_err());
    }

    #[test]
    fn accepted_manifest_is_consistent(
        rounds in 0u64..4,
        rest in 0u64..(3 * CHUNK),
        how_many in 0usize..5,
    ) {
        let size = (rounds << 52) + rest;
        let chunks = vec![ChunkHash([1; 32]); how_many];
        let m = Manifest {
            name: "f".into(),
            size,
            chunk_size: chunk_size_for(size),
            root: merkle_root(&chunks),
            chunks,
            modified: None,
        };
        if m.validate().is_ok() {
            let checksum: u64 = (0..u32::try_from(m.chunks.len()).unwrap())
                .map(|i| m.plain_len(i).unwrap() as u64)
                .sum();
            prop_assert_eq!(checksum, m.size);
        }
    }

    #[test]
    fn unreadable_manifest_does_not_crash(bytes in proptest::collection::vec(any::<u8>(), 0..600)) {
        if let Ok(m) = serde_json::from_slice::<Manifest>(&bytes) {
            let _ = m.validate();
        }
    }
}
