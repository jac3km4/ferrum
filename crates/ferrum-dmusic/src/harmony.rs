//! Harmony pitch mapping, curve interpolation, and pattern/variation selection.

use crate::format::segment::SubChord;
use crate::format::style::{Pattern, Style};
use crate::types::{MusicRng, PlayModeFlags};

const DEFAULT_SCALE: u32 = 0x00AB_5AB5;
const FALLBACK_SCALES: [u32; 12] = [
    0x00AB_5AB5,
    0x006A_D6AD,
    0x005A_B5AB,
    0x00AD_5AD5,
    0x006B_56B5,
    0x005A_D5AD,
    0x0056_B56B,
    0x00D5_AD5A,
    0x00B5_6B56,
    0x00D6_AD6A,
    0x00B5_AB5A,
    0x00AD_6AD6,
];

/// Fixes up a 12-bit scale pattern into two octaves, shifting by root and falling back when sparse.
pub fn fixup_scale(scale: u32, scale_root: u8) -> u32 {
    let mut scale = (scale & 0x0FFF) | (scale << 12);
    let shift = 12u32.saturating_sub(u32::from(scale_root % 12));
    scale >>= shift;
    scale = (scale & 0x0FFF) | (scale << 12);
    if (scale & 0x0FFF).count_ones() <= 4 {
        let mut best_scale = FALLBACK_SCALES[0];
        let mut best_score = 0;
        for candidate in FALLBACK_SCALES {
            let score = (candidate & scale & 0x0FFF).count_ones();
            if score > best_score {
                best_scale = candidate;
                best_score = score;
            }
        }
        scale = best_scale;
    }
    if scale & 0xFF00_0000 == 0 {
        scale |= (scale & 0x00FF_F000) << 12;
    }
    scale
}

/// Maps a `DirectMusic` music value to a MIDI note via chord/scale patterns.
#[must_use]
pub fn music_value_to_midi(chord: &SubChord, mode: PlayModeFlags, mut value: u16) -> Option<u8> {
    let mut offset: i32 = 0;
    while value >= 0xE000 {
        value = value.wrapping_add(0x1000);
        offset -= 12;
    }
    let music_tmp = (value & 0x00F0).wrapping_add(0x0070);
    if music_tmp & 0x0F00 != 0 {
        value = (value & 0xFF0F) | (music_tmp & 0x00F0);
        offset -= 12;
    }
    let root = if mode.contains(PlayModeFlags::CHORD_ROOT) {
        i32::from(chord.chord_root)
    } else if mode.contains(PlayModeFlags::KEY_ROOT) {
        return None;
    } else {
        0
    };
    if !mode.intersects(PlayModeFlags::CHORD_INTERVALS | PlayModeFlags::SCALE_INTERVALS) {
        return None;
    }
    let scale_pattern = fixup_scale(
        if chord.scale_pattern == 0 {
            DEFAULT_SCALE
        } else {
            chord.scale_pattern
        },
        chord.scale_root,
    );
    let mut chord_pattern = if chord.chord_pattern == 0 {
        1
    } else {
        chord.chord_pattern
    };
    let chord_position = i32::from((value & 0x0F00) >> 8);
    let scale_position = i32::from((value & 0x0070) >> 4);
    let mut accidentals = i32::from(value & 0x000F);
    if accidentals > 8 {
        accidentals -= 16;
    }
    let root_octave = root % 12;
    let chord_bits = chord_pattern.count_ones().cast_signed();
    let mut note_value = 0i32;
    let note_offset;
    let mut note_pattern: u32;
    let mut note_position: i32;

    if mode.contains(PlayModeFlags::CHORD_INTERVALS)
        && scale_position == 0
        && chord_position < chord_bits
    {
        note_offset = root + accidentals;
        note_pattern = chord_pattern;
        note_position = chord_position;
    } else if mode.contains(PlayModeFlags::CHORD_INTERVALS) && chord_position < chord_bits {
        note_pattern = chord_pattern;
        note_position = chord_position;
        while note_pattern & 1 == 0 && note_pattern != 0 {
            note_pattern >>= 1;
            note_value += 1;
        }
        if note_position > 0 {
            loop {
                note_pattern >>= 1;
                note_value += 1;
                if note_pattern & 1 != 0 {
                    note_position -= 1;
                }
                if note_pattern == 0 {
                    note_value += note_position;
                    break;
                }
                if note_position <= 0 {
                    break;
                }
            }
        }
        note_value += root_octave;
        note_offset = accidentals + root - root_octave;
        note_pattern = scale_pattern >> (note_value.rem_euclid(12));
        note_position = scale_position;
    } else if mode.contains(PlayModeFlags::SCALE_INTERVALS) {
        note_value = root_octave;
        note_offset = accidentals + root - root_octave;
        note_pattern = scale_pattern >> root_octave;
        note_position = chord_position * 2 + scale_position;
    } else {
        return None;
    }
    let _ = &mut chord_pattern;
    note_position += 1;
    while note_position > 0 {
        note_value += 1;
        if note_pattern & 1 != 0 {
            note_position -= 1;
        }
        note_pattern >>= 1;
        if note_pattern == 0 {
            note_value += note_position;
            break;
        }
    }
    note_value -= 1;
    note_value += note_offset;
    note_value += offset;
    let octave = i32::from((value >> 12) & 0xF);
    if mode.contains(PlayModeFlags::CHORD_ROOT) {
        note_value = octave * 12 + note_value - 12;
    } else {
        note_value += octave * 12;
    }
    u8::try_from(note_value.clamp(0, 127)).ok()
}

