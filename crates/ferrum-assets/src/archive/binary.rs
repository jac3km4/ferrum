//! `BINARY` packed archive pull-parser.

use ferrum_core::{SourceAabb, SourceMat3, SourcePoint};

use crate::archive::{ArchiveHeader, ArchiveReader, ObjectHeader, decode_latin1};
use crate::cursor::ByteCursor;
use crate::error::{ArchiveError, CursorError};

/// Pull-parser for `BINARY` wire-encoded archives.
#[derive(Debug)]
pub struct BinaryArchiveReader<'a> {
    header: ArchiveHeader,
    cursor: ByteCursor<'a>,
    end_stack: Vec<usize>,
}

impl<'a> BinaryArchiveReader<'a> {
    pub fn new(header: ArchiveHeader, cursor: ByteCursor<'a>) -> Self {
        Self {
            header,
            cursor,
            end_stack: Vec::new(),
        }
    }

    pub fn cursor(&self) -> &ByteCursor<'a> {
        &self.cursor
    }

    pub fn cursor_mut(&mut self) -> &mut ByteCursor<'a> {
        &mut self.cursor
    }

    pub fn depth(&self) -> usize {
        self.end_stack.len()
    }
}

impl ArchiveReader for BinaryArchiveReader<'_> {
    fn header(&self) -> &ArchiveHeader {
        &self.header
    }

    fn read_object_begin(&mut self) -> Result<Option<ObjectHeader>, ArchiveError> {
        if self.cursor.remaining() == 0 {
            return Ok(None);
        }
        if self.end_stack.last().copied() == Some(self.cursor.pos()) {
            return Ok(None);
        }

        let start = self.cursor.pos();
        let chunk_size = self.cursor.read_u32()? as usize;
        if chunk_size < 10 {
            return Err(ArchiveError::MalformedField {
                offset: start,
                message: format!("binary object chunk size {chunk_size} < 10"),
            });
        }
        let end = start
            .checked_add(chunk_size)
            .ok_or(CursorError::UnexpectedEof {
                offset: start,
                needed: chunk_size,
                remaining: self.cursor.len().saturating_sub(start),
            })?;
        let limit = self.end_stack.last().copied().unwrap_or(self.cursor.len());
        if end > limit {
            return Err(CursorError::UnexpectedEof {
                offset: start,
                needed: chunk_size,
                remaining: limit.saturating_sub(start),
            }
            .into());
        }

        let version = self.cursor.read_u16()?;
        let index = self.cursor.read_u32()?;
        let name = decode_latin1(self.cursor.read_terminated_str()?);
        let class_name = decode_latin1(self.cursor.read_terminated_str()?);

        if self.cursor.pos() > end {
            return Err(ArchiveError::MalformedField {
                offset: start,
                message: format!(
                    "binary object header exceeded chunk boundary (pos={} > end={end})",
                    self.cursor.pos()
                ),
            });
        }

        self.end_stack.push(end);
        Ok(Some(ObjectHeader {
            name,
            class_name,
            version,
            index,
        }))
    }

    fn read_object_end(&mut self) -> Result<(), ArchiveError> {
        let Some(&expected_end) = self.end_stack.last() else {
            return Err(ArchiveError::MalformedField {
                offset: self.cursor.pos(),
                message: "read_object_end called with empty object stack".into(),
            });
        };
        if self.cursor.pos() != expected_end {
            return Err(ArchiveError::MalformedField {
                offset: self.cursor.pos(),
                message: format!(
                    "binary object end mismatch: cursor at {}, chunk ends at {expected_end}",
                    self.cursor.pos()
                ),
            });
        }
        let _ = self.end_stack.pop();
        Ok(())
    }

    fn skip_object(&mut self) -> Result<(), ArchiveError> {
        let Some(expected_end) = self.end_stack.pop() else {
            return Err(ArchiveError::MalformedField {
                offset: self.cursor.pos(),
                message: "skip_object called with empty object stack".into(),
            });
        };
        self.cursor.seek(expected_end)?;
        Ok(())
    }

    fn read_string(&mut self) -> Result<String, ArchiveError> {
        Ok(decode_latin1(self.cursor.read_terminated_str()?))
    }

    fn read_i32(&mut self) -> Result<i32, ArchiveError> {
        Ok(self.cursor.read_i32()?)
    }

    fn read_u8(&mut self) -> Result<u8, ArchiveError> {
        Ok(self.cursor.read_u8()?)
    }

    fn read_u16(&mut self) -> Result<u16, ArchiveError> {
        Ok(self.cursor.read_u16()?)
    }

    fn read_f32(&mut self) -> Result<f32, ArchiveError> {
        Ok(self.cursor.read_f32()?)
    }

    fn read_bool(&mut self) -> Result<bool, ArchiveError> {
        Ok(self.cursor.read_u8()? != 0)
    }

    fn read_enum(&mut self) -> Result<u32, ArchiveError> {
        Ok(u32::from(self.cursor.read_u8()?))
    }

    fn read_color(&mut self) -> Result<[u8; 4], ArchiveError> {
        let [b, g, r, a] = self.cursor.read_array::<4>()?;
        Ok([r, g, b, a])
    }

    fn read_vec2(&mut self) -> Result<[f32; 2], ArchiveError> {
        let x = self.cursor.read_f32()?;
        let y = self.cursor.read_f32()?;
        Ok([x, y])
    }

    fn read_source_vec3(&mut self) -> Result<SourcePoint, ArchiveError> {
        let x = self.cursor.read_f32()?;
        let y = self.cursor.read_f32()?;
        let z = self.cursor.read_f32()?;
        Ok(SourcePoint([x, y, z]))
    }

    fn read_source_aabb(&mut self) -> Result<SourceAabb, ArchiveError> {
        let min = self.read_source_vec3()?;
        let max = self.read_source_vec3()?;
        Ok(SourceAabb { min, max })
    }

    fn read_source_mat3(&mut self) -> Result<SourceMat3, ArchiveError> {
        let mut m = [0.0f32; 9];
        for slot in &mut m {
            *slot = self.cursor.read_f32()?;
        }
        Ok(SourceMat3::from_row_major(m))
    }

    fn read_raw(&mut self, len: usize) -> Result<Vec<u8>, ArchiveError> {
        Ok(self.cursor.read_bytes(len)?.to_vec())
    }
}
