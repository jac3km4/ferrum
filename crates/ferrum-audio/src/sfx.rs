//! Multi-variant spatial sound effect definitions (`Sfx.dat` runtime table).

use std::collections::HashMap;

use bevy_ecs::prelude::Resource;
use compact_str::CompactString;

/// Single sound effect variant with pitch/volume randomization parameters.
#[derive(Clone, Debug, PartialEq)]
pub struct SfxVariant {
    pub file: CompactString,
    pub pitch_offset: f32,
    pub pitch_variance: f32,
    pub volume: f32,
    pub looping: bool,
    pub range: f32,
}

/// Concrete resolved playback parameters selected from an [`SfxTable`] entry.
#[derive(Clone, Debug, PartialEq)]
pub struct SfxSelection {
    pub file: CompactString,
    pub pitch: f32,
    pub volume: f32,
    pub looping: bool,
    pub range: f32,
}

/// Runtime SFX catalog indexed by uppercase effect name.
#[derive(Resource, Clone, Debug, Default)]
pub struct SfxTable {
    entries: HashMap<CompactString, Vec<SfxVariant>>,
}

impl SfxTable {
    /// Registers a variant under `name` (normalized to uppercase).
    pub fn insert(&mut self, name: impl AsRef<str>, variant: SfxVariant) {
        let key: CompactString = name.as_ref().to_ascii_uppercase().into();
        self.entries.entry(key).or_default().push(variant);
    }

    /// Looks up all registered variants for `name` (case-insensitive).
    pub fn get(&self, name: &str) -> Option<&[SfxVariant]> {
        let key: CompactString = name.to_ascii_uppercase().into();
        self.entries.get(&key).map(Vec::as_slice)
    }

    /// Returns `true` if `name` exists in the catalog.
    pub fn contains(&self, name: &str) -> bool {
        self.get(name).is_some()
    }

    /// Number of distinct SFX keys registered.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Returns `true` if no SFX definitions are registered.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Deterministically picks a variant and computes its randomized pitch multiplier from `seed`.
    pub fn pick_variant(&self, name: &str, seed: u64) -> Option<SfxSelection> {
        let variants = self.get(name)?;
        if variants.is_empty() {
            return None;
        }
        let h1 = splitmix64(seed);
        let h2 = splitmix64(h1);
        let idx = (h1 as usize) % variants.len();
        let v = &variants[idx];

        // Map h2 to [-1.0, 1.0] for pitch variance in semitones.
        let unit = ((h2 >> 11) as f64 / ((1u64 << 53) as f64)) as f32;
        let jitter = (unit * 2.0 - 1.0) * v.pitch_variance;
        let semitones = v.pitch_offset + jitter;
        let pitch = 2.0f32.powf(semitones / 12.0).clamp(0.25, 4.0);

        Some(SfxSelection {
            file: v.file.clone(),
            pitch,
            volume: v.volume.clamp(0.0, 1.0),
            looping: v.looping,
            range: v.range.max(0.0),
        })
    }
}

#[inline]
fn splitmix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}
