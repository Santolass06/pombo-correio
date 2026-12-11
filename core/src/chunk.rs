use std::io::Read;

use serde::{Deserialize, Serialize};

use crate::{Error, Result};

pub const CHUNK_SIZE: usize = 1 << 20;

pub const CHUNK_SIZE_U32: u32 = 1 << 20;

const _: () = assert!(CHUNK_SIZE_U32 as usize == CHUNK_SIZE);

pub const MAX_CHUNKS: u32 = 1 << 17;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChunkHash(pub [u8; 32]);

pub fn hash_chunk(index: u32, data: &[u8]) -> ChunkHash {
    let mut h = blake3::Hasher::new_derive_key("pombo-chunk-v1");
    h.update(&index.to_le_bytes());
    h.update(data);
    ChunkHash(*h.finalize().as_bytes())
}

fn hash_pair(left: &[u8; 32], right: &[u8; 32]) -> [u8; 32] {
    let mut h = blake3::Hasher::new_derive_key("pombo-node-v1");
    h.update(left);
    h.update(right);
    *h.finalize().as_bytes()
}

pub fn merkle_root(chunks: &[ChunkHash]) -> [u8; 32] {
    if chunks.is_empty() {
        return *blake3::Hasher::new_derive_key("pombo-empty-v1")
            .finalize()
            .as_bytes();
    }

    let mut level: Vec<[u8; 32]> = chunks.iter().map(|c| c.0).collect();

    while level.len() > 1 {
        level = level
            .chunks(2)
            .map(|p| if p.len() == 2 { hash_pair(&p[0], &p[1]) } else { p[0] })
            .collect();
    }

    level[0]
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    pub name: String,
    pub size: u64,
    pub chunk_size: u32,
    pub root: [u8; 32],
    pub chunks: Vec<ChunkHash>,
}

fn too_big() -> Error {
    Error::BadManifest(format!("larger than {} GiB: not sent", (u64::from(MAX_CHUNKS) * CHUNK_SIZE as u64) >> 30))
}

impl Manifest {
    pub fn from_bytes(name: impl Into<String>, data: &[u8]) -> Self {
        let chunks: Vec<ChunkHash> = data
            .chunks(CHUNK_SIZE)
            .enumerate()
            .map(|(i, c)| hash_chunk(u32::try_from(i).expect("a slice in memory has fewer than 2^32 chunks"), c))
            .collect();

        Self {
            name: name.into(),
            size: data.len() as u64,
            chunk_size: CHUNK_SIZE_U32,
            root: merkle_root(&chunks),
            chunks,
        }
    }

    pub fn from_reader<R: std::io::Read>(name: impl Into<String>, r: R) -> Result<Self> {
        Self::from_reader_up_to(name, r, MAX_CHUNKS)
    }

    fn from_reader_up_to<R: std::io::Read>(name: impl Into<String>, mut r: R, max_chunks: u32) -> Result<Self> {
        let mut chunks = Vec::new();
        let mut buf = Vec::with_capacity(CHUNK_SIZE);
        let mut size: u64 = 0;
        let mut index: u32 = 0;

        loop {
            buf.clear();
            let filled = r.by_ref().take(CHUNK_SIZE as u64).read_to_end(&mut buf)?;
            if filled == 0 {
                break;
            }
            if index >= max_chunks {
                return Err(too_big());
            }
            chunks.push(hash_chunk(index, &buf));
            size += filled as u64;
            index += 1;
        }

        Ok(Self {
            name: name.into(),
            size,
            chunk_size: CHUNK_SIZE_U32,
            root: merkle_root(&chunks),
            chunks,
        })
    }

    pub fn fits(size: u64) -> bool {
        size <= u64::from(MAX_CHUNKS) * CHUNK_SIZE as u64
    }

    pub fn expected_chunks(&self) -> u32 {
        u32::try_from(self.size.div_ceil(u64::from(self.chunk_size.max(1)))).unwrap_or(u32::MAX)
    }

    pub fn plain_len(&self, index: u32) -> Option<usize> {
        let n = self.expected_chunks();
        if index >= n {
            return None;
        }
        Some(if index + 1 < n {
            self.chunk_size as usize
        } else {
            match self.size % u64::from(self.chunk_size) {
                0 => self.chunk_size as usize,
                rest => usize::try_from(rest).expect("less than a chunk, which is a u32"),
            }
        })
    }

