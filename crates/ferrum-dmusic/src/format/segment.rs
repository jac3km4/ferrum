//! `DirectMusic` Segment (`DMSG`) parser and typed event tracks.

use compact_str::CompactString;
use smallvec::SmallVec;

use crate::error::DmusicError;
use crate::format::band::{Band, parse_dmbd_chunk};
use crate::format::common::{
    Reference, Unfo, Version, decode_utf16_units, parse_reference, parse_unfo, parse_version,
};
use crate::riff::{ByteCursor, RiffChunk, RiffReader};
use crate::types::{FourCc, Guid, ResolveFlags};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum CommandType {
    #[default]
    Groove = 0,
    Fill = 1,
    Intro = 2,
    Break = 3,
    End = 4,
    EndAndIntro = 5,
}

impl CommandType {
    #[must_use]
    pub const fn from_raw(value: u8) -> Self {
        match value {
            1 => Self::Fill,
            2 => Self::Intro,
            3 => Self::Break,
            4 => Self::End,
            5 => Self::EndAndIntro,
            _ => Self::Groove,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum PatternSelectMode {
    #[default]
    Random = 0,
    Repeat = 1,
    Sequential = 2,
    RandomStart = 3,
    NoRepeat = 4,
    RandomRow = 5,
}

impl PatternSelectMode {
    #[must_use]
    pub const fn from_raw(value: u8) -> Self {
        match value {
            1 => Self::Repeat,
            2 => Self::Sequential,
            3 => Self::RandomStart,
            4 => Self::NoRepeat,
            5 => Self::RandomRow,
            _ => Self::Random,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct CommandEvent {
    pub measure: u16,
    pub beat: u8,
    pub command: u8,
    pub groove_level: u8,
    pub groove_range: u8,
    pub repeat_mode: PatternSelectMode,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SubChord {
    pub chord_pattern: u32,
    pub scale_pattern: u32,
    pub inversion_points: u32,
    pub levels: u32,
    pub chord_root: u8,
    pub scale_root: u8,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ChordEvent {
    pub name: CompactString,
    pub measure: u16,
    pub beat: u8,
    pub silent: bool,
    pub subchords: SmallVec<[SubChord; 4]>,
}

#[derive(Clone, Debug)]
pub enum SegmentEvent {
    Tempo { time: u32, tempo: f64 },
    Command { time: u32, command: CommandEvent },
    Chord { time: u32, chord: ChordEvent },
    Style { time: u32, reference: Reference },
    Band { time: u32, band: Band },
}

impl SegmentEvent {
    #[must_use]
    pub fn time(&self) -> u32 {
        match self {
            Self::Tempo { time, .. }
            | Self::Command { time, .. }
            | Self::Chord { time, .. }
            | Self::Style { time, .. }
            | Self::Band { time, .. } => *time,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Segment {
    pub repeats: u32,
    pub length: u32,
    pub play_start: u32,
    pub loop_start: u32,
    pub loop_end: u32,
    pub resolution: ResolveFlags,
    pub guid: Guid,
    pub info: Unfo,
    pub version: Version,
    pub events: Vec<SegmentEvent>,
}

impl Segment {
    /// Parses a RIFF `DMSG` segment from raw bytes.
    pub fn parse(data: &[u8]) -> Result<Self, DmusicError> {
        let reader = RiffReader::parse(data)?;
        if &reader.form_type().0 != b"DMSG" {
            return Err(DmusicError::InvalidRiffHeader {
                offset: 8,
                expected: "DMSG".to_string(),
                found: reader.form_type().to_string(),
            });
        }
        let mut out = Self::default();
        for chunk in reader.chunks() {
            let chunk = chunk?;
            if chunk.is_list(FourCc::new(b"UNFO")) {
                out.info = parse_unfo(chunk)?;
            } else if chunk.is_list(FourCc::new(b"trkl")) {
                parse_track_list(chunk, &mut out.events)?;
            } else if chunk.id == FourCc::new(b"segh") {
                let mut c = chunk.cursor();
                out.repeats = c.read_u32()?;
                out.length = c.read_u32()?;
                out.play_start = c.read_u32()?;
                out.loop_start = c.read_u32()?;
                out.loop_end = c.read_u32()?;
                out.resolution = ResolveFlags::from_bits_truncate(c.read_u32()?);
            } else if chunk.id == FourCc::new(b"guid") {
                out.guid = chunk.cursor().read_guid()?;
            } else if chunk.id == FourCc::new(b"vers") {
                out.version = parse_version(chunk.data, chunk.offset)?;
            }
        }
        out.events.sort_by_key(SegmentEvent::time);
        Ok(out)
    }
}

fn parse_track_list(chunk: RiffChunk<'_>, out: &mut Vec<SegmentEvent>) -> Result<(), DmusicError> {
    for child in chunk.children() {
        let child = child?;
        if child.id == FourCc::new(b"RIFF") && child.list_type == Some(FourCc::new(b"DMTK")) {
            parse_track(child, out)?;
        }
    }
    Ok(())
}

fn parse_track(chunk: RiffChunk<'_>, out: &mut Vec<SegmentEvent>) -> Result<(), DmusicError> {
    for child in chunk.children() {
        let child = child?;
        if child.is_list(FourCc::new(b"cord")) {
            parse_chord_track(child, out)?;
        } else if child.is_list(FourCc::new(b"sttr")) {
            parse_style_track(child, out)?;
        } else if child.id == FourCc::new(b"RIFF") && child.list_type == Some(FourCc::new(b"DMBT"))
        {
            parse_band_track(child, out)?;
        } else if child.id == FourCc::new(b"tetr") {
            parse_tempo_track(child, out)?;
        } else if child.id == FourCc::new(b"cmnd") {
            parse_command_track(child, out)?;
        }
    }
    Ok(())
}

fn parse_tempo_track(chunk: RiffChunk<'_>, out: &mut Vec<SegmentEvent>) -> Result<(), DmusicError> {
    let mut c = chunk.cursor();
    let item_size = usize_try(c.read_u32()?);
    if item_size == 0 {
        return Err(DmusicError::InvalidData {
            offset: c.offset(),
            message: "tempo item_size is zero".to_string(),
        });
    }
    let count = c.remaining() / item_size;
    for _ in 0..count {
        let base = c.offset();
        let item = c.read_bytes(item_size)?;
        let mut ic = ByteCursor::new(item, base);
        let time = ic.read_u32()?;
        let _pad = ic.read_u32()?;
        let tempo = ic.read_f64()?;
        out.push(SegmentEvent::Tempo { time, tempo });
    }
    Ok(())
}

fn parse_command_track(
    chunk: RiffChunk<'_>,
    out: &mut Vec<SegmentEvent>,
) -> Result<(), DmusicError> {
    let mut c = chunk.cursor();
    let item_size = usize_try(c.read_u32()?);
    if item_size == 0 {
        return Err(DmusicError::InvalidData {
            offset: c.offset(),
            message: "command item_size is zero".to_string(),
        });
    }
    let count = c.remaining() / item_size;
    for _ in 0..count {
        let base = c.offset();
        let item = c.read_bytes(item_size)?;
        let mut ic = ByteCursor::new(item, base);
        let time = ic.read_u32()?;
        let measure = ic.read_u16()?;
        let beat = ic.read_u8()?;
        let command = ic.read_u8()?;
        let groove_level = ic.read_u8()?;
        let mut groove_range = ic.read_u8()?;
        let repeat_mode = PatternSelectMode::from_raw(ic.read_u8()?);
        if groove_range > 100 {
            groove_range = 0;
        }
        if groove_range % 2 != 0 {
            groove_range -= 1;
        }
        out.push(SegmentEvent::Command {
            time,
            command: CommandEvent {
                measure,
                beat,
                command,
                groove_level,
                groove_range,
                repeat_mode,
            },
        });
    }
    Ok(())
}

fn parse_chord_track(chunk: RiffChunk<'_>, out: &mut Vec<SegmentEvent>) -> Result<(), DmusicError> {
    for child in chunk.children() {
        let child = child?;
        if child.id == FourCc::new(b"crdb") {
            parse_chord_item(child, out)?;
        }
    }
    Ok(())
}

fn parse_chord_item(chunk: RiffChunk<'_>, out: &mut Vec<SegmentEvent>) -> Result<(), DmusicError> {
    let mut c = chunk.cursor();
    let header_size = usize_try(c.read_u32()?);
    let header = c.read_bytes(header_size)?;
    let mut hc = ByteCursor::new(header, chunk.offset + 4);
    let mut units = [0u16; 16];
    for unit in &mut units {
        *unit = hc.read_u16()?;
    }
    let time = hc.read_u32()?;
    let measure = hc.read_u16()?;
    let beat = hc.read_u8()?;
    let silent = hc.read_u8()? == 1;
    let sub_count = c.read_u32()?;
    let sub_item_size = usize_try(c.read_u32()?);
    if sub_item_size == 0 && sub_count > 0 {
        return Err(DmusicError::InvalidData {
            offset: c.offset(),
            message: "chord subchord item_size is zero".to_string(),
        });
    }
    let count = usize_try(sub_count).min(4);
    let mut subchords = SmallVec::new();
    for _ in 0..count {
        if c.remaining() < sub_item_size {
            break;
        }
        let base = c.offset();
        let item = c.read_bytes(sub_item_size)?;
        let mut sc = ByteCursor::new(item, base);
        subchords.push(SubChord {
            chord_pattern: sc.read_u32()?,
            scale_pattern: sc.read_u32()?,
            inversion_points: sc.read_u32()?,
            levels: sc.read_u32()?,
            chord_root: sc.read_u8()?,
            scale_root: sc.read_u8()?,
        });
    }
    out.push(SegmentEvent::Chord {
        time,
        chord: ChordEvent {
            name: decode_utf16_units(&units),
            measure,
            beat,
            silent,
            subchords,
        },
    });
    Ok(())
}

fn parse_style_track(chunk: RiffChunk<'_>, out: &mut Vec<SegmentEvent>) -> Result<(), DmusicError> {
    for child in chunk.children() {
        let child = child?;
        if !child.is_list(FourCc::new(b"strf")) {
            continue;
        }
        let mut time = 0u32;
        let mut reference = Reference::default();
        for part in child.children() {
            let part = part?;
            if part.id == FourCc::new(b"stmp") {
                time = part.cursor().read_u32()?;
            } else if part.is_list(FourCc::new(b"DMRF")) {
                reference = parse_reference(part)?;
            }
        }
        out.push(SegmentEvent::Style { time, reference });
    }
    Ok(())
}

fn parse_band_track(chunk: RiffChunk<'_>, out: &mut Vec<SegmentEvent>) -> Result<(), DmusicError> {
    for list in chunk.children() {
        let list = list?;
        if !list.is_list(FourCc::new(b"lbdl")) {
            continue;
        }
        for band_item in list.children() {
            let band_item = band_item?;
            if !band_item.is_list(FourCc::new(b"lbnd")) {
                continue;
            }
            let mut time = 0u32;
            let mut band = Band::default();
            for part in band_item.children() {
                let part = part?;
                if part.id == FourCc::new(b"bdih") {
                    time = part.cursor().read_u32()?;
                } else if part.id == FourCc::new(b"RIFF")
                    && part.list_type == Some(FourCc::new(b"DMBD"))
                {
                    band = parse_dmbd_chunk(part)?;
                }
            }
            out.push(SegmentEvent::Band { time, band });
        }
    }
    Ok(())
}

fn usize_try(value: u32) -> usize {
    usize::try_from(value).unwrap_or(usize::MAX)
}
