//! Typed error definitions for `ferrum-vfs`.

use std::path::PathBuf;

use thiserror::Error;

/// Errors produced while mounting VDF volumes or reading virtual filesystem entries.
#[derive(Debug, Error)]
pub enum VfsError {
    #[error("I/O error on '{path}': {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("invalid VDF signature at offset {offset}")]
    InvalidSignature { offset: usize },

    #[error("truncated VDF data at offset {offset}: needed {needed} bytes, remaining {remaining}")]
    Truncated {
        offset: usize,
        needed: usize,
        remaining: usize,
    },

    #[error("invalid VDF catalog count {count} at offset {offset}")]
    InvalidCount { offset: usize, count: u32 },

    #[error("failed to decompress compressed VDF stream block {block}: {message}")]
    DecompressFailed { block: u32, message: String },

    #[error("virtual path not found: '{0}'")]
    NotFound(String),
}
