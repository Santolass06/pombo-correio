//! Content addressing with a Merkle tree.
//!
//! A file is split into fixed-size chunks, each chunk is hashed with BLAKE3,
//! and a binary tree is built over those hashes whose root identifies the
//! whole file.
//!
//! This is what replaces BitTorrent in the design. It gives the three
//! properties that mattered:
//!
//! - **Resume**: knowing which chunks already arrived, it carries on from
//!   where it was.
//! - **Per-chunk verification**: each chunk is checked on arrival, without
//!   waiting for the whole file, so corruption is caught early, not at the end.
//! - **Multi-source**: since a chunk's identity is its content, equal chunks
//!   from different sources are interchangeable. This is what will later allow
//!   pulling from several devices at once.

use serde::{Deserialize, Serialize};

use crate::{Error, Result};

/// 1 MiB. A trade-off between the manifest's weight and resume granularity:
/// a 4 GB video gives ~4096 chunks, that is ~128 KB of hashes.
pub const CHUNK_SIZE: usize = 1 << 20;

/// How many chunks a manifest may have: 128 GiB. It is what fits in the offer
/// (`OFFER_LIMIT`, in `net`, which has a test proving it), and what bounds the
/// tree the receiver computes. Applies to every transport.
pub const MAX_CHUNKS: u32 = 1 << 17;

/// Hash of a chunk.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChunkHash(pub [u8; 32]);

/// Hashes a chunk, binding it to its position.
///
/// The index goes into the hash on purpose: without it, chunks with the same
/// content would be indistinguishable and someone could reorder a file while
/// keeping every hash valid.
pub fn hash_chunk(index: u32, data: &[u8]) -> ChunkHash {
    let mut h = blake3::Hasher::new_derive_key("pombo-chunk-v1");
    h.update(&index.to_le_bytes());
    h.update(data);
    ChunkHash(*h.finalize().as_bytes())
}

/// Combines two inner nodes of the tree.
///
/// The derivation key differs from the leaves' so that an inner node can never
/// be mistaken for a leaf; without that, the tree is open to the classic
/// second-preimage attack.
fn hash_pair(left: &[u8; 32], right: &[u8; 32]) -> [u8; 32] {
    let mut h = blake3::Hasher::new_derive_key("pombo-node-v1");
    h.update(left);
    h.update(right);
    *h.finalize().as_bytes()
}

