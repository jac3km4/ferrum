//! `ASCII` text archive pull-parser.

use ferrum_core::{SourceAabb, SourceMat3, SourcePoint};

use crate::archive::{
    ArchiveHeader, ArchiveReader, ObjectHeader, decode_latin1, parse_object_bracket_line,
};
use crate::cursor::ByteCursor;
use crate::error::{ArchiveError, CursorError};

/// Pull-parser for `ASCII` wire-encoded archives.
#[derive(Debug)]
pub struct AsciiArchiveReader<'a> {
    header: ArchiveHeader,
    cursor: ByteCursor<'a>,
}

impl<'a> AsciiArchiveReader<'a> {
    pub fn new(header: ArchiveHeader, cursor: ByteCursor<'a>) -> Self {
        Self { header, cursor }
    }

    pub fn cursor(&self) -> &ByteCursor<'a> {
        &self.cursor
    }

    pub fn cursor_mut(&mut self) -> &mut ByteCursor<'a> {
        &mut self.cursor
    }

    fn read_non_empty_line(&mut self) -> Result<Option<(usize, String)>, ArchiveError> {
        loop {
            if self.cursor.remaining() == 0 {
                return Ok(None);
            }
            let off = self.cursor.pos();
            let raw = self.cursor.read_line()?;
            let text = decode_latin1(raw);
            if !text.trim().is_empty() {
                return Ok(Some((off, text)));
            }
        }
    }

    fn read_typed_field(
        &mut self,
        accepted_types: &[&str],
    ) -> Result<(usize, String, String), ArchiveError> {
        let Some((off, line)) = self.read_non_empty_line()? else {
            return Err(CursorError::UnexpectedEof {
                offset: self.cursor.pos(),
                needed: 1,
                remaining: 0,
            }
            .into());
        };
        let trimmed_start = line.trim_start_matches(|c: char| c.is_ascii_whitespace());
        let Some((_, rhs)) = trimmed_start.split_once('=') else {
            return Err(ArchiveError::MalformedField {
                offset: off,
                message: format!("expected '<name>=<type>:<value>', got '{trimmed_start}'"),
            });
        };
        let Some((ty, val)) = rhs.split_once(':') else {
            return Err(ArchiveError::MalformedField {
                offset: off,
                message: format!("missing ':' type delimiter in '{rhs}'"),
            });
        };
        if !accepted_types.contains(&ty) {
            return Err(ArchiveError::MalformedField {
                offset: off,
                message: format!("type mismatch: expected {accepted_types:?}, got '{ty}'"),
            });
        }
        Ok((off, ty.to_string(), val.to_string()))
    }
}

