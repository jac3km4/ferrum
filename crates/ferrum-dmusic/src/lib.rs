//! Pure-Rust `DirectMusic` engine: zero-`unsafe`, Bevy-independent RIFF/DLS parser,
//! native DLS wavetable synthesizer, and sample-accurate performance sequencer.

pub mod composer;
pub mod error;
pub mod format;
pub mod harmony;
pub mod loader;
pub mod performance;
pub mod queue;
pub mod riff;
pub mod synth;
pub mod types;
pub mod wave;

pub use error::{DiagnosticLog, DmusicError};
pub use loader::{
    LoadedEvent, LoadedSegment, Loader, ResolvedBand, ResolvedBandInstrument, ResolvedStyle,
    ResourceResolver,
};
pub use performance::{Embellishment, Performance, TimingBoundary};
pub use types::{
    BankId, ChannelId, CurveFlags, EmbellishmentFlags, FourCc, GrooveLevel, Guid, InstrumentFlags,
    MidiNote, MidiVelocity, MusicRng, MusicTime, PlayModeFlags, PresetKey, ResolveFlags,
    TimeSignature, VariationMask,
};
