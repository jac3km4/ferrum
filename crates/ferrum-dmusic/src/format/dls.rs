//! DLS1/DLS2 collection parser preserving raw wave payloads and articulator precedence.

use crate::error::DmusicError;
use crate::format::common::{Info, Version, parse_info, parse_version};
use crate::riff::{RiffChunk, RiffReader};
use crate::types::{FourCc, Guid};

pub const ADPCM_COEFF1: [i16; 7] = [256, 512, 0, 192, 240, 460, 392];
pub const ADPCM_COEFF2: [i16; 7] = [0, -256, 0, 64, 0, -208, -232];

#[derive(Clone, Debug, Default)]
#[allow(clippy::struct_excessive_bools)]
pub struct DlsWaveSample {
    pub unity_note: u16,
    pub fine_tune: i16,
    pub gain: i32,
    pub allow_truncation: bool,
    pub allow_compression: bool,
    pub looping: bool,
    pub loop_with_release: bool,
    pub loop_start: u32,
    pub loop_length: u32,
}

#[derive(Clone, Debug, Default)]
pub struct ArticulatorConnection {
    pub source: u16,
    pub control: u16,
    pub destination: u16,
    pub output_transform: u16,
    pub control_transform: u16,
    pub source_transform: u16,
    pub scale: i32,
}

#[derive(Clone, Debug, Default)]
pub struct Articulator {
    pub level: u8,
    pub connections: Vec<ArticulatorConnection>,
}

#[derive(Clone, Debug, Default)]
pub struct DlsRegion {
    pub range_low: u16,
    pub range_high: u16,
    pub velocity_low: u16,
    pub velocity_high: u16,
    pub key_group: u16,
    pub nonexclusive: bool,
    pub info: Info,
    pub sample: DlsWaveSample,
    pub link_phase_master: bool,
    pub link_multi_channel: bool,
    pub link_phase_group: u16,
    pub link_channel: u32,
    pub link_table_index: u32,
    pub articulators: Vec<Articulator>,
}

#[derive(Clone, Debug, Default)]
pub struct DlsInstrument {
    pub guid: Guid,
    pub info: Info,
    pub bank: u32,
    pub patch: u32,
    pub regions: Vec<DlsRegion>,
    pub articulators: Vec<Articulator>,
}

#[derive(Clone, Debug, Default)]
pub struct DlsWave {
    pub info: Info,
    pub guid: Guid,
    pub format: u16,
    pub channels: u16,
    pub sample_rate: u32,
    pub avg_bytes_per_second: u32,
    pub block_align: u16,
    pub bits_per_sample: u16,
    pub samples_per_block: u16,
    pub coefficient_table_0: [i16; 7],
    pub coefficient_table_1: [i16; 7],
    pub sample: DlsWaveSample,
    pub pcm: Vec<u8>,
}

#[derive(Clone, Debug, Default)]
pub struct DlsCollection {
    pub guid: Guid,
    pub version: Version,
    pub info: Info,
    pub instruments: Vec<DlsInstrument>,
    pub pool_table: Vec<u32>,
    pub waves: Vec<DlsWave>,
}

impl DlsCollection {
    /// Parses a RIFF DLS collection from raw file bytes.
    pub fn parse(data: &[u8]) -> Result<Self, DmusicError> {
        let reader = RiffReader::parse(data)?;
        if &reader.form_type().0 != b"DLS " && &reader.form_type().0 != b"DLS2" {
            return Err(DmusicError::InvalidRiffHeader {
                offset: 8,
                expected: "DLS ".to_string(),
                found: reader.form_type().to_string(),
            });
        }
        let mut out = Self::default();
        for chunk in reader.chunks() {
            let chunk = chunk?;
            if chunk.is_list(FourCc::new(b"INFO")) {
                out.info = parse_info(chunk)?;
                continue;
            }
            if chunk.is_list(FourCc::new(b"lins")) {
                parse_instrument_list(chunk, &mut out.instruments)?;
                continue;
            }
            if chunk.is_list(FourCc::new(b"wvpl")) {
                parse_wave_pool(chunk, &mut out.waves)?;
                continue;
            }
            match &chunk.id.0 {
                b"dlid" => out.guid = chunk.cursor().read_guid()?,
                b"vers" => out.version = parse_version(chunk.data, chunk.offset)?,
                b"ptbl" => out.pool_table = parse_pool_table(chunk)?,
                _ => {}
            }
        }
        Ok(out)
    }
}