/// Merkle root over the chunk hashes.
///
/// When a level has an odd number of nodes, the last one goes up unchanged
/// instead of being duplicated. Duplicating is Bitcoin's choice and brings the
/// CVE-2012-2459 ambiguity, where two different lists produce the same root.
pub fn merkle_root(chunks: &[ChunkHash]) -> [u8; 32] {
    if chunks.is_empty() {
        // An empty file still needs a stable identity.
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

/// Full description of a file, enough to request and verify it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    /// Original name. Never used as a path without being sanitized first.
    pub name: String,
    pub size: u64,
    pub chunk_size: u32,
    pub root: [u8; 32],
    pub chunks: Vec<ChunkHash>,
}

fn too_big() -> Error {
    Error::BadManifest(format!("maior do que {} GiB: não se envia", (MAX_CHUNKS as u64 * CHUNK_SIZE as u64) >> 30))
}

impl Manifest {
    /// Builds the manifest from an in-memory buffer.
    pub fn from_bytes(name: impl Into<String>, data: &[u8]) -> Self {
        let chunks: Vec<ChunkHash> = data
            .chunks(CHUNK_SIZE)
            .enumerate()
            .map(|(i, c)| hash_chunk(i as u32, c))
            .collect();

        Self {
            name: name.into(),
            size: data.len() as u64,
            chunk_size: CHUNK_SIZE as u32,
            root: merkle_root(&chunks),
            chunks,
        }
    }

    /// Builds the manifest by streaming, without loading the whole file.
    ///
    /// This is the path used in practice: a 4 GB video does not fit comfortably in
    /// memory on an ARM board.
    ///
    /// Stops with an error past [`MAX_CHUNKS`], without reading the rest.
    pub fn from_reader<R: std::io::Read>(name: impl Into<String>, r: R) -> Result<Self> {
        Self::from_reader_up_to(name, r, MAX_CHUNKS)
    }

    fn from_reader_up_to<R: std::io::Read>(name: impl Into<String>, mut r: R, max_chunks: u32) -> Result<Self> {
        let mut chunks = Vec::new();
        let mut buf = vec![0u8; CHUNK_SIZE];
        let mut size: u64 = 0;
        let mut index: u32 = 0;

        loop {
            // `read` may return less than requested without being at the end of the
            // file, so the buffer is filled up to the limit before cutting the chunk.
            // Without this, chunks would come out with irregular sizes and the manifest
            // would not reproduce.
            let mut filled = 0;
            while filled < CHUNK_SIZE {
                match r.read(&mut buf[filled..])? {
                    0 => break,
                    n => filled += n,
                }
            }

            if filled == 0 {
                break;
            }
            if index >= max_chunks {
                return Err(too_big());
            }

            chunks.push(hash_chunk(index, &buf[..filled]));
            size += filled as u64;
            index += 1;

            if filled < CHUNK_SIZE {
                break;
            }
        }

        Ok(Self {
            name: name.into(),
            size,
            chunk_size: CHUNK_SIZE as u32,
            root: merkle_root(&chunks),
            chunks,
        })
    }

    /// A file of this size fits in a manifest. The sender asks before reading the
    /// whole file.
    pub fn fits(size: u64) -> bool {
        size <= MAX_CHUNKS as u64 * CHUNK_SIZE as u64
    }

    /// Number of chunks expected from the declared size.
    pub fn expected_chunks(&self) -> u32 {
        self.size.div_ceil(self.chunk_size as u64) as u32
    }

    /// Plaintext size of chunk `index`.
    ///
    /// Every chunk is `chunk_size` except the last, which takes the rest. The
    /// receiver needs this to frame the stream: without knowing where each sealed
    /// chunk ends, it cannot split them to open them.
    pub fn plain_len(&self, index: u32) -> Option<usize> {
        let n = self.expected_chunks();
        if index >= n {
            return None;
        }
        Some(if index + 1 < n {
            self.chunk_size as usize
        } else {
            // The last chunk takes what is left; if the size is an exact multiple of the
            // chunk, a whole chunk is left over, not zero.
            match self.size % self.chunk_size as u64 {
                0 => self.chunk_size as usize,
                rest => rest as usize,
            }
        })
    }

    /// Checks that the manifest is internally consistent.
    ///
    /// Must run on **every** manifest received from the network before anything
    /// is allocated based on it.
    pub fn validate(&self) -> Result<()> {
        // The chunk size is fixed by the protocol. Accepting whatever the sender
        // declares would let it dictate how much memory the receiver spends.
        if self.chunk_size != CHUNK_SIZE as u32 {
            return Err(Error::BadManifest(format!(
                "blocos de {} bytes; têm de ser de {CHUNK_SIZE}",
                self.chunk_size
            )));
        }
        // Also stops the 32-bit counter from wrapping (a huge size would pass as a
        // one-chunk file), and the tree from growing.
        if !Self::fits(self.size) || self.chunks.len() > MAX_CHUNKS as usize {
            return Err(too_big());
        }
        if self.chunks.len() != self.expected_chunks() as usize {
            return Err(Error::BadManifest(format!(
                "declara {} bytes ({} blocos) mas traz {} hashes",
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

    /// Verifies a received chunk against the manifest.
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
    use super::*;

    fn data(n: usize) -> Vec<u8> {
        (0..n).map(|i| (i % 251) as u8).collect()
    }

    #[test]
    fn manifest_matches_between_memory_and_streaming() {
        // The streaming path is the one used in production; if it diverges from the
        // simple one, large files stop validating.
        let d = data(CHUNK_SIZE * 2 + 12_345);
        let a = Manifest::from_bytes("v.mp4", &d);
        let b = Manifest::from_reader("v.mp4", std::io::Cursor::new(&d)).unwrap();
        assert_eq!(a, b);
    }

    #[test]
    fn fragmented_reads_do_not_change_the_manifest() {
        /// Reader that returns a few bytes at a time, like a slow socket.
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

    /// The size guard on its own: 2³² chunks' worth of bytes wraps the 32-bit
    /// count to zero, so an empty chunk list with the empty root would agree
    /// with it. Only `fits` stops it (review P10).
    #[test]
    fn a_size_whose_count_wraps_to_zero_is_invalid() {
        let mut m = Manifest::from_bytes("f", b"");
        m.size = (1u64 << 32) * CHUNK_SIZE as u64;
        m.chunks = vec![];
        m.root = merkle_root(&[]);
        assert_eq!(m.expected_chunks(), 0, "the count no longer wraps: the test lost its point");
        assert!(m.validate().is_err(), "accepted 4 PiB with no chunks");
    }

    /// Above [`MAX_CHUNKS`]: the manifest is invalid, and whoever reads the file
    /// stops right after the limit, without reading the rest (CORE-9).
    #[test]
    fn more_chunks_than_the_limit_is_invalid_and_not_read() {
        let mut m = Manifest::from_bytes("f", b"x");
        m.size = MAX_CHUNKS as u64 * CHUNK_SIZE as u64 + 1;
        m.chunks = vec![ChunkHash([0; 32]); MAX_CHUNKS as usize + 1];
        m.root = merkle_root(&m.chunks);
        assert!(m.validate().is_err());
        assert!(Manifest::fits(MAX_CHUNKS as u64 * CHUNK_SIZE as u64));
        assert!(!Manifest::fits(MAX_CHUNKS as u64 * CHUNK_SIZE as u64 + 1));

        struct AlmostEndless(u64);
        impl std::io::Read for AlmostEndless {
            // Ends at 10 chunks, so an error here fails instead of hanging.
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                let n = buf.len().min((10 * CHUNK_SIZE as u64 - self.0) as usize);
                self.0 += n as u64;
                buf[..n].fill(7);
                Ok(n)
            }
        }
        let mut reader = AlmostEndless(0);
        assert!(Manifest::from_reader_up_to("f", &mut reader, 3).is_err());
        assert!(reader.0 <= 4 * CHUNK_SIZE as u64, "leu {} bytes", reader.0);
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
        // The chunk↔position binding is what prevents reordering the file.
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
        // The case `%` gets wrong: with an exact multiple, the remainder is zero but
        // the last chunk is full, not empty.
        let m = Manifest::from_bytes("x", &data(CHUNK_SIZE * 2));
        assert_eq!(m.expected_chunks(), 2);
        assert_eq!(m.plain_len(1), Some(CHUNK_SIZE));
        assert_eq!(m.plain_len(2), None);
    }

    #[test]
    fn merkle_distinguishes_odd_length_lists() {
        // Guards against the ambiguity that comes from duplicating the last node:
        // these two lists must give distinct roots.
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
