//! Typed error definitions for binary cursors, archives, and asset decoders.

use thiserror::Error;

/// Low-level bounds and decoding errors from [`crate::cursor::ByteCursor`].
#[derive(Debug, Error, PartialEq, Eq)]
pub enum CursorError {
    #[error("unexpected EOF at offset {offset}: needed {needed} bytes, remaining {remaining}")]
    UnexpectedEof {
        offset: usize,
        needed: usize,
        remaining: usize,
    },

    #[error("invalid allocation count {count} (min item size {min_item_size}) at offset {offset}")]
    InvalidCount {
        offset: usize,
        count: usize,
        min_item_size: usize,
    },

    #[error("seek offset {target} out of bounds (len {len})")]
    SeekOutOfBounds { target: usize, len: usize },
}

/// Errors emitted while parsing `ASCII`, `BINARY`, or `BIN_SAFE` archives.
#[derive(Debug, Error)]
pub enum ArchiveError {
    #[error(transparent)]
    Cursor(#[from] CursorError),

    #[error("invalid archive header at offset {offset}: {message}")]
    InvalidHeader { offset: usize, message: String },

    #[error("unsupported archive encoding '{0}'")]
    UnsupportedEncoding(String),

    #[error("unexpected type tag 0x{found:02x} (expected 0x{expected:02x}) at offset {offset}")]
    UnexpectedTag {
        offset: usize,
        expected: u8,
        found: u8,
    },

    #[error("malformed field at offset {offset}: {message}")]
    MalformedField { offset: usize, message: String },
}

/// Top-level error enum for all asset format decoders in `ferrum-assets`.
#[derive(Debug, Error)]
pub enum AssetError {
    #[error(transparent)]
    Cursor(#[from] CursorError),

    #[error(transparent)]
    Archive(#[from] ArchiveError),

    #[error("I/O error while reading asset: {0}")]
    Io(#[from] std::io::Error),

    #[error("invalid magic header in {format} at offset {offset}")]
    InvalidMagic { format: &'static str, offset: usize },

    #[error("unsupported version {version} in {format}")]
    UnsupportedVersion { format: &'static str, version: u32 },

    #[error("malformed {format} data at offset {offset}: {message}")]
    Malformed {
        format: &'static str,
        offset: usize,
        message: String,
    },
}
