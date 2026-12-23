use std::io::Read;

use serde::{Deserialize, Serialize};

use crate::{Error, Result};

pub const MAX_SIZE: u64 = 128 << 30;

pub const SMALL_FILE_CHUNK: usize = 1 << 18;

pub const CHUNK_RANGES: [(u64, u32); 3] = [(256 << 20, 1 << 18), (16 << 30, 1 << 20), (MAX_SIZE, 1 << 22)];

pub const fn chunk_size_for(size: u64) -> u32 {
    let mut i = 0;
    while i + 1 < CHUNK_RANGES.len() && size > CHUNK_RANGES[i].0 {
        i += 1;
    }
    CHUNK_RANGES[i].1
}

pub const MAX_CHUNKS: u32 = most_chunks();

const fn most_chunks() -> u32 {
    let (mut i, mut most, mut lower) = (0, 0, 0);
    while i < CHUNK_RANGES.len() {
        let (upto, chunk) = CHUNK_RANGES[i];
        assert!(upto > lower && upto % chunk as u64 == 0);
        let n = upto / chunk as u64;
        if n > most {
            most = n;
        }
        lower = upto;
        i += 1;
    }
    assert!(most <= u32::MAX as u64);
    as_u32_checked_above(most)
}

#[expect(clippy::cast_possible_truncation, reason = "a const fn cannot call try_from; the caller asserts it fits")]
const fn as_u32_checked_above(n: u64) -> u32 {
    n as u32
}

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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modified: Option<u64>,
}

fn too_big() -> Error {
    Error::BadManifest(format!("larger than {} GiB: not sent", MAX_SIZE >> 30))
}

fn changed_while_read() -> Error {
    Error::BadManifest("the file changed size while it was read: try again".into())
}

impl Manifest {
    pub fn from_bytes(name: impl Into<String>, data: &[u8]) -> Self {
        let chunk_size = chunk_size_for(data.len() as u64);
        let chunks: Vec<ChunkHash> = data
            .chunks(chunk_size as usize)
            .enumerate()
            .map(|(i, c)| hash_chunk(u32::try_from(i).expect("a slice in memory has fewer than 2^32 chunks"), c))
            .collect();

        Self {
            name: name.into(),
            size: data.len() as u64,
            chunk_size,
            root: merkle_root(&chunks),
            chunks,
            modified: None,
        }
    }

    pub fn from_reader<R: std::io::Read>(name: impl Into<String>, size: u64, mut r: R) -> Result<Self> {
        if !Self::fits(size) {
            return Err(too_big());
        }
        let chunk_size = chunk_size_for(size);
        let mut chunks = Vec::new();
        let mut buf = Vec::with_capacity(chunk_size as usize);
        let mut read: u64 = 0;
        let mut index: u32 = 0;

        while read < size {
            buf.clear();
            let wanted = u64::from(chunk_size).min(size - read);
            let filled = r.by_ref().take(wanted).read_to_end(&mut buf)? as u64;
            if filled < wanted {
                return Err(changed_while_read());
            }
            chunks.push(hash_chunk(index, &buf));
            read += filled;
            index += 1;
        }
        if r.read(&mut [0u8; 1])? != 0 {
            return Err(changed_while_read());
        }

        Ok(Self {
            name: name.into(),
            size,
            chunk_size,
            root: merkle_root(&chunks),
            chunks,
            modified: None,
        })
    }

    pub fn modified_at(&self) -> Option<std::time::SystemTime> {
        std::time::UNIX_EPOCH.checked_add(std::time::Duration::from_secs(self.modified?))
    }

