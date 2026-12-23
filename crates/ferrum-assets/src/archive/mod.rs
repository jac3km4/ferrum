//! Unified pull-parser for all three archive wire encodings (`ASCII`, `BINARY`, `BIN_SAFE`).

pub mod ascii;
pub mod binary;
pub mod binsafe;

use ferrum_core::{SourceAabb, SourceMat3, SourcePoint};

use crate::cursor::ByteCursor;
use crate::error::ArchiveError;

pub use ascii::AsciiArchiveReader;
pub use binary::BinaryArchiveReader;
pub use binsafe::BinSafeArchiveReader;

/// Wire format encoding declared in the archive text header.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ArchiveEncoding {
    Ascii,
    Binary,
    BinSafe,
}

/// Parsed common header envelope present at the start of every archive.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArchiveHeader {
    pub version: u32,
    pub archiver: String,
    pub encoding: ArchiveEncoding,
    pub save_game: bool,
    pub date: Option<String>,
    pub user: Option<String>,
    pub object_count: u32,
}

/// Metadata header of an archive object chunk (`[name class ver idx]`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ObjectHeader {
    pub name: String,
    pub class_name: String,
    pub version: u16,
    pub index: u32,
}

impl ObjectHeader {
    /// Returns `true` if this chunk is a `§` (Latin-1 `0xA7`) back-reference to a cached object.
    pub fn is_reference(&self) -> bool {
        self.class_name == "\u{00A7}" || self.class_name.as_bytes() == [0xA7]
    }

    /// Returns `true` if this chunk is a `%` null object placeholder.
    pub fn is_null(&self) -> bool {
        self.class_name == "%"
    }
}

/// Zero-boxing pull-parser trait implemented identically by `ASCII`, `BINARY`, and `BIN_SAFE`.
pub trait ArchiveReader {
    fn header(&self) -> &ArchiveHeader;
    fn read_object_begin(&mut self) -> Result<Option<ObjectHeader>, ArchiveError>;
    fn read_object_end(&mut self) -> Result<(), ArchiveError>;
    fn skip_object(&mut self) -> Result<(), ArchiveError>;

    fn read_string(&mut self) -> Result<String, ArchiveError>;
    fn read_i32(&mut self) -> Result<i32, ArchiveError>;
    fn read_u8(&mut self) -> Result<u8, ArchiveError>;
    fn read_u16(&mut self) -> Result<u16, ArchiveError>;
    fn read_f32(&mut self) -> Result<f32, ArchiveError>;
    fn read_bool(&mut self) -> Result<bool, ArchiveError>;
    fn read_enum(&mut self) -> Result<u32, ArchiveError>;
    /// Reads a color normalized to canonical `[r, g, b, a]` order.
    fn read_color(&mut self) -> Result<[u8; 4], ArchiveError>;
    fn read_vec2(&mut self) -> Result<[f32; 2], ArchiveError>;
    fn read_source_vec3(&mut self) -> Result<SourcePoint, ArchiveError>;
    fn read_source_aabb(&mut self) -> Result<SourceAabb, ArchiveError>;
    /// Reads a row-major 3x3 matrix and transposes it into column-major [`SourceMat3`].
    fn read_source_mat3(&mut self) -> Result<SourceMat3, ArchiveError>;
    fn read_raw(&mut self, len: usize) -> Result<Vec<u8>, ArchiveError>;
}