    pub fn validate(&self) -> Result<()> {
        if self.chunk_size != CHUNK_SIZE_U32 {
            return Err(Error::BadManifest(format!(
                "chunks of {} bytes; they must be {CHUNK_SIZE}",
                self.chunk_size
            )));
        }
        if !Self::fits(self.size) || self.chunks.len() > MAX_CHUNKS as usize {
            return Err(too_big());
        }
        if self.chunks.len() != self.expected_chunks() as usize {
            return Err(Error::BadManifest(format!(
                "declares {} bytes ({} chunks) but carries {} hashes",
                self.size,
                self.expected_chunks(),
                self.chunks.len()
            )));
        }
        if merkle_root(&self.chunks) != self.root {
            return Err(Error::RootMismatch);
        }
        Ok(())
    }

    pub fn verify_chunk(&self, index: u32, data: &[u8]) -> Result<()> {
        let expected = self
            .chunks
            .get(index as usize)
            .ok_or(Error::ChunkMismatch { index })?;

        if hash_chunk(index, data) != *expected {
            return Err(Error::ChunkMismatch { index });
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_manifest_with_chunks_of_no_bytes_is_refused_without_dividing_by_zero() {
        let mut m = Manifest::from_bytes("x", &[1u8; 10]);
        m.chunk_size = 0;
        assert_eq!(m.expected_chunks(), 10, "zero is read as one byte per chunk");
        assert!(m.validate().is_err());
        m.size = u64::MAX;
        assert_eq!(m.expected_chunks(), u32::MAX, "a count past u32 saturates instead of wrapping");
        assert!(m.validate().is_err());
    }

    use super::*;

    fn data(n: usize) -> Vec<u8> {
        (0..n).map(|i| u8::try_from(i % 251).unwrap()).collect()
    }

    #[test]
    fn manifest_matches_between_memory_and_streaming() {
        let d = data(CHUNK_SIZE * 2 + 12_345);
        let a = Manifest::from_bytes("v.mp4", &d);
        let b = Manifest::from_reader("v.mp4", std::io::Cursor::new(&d)).unwrap();
        assert_eq!(a, b);
    }

    #[test]
    fn the_root_pairs_each_level_and_carries_an_odd_one_up() {
        let (a, b, c) = (hash_chunk(0, b"a"), hash_chunk(1, b"b"), hash_chunk(2, b"c"));
        assert_eq!(merkle_root(&[a]), a.0);
        assert_eq!(merkle_root(&[a, b]), hash_pair(&a.0, &b.0));
        assert_eq!(merkle_root(&[a, b, c]), hash_pair(&hash_pair(&a.0, &b.0), &c.0));
    }

    #[test]
    fn fragmented_reads_do_not_change_the_manifest() {
        struct Slow(Vec<u8>, usize);
        impl std::io::Read for Slow {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                let n = buf.len().min(1000).min(self.0.len() - self.1);
                buf[..n].copy_from_slice(&self.0[self.1..self.1 + n]);
                self.1 += n;
                Ok(n)
            }
        }

        let d = data(CHUNK_SIZE + 5000);
        let expected = Manifest::from_bytes("x", &d);
        let obtained = Manifest::from_reader("x", Slow(d, 0)).unwrap();
        assert_eq!(expected, obtained);
    }

    #[test]
    fn different_contents_give_different_roots() {
        assert_ne!(
            Manifest::from_bytes("a", b"abc").root,
            Manifest::from_bytes("a", b"abd").root
        );
    }

    #[test]
    fn empty_file_is_valid() {
        let m = Manifest::from_bytes("vazio", b"");
        assert_eq!(m.size, 0);
        assert!(m.chunks.is_empty());
        assert!(m.validate().is_ok());
    }

    #[test]
    fn validate_accepts_intact_manifest() {
        assert!(Manifest::from_bytes("x", &data(CHUNK_SIZE * 3)).validate().is_ok());
    }

    #[test]
    fn validate_detects_tampered_root() {
        let mut m = Manifest::from_bytes("x", &data(5000));
        m.root[0] ^= 1;
        assert!(matches!(m.validate(), Err(Error::RootMismatch)));
    }

    #[test]
    fn validate_rejects_another_chunk_size() {
        for size in [0, 1, u32::MAX] {
            let mut m = Manifest::from_bytes("f", b"ola");
            m.chunk_size = size;
            assert!(m.validate().is_err(), "accepted chunks of {size}");
        }
    }

    #[test]
    fn validate_rejects_a_size_that_wraps_the_counter() {
        let mut m = Manifest::from_bytes("f", b"x");
        m.size = (1 << 52) + 1;
        assert!(m.validate().is_err(), "accepted 4 PiB with a single chunk");
    }

    #[test]
    fn a_size_whose_count_once_wrapped_to_zero_is_invalid() {
        let mut m = Manifest::from_bytes("f", b"");
        m.size = (1u64 << 32) * CHUNK_SIZE as u64;
        m.chunks = vec![];
        m.root = merkle_root(&[]);
        assert_eq!(m.expected_chunks(), u32::MAX, "the count wraps again instead of saturating");
        assert!(m.validate().is_err(), "accepted 4 PiB with no chunks");
    }

    #[test]
    fn more_chunks_than_the_limit_is_invalid_and_not_read() {
        let mut m = Manifest::from_bytes("f", b"x");
        m.size = u64::from(MAX_CHUNKS) * CHUNK_SIZE as u64 + 1;
        m.chunks = vec![ChunkHash([0; 32]); MAX_CHUNKS as usize + 1];
        m.root = merkle_root(&m.chunks);
        assert!(m.validate().unwrap_err().to_string().contains("larger than"), "refused, but not for its size");
        m.chunks.pop();
        m.root = merkle_root(&m.chunks);
        assert!(m.validate().unwrap_err().to_string().contains("larger than"), "a size past the limit passes with chunks at the limit");
        m.size -= 1;
        assert!(m.validate().is_ok(), "the largest file allowed is refused");
        assert!(Manifest::fits(u64::from(MAX_CHUNKS) * CHUNK_SIZE as u64));
        assert!(!Manifest::fits(u64::from(MAX_CHUNKS) * CHUNK_SIZE as u64 + 1));

        struct AlmostEndless(u64);
        impl std::io::Read for AlmostEndless {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                let n = buf.len().min(usize::try_from(10 * CHUNK_SIZE as u64 - self.0).unwrap());
                self.0 += n as u64;
                buf[..n].fill(7);
                Ok(n)
            }
        }
        let mut reader = AlmostEndless(0);
        assert!(Manifest::from_reader_up_to("f", &mut reader, 3).is_err());
        assert!(reader.0 <= 4 * CHUNK_SIZE as u64, "read {} bytes", reader.0);
        let exact = Manifest::from_reader_up_to("f", &data(3 * CHUNK_SIZE)[..], 3).unwrap();
        exact.validate().unwrap();
    }