    pub fn with_modified(mut self, when: Option<std::time::SystemTime>) -> Self {
        self.modified = when.and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs());
        self
    }

    pub fn fits(size: u64) -> bool {
        size <= MAX_SIZE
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
        if !Self::fits(self.size) || self.chunks.len() > MAX_CHUNKS as usize {
            return Err(too_big());
        }
        if self.chunk_size != chunk_size_for(self.size) {
            return Err(Error::BadManifest(format!(
                "chunks of {} bytes; for {} bytes they must be {}",
                self.chunk_size,
                self.size,
                chunk_size_for(self.size)
            )));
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
    fn the_time_a_file_was_changed_survives_to_the_second_and_a_time_before_1970_is_dropped() {
        let when = std::time::UNIX_EPOCH + std::time::Duration::from_millis(86_400_500);
        let m = Manifest::from_reader("a", 1, &b"x"[..]).unwrap();
        assert_eq!(m.modified_at(), None);
        let m = m.with_modified(Some(when));
        assert_eq!(m.modified_at(), Some(std::time::UNIX_EPOCH + std::time::Duration::from_secs(86_400)));
        let before = std::time::UNIX_EPOCH - std::time::Duration::from_secs(1);
        assert_eq!(m.with_modified(Some(before)).modified_at(), None);
    }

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
        let d = data(SMALL_FILE_CHUNK * 2 + 12_345);
        let a = Manifest::from_bytes("v.mp4", &d);
        let b = Manifest::from_reader("v.mp4", d.len() as u64, std::io::Cursor::new(&d)).unwrap();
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

        let d = data(SMALL_FILE_CHUNK + 5000);
        let expected = Manifest::from_bytes("x", &d);
        let obtained = Manifest::from_reader("x", d.len() as u64, Slow(d, 0)).unwrap();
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
        assert!(Manifest::from_bytes("x", &data(SMALL_FILE_CHUNK * 3)).validate().is_ok());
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
        m.size = (1u64 << 32) * u64::from(chunk_size_for(MAX_SIZE));
        m.chunk_size = chunk_size_for(MAX_SIZE);
        m.chunks = vec![];
        m.root = merkle_root(&[]);
        assert_eq!(m.expected_chunks(), u32::MAX, "the count wraps again instead of saturating");
        assert!(m.validate().is_err(), "accepted 16 PiB with no chunks");
    }

    #[test]
    fn each_range_has_its_chunk_and_the_edges_belong_to_the_smaller() {
        assert_eq!(chunk_size_for(0), 1 << 18);
        assert_eq!(chunk_size_for(256 << 20), 1 << 18);
        assert_eq!(chunk_size_for((256 << 20) + 1), 1 << 20);
        assert_eq!(chunk_size_for(16 << 30), 1 << 20);
        assert_eq!(chunk_size_for((16 << 30) + 1), 1 << 22);
        assert_eq!(chunk_size_for(MAX_SIZE), 1 << 22);
        assert_eq!(chunk_size_for(u64::MAX), 1 << 22);
        assert_eq!(MAX_CHUNKS, 1 << 15);
        for size in [0, 1, 256 << 20, (256 << 20) + 1, 16 << 30, (16 << 30) + 1, MAX_SIZE] {
            let chunks = size.div_ceil(u64::from(chunk_size_for(size)));
            assert!(chunks <= u64::from(MAX_CHUNKS), "{size} bytes need {chunks} chunks");
        }
    }

    #[test]
    fn a_file_in_the_middle_range_gets_one_mib_chunks() {
        let size = (256u64 << 20) + 1;
        let m = Manifest::from_reader("f", size, std::io::repeat(3).take(size)).unwrap();
        assert_eq!(m.chunk_size, 1 << 20);
        assert_eq!(m.expected_chunks(), 257);
        assert_eq!(m.plain_len(256), Some(1));
        m.validate().unwrap();
        let mut smaller = m;
        smaller.chunk_size = 1 << 18;
        assert!(smaller.validate().is_err(), "chunks from another range were accepted");
    }

    #[test]
    fn past_the_limit_is_refused_before_anything_is_read() {
        let mut m = Manifest::from_bytes("f", b"x");
        m.size = MAX_SIZE + 1;
        m.chunk_size = chunk_size_for(m.size);
        m.chunks = vec![ChunkHash([0; 32]); MAX_CHUNKS as usize + 1];
        m.root = merkle_root(&m.chunks);
        assert!(m.validate().unwrap_err().to_string().contains("larger than"), "refused, but not for its size");
        m.chunks.pop();
        m.root = merkle_root(&m.chunks);
        assert!(m.validate().unwrap_err().to_string().contains("larger than"), "a size past the limit passes with chunks at the limit");
        m.size -= 1;
        assert!(m.validate().is_ok(), "the largest file allowed is refused");
        assert!(Manifest::fits(MAX_SIZE));
        assert!(!Manifest::fits(MAX_SIZE + 1));

        struct Counting(u64);
        impl std::io::Read for Counting {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                self.0 += buf.len() as u64;
                Ok(buf.len())
            }
        }
        let mut reader = Counting(0);
        assert!(Manifest::from_reader("f", MAX_SIZE + 1, &mut reader).is_err());
        assert_eq!(reader.0, 0, "it read before refusing");
    }

    #[test]
    fn a_file_that_grows_or_shrinks_while_read_is_refused() {
        let d = data(3 * SMALL_FILE_CHUNK + 9);
        let size = d.len() as u64;
        assert!(Manifest::from_reader("f", size, &d[..]).is_ok());
        assert!(Manifest::from_reader("f", size - 1, &d[..]).unwrap_err().to_string().contains("changed size"));
        assert!(Manifest::from_reader("f", size + 1, &d[..]).unwrap_err().to_string().contains("changed size"));
        assert!(Manifest::from_reader("f", 0, &d[..]).is_err());
    }

    #[test]
    fn validate_detects_inconsistent_count() {
        let mut m = Manifest::from_bytes("x", &data(SMALL_FILE_CHUNK * 2));
        m.chunks.pop();
        assert!(matches!(m.validate(), Err(Error::BadManifest(_))));
    }

    #[test]
    fn verify_chunk_accepts_the_right_chunk_and_rejects_the_altered_one() {
        let d = data(SMALL_FILE_CHUNK + 100);
        let m = Manifest::from_bytes("x", &d);

        assert!(m.verify_chunk(0, &d[..SMALL_FILE_CHUNK]).is_ok());
        assert!(m.verify_chunk(1, &d[SMALL_FILE_CHUNK..]).is_ok());

        let mut bad = d[..SMALL_FILE_CHUNK].to_vec();
        bad[0] ^= 1;
        assert!(m.verify_chunk(0, &bad).is_err());
    }

    #[test]
    fn right_chunk_at_wrong_index_is_rejected() {
        let d = data(SMALL_FILE_CHUNK * 2);
        let m = Manifest::from_bytes("x", &d);
        assert!(m.verify_chunk(1, &d[..SMALL_FILE_CHUNK]).is_err());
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
        for size in [1, 5000, SMALL_FILE_CHUNK, SMALL_FILE_CHUNK + 1, SMALL_FILE_CHUNK * 3 + 77] {
            let m = Manifest::from_bytes("x", &data(size));
            let checksum: usize = (0..m.expected_chunks()).map(|i| m.plain_len(i).unwrap()).sum();
            assert_eq!(checksum as u64, m.size, "failed with {size} bytes");
        }
    }

    #[test]
    fn exact_multiple_of_the_chunk_has_no_empty_last_chunk() {
        let m = Manifest::from_bytes("x", &data(SMALL_FILE_CHUNK * 2));
        assert_eq!(m.expected_chunks(), 2);
        assert_eq!(m.plain_len(1), Some(SMALL_FILE_CHUNK));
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