/// Concrete enum dispatching across all three encodings without heap boxing.
#[derive(Debug)]
pub enum AnyArchiveReader<'a> {
    Ascii(AsciiArchiveReader<'a>),
    Binary(BinaryArchiveReader<'a>),
    BinSafe(BinSafeArchiveReader<'a>),
}

impl<'a> AnyArchiveReader<'a> {
    /// Current byte offset consumed from the underlying archive slice.
    pub fn cursor_pos(&self) -> usize {
        match self {
            Self::Ascii(r) => r.cursor().pos(),
            Self::Binary(r) => r.cursor().pos(),
            Self::BinSafe(r) => r.cursor().pos(),
        }
    }

    /// Mutable access to the underlying raw [`ByteCursor`] for embedded binary sections (`MeshAndBsp`).
    pub fn cursor_mut(&mut self) -> &mut ByteCursor<'a> {
        match self {
            Self::Ascii(r) => r.cursor_mut(),
            Self::Binary(r) => r.cursor_mut(),
            Self::BinSafe(r) => r.cursor_mut(),
        }
    }

    /// Reads an unframed raw `u32` directly from the archive cursor (used by `.MSH` `0xB020`).
    pub fn read_embedded_u32(&mut self) -> Result<u32, ArchiveError> {
        match self {
            Self::Ascii(r) => Ok(r.cursor_mut().read_u32()?),
            Self::Binary(r) => Ok(r.cursor_mut().read_u32()?),
            Self::BinSafe(r) => Ok(r.cursor_mut().read_u32()?),
        }
    }

    /// Reads an unframed raw `u8` directly from the archive cursor.
    pub fn read_embedded_u8(&mut self) -> Result<u8, ArchiveError> {
        match self {
            Self::Ascii(r) => Ok(r.cursor_mut().read_u8()?),
            Self::Binary(r) => Ok(r.cursor_mut().read_u8()?),
            Self::BinSafe(r) => Ok(r.cursor_mut().read_u8()?),
        }
    }
}

impl ArchiveReader for AnyArchiveReader<'_> {
    fn header(&self) -> &ArchiveHeader {
        match self {
            Self::Ascii(r) => r.header(),
            Self::Binary(r) => r.header(),
            Self::BinSafe(r) => r.header(),
        }
    }

    fn read_object_begin(&mut self) -> Result<Option<ObjectHeader>, ArchiveError> {
        match self {
            Self::Ascii(r) => r.read_object_begin(),
            Self::Binary(r) => r.read_object_begin(),
            Self::BinSafe(r) => r.read_object_begin(),
        }
    }

    fn read_object_end(&mut self) -> Result<(), ArchiveError> {
        match self {
            Self::Ascii(r) => r.read_object_end(),
            Self::Binary(r) => r.read_object_end(),
            Self::BinSafe(r) => r.read_object_end(),
        }
    }

    fn skip_object(&mut self) -> Result<(), ArchiveError> {
        match self {
            Self::Ascii(r) => r.skip_object(),
            Self::Binary(r) => r.skip_object(),
            Self::BinSafe(r) => r.skip_object(),
        }
    }

    fn read_string(&mut self) -> Result<String, ArchiveError> {
        match self {
            Self::Ascii(r) => r.read_string(),
            Self::Binary(r) => r.read_string(),
            Self::BinSafe(r) => r.read_string(),
        }
    }

    fn read_i32(&mut self) -> Result<i32, ArchiveError> {
        match self {
            Self::Ascii(r) => r.read_i32(),
            Self::Binary(r) => r.read_i32(),
            Self::BinSafe(r) => r.read_i32(),
        }
    }

    fn read_u8(&mut self) -> Result<u8, ArchiveError> {
        match self {
            Self::Ascii(r) => r.read_u8(),
            Self::Binary(r) => r.read_u8(),
            Self::BinSafe(r) => r.read_u8(),
        }
    }

    fn read_u16(&mut self) -> Result<u16, ArchiveError> {
        match self {
            Self::Ascii(r) => r.read_u16(),
            Self::Binary(r) => r.read_u16(),
            Self::BinSafe(r) => r.read_u16(),
        }
    }

    fn read_f32(&mut self) -> Result<f32, ArchiveError> {
        match self {
            Self::Ascii(r) => r.read_f32(),
            Self::Binary(r) => r.read_f32(),
            Self::BinSafe(r) => r.read_f32(),
        }
    }

    fn read_bool(&mut self) -> Result<bool, ArchiveError> {
        match self {
            Self::Ascii(r) => r.read_bool(),
            Self::Binary(r) => r.read_bool(),
            Self::BinSafe(r) => r.read_bool(),
        }
    }

    fn read_enum(&mut self) -> Result<u32, ArchiveError> {
        match self {
            Self::Ascii(r) => r.read_enum(),
            Self::Binary(r) => r.read_enum(),
            Self::BinSafe(r) => r.read_enum(),
        }
    }

    fn read_color(&mut self) -> Result<[u8; 4], ArchiveError> {
        match self {
            Self::Ascii(r) => r.read_color(),
            Self::Binary(r) => r.read_color(),
            Self::BinSafe(r) => r.read_color(),
        }
    }

    fn read_vec2(&mut self) -> Result<[f32; 2], ArchiveError> {
        match self {
            Self::Ascii(r) => r.read_vec2(),
            Self::Binary(r) => r.read_vec2(),
            Self::BinSafe(r) => r.read_vec2(),
        }
    }

    fn read_source_vec3(&mut self) -> Result<SourcePoint, ArchiveError> {
        match self {
            Self::Ascii(r) => r.read_source_vec3(),
            Self::Binary(r) => r.read_source_vec3(),
            Self::BinSafe(r) => r.read_source_vec3(),
        }
    }

    fn read_source_aabb(&mut self) -> Result<SourceAabb, ArchiveError> {
        match self {
            Self::Ascii(r) => r.read_source_aabb(),
            Self::Binary(r) => r.read_source_aabb(),
            Self::BinSafe(r) => r.read_source_aabb(),
        }
    }

    fn read_source_mat3(&mut self) -> Result<SourceMat3, ArchiveError> {
        match self {
            Self::Ascii(r) => r.read_source_mat3(),
            Self::Binary(r) => r.read_source_mat3(),
            Self::BinSafe(r) => r.read_source_mat3(),
        }
    }

    fn read_raw(&mut self, len: usize) -> Result<Vec<u8>, ArchiveError> {
        match self {
            Self::Ascii(r) => r.read_raw(len),
            Self::Binary(r) => r.read_raw(len),
            Self::BinSafe(r) => r.read_raw(len),
        }
    }
}

