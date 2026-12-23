//! `BIN_SAFE` tagged and hash-table-indexed archive pull-parser.

use ferrum_core::{SourceAabb, SourceMat3, SourcePoint};

use crate::archive::{
    ArchiveHeader, ArchiveReader, ObjectHeader, decode_latin1, parse_object_bracket_line,
};
use crate::cursor::ByteCursor;
use crate::error::ArchiveError;

pub(crate) const TAG_STRING: u8 = 0x01;
pub(crate) const TAG_INT: u8 = 0x02;
pub(crate) const TAG_FLOAT: u8 = 0x03;
pub(crate) const TAG_BYTE: u8 = 0x04;
pub(crate) const TAG_WORD: u8 = 0x05;
pub(crate) const TAG_BOOL: u8 = 0x06;
pub(crate) const TAG_VEC3: u8 = 0x07;
pub(crate) const TAG_COLOR: u8 = 0x08;
pub(crate) const TAG_RAW: u8 = 0x09;
pub(crate) const TAG_RAW_FLOAT: u8 = 0x10;
pub(crate) const TAG_ENUM: u8 = 0x11;
pub(crate) const TAG_HASH: u8 = 0x12;

/// Pull-parser for `BIN_SAFE` wire-encoded archives.
#[derive(Debug)]
pub struct BinSafeArchiveReader<'a> {
    header: ArchiveHeader,
    cursor: ByteCursor<'a>,
    hash_keys: Vec<String>,
}

impl<'a> BinSafeArchiveReader<'a> {
    pub fn new(header: ArchiveHeader, cursor: ByteCursor<'a>, hash_keys: Vec<String>) -> Self {
        Self {
            header,
            cursor,
            hash_keys,
        }
    }

    pub fn hash_keys(&self) -> &[String] {
        &self.hash_keys
    }

    pub fn cursor(&self) -> &ByteCursor<'a> {
        &self.cursor
    }

    pub fn cursor_mut(&mut self) -> &mut ByteCursor<'a> {
        &mut self.cursor
    }

    /// Peeks the field key name of the next `HASH` entry without advancing the cursor.
    pub fn peek_field_name(&self) -> Option<&str> {
        let rest = self.cursor.rest();
        if rest.len() < 5 || rest[0] != TAG_HASH {
            return None;
        }
        let idx = u32::from_le_bytes([rest[1], rest[2], rest[3], rest[4]]) as usize;
        self.hash_keys.get(idx).map(String::as_str)
    }

    fn read_field_tag(&mut self, expected: u8) -> Result<(), ArchiveError> {
        let hash_off = self.cursor.pos();
        let hash_tag = self.cursor.read_u8()?;
        if hash_tag != TAG_HASH {
            return Err(ArchiveError::UnexpectedTag {
                offset: hash_off,
                expected: TAG_HASH,
                found: hash_tag,
            });
        }
        let key_idx = self.cursor.read_u32()? as usize;
        if key_idx >= self.hash_keys.len() {
            return Err(ArchiveError::MalformedField {
                offset: hash_off + 1,
                message: format!(
                    "BIN_SAFE hash index {key_idx} out of bounds (table size {})",
                    self.hash_keys.len()
                ),
            });
        }

        let val_off = self.cursor.pos();
        let val_tag = self.cursor.read_u8()?;
        if val_tag != expected {
            return Err(ArchiveError::UnexpectedTag {
                offset: val_off,
                expected,
                found: val_tag,
            });
        }
        Ok(())
    }

    fn skip_single_entry(&mut self) -> Result<(), ArchiveError> {
        let off = self.cursor.pos();
        let tag = self.cursor.read_u8()?;
        match tag {
            TAG_STRING | TAG_RAW | TAG_RAW_FLOAT => {
                let len = usize::from(self.cursor.read_u16()?);
                self.cursor.skip(len)?;
            }
            TAG_INT | TAG_FLOAT | TAG_BOOL | TAG_COLOR | TAG_ENUM => {
                self.cursor.skip(4)?;
            }
            TAG_BYTE => {
                self.cursor.skip(1)?;
            }
            TAG_WORD => {
                self.cursor.skip(2)?;
            }
            TAG_VEC3 => {
                self.cursor.skip(12)?;
            }
            TAG_HASH => {
                // A field entry is `TAG_HASH + key_idx + value`; skipping only the hash tag
                // leaves the value behind and desynchronizes string values containing `[]`.
                self.cursor.skip(4)?;
                let val_tag = self.cursor.read_u8()?;
                match val_tag {
                    TAG_STRING | TAG_RAW | TAG_RAW_FLOAT => {
                        let len = usize::from(self.cursor.read_u16()?);
                        self.cursor.skip(len)?;
                    }
                    TAG_INT | TAG_FLOAT | TAG_BOOL | TAG_COLOR | TAG_ENUM => {
                        self.cursor.skip(4)?;
                    }
                    TAG_BYTE => self.cursor.skip(1)?,
                    TAG_WORD => self.cursor.skip(2)?,
                    TAG_VEC3 => self.cursor.skip(12)?,
                    _ => {
                        return Err(ArchiveError::UnexpectedTag {
                            offset: self.cursor.pos(),
                            expected: TAG_HASH,
                            found: val_tag,
                        });
                    }
                }
            }
            _ => {
                return Err(ArchiveError::UnexpectedTag {
                    offset: off,
                    expected: TAG_HASH,
                    found: tag,
                });
            }
        }
        Ok(())
    }
}