impl ArchiveReader for AsciiArchiveReader<'_> {
    fn header(&self) -> &ArchiveHeader {
        &self.header
    }

    fn read_object_begin(&mut self) -> Result<Option<ObjectHeader>, ArchiveError> {
        let mark = self.cursor.pos();
        let Some((_, line)) = self.read_non_empty_line()? else {
            return Ok(None);
        };
        if let Some(obj) = parse_object_bracket_line(&line) {
            return Ok(Some(obj));
        }
        self.cursor.seek(mark)?;
        Ok(None)
    }

    fn read_object_end(&mut self) -> Result<(), ArchiveError> {
        let mark = self.cursor.pos();
        let Some((off, line)) = self.read_non_empty_line()? else {
            return Err(CursorError::UnexpectedEof {
                offset: mark,
                needed: 2,
                remaining: 0,
            }
            .into());
        };
        if line.trim() == "[]" {
            return Ok(());
        }
        self.cursor.seek(mark)?;
        Err(ArchiveError::MalformedField {
            offset: off,
            message: format!("expected '[]', got '{}'", line.trim()),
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
            } else if self.read_non_empty_line()?.is_none() {
                return Err(CursorError::UnexpectedEof {
                    offset: self.cursor.pos(),
                    needed: 2,
                    remaining: 0,
                }
                .into());
            }
        }
        Ok(())
    }

    fn read_string(&mut self) -> Result<String, ArchiveError> {
        let (_, _, val) = self.read_typed_field(&["string"])?;
        Ok(val)
    }

    fn read_i32(&mut self) -> Result<i32, ArchiveError> {
        let (off, _, val) = self.read_typed_field(&["int"])?;
        val.trim()
            .parse::<i32>()
            .map_err(|_| ArchiveError::MalformedField {
                offset: off,
                message: format!("invalid i32 '{val}'"),
            })
    }

    fn read_u8(&mut self) -> Result<u8, ArchiveError> {
        let (off, _, val) = self.read_typed_field(&["int", "byte"])?;
        let parsed = val
            .trim()
            .parse::<i64>()
            .map_err(|_| ArchiveError::MalformedField {
                offset: off,
                message: format!("invalid u8 '{val}'"),
            })?;
        Ok((parsed & 0xFF) as u8)
    }

    fn read_u16(&mut self) -> Result<u16, ArchiveError> {
        let (off, _, val) = self.read_typed_field(&["int", "word"])?;
        let parsed = val
            .trim()
            .parse::<i64>()
            .map_err(|_| ArchiveError::MalformedField {
                offset: off,
                message: format!("invalid u16 '{val}'"),
            })?;
        Ok((parsed & 0xFFFF) as u16)
    }

    fn read_f32(&mut self) -> Result<f32, ArchiveError> {
        let (off, _, val) = self.read_typed_field(&["float"])?;
        val.trim()
            .parse::<f32>()
            .map_err(|_| ArchiveError::MalformedField {
                offset: off,
                message: format!("invalid f32 '{val}'"),
            })
    }

    fn read_bool(&mut self) -> Result<bool, ArchiveError> {
        let (off, _, val) = self.read_typed_field(&["bool"])?;
        let parsed = val
            .trim()
            .parse::<u32>()
            .map_err(|_| ArchiveError::MalformedField {
                offset: off,
                message: format!("invalid bool '{val}'"),
            })?;
        Ok(parsed != 0)
    }

    fn read_enum(&mut self) -> Result<u32, ArchiveError> {
        let (off, _, val) = self.read_typed_field(&["enum"])?;
        val.trim()
            .parse::<u32>()
            .map_err(|_| ArchiveError::MalformedField {
                offset: off,
                message: format!("invalid enum '{val}'"),
            })
    }

    fn read_color(&mut self) -> Result<[u8; 4], ArchiveError> {
        let (off, _, val) = self.read_typed_field(&["color"])?;
        let nums = parse_whitespace_u8s::<4>(&val, off)?;
        Ok(nums)
    }

    fn read_vec2(&mut self) -> Result<[f32; 2], ArchiveError> {
        let (off, _, val) = self.read_typed_field(&["rawFloat"])?;
        parse_whitespace_f32s::<2>(&val, off)
    }

    fn read_source_vec3(&mut self) -> Result<SourcePoint, ArchiveError> {
        let (off, _, val) = self.read_typed_field(&["vec3"])?;
        let floats = parse_whitespace_f32s::<3>(&val, off)?;
        Ok(SourcePoint(floats))
    }

    fn read_source_aabb(&mut self) -> Result<SourceAabb, ArchiveError> {
        let (off, _, val) = self.read_typed_field(&["rawFloat"])?;
        let floats = parse_whitespace_f32s::<6>(&val, off)?;
        Ok(SourceAabb {
            min: SourcePoint([floats[0], floats[1], floats[2]]),
            max: SourcePoint([floats[3], floats[4], floats[5]]),
        })
    }

    fn read_source_mat3(&mut self) -> Result<SourceMat3, ArchiveError> {
        let (off, ty, val) = self.read_typed_field(&["raw", "rawFloat"])?;
        if ty == "rawFloat" {
            let floats = parse_whitespace_f32s::<9>(&val, off)?;
            return Ok(SourceMat3::from_row_major(floats));
        }

        let bytes = decode_hex_bytes(val.trim(), off)?;
        if bytes.len() < 36 {
            return Err(ArchiveError::MalformedField {
                offset: off,
                message: format!("mat3 raw entry has {} bytes (need 36)", bytes.len()),
            });
        }
        let mut floats = [0.0f32; 9];
        for (i, slot) in floats.iter_mut().enumerate() {
            let chunk = &bytes[i * 4..i * 4 + 4];
            let arr: [u8; 4] = chunk.try_into().map_err(|_| ArchiveError::MalformedField {
                offset: off,
                message: "failed to read mat3 float bytes".into(),
            })?;
            *slot = f32::from_le_bytes(arr);
        }
        Ok(SourceMat3::from_row_major(floats))
    }

    fn read_raw(&mut self, len: usize) -> Result<Vec<u8>, ArchiveError> {
        let (off, _, val) = self.read_typed_field(&["raw"])?;
        let bytes = decode_hex_bytes(val.trim(), off)?;
        if bytes.len() < len {
            return Err(ArchiveError::MalformedField {
                offset: off,
                message: format!(
                    "raw entry has {} bytes, expected at least {len}",
                    bytes.len()
                ),
            });
        }
        Ok(bytes)
    }
}

fn parse_whitespace_u8s<const N: usize>(s: &str, offset: usize) -> Result<[u8; N], ArchiveError> {
    let mut out = [0u8; N];
    let mut iter = s.split_ascii_whitespace();
    for slot in &mut out {
        let tok = iter.next().ok_or_else(|| ArchiveError::MalformedField {
            offset,
            message: format!("expected {N} color components in '{s}'"),
        })?;
        let v = tok
            .parse::<u16>()
            .map_err(|_| ArchiveError::MalformedField {
                offset,
                message: format!("invalid color component '{tok}'"),
            })?;
        *slot = (v & 0xFF) as u8;
    }
    Ok(out)
}

fn parse_whitespace_f32s<const N: usize>(s: &str, offset: usize) -> Result<[f32; N], ArchiveError> {
    let mut out = [0.0f32; N];
    let mut iter = s.split_ascii_whitespace();
    for slot in &mut out {
        let tok = iter.next().ok_or_else(|| ArchiveError::MalformedField {
            offset,
            message: format!("expected {N} float components in '{s}'"),
        })?;
        *slot = tok
            .parse::<f32>()
            .map_err(|_| ArchiveError::MalformedField {
                offset,
                message: format!("invalid float '{tok}'"),
            })?;
    }
    Ok(out)
}

fn decode_hex_bytes(hex: &str, offset: usize) -> Result<Vec<u8>, ArchiveError> {
    let raw = hex.as_bytes();
    if !raw.len().is_multiple_of(2) {
        return Err(ArchiveError::MalformedField {
            offset,
            message: format!("odd hex length {} in raw field", raw.len()),
        });
    }
    let mut out = Vec::with_capacity(raw.len() / 2);
    for pair in raw.as_chunks::<2>().0 {
        let hi = hex_nibble(pair[0]).ok_or_else(|| ArchiveError::MalformedField {
            offset,
            message: "invalid hex digit in raw field".into(),
        })?;
        let lo = hex_nibble(pair[1]).ok_or_else(|| ArchiveError::MalformedField {
            offset,
            message: "invalid hex digit in raw field".into(),
        })?;
        out.push((hi << 4) | lo);
    }
    Ok(out)
}

#[inline]
fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}
