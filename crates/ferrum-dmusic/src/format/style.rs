//! `DirectMusic` Style (`DMST`) parser.

use crate::error::DmusicError;
use crate::format::band::{Band, parse_dmbd_chunk};
use crate::format::common::{Unfo, Version, parse_time_signature, parse_unfo, parse_version};
use crate::riff::{ByteCursor, RiffChunk, RiffReader};
use crate::types::{FourCc, Guid, PlayModeFlags, TimeSignature};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum VariationType {
    #[default]
    Sequential = 0,
    Random = 1,
    RandomStart = 2,
    NoRepeat = 3,
    RandomRow = 4,
}

impl VariationType {
    #[must_use]
    pub const fn from_raw(raw: u8) -> Self {
        match raw {
            1 => Self::Random,
            2 => Self::RandomStart,
            3 => Self::NoRepeat,
            4 => Self::RandomRow,
            _ => Self::Sequential,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct PartReference {
    pub info: Unfo,
    pub part_id: Guid,
    pub logical_part_id: u16,
    pub variation_lock_id: u8,
    pub subchord_level: u8,
    pub priority: u8,
    pub random_variation: VariationType,
}

#[derive(Clone, Debug, Default)]
pub struct Note {
    pub grid_start: u32,
    pub variation: u32,
    pub duration: u32,
    pub time_offset: i16,
    pub music_value: u16,
    pub velocity: u8,
    pub time_range: u32,
    pub duration_range: u32,
    pub velocity_range: u8,
    pub inversion_id: u8,
    pub play_mode_flags: PlayModeFlags,
}

#[derive(Clone, Debug, Default)]
pub struct Curve {
    pub grid_start: u32,
    pub variation: u32,
    pub duration: u32,
    pub reset_duration: u32,
    pub time_offset: i16,
    pub start_value: i16,
    pub end_value: i16,
    pub reset_value: i16,
    pub event_type: u8,
    pub curve_shape: u8,
    pub cc_data: u8,
    pub flags: u8,
}

#[derive(Clone, Debug, Default)]
pub struct Part {
    pub info: Unfo,
    pub time_signature: TimeSignature,
    pub variation_choices: [u32; 32],
    pub part_id: Guid,
    pub length_measures: u16,
    pub play_mode_flags: PlayModeFlags,
    pub invert_upper: u8,
    pub invert_lower: u8,
    pub notes: Vec<Note>,
    pub curves: Vec<Curve>,
}

impl Part {
    /// Number of non-zero variation choice slots.
    #[must_use]
    pub fn valid_variation_count(&self) -> usize {
        self.variation_choices
            .iter()
            .position(|&v| v.trailing_zeros() >= 28)
            .unwrap_or(32)
    }
}

#[derive(Clone, Debug, Default)]
pub struct Pattern {
    pub info: Unfo,
    pub time_signature: TimeSignature,
    pub groove_bottom: u8,
    pub groove_top: u8,
    pub embellishment: u16,
    pub length_measures: u16,
    pub rhythm: Vec<u32>,
    pub parts: Vec<PartReference>,
}

#[derive(Clone, Debug, Default)]
pub struct Style {
    pub guid: Guid,
    pub info: Unfo,
    pub version: Version,
    pub time_signature: TimeSignature,
    pub tempo: f64,
    pub bands: Vec<Band>,
    pub parts: Vec<Part>,
    pub patterns: Vec<Pattern>,
}

impl Style {
    /// Parses a RIFF `DMST` style from raw bytes.
    pub fn parse(data: &[u8]) -> Result<Self, DmusicError> {
        let reader = RiffReader::parse(data)?;
        if &reader.form_type().0 != b"DMST" {
            return Err(DmusicError::InvalidRiffHeader {
                offset: 8,
                expected: "DMST".to_string(),
                found: reader.form_type().to_string(),
            });
        }
        let mut out = Self::default();
        for chunk in reader.chunks() {
            let chunk = chunk?;
            if chunk.is_list(FourCc::new(b"UNFO")) {
                out.info = parse_unfo(chunk)?;
            } else if chunk.is_list(FourCc::new(b"part")) {
                out.parts.push(parse_part(chunk)?);
            } else if chunk.is_list(FourCc::new(b"pttn")) {
                out.patterns.push(parse_pattern(chunk)?);
            } else if chunk.id == FourCc::new(b"RIFF")
                && chunk.list_type == Some(FourCc::new(b"DMBD"))
            {
                out.bands.push(parse_dmbd_chunk(chunk)?);
            } else if chunk.id == FourCc::new(b"styh") {
                let mut c = chunk.cursor();
                out.time_signature = parse_time_signature(&mut c)?;
                out.tempo = c.read_f64()?;
            } else if chunk.id == FourCc::new(b"guid") {
                out.guid = chunk.cursor().read_guid()?;
            } else if chunk.id == FourCc::new(b"vers") {
                out.version = parse_version(chunk.data, chunk.offset)?;
            }
        }
        Ok(out)
    }

    /// Finds a part matching `reference`.
    #[must_use]
    pub fn find_part(&self, reference: &PartReference) -> Option<&Part> {
        self.parts
            .iter()
            .find(|part| part.part_id == reference.part_id)
    }
}

fn parse_part(chunk: RiffChunk<'_>) -> Result<Part, DmusicError> {
    let mut out = Part::default();
    for child in chunk.children() {
        let child = child?;
        if child.is_list(FourCc::new(b"UNFO")) {
            out.info = parse_unfo(child)?;
        } else if child.id == FourCc::new(b"prth") {
            let mut c = child.cursor();
            out.time_signature = parse_time_signature(&mut c)?;
            for slot in &mut out.variation_choices {
                *slot = c.read_u32()?;
            }
            out.part_id = c.read_guid()?;
            out.length_measures = c.read_u16()?;
            out.play_mode_flags = PlayModeFlags::from_bits_truncate(c.read_u8()?);
            out.invert_upper = c.read_u8()?;
            out.invert_lower = c.read_u8()?;
        } else if child.id == FourCc::new(b"note") {
            out.notes = parse_notes(child)?;
        } else if child.id == FourCc::new(b"crve") {
            out.curves = parse_curves(child)?;
        }
    }
    Ok(out)
}

fn parse_notes(chunk: RiffChunk<'_>) -> Result<Vec<Note>, DmusicError> {
    let mut c = chunk.cursor();
    let item_size = usize_try(c.read_u32()?);
    if item_size == 0 {
        return Err(DmusicError::InvalidData {
            offset: c.offset(),
            message: "style note item_size is zero".to_string(),
        });
    }
    let count = c.remaining() / item_size;
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        let base = c.offset();
        let item = c.read_bytes(item_size)?;
        let mut ic = ByteCursor::new(item, base);
        let mut note = Note {
            grid_start: ic.read_u32()?,
            variation: ic.read_u32()?,
            duration: ic.read_u32()?,
            time_offset: ic.read_i16()?,
            music_value: ic.read_u16()?,
            velocity: ic.read_u8()?,
            ..Note::default()
        };
        note.time_range = corrected_range(ic.read_u8()?);
        note.duration_range = corrected_range(ic.read_u8()?);
        note.velocity_range = ic.read_u8()?;
        note.inversion_id = ic.read_u8()?;
        note.play_mode_flags = PlayModeFlags::from_bits_truncate(ic.read_u8()?);
        out.push(note);
    }
    Ok(out)
}

fn parse_curves(chunk: RiffChunk<'_>) -> Result<Vec<Curve>, DmusicError> {
    let mut c = chunk.cursor();
    let item_size = usize_try(c.read_u32()?);
    if item_size == 0 {
        return Err(DmusicError::InvalidData {
            offset: c.offset(),
            message: "style curve item_size is zero".to_string(),
        });
    }
    let count = c.remaining() / item_size;
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        let base = c.offset();
        let item = c.read_bytes(item_size)?;
        let mut ic = ByteCursor::new(item, base);
        out.push(Curve {
            grid_start: ic.read_u32()?,
            variation: ic.read_u32()?,
            duration: ic.read_u32()?,
            reset_duration: ic.read_u32()?,
            time_offset: ic.read_i16()?,
            start_value: ic.read_i16()?,
            end_value: ic.read_i16()?,
            reset_value: ic.read_i16()?,
            event_type: ic.read_u8()?,
            curve_shape: ic.read_u8()?,
            cc_data: ic.read_u8()?,
            flags: ic.read_u8()?,
        });
    }
    Ok(out)
}

fn parse_pattern(chunk: RiffChunk<'_>) -> Result<Pattern, DmusicError> {
    let mut out = Pattern::default();
    for child in chunk.children() {
        let child = child?;
        if child.is_list(FourCc::new(b"UNFO")) {
            out.info = parse_unfo(child)?;
        } else if child.id == FourCc::new(b"ptnh") {
            let mut c = child.cursor();
            out.time_signature = parse_time_signature(&mut c)?;
            out.groove_bottom = c.read_u8()?;
            out.groove_top = c.read_u8()?;
            out.embellishment = c.read_u16()?;
            out.length_measures = c.read_u16()?;
        } else if child.id == FourCc::new(b"rhtm") {
            let mut c = child.cursor();
            while c.remaining() >= 4 {
                out.rhythm.push(c.read_u32()?);
            }
        } else if child.is_list(FourCc::new(b"pref")) {
            out.parts.push(parse_part_reference(child)?);
        }
    }
    Ok(out)
}

fn parse_part_reference(chunk: RiffChunk<'_>) -> Result<PartReference, DmusicError> {
    let mut out = PartReference::default();
    for child in chunk.children() {
        let child = child?;
        if child.is_list(FourCc::new(b"UNFO")) {
            out.info = parse_unfo(child)?;
        } else if child.id == FourCc::new(b"prfc") {
            let mut c = child.cursor();
            out.part_id = c.read_guid()?;
            out.logical_part_id = c.read_u16()?;
            out.variation_lock_id = c.read_u8()?;
            out.subchord_level = c.read_u8()?;
            out.priority = c.read_u8()?;
            out.random_variation = VariationType::from_raw(c.read_u8()?);
        }
    }
    Ok(out)
}

/// Maps `DirectMusic`'s piecewise-encoded note range byte into ticks.
#[must_use]
pub fn corrected_range(range: u8) -> u32 {
    match range {
        0..=190 => u32::from(range),
        191..=212 => u32::from(range - 190) * 5 + 190,
        213..=232 => u32::from(range - 212) * 10 + 300,
        _ => u32::from(range - 232) * 50 + 500,
    }
}

fn usize_try(value: u32) -> usize {
    usize::try_from(value).unwrap_or(usize::MAX)
}