impl ArchiveReader for BinSafeArchiveReader<'_> {
    fn header(&self) -> &ArchiveHeader {
        &self.header
    }

    fn read_object_begin(&mut self) -> Result<Option<ObjectHeader>, ArchiveError> {
        if self.cursor.remaining() == 0 {
            return Ok(None);
        }
        let mark = self.cursor.pos();
        let tag = self.cursor.read_u8()?;
        if tag != TAG_STRING {
            self.cursor.seek(mark)?;
            return Ok(None);
        }
        let len = usize::from(self.cursor.read_u16()?);
        let bytes = self.cursor.read_bytes(len)?;
        let text = decode_latin1(bytes);
        if let Some(obj) = parse_object_bracket_line(&text) {
            return Ok(Some(obj));
        }
        self.cursor.seek(mark)?;
        Ok(None)
    }

    fn read_object_end(&mut self) -> Result<(), ArchiveError> {
        let mark = self.cursor.pos();
        let tag = self.cursor.read_u8()?;
        if tag != TAG_STRING {
            self.cursor.seek(mark)?;
            return Err(ArchiveError::UnexpectedTag {
                offset: mark,
                expected: TAG_STRING,
                found: tag,
            });
        }
        let len = usize::from(self.cursor.read_u16()?);
        let bytes = self.cursor.read_bytes(len)?;
        if bytes == b"[]" {
            return Ok(());
        }
        self.cursor.seek(mark)?;
        Err(ArchiveError::MalformedField {
            offset: mark,
            message: format!("expected '[]', got '{}'", decode_latin1(bytes)),
        })
    }

    fn skip_object(&mut self) -> Result<(), ArchiveError> {
        let mut depth: u32 = 1;
        while depth > 0 {
            if self.read_object_begin()?.is_some() {
                depth = depth
                    .checked_add(1)
                    .ok_or_else(|| ArchiveError::MalformedField {
                        offset: self.cursor.pos(),
                        message: "object nesting depth overflow".into(),
                    })?;
            } else if self.read_object_end().is_ok() {
                depth -= 1;
            } else {
                self.skip_single_entry()?;
            }
        }
        Ok(())
    }

    fn read_string(&mut self) -> Result<String, ArchiveError> {
        self.read_field_tag(TAG_STRING)?;
        let len = usize::from(self.cursor.read_u16()?);
        let bytes = self.cursor.read_bytes(len)?;
        Ok(decode_latin1(bytes))
    }

    fn read_i32(&mut self) -> Result<i32, ArchiveError> {
        self.read_field_tag(TAG_INT)?;
        Ok(self.cursor.read_i32()?)
    }

    fn read_u8(&mut self) -> Result<u8, ArchiveError> {
        self.read_field_tag(TAG_BYTE)?;
        Ok(self.cursor.read_u8()?)
    }

    fn read_u16(&mut self) -> Result<u16, ArchiveError> {
        self.read_field_tag(TAG_WORD)?;
        Ok(self.cursor.read_u16()?)
    }

    fn read_f32(&mut self) -> Result<f32, ArchiveError> {
        self.read_field_tag(TAG_FLOAT)?;
        Ok(self.cursor.read_f32()?)
    }

    fn read_bool(&mut self) -> Result<bool, ArchiveError> {
        self.read_field_tag(TAG_BOOL)?;
        Ok(self.cursor.read_u32()? != 0)
    }

    fn read_enum(&mut self) -> Result<u32, ArchiveError> {
        self.read_field_tag(TAG_ENUM)?;
        Ok(self.cursor.read_u32()?)
    }

    fn read_color(&mut self) -> Result<[u8; 4], ArchiveError> {
        self.read_field_tag(TAG_COLOR)?;
        let [b, g, r, a] = self.cursor.read_array::<4>()?;
        Ok([r, g, b, a])
    }

    fn read_vec2(&mut self) -> Result<[f32; 2], ArchiveError> {
        let off = self.cursor.pos();
        self.read_field_tag(TAG_RAW_FLOAT)?;
        let byte_len = usize::from(self.cursor.read_u16()?);
        if byte_len < 8 {
            return Err(ArchiveError::MalformedField {
                offset: off,
                message: format!("BIN_SAFE vec2 rawFloat length {byte_len} < 8"),
            });
        }
        let x = self.cursor.read_f32()?;
        let y = self.cursor.read_f32()?;
        self.cursor.skip(byte_len - 8)?;
        Ok([x, y])
    }

    fn read_source_vec3(&mut self) -> Result<SourcePoint, ArchiveError> {
        self.read_field_tag(TAG_VEC3)?;
        let x = self.cursor.read_f32()?;
        let y = self.cursor.read_f32()?;
        let z = self.cursor.read_f32()?;
        Ok(SourcePoint([x, y, z]))
    }

    fn read_source_aabb(&mut self) -> Result<SourceAabb, ArchiveError> {
        let off = self.cursor.pos();
        self.read_field_tag(TAG_RAW_FLOAT)?;
        let byte_len = usize::from(self.cursor.read_u16()?);
        if byte_len < 24 {
            return Err(ArchiveError::MalformedField {
                offset: off,
                message: format!("BIN_SAFE aabb rawFloat length {byte_len} < 24"),
            });
        }
        let min = SourcePoint([
            self.cursor.read_f32()?,
            self.cursor.read_f32()?,
            self.cursor.read_f32()?,
        ]);
        let max = SourcePoint([
            self.cursor.read_f32()?,
            self.cursor.read_f32()?,
            self.cursor.read_f32()?,
        ]);
        self.cursor.skip(byte_len - 24)?;
        Ok(SourceAabb { min, max })
    }

    fn read_source_mat3(&mut self) -> Result<SourceMat3, ArchiveError> {
        let off = self.cursor.pos();
        self.read_field_tag(TAG_RAW)?;
        let byte_len = usize::from(self.cursor.read_u16()?);
        if byte_len < 36 {
            return Err(ArchiveError::MalformedField {
                offset: off,
                message: format!("BIN_SAFE mat3 raw length {byte_len} < 36"),
            });
        }
        let mut m = [0.0f32; 9];
        for slot in &mut m {
            *slot = self.cursor.read_f32()?;
        }
        self.cursor.skip(byte_len - 36)?;
        Ok(SourceMat3::from_row_major(m))
    }

    fn read_raw(&mut self, len: usize) -> Result<Vec<u8>, ArchiveError> {
        let off = self.cursor.pos();
        self.read_field_tag(TAG_RAW)?;
        let byte_len = usize::from(self.cursor.read_u16()?);
        if byte_len < len {
            return Err(ArchiveError::MalformedField {
                offset: off,
                message: format!("BIN_SAFE raw length {byte_len} < requested {len}"),
            });
        }
        Ok(self.cursor.read_bytes(byte_len)?.to_vec())
    }
}
