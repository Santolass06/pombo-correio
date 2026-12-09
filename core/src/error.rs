use thiserror::Error;

#[derive(Debug, Error)]
pub enum Error {
    #[error("invalid key: {0}")]
    InvalidKey(String),

    #[error("invalid signature")]
    BadSignature,

    #[error("decryption failed: wrong key or corrupted data")]
    Decrypt,

    #[error("chunk {index} does not match the expected hash")]
    ChunkMismatch { index: u32 },

    #[error("the Merkle root does not match the manifest")]
    RootMismatch,

    #[error("invalid manifest: {0}")]
    BadManifest(String),

    #[error("family list: {0}")]
    Family(String),

    #[error(transparent)]
    Io(#[from] std::io::Error),
}

pub type Result<T> = std::result::Result<T, Error>;