    #[test]
    fn validate_detects_inconsistent_count() {
        let mut m = Manifest::from_bytes("x", &data(CHUNK_SIZE * 2));
        m.chunks.pop();
        assert!(matches!(m.validate(), Err(Error::BadManifest(_))));
    }

    #[test]
    fn verify_chunk_accepts_the_right_chunk_and_rejects_the_altered_one() {
        let d = data(CHUNK_SIZE + 100);
        let m = Manifest::from_bytes("x", &d);

        assert!(m.verify_chunk(0, &d[..CHUNK_SIZE]).is_ok());
        assert!(m.verify_chunk(1, &d[CHUNK_SIZE..]).is_ok());

        let mut bad = d[..CHUNK_SIZE].to_vec();
        bad[0] ^= 1;
        assert!(m.verify_chunk(0, &bad).is_err());
    }

    #[test]
    fn right_chunk_at_wrong_index_is_rejected() {
        let d = data(CHUNK_SIZE * 2);
        let m = Manifest::from_bytes("x", &d);
        assert!(m.verify_chunk(1, &d[..CHUNK_SIZE]).is_err());
    }

    #[test]
    fn out_of_range_index_is_rejected() {
        let m = Manifest::from_bytes("x", b"abc");
        assert!(matches!(
            m.verify_chunk(99, b"abc"),
            Err(Error::ChunkMismatch { index: 99 })
        ));
    }

    #[test]
    fn plain_len_adds_up_to_the_total_size() {
        for size in [1, 5000, CHUNK_SIZE, CHUNK_SIZE + 1, CHUNK_SIZE * 3 + 77] {
            let m = Manifest::from_bytes("x", &data(size));
            let checksum: usize = (0..m.expected_chunks()).map(|i| m.plain_len(i).unwrap()).sum();
            assert_eq!(checksum as u64, m.size, "failed with {size} bytes");
        }
    }

    #[test]
    fn exact_multiple_of_the_chunk_has_no_empty_last_chunk() {
        let m = Manifest::from_bytes("x", &data(CHUNK_SIZE * 2));
        assert_eq!(m.expected_chunks(), 2);
        assert_eq!(m.plain_len(1), Some(CHUNK_SIZE));
        assert_eq!(m.plain_len(2), None);
    }

    #[test]
    fn merkle_distinguishes_odd_length_lists() {
        let a = [ChunkHash([1; 32]), ChunkHash([2; 32]), ChunkHash([3; 32])];
        let b = [
            ChunkHash([1; 32]),
            ChunkHash([2; 32]),
            ChunkHash([3; 32]),
            ChunkHash([3; 32]),
        ];
        assert_ne!(merkle_root(&a), merkle_root(&b));
    }
}
