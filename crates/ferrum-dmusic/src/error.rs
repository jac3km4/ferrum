//! Structured `DirectMusic` parse/playback errors and deduplicated diagnostics.

use std::collections::HashSet;

use compact_str::CompactString;
use thiserror::Error;

/// Structured error returned by format parsing, loading, and PCM rendering.
#[derive(Debug, Error)]
pub enum DmusicError {
    #[error(
        "unexpected end of data at offset {offset}: needed {needed} bytes, {remaining} remaining"
    )]
    UnexpectedEof {
        offset: usize,
        needed: usize,
        remaining: usize,
    },
    #[error("invalid RIFF header at offset {offset}: expected {expected}, found {found}")]
    InvalidRiffHeader {
        offset: usize,
        expected: String,
        found: String,
    },
    #[error("invalid chunk size at offset {offset} for {fourcc}: {size} bytes")]
    InvalidChunkSize {
        offset: usize,
        fourcc: String,
        size: usize,
    },
    #[error(
        "invalid allocation count at offset {offset}: {count} items of at least {min_item_size} bytes"
    )]
    InvalidAllocationCount {
        offset: usize,
        count: u64,
        min_item_size: usize,
    },
    #[error("unsupported wave format {format} with {bits_per_sample} bits per sample")]
    UnsupportedWaveFormat { format: u16, bits_per_sample: u16 },
    #[error("resource not found: {name}")]
    ResourceNotFound { name: String },
    #[error("invalid audio buffer length {len} for {channels} channels")]
    InvalidBufferLength { len: usize, channels: usize },
    #[error("invalid sample rate {rate}")]
    InvalidSampleRate { rate: u32 },
    #[error("invalid data at offset {offset}: {message}")]
    InvalidData { offset: usize, message: String },
}

/// Deduplicated warning buffer for recoverable retail-data quirks.
#[derive(Clone, Debug, Default)]
pub struct DiagnosticLog {
    seen: HashSet<CompactString>,
    messages: Vec<CompactString>,
}

impl DiagnosticLog {
    /// Records `message` once for `key`.
    pub fn record_once(
        &mut self,
        key: impl Into<CompactString>,
        message: impl Into<CompactString>,
    ) {
        let key = key.into();
        if self.seen.insert(key) {
            self.messages.push(message.into());
        }
    }

    /// Recorded warning strings in first-seen order.
    #[must_use]
    pub fn messages(&self) -> &[CompactString] {
        &self.messages
    }

    /// Returns true when no warnings were recorded.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.messages.is_empty()
    }
}
