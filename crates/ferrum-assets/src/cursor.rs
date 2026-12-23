//! Zero-copy little-endian binary slice cursor with allocation-bomb guards.

use crate::error::CursorError;

/// Zero-copy cursor over an immutable byte slice `&'a [u8]`.
#[derive(Clone, Copy, Debug)]
pub struct ByteCursor<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> ByteCursor<'a> {
    /// Creates a new cursor positioned at byte offset `0`.
    #[inline]
    pub const fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    /// Current byte offset from the start of the underlying slice.
    #[inline]
    pub const fn pos(&self) -> usize {
        self.pos
    }

    /// Total length of the underlying slice.
    #[inline]
    pub const fn len(&self) -> usize {
        self.data.len()
    }

    /// Returns `true` if the underlying slice is empty.
    #[inline]
    pub const fn is_empty(&self) -> bool {
        self.data.is_empty()
    }

    /// Number of unread bytes remaining.
    #[inline]
    pub const fn remaining(&self) -> usize {
        self.data.len().saturating_sub(self.pos)
    }

    /// Returns the unread tail slice without advancing the cursor.
    #[inline]
    pub fn rest(&self) -> &'a [u8] {
        &self.data[self.pos..]
    }

    /// Seeks to an absolute byte offset within the underlying slice.
    pub fn seek(&mut self, target: usize) -> Result<(), CursorError> {
        if target > self.data.len() {
            return Err(CursorError::SeekOutOfBounds {
                target,
                len: self.data.len(),
            });
        }
        self.pos = target;
        Ok(())
    }

    /// Advances the cursor by `len` bytes.
    pub fn skip(&mut self, len: usize) -> Result<(), CursorError> {
        let _ = self.read_bytes(len)?;
        Ok(())
    }

    /// Validates that `count` elements of at least `min_item_size` bytes fit in the remaining slice.
    pub fn guarded_capacity(
        &self,
        count: usize,
        min_item_size: usize,
    ) -> Result<usize, CursorError> {
        let needed = count
            .checked_mul(min_item_size)
            .ok_or(CursorError::InvalidCount {
                offset: self.pos,
                count,
                min_item_size,
            })?;
        if needed > self.remaining() {
            return Err(CursorError::InvalidCount {
                offset: self.pos,
                count,
                min_item_size,
            });
        }
        Ok(count)
    }

    /// Reads an exact subslice of `len` bytes without copying.
    pub fn read_bytes(&mut self, len: usize) -> Result<&'a [u8], CursorError> {
        let rem = self.remaining();
        if len > rem {
            return Err(CursorError::UnexpectedEof {
                offset: self.pos,
                needed: len,
                remaining: rem,
            });
        }
        let start = self.pos;
        self.pos += len;
        Ok(&self.data[start..self.pos])
    }

    /// Reads a fixed-size byte array `[u8; N]`.
    pub fn read_array<const N: usize>(&mut self) -> Result<[u8; N], CursorError> {
        let bytes = self.read_bytes(N)?;
        let mut out = [0u8; N];
        out.copy_from_slice(bytes);
        Ok(out)
    }

    pub fn read_u8(&mut self) -> Result<u8, CursorError> {
        Ok(self.read_array::<1>()?[0])
    }

    pub fn read_i8(&mut self) -> Result<i8, CursorError> {
        Ok(i8::from_le_bytes(self.read_array::<1>()?))
    }

    pub fn read_u16(&mut self) -> Result<u16, CursorError> {
        Ok(u16::from_le_bytes(self.read_array::<2>()?))
    }

    pub fn read_i16(&mut self) -> Result<i16, CursorError> {
        Ok(i16::from_le_bytes(self.read_array::<2>()?))
    }

    pub fn read_u32(&mut self) -> Result<u32, CursorError> {
        Ok(u32::from_le_bytes(self.read_array::<4>()?))
    }

    pub fn read_i32(&mut self) -> Result<i32, CursorError> {
        Ok(i32::from_le_bytes(self.read_array::<4>()?))
    }

    pub fn read_f32(&mut self) -> Result<f32, CursorError> {
        Ok(f32::from_le_bytes(self.read_array::<4>()?))
    }

    /// Reads a null-terminated C-string slice (excluding the trailing `\0`).
    pub fn read_cstr(&mut self) -> Result<&'a [u8], CursorError> {
        let rest = self.rest();
        let Some(rel) = rest.iter().position(|&b| b == 0) else {
            return Err(CursorError::UnexpectedEof {
                offset: self.pos,
                needed: 1,
                remaining: rest.len(),
            });
        };
        let start = self.pos;
        self.pos += rel + 1;
        Ok(&self.data[start..start + rel])
    }

    /// Reads a string terminated by `\0`, `\n`, or `\r\n`, returning EOF if no terminator exists.
    pub fn read_terminated_str(&mut self) -> Result<&'a [u8], CursorError> {
        let rest = self.rest();
        let Some(rel) = rest
            .iter()
            .position(|&b| b == 0 || b == b'\n' || b == b'\r')
        else {
            return Err(CursorError::UnexpectedEof {
                offset: self.pos,
                needed: 1,
                remaining: rest.len(),
            });
        };
        let start = self.pos;
        let delim = rest[rel];
        self.pos += rel + 1;
        if delim == b'\r' && self.data.get(self.pos) == Some(&b'\n') {
            self.pos += 1;
        }
        Ok(&self.data[start..start + rel])
    }

    /// Reads a single line terminated by `\n`, `\r\n`, or `\0` (or the final bytes before EOF).
    pub fn read_line(&mut self) -> Result<&'a [u8], CursorError> {
        let rest = self.rest();
        if rest.is_empty() {
            return Err(CursorError::UnexpectedEof {
                offset: self.pos,
                needed: 1,
                remaining: 0,
            });
        }
        let start = self.pos;
        if let Some(rel) = rest
            .iter()
            .position(|&b| b == b'\n' || b == b'\r' || b == 0)
        {
            let delim = rest[rel];
            self.pos += rel + 1;
            if delim == b'\r' && self.data.get(self.pos) == Some(&b'\n') {
                self.pos += 1;
            }
            Ok(&self.data[start..start + rel])
        } else {
            self.pos = self.data.len();
            Ok(&self.data[start..])
        }
    }

    /// Reads a Gothic format line terminated by `\0`, `\r`, or `\n` with lookahead handling.
    /// When `skip_ws` is true and the delimiter was not `\0`, skips trailing ASCII whitespace.
    pub fn read_zen_line(&mut self, skip_ws: bool) -> Result<&'a [u8], CursorError> {
        let rest = self.rest();
        if rest.is_empty() {
            return Err(CursorError::UnexpectedEof {
                offset: self.pos,
                needed: 1,
                remaining: 0,
            });
        }
        let start = self.pos;
        if let Some(rel) = rest
            .iter()
            .position(|&b| b == 0 || b == b'\r' || b == b'\n')
        {
            let delim = rest[rel];
            self.pos += rel + 1;
            if skip_ws && delim != 0 {
                while let Some(&b) = self.data.get(self.pos) {
                    if matches!(b, b' ' | b'\t' | b'\r' | b'\n' | 0x0b | 0x0c) {
                        self.pos += 1;
                    } else {
                        break;
                    }
                }
            }
            Ok(&self.data[start..start + rel])
        } else {
            self.pos = self.data.len();
            Ok(&self.data[start..])
        }
    }
}