/// Evaluates a curve shape at `phase` (`0..=1`).
#[must_use]
pub fn evaluate_curve(shape: u8, phase: f32, start: i16, end: i16) -> f32 {
    let p = phase.clamp(0.0, 1.0);
    let t = match shape {
        1 => 1.0, // Instant
        2 => p.powi(4),
        3 => p.sqrt(),
        4 => ((p - 0.5) * std::f32::consts::PI).sin() * 0.5 + 0.5,
        _ => p,
    };
    f32::from(start) + (f32::from(end) - f32::from(start)) * t
}

/// Selects a pattern matching groove level/embellishment, preserving Gothic 2's dummy-pattern skip.
pub fn select_pattern<'a>(
    style: &'a Style,
    groove: u8,
    embellishment: u32,
    rng: &mut MusicRng,
) -> Option<&'a Pattern> {
    let mut candidates = Vec::new();
    for pattern in &style.patterns {
        if groove < pattern.groove_bottom || groove > pattern.groove_top {
            continue;
        }
        if pattern.embellishment != embellishment as u16
            && (u32::from(pattern.embellishment) & embellishment) == 0
        {
            continue;
        }
        if pattern.embellishment == 0 && pattern.length_measures == 1 {
            continue;
        }
        candidates.push(pattern);
    }
    if candidates.is_empty() {
        return None;
    }
    let index = rng.range(u32::try_from(candidates.len()).unwrap_or(u32::MAX)) as usize;
    candidates.get(index).copied()
}

/// Embellishment bitmask for a command code.
#[must_use]
pub const fn embellishment_flag(command: u8) -> u32 {
    let mut flags = 0u32;
    if command & 1 != 0 {
        flags |= 1;
    }
    if command & 2 != 0 {
        flags |= 2;
    }
    if command & 4 != 0 {
        flags |= 4;
    }
    if command & 8 != 0 {
        flags |= 8;
    }
    flags
}

/// Per-pattern variation state supporting sequential/random/no-repeat policies.
#[derive(Clone, Debug, Default)]
pub struct VariationTracker {
    previous: Vec<u32>,
}

impl VariationTracker {
    pub fn next(
        &mut self,
        key: usize,
        mode: crate::format::style::VariationType,
        seq: u32,
        rng: &mut MusicRng,
    ) -> u32 {
        if self.previous.len() <= key {
            self.previous.resize(key + 1, 0);
        }
        let value = match mode {
            crate::format::style::VariationType::Sequential => seq,
            crate::format::style::VariationType::Random => rng.next_u32(),
            crate::format::style::VariationType::RandomStart => {
                self.previous[key].wrapping_add(seq)
            }
            crate::format::style::VariationType::NoRepeat
            | crate::format::style::VariationType::RandomRow => {
                let prev = self.previous[key];
                let mut next = rng.next_u32();
                if next == prev {
                    next = next.wrapping_add(1);
                }
                next
            }
        };
        self.previous[key] = value;
        value
    }
}
