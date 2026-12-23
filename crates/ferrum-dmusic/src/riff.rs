//! Zero-copy bounds-checked RIFF/LIST walker and byte cursor.

use compact_str::CompactString;

use crate::error::DmusicError;
use crate::types::{FourCc, Guid};

pub const RIFF: FourCc = FourCc::new(b"RIFF");
pub const LIST: FourCc = FourCc::new(b"LIST");

/// A single RIFF/AIFF chunk slice with file-relative offset.
#[derive(Clone, Copy, Debug)]
pub struct RiffChunk<'a> {
    pub id: FourCc,
    pub list_type: Option<FourCc>,
    pub offset: usize,
    pub data: &'a [u8],
}

impl<'a> RiffChunk<'a> {
    /// Returns a cursor over this chunk's payload.
    #[must_use]
    pub fn cursor(&self) -> ByteCursor<'a> {
        ByteCursor::new(
            self.data,
            self.offset + 8 + usize::from(self.list_type.is_some()) * 4,
        )
    }

    /// Returns true for a `LIST` chunk with form type `form`.
    #[must_use]
    pub fn is_list(self, form: FourCc) -> bool {
        self.id == LIST && self.list_type == Some(form)
    }

    /// Iterates child chunks contained in this chunk payload.
    #[must_use]
    pub fn children(self) -> ChunkIter<'a> {
        let header_bytes = if self.list_type.is_some() { 12 } else { 8 };
        ChunkIter {
            data: self.data,
            offset: 0,
            base_offset: self.offset + header_bytes,
            failed: false,
        }
    }
}

/// Top-level RIFF container reader.
#[derive(Clone, Copy, Debug)]
pub struct RiffReader<'a> {
    form_type: FourCc,
    content: &'a [u8],
    content_offset: usize,
}

impl<'a> RiffReader<'a> {
    /// Validates and constructs a top-level RIFF reader.
    pub fn parse(data: &'a [u8]) -> Result<Self, DmusicError> {
        if data.len() < 12 {
            return Err(DmusicError::UnexpectedEof {
                offset: 0,
                needed: 12,
                remaining: data.len(),
            });
        }
        let id = FourCc([data[0], data[1], data[2], data[3]]);
        if id != RIFF {
            return Err(DmusicError::InvalidRiffHeader {
                offset: 0,
                expected: RIFF.to_string(),
                found: id.to_string(),
            });
        }
        let declared = usize_from_u32(&data[4..8]);
        if declared < 4 {
            return Err(DmusicError::InvalidChunkSize {
                offset: 4,
                fourcc: RIFF.to_string(),
                size: declared,
            });
        }
        let end = 8usize.saturating_add(declared);
        if end > data.len() {
            return Err(DmusicError::UnexpectedEof {
                offset: 8,
                needed: declared,
                remaining: data.len().saturating_sub(8),
            });
        }
        let form_type = FourCc([data[8], data[9], data[10], data[11]]);
        Ok(Self {
            form_type,
            content: &data[12..end],
            content_offset: 12,
        })
    }

    /// RIFF form type (e.g. `DLS `, `DMSG`, `DMST`).
    #[must_use]
    pub fn form_type(&self) -> FourCc {
        self.form_type
    }

    /// Iterates child chunks, yielding errors for truncated or malformed sizes.
    #[must_use]
    pub fn chunks(&self) -> ChunkIter<'a> {
        ChunkIter {
            data: self.content,
            offset: 0,
            base_offset: self.content_offset,
            failed: false,
        }
    }
}

/// Iterator over subchunks inside a slice.
#[derive(Clone, Debug)]
pub struct ChunkIter<'a> {
    data: &'a [u8],
    offset: usize,
    base_offset: usize,
    failed: bool,
}

impl<'a> Iterator for ChunkIter<'a> {
    type Item = Result<RiffChunk<'a>, DmusicError>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.failed || self.offset >= self.data.len() {
            return None;
        }
        let remaining = self.data.len() - self.offset;
        if remaining < 8 {
            // Real files occasionally carry trailing padding bytes; reject only if
            // the remaining bytes cannot form another chunk and are not simply a pad.
            if remaining == 1 && self.data[self.offset] == 0 {
                self.offset = self.data.len();
                return None;
            }
            self.failed = true;
            return Some(Err(DmusicError::UnexpectedEof {
                offset: self.base_offset + self.offset,
                needed: 8,
                remaining,
            }));
        }
        let chunk_offset = self.base_offset + self.offset;
        let id = FourCc([
            self.data[self.offset],
            self.data[self.offset + 1],
            self.data[self.offset + 2],
            self.data[self.offset + 3],
        ]);
        let size = usize_from_u32(&self.data[self.offset + 4..self.offset + 8]);
        self.offset += 8;
        let is_list = id == RIFF || id == LIST;
        if is_list && self.offset + 4 > self.data.len() {
            self.failed = true;
            return Some(Err(DmusicError::UnexpectedEof {
                offset: chunk_offset,
                needed: 4,
                remaining: self.data.len() - self.offset,
            }));
        }
        if size < usize::from(is_list) * 4 {
            self.failed = true;
            return Some(Err(DmusicError::InvalidChunkSize {
                offset: chunk_offset + 4,
                fourcc: id.to_string(),
                size,
            }));
        }
        let payload_size = size - usize::from(is_list) * 4;
        let available = self.data.len() - self.offset - usize::from(is_list) * 4;
        if payload_size > available {
            self.failed = true;
            return Some(Err(DmusicError::UnexpectedEof {
                offset: self.offset,
                needed: payload_size,
                remaining: available,
            }));
        }
        let mut list_type = None;
        if is_list {
            list_type = Some(FourCc([
                self.data[self.offset],
                self.data[self.offset + 1],
                self.data[self.offset + 2],
                self.data[self.offset + 3],
            ]));
            self.offset += 4;
        }
        let start = self.offset;
        self.offset += payload_size;
        let padded = payload_size + (payload_size & 1);
        if self.offset + (padded - payload_size) <= self.data.len() {
            self.offset += padded - payload_size;
        } else {
            // Odd final chunk without pad byte; stop after this chunk.
            self.offset = self.data.len();
        }
        Some(Ok(RiffChunk {
            id,
            list_type,
            offset: chunk_offset,
            data: &self.data[start..start + payload_size],
        }))
    }
}