/// Parses the common text envelope and constructs the matching concrete archive reader.
pub fn open_archive(bytes: &[u8]) -> Result<AnyArchiveReader<'_>, ArchiveError> {
    let mut cursor = ByteCursor::new(bytes);

    let magic_off = cursor.pos();
    let magic = read_trimmed_header_line(&mut cursor)?;
    if magic != "ZenGin Archive" {
        return Err(ArchiveError::InvalidHeader {
            offset: magic_off,
            message: format!("expected 'ZenGin Archive', got '{magic}'"),
        });
    }

    let ver_off = cursor.pos();
    let ver_line = read_trimmed_header_line(&mut cursor)?;
    let ver_str = ver_line
        .strip_prefix("ver ")
        .ok_or_else(|| ArchiveError::InvalidHeader {
            offset: ver_off,
            message: format!("missing 'ver ' field, got '{ver_line}'"),
        })?;
    let version = ver_str
        .trim()
        .parse::<u32>()
        .map_err(|_| ArchiveError::InvalidHeader {
            offset: ver_off,
            message: format!("invalid archive version '{ver_str}'"),
        })?;
    if version != 1 {
        return Err(ArchiveError::InvalidHeader {
            offset: ver_off,
            message: format!("unsupported archive version {version}"),
        });
    }

    let archiver = read_trimmed_header_line(&mut cursor)?;
    let enc_line = read_trimmed_header_line(&mut cursor)?;
    let encoding = match enc_line.as_str() {
        "ASCII" => ArchiveEncoding::Ascii,
        "BINARY" => ArchiveEncoding::Binary,
        "BIN_SAFE" => ArchiveEncoding::BinSafe,
        _ => return Err(ArchiveError::UnsupportedEncoding(enc_line)),
    };

    let save_off = cursor.pos();
    let save_line = read_trimmed_header_line(&mut cursor)?;
    let save_str =
        save_line
            .strip_prefix("saveGame ")
            .ok_or_else(|| ArchiveError::InvalidHeader {
                offset: save_off,
                message: format!("missing 'saveGame ' field, got '{save_line}'"),
            })?;
    let save_num = save_str
        .trim()
        .parse::<u32>()
        .map_err(|_| ArchiveError::InvalidHeader {
            offset: save_off,
            message: format!("invalid saveGame value '{save_str}'"),
        })?;
    let save_game = save_num != 0;

    let mut date = None;
    let mut user = None;
    let mut next_off = cursor.pos();
    let mut next_line = read_trimmed_header_line(&mut cursor)?;

    if let Some(rest) = next_line.strip_prefix("date ") {
        date = Some(rest.trim().to_string());
        next_off = cursor.pos();
        next_line = read_trimmed_header_line(&mut cursor)?;
    }

    if let Some(rest) = next_line.strip_prefix("user ") {
        user = Some(rest.trim().to_string());
        next_off = cursor.pos();
        next_line = read_trimmed_header_line(&mut cursor)?;
    }

    if next_line != "END" {
        return Err(ArchiveError::InvalidHeader {
            offset: next_off,
            message: format!("expected primary header 'END', got '{next_line}'"),
        });
    }

    match encoding {
        ArchiveEncoding::Ascii => {
            let object_count = read_objects_line(&mut cursor)?;
            let end_off = cursor.pos();
            let secondary_end = read_trimmed_header_line(&mut cursor)?;
            if secondary_end != "END" {
                return Err(ArchiveError::InvalidHeader {
                    offset: end_off,
                    message: format!("expected secondary header 'END', got '{secondary_end}'"),
                });
            }
            let header = ArchiveHeader {
                version,
                archiver,
                encoding,
                save_game,
                date,
                user,
                object_count,
            };
            Ok(AnyArchiveReader::Ascii(AsciiArchiveReader::new(
                header, cursor,
            )))
        }
        ArchiveEncoding::Binary => {
            let object_count = read_objects_line(&mut cursor)?;
            let end_off = cursor.pos();
            let secondary_end = read_trimmed_header_line(&mut cursor)?;
            if secondary_end != "END" {
                return Err(ArchiveError::InvalidHeader {
                    offset: end_off,
                    message: format!("expected secondary header 'END', got '{secondary_end}'"),
                });
            }
            // BINARY archives have at most one trailing blank newline after `END\n`;
            // skip it without swallowing a first object header byte `0x0A`/`0x0D`.
            if cursor.rest().starts_with(b"\r\n") {
                cursor.skip(2)?;
            } else if cursor.rest().first() == Some(&b'\n') {
                cursor.skip(1)?;
            }
            let header = ArchiveHeader {
                version,
                archiver,
                encoding,
                save_game,
                date,
                user,
                object_count,
            };
            Ok(AnyArchiveReader::Binary(BinaryArchiveReader::new(
                header, cursor,
            )))
        }
        ArchiveEncoding::BinSafe => {
            let bs_off = cursor.pos();
            let bs_version = cursor.read_u32()?;
            if bs_version != 2 {
                return Err(ArchiveError::InvalidHeader {
                    offset: bs_off,
                    message: format!("unsupported BIN_SAFE version {bs_version}"),
                });
            }
            let object_count = cursor.read_u32()?;
            let hash_off_pos = cursor.pos();
            let hash_table_offset = cursor.read_u32()? as usize;
            let payload_start = cursor.pos();

            if hash_table_offset < payload_start || hash_table_offset > bytes.len() {
                return Err(ArchiveError::InvalidHeader {
                    offset: hash_off_pos,
                    message: format!(
                        "BIN_SAFE hash table offset {hash_table_offset} out of bounds (payload_start={payload_start}, len={})",
                        bytes.len()
                    ),
                });
            }

            let mut hash_cursor = ByteCursor::new(bytes);
            hash_cursor.seek(hash_table_offset)?;
            let hash_count = hash_cursor.read_u32()? as usize;
            let _ = hash_cursor.guarded_capacity(hash_count, 8)?;

            let mut hash_keys = vec![String::new(); hash_count];
            for _ in 0..hash_count {
                let entry_off = hash_cursor.pos();
                let key_len = usize::from(hash_cursor.read_u16()?);
                let insertion_idx = usize::from(hash_cursor.read_u16()?);
                let _hash_val = hash_cursor.read_u32()?;
                let key_bytes = hash_cursor.read_bytes(key_len)?;
                let slot =
                    hash_keys
                        .get_mut(insertion_idx)
                        .ok_or_else(|| ArchiveError::InvalidHeader {
                            offset: entry_off,
                            message: format!(
                                "BIN_SAFE hash insertion index {insertion_idx} >= table size {hash_count}"
                            ),
                        })?;
                *slot = decode_latin1(key_bytes);
            }

            let mut payload_cursor = ByteCursor::new(&bytes[..hash_table_offset]);
            payload_cursor.seek(payload_start)?;

            let header = ArchiveHeader {
                version,
                archiver,
                encoding,
                save_game,
                date,
                user,
                object_count,
            };
            Ok(AnyArchiveReader::BinSafe(BinSafeArchiveReader::new(
                header,
                payload_cursor,
                hash_keys,
            )))
        }
    }
}

