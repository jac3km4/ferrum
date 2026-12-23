//! Shared RIFF metadata decoders (`vers`, `UNFO`, `INFO`, `DMRF`, time signatures).

use compact_str::CompactString;

use crate::error::DmusicError;
use crate::riff::{ByteCursor, RiffChunk};
use crate::types::{Guid, TimeSignature};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Version {
    pub ms: u32,
    pub ls: u32,
}

#[derive(Clone, Debug, Default)]
pub struct Unfo {
    pub unam: CompactString,
}

#[derive(Clone, Debug, Default)]
pub struct Info {
    pub inam: CompactString,
    pub icmt: CompactString,
    pub icop: CompactString,
    pub ieng: CompactString,
    pub isbj: CompactString,
    pub isft: CompactString,
    pub date: CompactString,
}

#[derive(Clone, Debug, Default)]
pub struct Reference {
    pub class_id: Guid,
    pub valid_data: u32,
    pub guid: Guid,
    pub name: CompactString,
    pub file: CompactString,
    pub version: Version,
}

pub(crate) fn parse_version(data: &[u8], offset: usize) -> Result<Version, DmusicError> {
    let mut c = ByteCursor::new(data, offset);
    Ok(Version {
        ms: c.read_u32()?,
        ls: c.read_u32()?,
    })
}

pub(crate) fn parse_unfo(chunk: RiffChunk<'_>) -> Result<Unfo, DmusicError> {
    let mut unfo = Unfo::default();
    for child in chunk.children() {
        let child = child?;
        if &child.id.0 == b"UNAM" {
            let mut c = child.cursor();
            unfo.unam = c.read_utf16le_zstr()?;
        }
    }
    Ok(unfo)
}

pub(crate) fn parse_info(chunk: RiffChunk<'_>) -> Result<Info, DmusicError> {
    let mut info = Info::default();
    for child in chunk.children() {
        let child = child?;
        let mut c = child.cursor();
        match &child.id.0 {
            b"INAM" => info.inam = c.read_ascii_zstr()?,
            b"ICMT" => info.icmt = c.read_ascii_zstr()?,
            b"ICOP" => info.icop = c.read_ascii_zstr()?,
            b"IENG" => info.ieng = c.read_ascii_zstr()?,
            b"ISBJ" => info.isbj = c.read_ascii_zstr()?,
            b"ISFT" => info.isft = c.read_ascii_zstr()?,
            b"DATE" => info.date = c.read_ascii_zstr()?,
            _ => {}
        }
    }
    Ok(info)
}

pub(crate) fn parse_reference(chunk: RiffChunk<'_>) -> Result<Reference, DmusicError> {
    let mut reference = Reference::default();
    for child in chunk.children() {
        let child = child?;
        if child.id.0 == *b"DMRF" {
            reference = parse_reference(child)?;
            continue;
        }
        let mut c = child.cursor();
        match &child.id.0 {
            b"refh" => {
                reference.class_id = c.read_guid()?;
                reference.valid_data = c.read_u32()?;
            }
            b"guid" => reference.guid = c.read_guid()?,
            b"name" => reference.name = c.read_utf16le_zstr()?,
            b"file" => reference.file = c.read_utf16le_zstr()?,
            b"vers" => {
                reference.version = parse_version(child.data, child.offset)?;
            }
            _ => {}
        }
    }
    Ok(reference)
}

pub(crate) fn parse_time_signature(
    cursor: &mut ByteCursor<'_>,
) -> Result<TimeSignature, DmusicError> {
    Ok(TimeSignature {
        beats_per_measure: cursor.read_u8()?,
        beat: cursor.read_u8()?,
        grids_per_beat: cursor.read_u16()?,
    })
}

pub(crate) fn decode_utf16_units(units: &[u16]) -> CompactString {
    let end = units.iter().position(|&u| u == 0).unwrap_or(units.len());
    let text = char::decode_utf16(units[..end].iter().copied())
        .map(|res| res.unwrap_or('\u{FFFD}'))
        .collect::<String>();
    CompactString::from(text)
}