/// Bounds-checked cursor over a chunk payload or byte buffer.
#[derive(Clone, Debug)]
pub struct ByteCursor<'a> {
    data: &'a [u8],
    pos: usize,
    base_offset: usize,
}

impl<'a> ByteCursor<'a> {
    #[must_use]
    pub fn new(data: &'a [u8], base_offset: usize) -> Self {
        Self {
            data,
            pos: 0,
            base_offset,
        }
    }

    #[must_use]
    pub fn offset(&self) -> usize {
        self.base_offset + self.pos
    }

    #[must_use]
    pub fn remaining(&self) -> usize {
        self.data.len().saturating_sub(self.pos)
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.pos >= self.data.len()
    }

    pub fn read_bytes(&mut self, len: usize) -> Result<&'a [u8], DmusicError> {
        let remaining = self.remaining();
        if len > remaining {
            return Err(DmusicError::UnexpectedEof {
                offset: self.offset(),
                needed: len,
                remaining,
            });
        }
        let slice = &self.data[self.pos..self.pos + len];
        self.pos += len;
        Ok(slice)
    }

    pub fn skip(&mut self, len: usize) -> Result<(), DmusicError> {
        let _ = self.read_bytes(len)?;
        Ok(())
    }

    pub fn read_u8(&mut self) -> Result<u8, DmusicError> {
        Ok(self.read_bytes(1)?[0])
    }

    pub fn read_u16(&mut self) -> Result<u16, DmusicError> {
        let b = self.read_bytes(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }

    pub fn read_i16(&mut self) -> Result<i16, DmusicError> {
        Ok(i16::from_le_bytes(
            self.read_bytes(2)?.try_into().unwrap_or([0; 2]),
        ))
    }

    pub fn read_u32(&mut self) -> Result<u32, DmusicError> {
        let b = self.read_bytes(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    pub fn read_i32(&mut self) -> Result<i32, DmusicError> {
        Ok(i32::from_le_bytes(
            self.read_bytes(4)?.try_into().unwrap_or([0; 4]),
        ))
    }

    pub fn read_f64(&mut self) -> Result<f64, DmusicError> {
        Ok(f64::from_le_bytes(
            self.read_bytes(8)?.try_into().unwrap_or([0; 8]),
        ))
    }

    pub fn read_fourcc(&mut self) -> Result<FourCc, DmusicError> {
        let b = self.read_bytes(4)?;
        Ok(FourCc([b[0], b[1], b[2], b[3]]))
    }

    pub fn read_guid(&mut self) -> Result<Guid, DmusicError> {
        let b = self.read_bytes(16)?;
        let mut out = [0u8; 16];
        out.copy_from_slice(b);
        Ok(Guid(out))
    }

    /// Reads a null-terminated UTF-16LE string with safe replacement decoding.
    pub fn read_utf16le_zstr(&mut self) -> Result<CompactString, DmusicError> {
        let mut units: Vec<u16> = Vec::new();
        loop {
            if self.remaining() < 2 {
                break;
            }
            let unit = self.read_u16()?;
            if unit == 0 {
                break;
            }
            units.push(unit);
        }
        let text = char::decode_utf16(units)
            .map(|res| res.unwrap_or('\u{FFFD}'))
            .collect::<String>();
        Ok(CompactString::from(text))
    }

    /// Reads a null-terminated or chunk-bounded ASCII/Latin-1 string.
    pub fn read_ascii_zstr(&mut self) -> Result<CompactString, DmusicError> {
        let start = self.pos;
        let mut end = self.data.len();
        for (idx, &byte) in self.data[start..].iter().enumerate() {
            if byte == 0 {
                end = start + idx;
                self.pos = end + 1;
                break;
            }
        }
        if end == self.data.len() {
            self.pos = self.data.len();
        }
        let bytes = &self.data[start..end.min(self.data.len())];
        let text: String = bytes.iter().map(|&b| char::from(b)).collect();
        Ok(CompactString::from(text))
    }

    /// Validates an item count against remaining bytes and a minimum item size.
    pub fn guarded_count(
        &mut self,
        count: u64,
        min_item_size: usize,
        remaining: usize,
    ) -> Result<usize, DmusicError> {
        if min_item_size == 0 {
            return Err(DmusicError::InvalidData {
                offset: self.offset(),
                message: "minimum item size must be non-zero".to_string(),
            });
        }
        let max_items = (remaining / min_item_size) as u64;
        if count > max_items {
            return Err(DmusicError::InvalidAllocationCount {
                offset: self.offset(),
                count,
                min_item_size,
            });
        }
        usize::try_from(count).map_err(|_| DmusicError::InvalidAllocationCount {
            offset: self.offset(),
            count,
            min_item_size,
        })
    }
}

fn usize_from_u32(bytes: &[u8]) -> usize {
    let arr: [u8; 4] = bytes.try_into().unwrap_or([0; 4]);
    usize::try_from(u32::from_le_bytes(arr)).unwrap_or(usize::MAX)
}
