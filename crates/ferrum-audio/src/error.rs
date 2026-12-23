//! Typed error definitions for `ferrum-audio`.

use thiserror::Error;

/// Errors emitted during WAV/ADPCM decoding or adaptive music playback.
#[derive(Debug, Error)]
pub enum AudioError {
    #[error("invalid RIFF/WAVE header at offset {offset}")]
    InvalidWavHeader { offset: usize },

    #[error("unsupported WAV audio format tag 0x{tag:04x}")]
    UnsupportedWavFormat { tag: u16 },

    #[error("truncated audio stream at offset {offset}")]
    Truncated { offset: usize },

    #[error("DirectMusic backend error: {0}")]
    DirectMusic(String),
}
