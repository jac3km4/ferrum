//! Typed error definitions for `ferrum-save`.

use thiserror::Error;

/// Errors emitted while creating, encoding, decoding, or restoring a Ferrum savegame archive.
#[derive(Debug, Error)]
pub enum SaveError {
    #[error("I/O error on save archive: {0}")]
    Io(#[from] std::io::Error),

    #[error("invalid FSAV magic header")]
    InvalidMagic,

    #[error("corrupt save archive: {0}")]
    Corrupt(String),

    #[error("unsupported save schema version {found} (supported: {expected})")]
    UnsupportedSchema { found: u32, expected: u32 },

    #[error("serialization failure: {0}")]
    Serialize(String),

    #[error("world restore failure: {0}")]
    WorldRestore(String),
}
