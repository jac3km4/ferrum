//! `DirectMusic` Band (`DMBD`) parser.

use crate::error::DmusicError;
use crate::format::common::{Reference, Unfo, parse_reference, parse_unfo};
use crate::riff::{RiffChunk, RiffReader};
use crate::types::{FourCc, Guid, InstrumentFlags};

#[derive(Clone, Debug, Default)]
pub struct BandInstrument {
    pub patch: u32,
    pub assign_patch: u32,
    pub note_ranges: [u32; 4],
    pub channel: u32,
    pub options: InstrumentFlags,
    pub pan: u8,
    pub volume: u8,
    pub transpose: i16,
    pub channel_priority: u32,
    pub reference: Reference,
}

#[derive(Clone, Debug, Default)]
pub struct Band {
    pub guid: Guid,
    pub info: Unfo,
    pub instruments: Vec<BandInstrument>,
}

impl Band {
    /// Parses a RIFF `DMBD` band from raw bytes.
    pub fn parse(data: &[u8]) -> Result<Self, DmusicError> {
        let reader = RiffReader::parse(data)?;
        if &reader.form_type().0 != b"DMBD" {
            return Err(DmusicError::InvalidRiffHeader {
                offset: 8,
                expected: "DMBD".to_string(),
                found: reader.form_type().to_string(),
            });
        }
        Self::from_chunks(reader.chunks())
    }

    /// Parses a band from a chunk iterator (used for embedded `DMBD` chunks).
    pub(crate) fn from_chunks<'a>(
        chunks: impl Iterator<Item = Result<RiffChunk<'a>, DmusicError>>,
    ) -> Result<Self, DmusicError> {
        let mut out = Self::default();
        for chunk in chunks {
            let chunk = chunk?;
            if chunk.is_list(FourCc::new(b"UNFO")) {
                out.info = parse_unfo(chunk)?;
            } else if chunk.is_list(FourCc::new(b"lbil")) {
                parse_instrument_list(chunk, &mut out.instruments)?;
            } else if chunk.id == FourCc::new(b"guid") {
                out.guid = chunk.cursor().read_guid()?;
            }
        }
        Ok(out)
    }

    /// Effective DLS file to resolve for an instrument (GM/GS/XG collections override file).
    #[must_use]
    pub fn effective_dls_file<'a>(&self, instrument: &'a BandInstrument) -> Option<&'a str> {
        if instrument.options.contains(InstrumentFlags::GENERAL_MIDI) {
            Some("gm.dls")
        } else if instrument.options.contains(InstrumentFlags::ROLAND_GS) {
            Some("gs.dls")
        } else if instrument.options.contains(InstrumentFlags::YAMAHA_XG) {
            Some("xg.dls")
        } else if instrument.reference.file.is_empty() {
            None
        } else {
            Some(instrument.reference.file.as_str())
        }
    }
}

fn parse_instrument_list(
    chunk: RiffChunk<'_>,
    out: &mut Vec<BandInstrument>,
) -> Result<(), DmusicError> {
    for child in chunk.children() {
        let child = child?;
        if child.is_list(FourCc::new(b"lbin")) {
            out.push(parse_instrument(child)?);
        }
    }
    Ok(())
}

fn parse_instrument(chunk: RiffChunk<'_>) -> Result<BandInstrument, DmusicError> {
    let mut out = BandInstrument::default();
    for child in chunk.children() {
        let child = child?;
        if child.is_list(FourCc::new(b"DMRF")) {
            out.reference = parse_reference(child)?;
        } else if child.id == FourCc::new(b"bins") {
            let mut c = child.cursor();
            out.patch = c.read_u32()?;
            out.assign_patch = c.read_u32()?;
            out.note_ranges = [c.read_u32()?, c.read_u32()?, c.read_u32()?, c.read_u32()?];
            out.channel = c.read_u32()?;
            out.options = InstrumentFlags::from_bits_truncate(c.read_u32()?);
            out.pan = c.read_u8()?.min(127);
            out.volume = c.read_u8()?.min(127);
            out.transpose = c.read_i16()?;
            out.channel_priority = c.read_u32()?;
        }
    }
    Ok(out)
}

/// Parses an embedded `RIFF DMBD` chunk payload.
pub(crate) fn parse_dmbd_chunk(chunk: RiffChunk<'_>) -> Result<Band, DmusicError> {
    Band::from_chunks(chunk.children())
}