fn read_objects_line(cursor: &mut ByteCursor<'_>) -> Result<u32, ArchiveError> {
    let off = cursor.pos();
    let line = read_trimmed_header_line(cursor)?;
    let rest = line
        .strip_prefix("objects ")
        .ok_or_else(|| ArchiveError::InvalidHeader {
            offset: off,
            message: format!("expected 'objects <N>', got '{line}'"),
        })?;
    rest.trim()
        .parse::<u32>()
        .map_err(|_| ArchiveError::InvalidHeader {
            offset: off,
            message: format!("invalid object count '{rest}'"),
        })
}

fn read_trimmed_header_line(cursor: &mut ByteCursor<'_>) -> Result<String, ArchiveError> {
    loop {
        let raw = cursor.read_line()?;
        let line = decode_latin1(raw);
        let trimmed = line.trim();
        if !trimmed.is_empty() {
            return Ok(trimmed.to_string());
        }
    }
}

#[inline]
pub(crate) fn decode_latin1(bytes: &[u8]) -> String {
    bytes.iter().map(|&b| char::from(b)).collect()
}

pub(crate) fn parse_object_bracket_line(line: &str) -> Option<ObjectHeader> {
    let trimmed = line.trim();
    let inner = trimmed.strip_prefix('[')?.strip_suffix(']')?;
    if inner.is_empty() {
        return None;
    }
    let mut parts = inner.split_ascii_whitespace();
    let name = parts.next()?.to_string();
    let class_name = parts.next()?.to_string();
    let version = parts.next()?.parse::<u16>().ok()?;
    let index = parts.next()?.parse::<u32>().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some(ObjectHeader {
        name,
        class_name,
        version,
        index,
    })
}
