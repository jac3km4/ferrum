//! Strongly typed `DirectMusic` domain primitives, flags, time signatures, and PRNG.

use std::fmt;
use std::hash::Hash;

use bitflags::bitflags;

/// Four-byte RIFF chunk identifier stored in file order.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct FourCc(pub [u8; 4]);

impl FourCc {
    /// Constructs a `FourCC` from four ASCII bytes.
    #[must_use]
    pub const fn new(bytes: &[u8; 4]) -> Self {
        Self(*bytes)
    }

    /// Raw bytes.
    #[must_use]
    pub const fn as_bytes(self) -> [u8; 4] {
        self.0
    }
}

impl fmt::Debug for FourCc {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "FourCc({self})")
    }
}

impl fmt::Display for FourCc {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for &byte in &self.0 {
            if byte.is_ascii_graphic() || byte == b' ' {
                write!(f, "{}", char::from(byte))?;
            } else {
                write!(f, "\\x{byte:02x}")?;
            }
        }
        Ok(())
    }
}

/// 128-bit `DirectMusic` GUID.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Guid(pub [u8; 16]);

impl Guid {
    /// Returns true if all bytes are zero.
    #[must_use]
    pub fn is_nil(self) -> bool {
        self.0 == [0; 16]
    }
}

impl fmt::Debug for Guid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Guid({self})")
    }
}

impl fmt::Display for Guid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let d = &self.0;
        write!(
            f,
            "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
            d[0],
            d[1],
            d[2],
            d[3],
            d[4],
            d[5],
            d[6],
            d[7],
            d[8],
            d[9],
            d[10],
            d[11],
            d[12],
            d[13],
            d[14],
            d[15]
        )
    }
}

/// `DirectMusic` time in ticks (`768` ticks per quarter note).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MusicTime(pub u32);

impl MusicTime {
    pub const ZERO: Self = Self(0);
    pub const MAX: Self = Self(u32::MAX);

    #[must_use]
    pub const fn saturating_add(self, rhs: u32) -> Self {
        Self(self.0.saturating_add(rhs))
    }

    #[must_use]
    pub const fn saturating_add_signed(self, rhs: i32) -> Self {
        if rhs >= 0 {
            Self(self.0.saturating_add(rhs as u32))
        } else {
            Self(self.0.saturating_sub(rhs.unsigned_abs()))
        }
    }
}

/// `DirectMusic` time signature with safe beat/measure/grid arithmetic.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TimeSignature {
    pub beats_per_measure: u8,
    pub beat: u8,
    pub grids_per_beat: u16,
}

impl Default for TimeSignature {
    fn default() -> Self {
        Self {
            beats_per_measure: 4,
            beat: 4,
            grids_per_beat: 2,
        }
    }
}

impl TimeSignature {
    /// Returns the number of ticks in one beat (`beat == 0` means a 256th note).
    #[must_use]
    pub fn beat_ticks(self) -> u32 {
        let denom = if self.beat == 0 {
            256
        } else {
            u32::from(self.beat)
        };
        ((768 * 4) / denom).max(1)
    }

    /// Returns ticks per measure (guaranteed non-zero).
    #[must_use]
    pub fn measure_ticks(self) -> u32 {
        u32::from(self.beats_per_measure.max(1))
            .saturating_mul(self.beat_ticks())
            .max(1)
    }

    /// Ticks per grid subdivision (guaranteed non-zero).
    #[must_use]
    pub fn grid_ticks(self) -> u32 {
        (self.beat_ticks() / u32::from(self.grids_per_beat.max(1))).max(1)
    }

    /// Ticks per second at `bpm` beats per minute.
    #[must_use]
    pub fn ticks_per_second(self, bpm: f64) -> f64 {
        f64::from(self.beat_ticks()) * bpm.max(1.0) / 60.0
    }

    /// Converts a grid position plus signed offset into absolute ticks.
    #[must_use]
    pub fn grid_offset_ticks(self, grid_start: u32, time_offset: i16) -> u32 {
        let grids = u32::from(self.grids_per_beat.max(1));
        let beat = self.beat_ticks();
        let full_beats = grid_start / grids;
        let partial = grid_start % grids;
        let base = full_beats
            .saturating_mul(beat)
            .saturating_add(partial.saturating_mul((beat / grids).max(1)));
        base.saturating_add_signed(i32::from(time_offset))
    }
}

/// `DirectMusic` performance channel (`dwPChannel`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ChannelId(pub u32);

/// Index into a performance's loaded banks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct BankId(pub usize);

/// DLS instrument selector parsed from `dwPatch`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct PresetKey {
    pub bank: u16,
    pub patch: u8,
    pub is_drum: bool,
}