fn parse_pool_table(chunk: RiffChunk<'_>) -> Result<Vec<u32>, DmusicError> {
    let mut c = chunk.cursor();
    let _structure_size = c.read_u32()?;
    let count = c.read_u32()?;
    let n = c.guarded_count(u64::from(count), 4, c.remaining())?;
    let mut out = Vec::with_capacity(n);
    for _ in 0..n {
        out.push(c.read_u32()?);
    }
    Ok(out)
}

fn parse_instrument_list(
    chunk: RiffChunk<'_>,
    out: &mut Vec<DlsInstrument>,
) -> Result<(), DmusicError> {
    for child in chunk.children() {
        let child = child?;
        if child.is_list(FourCc::new(b"ins ")) {
            out.push(parse_instrument(child)?);
        }
    }
    Ok(())
}

fn parse_instrument(chunk: RiffChunk<'_>) -> Result<DlsInstrument, DmusicError> {
    let mut out = DlsInstrument::default();
    for child in chunk.children() {
        let child = child?;
        if child.is_list(FourCc::new(b"INFO")) {
            out.info = parse_info(child)?;
        } else if child.is_list(FourCc::new(b"lrgn")) {
            parse_region_list(child, &mut out.regions)?;
        } else if child.is_list(FourCc::new(b"lart")) || child.is_list(FourCc::new(b"lar2")) {
            if child.is_list(FourCc::new(b"lar2")) || out.articulators.is_empty() {
                out.articulators = parse_articulator_list(child)?;
            }
        } else if child.id == FourCc::new(b"dlid") {
            out.guid = child.cursor().read_guid()?;
        } else if child.id == FourCc::new(b"insh") {
            let mut c = child.cursor();
            let _region_count = c.read_u32()?;
            out.bank = c.read_u32()?;
            out.patch = c.read_u32()?;
        }
    }
    Ok(out)
}

fn parse_region_list(chunk: RiffChunk<'_>, out: &mut Vec<DlsRegion>) -> Result<(), DmusicError> {
    for child in chunk.children() {
        let child = child?;
        if child.is_list(FourCc::new(b"rgn ")) || child.is_list(FourCc::new(b"rgn2")) {
            out.push(parse_region(child)?);
        }
    }
    Ok(())
}

fn parse_region(chunk: RiffChunk<'_>) -> Result<DlsRegion, DmusicError> {
    let mut out = DlsRegion::default();
    for child in chunk.children() {
        let child = child?;
        if child.is_list(FourCc::new(b"INFO")) {
            out.info = parse_info(child)?;
        } else if child.is_list(FourCc::new(b"lart")) || child.is_list(FourCc::new(b"lar2")) {
            if child.is_list(FourCc::new(b"lar2")) || out.articulators.is_empty() {
                out.articulators = parse_articulator_list(child)?;
            }
        } else if child.id == FourCc::new(b"rgnh") {
            let mut c = child.cursor();
            out.range_low = c.read_u16()?;
            out.range_high = c.read_u16()?;
            out.velocity_low = c.read_u16()?;
            out.velocity_high = c.read_u16()?;
            out.nonexclusive = c.read_u16()? & 1 != 0;
            out.key_group = c.read_u16()?;
        } else if child.id == FourCc::new(b"wsmp") {
            out.sample = parse_wave_sample(child)?;
        } else if child.id == FourCc::new(b"wlnk") {
            let mut c = child.cursor();
            let options = c.read_u16()?;
            out.link_phase_master = options & 1 != 0;
            out.link_multi_channel = options & 2 != 0;
            out.link_phase_group = c.read_u16()?;
            out.link_channel = c.read_u32()?;
            out.link_table_index = c.read_u32()?;
        }
    }
    Ok(out)
}

fn parse_wave_sample(chunk: RiffChunk<'_>) -> Result<DlsWaveSample, DmusicError> {
    let mut c = chunk.cursor();
    let _size = c.read_u32()?;
    let mut out = DlsWaveSample {
        unity_note: c.read_u16()?,
        fine_tune: c.read_i16()?,
        gain: c.read_i32()?,
        ..DlsWaveSample::default()
    };
    let flags = c.read_u32()?;
    out.allow_truncation = flags & 1 != 0;
    out.allow_compression = flags & 2 != 0;
    let mut loops = c.read_u32()?;
    if loops > 1 {
        loops = 1;
    }
    if loops == 0 {
        return Ok(out);
    }
    out.looping = true;
    if c.remaining() >= 16 {
        let _loop_size = c.read_u32()?;
        let loop_flags = c.read_u32()?;
        out.loop_start = c.read_u32()?;
        out.loop_length = c.read_u32()?;
        out.loop_with_release = loop_flags == 1;
    } else {
        out.looping = false;
    }
    Ok(out)
}

fn parse_articulator_list(chunk: RiffChunk<'_>) -> Result<Vec<Articulator>, DmusicError> {
    let mut out = Vec::new();
    for child in chunk.children() {
        let child = child?;
        let level = if child.id.0 == *b"art2" {
            2
        } else if child.id.0 == *b"art1" {
            1
        } else {
            continue;
        };
        let mut c = child.cursor();
        let _struct_size = c.read_u32()?;
        let count = c.read_u32()?;
        let n = c.guarded_count(u64::from(count), 12, c.remaining())?;
        let mut connections = Vec::with_capacity(n);
        for _ in 0..n {
            let source = c.read_u16()?;
            let control = c.read_u16()?;
            let destination = c.read_u16()?;
            let transform = c.read_u16()?;
            let scale = c.read_i32()?;
            let (output_transform, control_transform, source_transform) = if level == 2 {
                (
                    transform & 0xF,
                    (transform >> 4) & 0xF,
                    (transform >> 10) & 0xF,
                )
            } else {
                (transform, 0, transform)
            };
            connections.push(ArticulatorConnection {
                source,
                control,
                destination,
                output_transform,
                control_transform,
                source_transform,
                scale,
            });
        }
        out.push(Articulator { level, connections });
    }
    Ok(out)
}

fn parse_wave_pool(chunk: RiffChunk<'_>, out: &mut Vec<DlsWave>) -> Result<(), DmusicError> {
    for child in chunk.children() {
        let child = child?;
        if child.is_list(FourCc::new(b"wave")) {
            out.push(parse_wave(child)?);
        }
    }
    Ok(())
}

fn parse_wave(chunk: RiffChunk<'_>) -> Result<DlsWave, DmusicError> {
    let mut out = DlsWave {
        coefficient_table_0: ADPCM_COEFF1,
        coefficient_table_1: ADPCM_COEFF2,
        ..DlsWave::default()
    };
    for child in chunk.children() {
        let child = child?;
        if child.is_list(FourCc::new(b"INFO")) {
            out.info = parse_info(child)?;
        } else if child.id == FourCc::new(b"guid") {
            out.guid = child.cursor().read_guid()?;
        } else if child.id == FourCc::new(b"data") {
            out.pcm = child.data.to_vec();
        } else if child.id == FourCc::new(b"wsmp") {
            out.sample = parse_wave_sample(child)?;
        } else if child.id == FourCc::new(b"fmt ") {
            parse_wave_format(child, &mut out)?;
        }
    }
    Ok(out)
}

fn parse_wave_format(chunk: RiffChunk<'_>, out: &mut DlsWave) -> Result<(), DmusicError> {
    let mut c = chunk.cursor();
    out.format = c.read_u16()?;
    out.channels = c.read_u16()?;
    out.sample_rate = c.read_u32()?;
    out.avg_bytes_per_second = c.read_u32()?;
    out.block_align = c.read_u16()?;
    match out.format {
        1 => {
            out.bits_per_sample = c.read_u16()?;
            if c.remaining() >= 2 {
                c.skip(2)?;
            }
        }
        2 => {
            out.bits_per_sample = c.read_u16()?;
            let _size1 = c.read_u16()?;
            out.samples_per_block = c.read_u16()?;
            let coeff_count = c.read_u16()?;
            if coeff_count == 7 && c.remaining() >= 28 {
                let mut c1 = [0i16; 7];
                let mut c2 = [0i16; 7];
                for i in 0..7 {
                    c1[i] = c.read_i16()?;
                    c2[i] = c.read_i16()?;
                }
                out.coefficient_table_0 = c1;
                out.coefficient_table_1 = c2;
            }
        }
        0x11 => {
            out.bits_per_sample = c.read_u16()?;
            if c.remaining() >= 2 {
                let block = c.read_u16()?;
                out.samples_per_block = block.max(1);
            }
        }
        _ => {
            out.bits_per_sample = c.read_u16().unwrap_or(0);
        }
    }
    Ok(())
}

/// Returns whether the wave payload is usable for playback.
#[must_use]
pub fn wave_is_playable(wave: &DlsWave) -> bool {
    !wave.pcm.is_empty()
        && wave.sample_rate > 0
        && matches!(wave.format, 1 | 2 | 0x11)
        && wave.channels > 0
}