impl PresetKey {
    /// Parses a `DirectMusic` `dwPatch` value; bit 31 selects a drum kit.
    #[must_use]
    pub const fn from_patch(patch: u32) -> Self {
        Self {
            bank: ((patch & 0xFF00) >> 8) as u16,
            patch: (patch & 0xFF) as u8,
            is_drum: (patch & 0x8000_0000) != 0,
        }
    }
}

/// MIDI note number (`0..=127`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MidiNote(pub u8);

/// MIDI velocity (`0..=127`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MidiVelocity(pub u8);

/// Groove level (`0..=100`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct GrooveLevel(pub u8);

/// Variation bitmask.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct VariationMask(pub u32);

bitflags! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
    pub struct InstrumentFlags: u32 {
        const VALID_PATCH = 1 << 0;
        const VALID_BANKSELECT = 1 << 1;
        const VALID_ASSIGN_PATCH = 1 << 3;
        const VALID_NOTE_RANGES = 1 << 4;
        const VALID_PAN = 1 << 5;
        const VALID_VOLUME = 1 << 6;
        const VALID_TRANSPOSE = 1 << 7;
        const GENERAL_MIDI = 1 << 8;
        const ROLAND_GS = 1 << 9;
        const YAMAHA_XG = 1 << 10;
        const VALID_CHANNEL_PRIORITY = 1 << 11;
        const USE_DEFAULT_GM_SET = 1 << 12;
    }
}

bitflags! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
    pub struct PlayModeFlags: u8 {
        const KEY_ROOT = 1;
        const CHORD_ROOT = 2;
        const SCALE_INTERVALS = 4;
        const CHORD_INTERVALS = 8;
        const NONE = 16;
    }
}

bitflags! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
    pub struct ResolveFlags: u32 {
        const AFTER_PREPARE_TIME = 1 << 10;
        const GRID = 1 << 11;
        const BEAT = 1 << 12;
        const MEASURE = 1 << 13;
        const AFTER_QUEUE_TIME = 1 << 21;
        const AFTER_LATENCY_TIME = 1 << 22;
        const SEGMENT_END = 1 << 23;
        const MARKER = 1 << 24;
    }
}

bitflags! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
    pub struct EmbellishmentFlags: u32 {
        const FILL = 1;
        const INTRO = 2;
        const BREAK = 4;
        const END = 8;
    }
}

bitflags! {
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
    pub struct CurveFlags: u8 {
        const RESET = 1;
    }
}

/// Deterministic owned xorshift64* PRNG.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MusicRng {
    state: u64,
}

impl Default for MusicRng {
    fn default() -> Self {
        Self::new(0x9E37_79B9_7F4A_7C15)
    }
}

impl MusicRng {
    /// Creates a PRNG with a non-zero seed.
    #[must_use]
    pub fn new(seed: u64) -> Self {
        Self {
            state: if seed == 0 {
                0x9E37_79B9_7F4A_7C15
            } else {
                seed
            },
        }
    }

    /// Returns the next 32-bit pseudo-random value.
    pub fn next_u32(&mut self) -> u32 {
        let mut x = self.state;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.state = x;
        ((x.wrapping_mul(0x2545_F491_4F6C_DD1D)) >> 32) as u32
    }

    /// Returns a uniformly distributed value in `0..bound` or `0` when `bound == 0`.
    pub fn range(&mut self, bound: u32) -> u32 {
        if bound == 0 {
            0
        } else {
            self.next_u32() % bound
        }
    }

    /// Returns a centered signed jitter in `-(range/2)..=(range/2)`.
    pub fn next_signed_jitter(&mut self, range: u32) -> i32 {
        if range == 0 {
            return 0;
        }
        let half = i32::try_from(range / 2).unwrap_or(i32::MAX);
        if half == 0 {
            0
        } else {
            i32::try_from(self.range(range)).unwrap_or(0) - half
        }
    }
}

/// Returns `launch` aligned to the supplied grid size.
#[must_use]
pub fn align_time(time: u32, start: u32, grid: u32) -> u32 {
    let grid = grid.max(1);
    let offset = time.wrapping_sub(start);
    if offset == 0 || offset.is_multiple_of(grid) {
        time
    } else {
        time.saturating_add(grid - (offset % grid))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn time_signature_arithmetic_never_divides_by_zero() {
        let sig = TimeSignature {
            beats_per_measure: 0,
            beat: 0,
            grids_per_beat: 0,
        };
        assert!(sig.beat_ticks() >= 1);
        assert!(sig.measure_ticks() >= 1);
        assert!(sig.grid_ticks() >= 1);
    }
}
