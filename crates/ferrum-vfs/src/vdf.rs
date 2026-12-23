//! VDF v2 header, 80-byte catalog parser, MS-DOS timestamp, and compressed VDF stream decoder.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use compact_str::CompactString;

use crate::error::VfsError;
use crate::path::NormalizedPath;

/// Reads `buf.len()` bytes from `file` at `offset` without mutating the shared file cursor.
pub(crate) fn read_exact_at(
    file: &File,
    path: &Path,
    offset: u64,
    buf: &mut [u8],
) -> Result<(), VfsError> {
    if buf.is_empty() {
        return Ok(());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::FileExt;
        file.read_exact_at(buf, offset)
            .map_err(|source| VfsError::Io {
                path: path.to_path_buf(),
                source,
            })
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::FileExt;
        let mut done = 0usize;
        while done < buf.len() {
            let read = file
                .seek_read(&mut buf[done..], offset.saturating_add(done as u64))
                .map_err(|source| VfsError::Io {
                    path: path.to_path_buf(),
                    source,
                })?;
            if read == 0 {
                return Err(VfsError::Io {
                    path: path.to_path_buf(),
                    source: std::io::Error::new(
                        std::io::ErrorKind::UnexpectedEof,
                        "short positional read",
                    ),
                });
            }
            done += read;
        }
        Ok(())
    }
    #[cfg(not(any(unix, windows)))]
    {
        let mut cloned = file.try_clone().map_err(|source| VfsError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        cloned
            .seek(SeekFrom::Start(offset))
            .map_err(|source| VfsError::Io {
                path: path.to_path_buf(),
                source,
            })?;
        cloned.read_exact(buf).map_err(|source| VfsError::Io {
            path: path.to_path_buf(),
            source,
        })
    }
}

/// Exact byte length of a VDF v2 header.
pub const VDF_HEADER_SIZE: usize = 296;
/// Exact byte length of a VDF catalog entry.
pub const VDF_CATALOG_ENTRY_SIZE: usize = 80;
/// Volume flag indicating standard uncompressed VDF payloads.
pub const VDF_FLAG_NORMAL: u32 = 0x50;
/// Volume flag indicating compressed VDF stream compressed payloads.
pub const VDF_FLAG_ZIPPED: u32 = 0xA0;

/// Catalog entry flag bit indicating a directory node.
pub const VDF_ENTRY_FLAG_DIR: u32 = 0x8000_0000;
/// Catalog entry flag bit indicating the last sibling in a directory.
pub const VDF_ENTRY_FLAG_LAST: u32 = 0x4000_0000;

const SIG_GOTHIC1: &[u8; 16] = b"PSVDSC_V2.00\r\n\r\n";
const SIG_GOTHIC2: &[u8; 16] = b"PSVDSC_V2.00\n\r\n\r";
const SIG_TOOL: &[u8; 16] = b"PSVDSC_V2.00\x1A\x1A\x1A\x1A";
const ZIPPED_HEADER_SIZE: usize = 12;
const ZIPPED_BLOCK_HEADER_SIZE: usize = 12;

/// Recognized VDF v2 magic signature variants.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum VdfSignature {
    /// Gothic 1 (`"PSVDSC_V2.00\r\n\r\n"`).
    Gothic1,
    /// Gothic 2 (`"PSVDSC_V2.00\n\r\n\r"`).
    Gothic2,
    /// Modding tool signature (`"PSVDSC_V2.00\x1A\x1A\x1A\x1A"`).
    Tool,
}

impl VdfSignature {
    /// Returns the 16-byte on-disk magic bytes for this signature variant.
    #[inline]
    pub const fn as_bytes(self) -> &'static [u8; 16] {
        match self {
            Self::Gothic1 => SIG_GOTHIC1,
            Self::Gothic2 => SIG_GOTHIC2,
            Self::Tool => SIG_TOOL,
        }
    }
}

/// MS-DOS packed timestamp used for VDF overwrite precedence.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DosTimestamp(pub u32);

impl DosTimestamp {
    /// Packs `(year, month, day, hour, minute, second)` into MS-DOS packed format.
    pub const fn from_ymd_hms(
        year: u32,
        month: u32,
        day: u32,
        hour: u32,
        minute: u32,
        second: u32,
    ) -> Self {
        let y = year.saturating_sub(1980) & 0x7F;
        let packed = (y << 25)
            | ((month & 0x0F) << 21)
            | ((day & 0x1F) << 16)
            | ((hour & 0x1F) << 11)
            | ((minute & 0x3F) << 5)
            | ((second / 2) & 0x1F);
        Self(packed)
    }

    /// Unpacks `(year, month, day, hour, minute, second)`.
    pub const fn to_ymd_hms(self) -> (u32, u32, u32, u32, u32, u32) {
        let d = self.0;
        let year = ((d >> 25) & 0x7F) + 1980;
        let month = (d >> 21) & 0x0F;
        let day = (d >> 16) & 0x1F;
        let hour = (d >> 11) & 0x1F;
        let minute = (d >> 5) & 0x3F;
        let second = (d & 0x1F) * 2;
        (year, month, day, hour, minute, second)
    }
}

/// Decoded 296-byte VDF v2 volume header.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VdfHeader {
    pub comment: String,
    pub signature: VdfSignature,
    pub entry_count: u32,
    pub file_count: u32,
    pub timestamp: DosTimestamp,
    pub catalog_offset: u32,
    pub volume_flags: u32,
}

impl VdfHeader {
    /// Returns true if payloads inside this archive may use compressed VDF stream compression.
    #[inline]
    pub const fn is_zipped(&self) -> bool {
        self.volume_flags == VDF_FLAG_ZIPPED
    }
}

/// Decoded entry within a parsed VDF catalog.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VdfCatalogEntry {
    pub name: CompactString,
    pub path: NormalizedPath,
    pub offset: u32,
    pub size: u32,
}

/// Parsed in-memory catalog index for a single VDF archive (payloads stay on disk).
#[derive(Clone, Debug)]
pub struct VdfIndex {
    pub header: VdfHeader,
    pub files: Vec<VdfCatalogEntry>,
}

/// Parses a 296-byte VDF v2 header from the beginning of `bytes`.
pub fn parse_vdf_header(bytes: &[u8]) -> Result<VdfHeader, VfsError> {
    if bytes.len() < VDF_HEADER_SIZE {
        return Err(VfsError::Truncated {
            offset: 0,
            needed: VDF_HEADER_SIZE,
            remaining: bytes.len(),
        });
    }

    let comment_raw = &bytes[0..256];
    let comment_end = comment_raw
        .iter()
        .position(|&b| b == 0x1A || b == 0x00)
        .unwrap_or(comment_raw.len());
    let comment = decode_latin1(&comment_raw[..comment_end]);

    let sig_slice = &bytes[256..272];
    let signature = if sig_slice == SIG_GOTHIC1 {
        VdfSignature::Gothic1
    } else if sig_slice == SIG_GOTHIC2 {
        VdfSignature::Gothic2
    } else if sig_slice == SIG_TOOL {
        VdfSignature::Tool
    } else {
        return Err(VfsError::InvalidSignature { offset: 256 });
    };

    let entry_count = read_u32_le(bytes, 272)?;
    let file_count = read_u32_le(bytes, 276)?;
    let timestamp = DosTimestamp(read_u32_le(bytes, 280)?);
    let _archive_size = read_u32_le(bytes, 284)?;
    let raw_catalog_offset = read_u32_le(bytes, 288)?;
    let catalog_offset = if raw_catalog_offset == 0 {
        VDF_HEADER_SIZE as u32
    } else {
        raw_catalog_offset
    };
    let volume_flags = read_u32_le(bytes, 292)?;

    Ok(VdfHeader {
        comment,
        signature,
        entry_count,
        file_count,
        timestamp,
        catalog_offset,
        volume_flags,
    })
}

/// Parses a VDF header and traverses its 80-byte directory/file catalog tree from an in-memory archive.
pub fn parse_vdf_index(bytes: &[u8]) -> Result<VdfIndex, VfsError> {
    let header = parse_vdf_header(bytes)?;
    let archive_len = bytes.len() as u64;
    let cat_off = header.catalog_offset as usize;
    if cat_off > bytes.len() {
        return Err(VfsError::Truncated {
            offset: cat_off,
            needed: 0,
            remaining: 0,
        });
    }

    let remaining = bytes.len() - cat_off;
    let catalog_byte_len = validated_catalog_byte_len(header.entry_count, remaining)?;
    let catalog_bytes = &bytes[cat_off..cat_off + catalog_byte_len];
    parse_catalog_entries(header, catalog_bytes, archive_len)
}

/// Parses a VDF header and catalog table directly from disk without reading file payloads into RAM.
pub(crate) fn parse_vdf_index_from_file(path: &Path) -> Result<VdfIndex, VfsError> {
    let mut file = File::open(path).map_err(|source| VfsError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    let file_len = file
        .metadata()
        .map_err(|source| VfsError::Io {
            path: path.to_path_buf(),
            source,
        })?
        .len();

    if file_len < VDF_HEADER_SIZE as u64 {
        return Err(VfsError::Truncated {
            offset: 0,
            needed: VDF_HEADER_SIZE,
            remaining: file_len as usize,
        });
    }

    let mut header_buf = [0u8; VDF_HEADER_SIZE];
    file.read_exact(&mut header_buf)
        .map_err(|source| VfsError::Io {
            path: path.to_path_buf(),
            source,
        })?;
    let header = parse_vdf_header(&header_buf)?;

    let cat_off = u64::from(header.catalog_offset);
    if cat_off > file_len {
        return Err(VfsError::Truncated {
            offset: cat_off as usize,
            needed: 0,
            remaining: 0,
        });
    }

    let remaining_u64 = file_len - cat_off;
    let remaining_usize = usize::try_from(remaining_u64).unwrap_or(usize::MAX);
    let catalog_byte_len = validated_catalog_byte_len(header.entry_count, remaining_usize)?;

    let mut catalog_buf = vec![0u8; catalog_byte_len];
    if catalog_byte_len > 0 {
        file.seek(SeekFrom::Start(cat_off))
            .map_err(|source| VfsError::Io {
                path: path.to_path_buf(),
                source,
            })?;
        file.read_exact(&mut catalog_buf)
            .map_err(|source| VfsError::Io {
                path: path.to_path_buf(),
                source,
            })?;
    }

    parse_catalog_entries(header, &catalog_buf, file_len)
}

fn validated_catalog_byte_len(entry_count: u32, remaining: usize) -> Result<usize, VfsError> {
    let needed_u64 = u64::from(entry_count)
        .checked_mul(VDF_CATALOG_ENTRY_SIZE as u64)
        .ok_or(VfsError::InvalidCount {
            offset: 272,
            count: entry_count,
        })?;
    if needed_u64 > remaining as u64 {
        return Err(VfsError::InvalidCount {
            offset: 272,
            count: entry_count,
        });
    }
    usize::try_from(needed_u64).map_err(|_| VfsError::InvalidCount {
        offset: 272,
        count: entry_count,
    })
}

fn parse_catalog_entries(
    header: VdfHeader,
    catalog_bytes: &[u8],
    archive_len: u64,
) -> Result<VdfIndex, VfsError> {
    let entry_count = header.entry_count as usize;
    if entry_count == 0 {
        return Ok(VdfIndex {
            header,
            files: Vec::new(),
        });
    }

    let cat_base = header.catalog_offset as usize;
    let mut visited = vec![false; entry_count];
    let mut files = Vec::with_capacity(usize::min(header.file_count as usize, entry_count));
    let mut stack: Vec<(usize, String)> = vec![(0, String::new())];

    while let Some((start_idx, prefix)) = stack.pop() {
        let mut idx = start_idx;
        loop {
            if idx >= entry_count {
                return Err(VfsError::Truncated {
                    offset: cat_base.saturating_add(idx.saturating_mul(VDF_CATALOG_ENTRY_SIZE)),
                    needed: VDF_CATALOG_ENTRY_SIZE,
                    remaining: 0,
                });
            }
            if visited[idx] {
                return Err(VfsError::InvalidCount {
                    offset: cat_base.saturating_add(idx.saturating_mul(VDF_CATALOG_ENTRY_SIZE)),
                    count: idx as u32,
                });
            }
            visited[idx] = true;

            let off = idx * VDF_CATALOG_ENTRY_SIZE;
            let entry = &catalog_bytes[off..off + VDF_CATALOG_ENTRY_SIZE];
            let raw_name = trim_catalog_name(&entry[0..64]);
            let name = CompactString::from(decode_latin1(raw_name));
            let entry_offset = read_u32_le(entry, 64)?;
            let entry_size = read_u32_le(entry, 68)?;
            let flags = read_u32_le(entry, 72)?;
            let _attributes = read_u32_le(entry, 76)?;

            let is_dir = (flags & VDF_ENTRY_FLAG_DIR) != 0;
            let is_last = (flags & VDF_ENTRY_FLAG_LAST) != 0;

            let joined = if prefix.is_empty() {
                name.to_string()
            } else {
                format!("{prefix}/{name}")
            };

            if is_dir {
                let child_idx = entry_offset as usize;
                if child_idx >= entry_count {
                    return Err(VfsError::Truncated {
                        offset: cat_base
                            .saturating_add(child_idx.saturating_mul(VDF_CATALOG_ENTRY_SIZE)),
                        needed: VDF_CATALOG_ENTRY_SIZE,
                        remaining: 0,
                    });
                }
                stack.push((child_idx, joined));
            } else {
                validate_file_extent(header.is_zipped(), entry_offset, entry_size, archive_len)?;
                files.push(VdfCatalogEntry {
                    name,
                    path: NormalizedPath::new(&joined),
                    offset: entry_offset,
                    size: entry_size,
                });
            }

            if is_last {
                break;
            }
            idx += 1;
        }
    }

    Ok(VdfIndex { header, files })
}

fn validate_file_extent(
    is_zipped: bool,
    offset: u32,
    size: u32,
    archive_len: u64,
) -> Result<(), VfsError> {
    let offset_u64 = u64::from(offset);
    if is_zipped {
        if offset_u64 > archive_len || (size > 0 && offset_u64 >= archive_len) {
            return Err(VfsError::Truncated {
                offset: offset as usize,
                needed: usize::from(size > 0),
                remaining: 0,
            });
        }
    } else {
        let end = offset_u64
            .checked_add(u64::from(size))
            .ok_or(VfsError::Truncated {
                offset: offset as usize,
                needed: size as usize,
                remaining: archive_len.saturating_sub(offset_u64) as usize,
            })?;
        if end > archive_len {
            return Err(VfsError::Truncated {
                offset: offset as usize,
                needed: size as usize,
                remaining: archive_len.saturating_sub(offset_u64) as usize,
            });
        }
    }
    Ok(())
}

/// Validated 12-byte compressed VDF stream stream header.
#[derive(Clone, Copy, Debug)]
struct CompressedVdfHeader {
    length_uncompressed: u32,
    block_size: u32,
    blocks_count: u32,
}

const MAX_ZIPPED_UNCOMPRESSED: u32 = 512 * 1024 * 1024;

fn parse_zipped_header(raw: &[u8], expected_size: usize) -> Result<CompressedVdfHeader, VfsError> {
    if raw.len() < ZIPPED_HEADER_SIZE {
        return Err(VfsError::Truncated {
            offset: 0,
            needed: ZIPPED_HEADER_SIZE,
            remaining: raw.len(),
        });
    }

    let length_uncompressed = read_u32_le(raw, 0)?;
    let block_size = read_u32_le(raw, 4)?;
    let blocks_count = read_u32_le(raw, 8)?;

    if length_uncompressed > MAX_ZIPPED_UNCOMPRESSED {
        return Err(VfsError::DecompressFailed {
            block: 0,
            message: format!(
                "Compressed VDF stream uncompressed length {length_uncompressed} exceeds safety cap"
            ),
        });
    }
    if length_uncompressed == 0 || block_size == 0 || blocks_count == 0 {
        return Err(VfsError::DecompressFailed {
            block: 0,
            message: format!(
                "invalid compressed VDF stream header: len={length_uncompressed}, block_size={block_size}, blocks={blocks_count}"
            ),
        });
    }

    let expected_blocks = length_uncompressed.div_ceil(block_size);
    if blocks_count != expected_blocks {
        return Err(VfsError::DecompressFailed {
            block: 0,
            message: format!(
                "Compressed VDF stream block count mismatch: expected {expected_blocks}, got {blocks_count}"
            ),
        });
    }

    if expected_size > 0 && length_uncompressed as usize != expected_size {
        return Err(VfsError::DecompressFailed {
            block: 0,
            message: format!(
                "Compressed VDF stream uncompressed size mismatch: expected {expected_size}, got {length_uncompressed}"
            ),
        });
    }

    Ok(CompressedVdfHeader {
        length_uncompressed,
        block_size,
        blocks_count,
    })
}

/// Decompresses a compressed VDF stream file payload using `miniz_oxide`.
pub fn decompress_zipped_stream(raw: &[u8], expected_size: usize) -> Result<Vec<u8>, VfsError> {
    let hdr = parse_zipped_header(raw, expected_size)?;

    let min_block_bytes = u64::from(hdr.blocks_count)
        .checked_mul(ZIPPED_BLOCK_HEADER_SIZE as u64)
        .and_then(|n| n.checked_add(ZIPPED_HEADER_SIZE as u64))
        .ok_or(VfsError::InvalidCount {
            offset: 8,
            count: hdr.blocks_count,
        })?;
    if min_block_bytes > raw.len() as u64 {
        return Err(VfsError::Truncated {
            offset: ZIPPED_HEADER_SIZE,
            needed: usize::try_from(min_block_bytes).unwrap_or(usize::MAX) - ZIPPED_HEADER_SIZE,
            remaining: raw.len().saturating_sub(ZIPPED_HEADER_SIZE),
        });
    }

    let mut pos = ZIPPED_HEADER_SIZE;
    let mut out = Vec::with_capacity(hdr.length_uncompressed as usize);
    let mut total_src: u64 = 0;

    for block_idx in 0..hdr.blocks_count {
        if pos + ZIPPED_BLOCK_HEADER_SIZE > raw.len() {
            return Err(VfsError::Truncated {
                offset: pos,
                needed: ZIPPED_BLOCK_HEADER_SIZE,
                remaining: raw.len().saturating_sub(pos),
            });
        }
        let len_src = read_u32_le(raw, pos)?;
        let len_cmp = read_u32_le(raw, pos + 4)?;
        let _size_blk = read_u32_le(raw, pos + 8)?;
        pos += ZIPPED_BLOCK_HEADER_SIZE;

        if len_src == 0 || len_src > hdr.block_size {
            return Err(VfsError::DecompressFailed {
                block: block_idx,
                message: format!(
                    "invalid block source length {len_src} (block_size={})",
                    hdr.block_size
                ),
            });
        }

        let end = pos
            .checked_add(len_cmp as usize)
            .ok_or(VfsError::Truncated {
                offset: pos,
                needed: len_cmp as usize,
                remaining: raw.len().saturating_sub(pos),
            })?;
        if end > raw.len() {
            return Err(VfsError::Truncated {
                offset: pos,
                needed: len_cmp as usize,
                remaining: raw.len().saturating_sub(pos),
            });
        }

        total_src = total_src.saturating_add(u64::from(len_src));
        let start = out.len();
        let dst_end = start.saturating_add(len_src as usize);
        out.resize(dst_end, 0);
        let written = miniz_oxide::inflate::decompress_slice_iter_to_slice(
            &mut out[start..dst_end],
            std::iter::once(&raw[pos..end]),
            true,
            false,
        )
        .map_err(|err| VfsError::DecompressFailed {
            block: block_idx,
            message: format!("{err:?}"),
        })?;
        if written != len_src as usize {
            return Err(VfsError::DecompressFailed {
                block: block_idx,
                message: format!("decompressed length {written} != expected {len_src}"),
            });
        }
        pos = end;
    }

    if total_src != u64::from(hdr.length_uncompressed) {
        return Err(VfsError::DecompressFailed {
            block: hdr.blocks_count.saturating_sub(1),
            message: format!(
                "sum of block source lengths ({total_src}) != header length ({})",
                hdr.length_uncompressed
            ),
        });
    }

    Ok(out)
}

/// Reads a payload from an in-memory zipped VDF, falling back to raw bytes when the entry
/// is stored uncompressed (e.g. `.WAV`/`.OGG` audio inside Union zipped VDFs).
pub(crate) fn read_zipped_or_raw_slice(
    archive: &[u8],
    offset: usize,
    uncompressed_size: usize,
) -> Result<Vec<u8>, VfsError> {
    if uncompressed_size == 0 {
        return Ok(Vec::new());
    }
    let slice = archive.get(offset..).ok_or(VfsError::Truncated {
        offset,
        needed: 1,
        remaining: 0,
    })?;

    if parse_zipped_header(slice, uncompressed_size).is_ok() {
        return decompress_zipped_stream(slice, uncompressed_size);
    }

    let end = offset
        .checked_add(uncompressed_size)
        .ok_or(VfsError::Truncated {
            offset,
            needed: uncompressed_size,
            remaining: slice.len(),
        })?;
    let raw = archive.get(offset..end).ok_or(VfsError::Truncated {
        offset,
        needed: uncompressed_size,
        remaining: slice.len(),
    })?;
    Ok(raw.to_vec())
}

/// Streams a payload from an on-disk zipped VDF without loading the whole archive into RAM.
pub(crate) fn read_zipped_or_raw_file(
    file: &File,
    path: &Path,
    file_len: u64,
    offset: u64,
    uncompressed_size: u32,
) -> Result<Vec<u8>, VfsError> {
    if uncompressed_size == 0 {
        return Ok(Vec::new());
    }

    if offset >= file_len {
        return Err(VfsError::Truncated {
            offset: offset as usize,
            needed: 1,
            remaining: 0,
        });
    }

    let remaining = file_len - offset;
    if remaining >= ZIPPED_HEADER_SIZE as u64 {
        let mut hdr_buf = [0u8; ZIPPED_HEADER_SIZE];
        read_exact_at(file, path, offset, &mut hdr_buf)?;

        if let Ok(hdr) = parse_zipped_header(&hdr_buf, uncompressed_size as usize) {
            let min_bytes = u64::from(hdr.blocks_count)
                .checked_mul(ZIPPED_BLOCK_HEADER_SIZE as u64)
                .and_then(|n| n.checked_add(ZIPPED_HEADER_SIZE as u64));
            if let Some(min_bytes) = min_bytes
                && min_bytes <= remaining
            {
                let mut out = Vec::with_capacity(hdr.length_uncompressed as usize);
                let mut cmp_buf = Vec::new();
                let mut consumed = ZIPPED_HEADER_SIZE as u64;

                for block_idx in 0..hdr.blocks_count {
                    if consumed + ZIPPED_BLOCK_HEADER_SIZE as u64 > remaining {
                        return Err(VfsError::Truncated {
                            offset: (offset + consumed) as usize,
                            needed: ZIPPED_BLOCK_HEADER_SIZE,
                            remaining: (remaining - consumed) as usize,
                        });
                    }
                    let mut blk_hdr = [0u8; ZIPPED_BLOCK_HEADER_SIZE];
                    read_exact_at(file, path, offset + consumed, &mut blk_hdr)?;
                    consumed += ZIPPED_BLOCK_HEADER_SIZE as u64;

                    let len_src = read_u32_le(&blk_hdr, 0)?;
                    let len_cmp = read_u32_le(&blk_hdr, 4)?;
                    let _size_blk = read_u32_le(&blk_hdr, 8)?;

                    if len_src == 0 || len_src > hdr.block_size {
                        return Err(VfsError::DecompressFailed {
                            block: block_idx,
                            message: format!(
                                "invalid block source length {len_src} (block_size={})",
                                hdr.block_size
                            ),
                        });
                    }
                    if consumed.saturating_add(u64::from(len_cmp)) > remaining {
                        return Err(VfsError::Truncated {
                            offset: (offset + consumed) as usize,
                            needed: len_cmp as usize,
                            remaining: (remaining - consumed) as usize,
                        });
                    }

                    cmp_buf.resize(len_cmp as usize, 0);
                    read_exact_at(file, path, offset + consumed, &mut cmp_buf)?;
                    consumed += u64::from(len_cmp);

                    let start = out.len();
                    let dst_end = start.saturating_add(len_src as usize);
                    out.resize(dst_end, 0);
                    let written = miniz_oxide::inflate::decompress_slice_iter_to_slice(
                        &mut out[start..dst_end],
                        std::iter::once(&cmp_buf[..len_cmp as usize]),
                        true,
                        false,
                    )
                    .map_err(|err| VfsError::DecompressFailed {
                        block: block_idx,
                        message: format!("{err:?}"),
                    })?;
                    if written != len_src as usize {
                        return Err(VfsError::DecompressFailed {
                            block: block_idx,
                            message: format!("decompressed length {written} != expected {len_src}"),
                        });
                    }
                }

                if out.len() != hdr.length_uncompressed as usize {
                    return Err(VfsError::DecompressFailed {
                        block: hdr.blocks_count.saturating_sub(1),
                        message: format!(
                            "total decompressed length {} != header length {}",
                            out.len(),
                            hdr.length_uncompressed
                        ),
                    });
                }
                return Ok(out);
            }
        }
    }

    // Fallback for raw uncompressed files (e.g. .WAV/.OGG) stored inside a zipped VDF.
    let needed = u64::from(uncompressed_size);
    if needed > remaining {
        return Err(VfsError::Truncated {
            offset: offset as usize,
            needed: uncompressed_size as usize,
            remaining: remaining as usize,
        });
    }
    let mut raw = vec![0u8; uncompressed_size as usize];
    read_exact_at(file, path, offset, &mut raw)?;
    Ok(raw)
}

#[inline]
fn read_u32_le(bytes: &[u8], offset: usize) -> Result<u32, VfsError> {
    let end = offset.checked_add(4).ok_or(VfsError::Truncated {
        offset,
        needed: 4,
        remaining: 0,
    })?;
    let slice = bytes.get(offset..end).ok_or(VfsError::Truncated {
        offset,
        needed: 4,
        remaining: bytes.len().saturating_sub(offset),
    })?;
    let arr: [u8; 4] = slice.try_into().map_err(|_| VfsError::Truncated {
        offset,
        needed: 4,
        remaining: slice.len(),
    })?;
    Ok(u32::from_le_bytes(arr))
}

#[inline]
fn trim_catalog_name(raw: &[u8]) -> &[u8] {
    let mut end = raw.len();
    while end > 0 && (raw[end - 1].is_ascii_whitespace() || raw[end - 1] == 0) {
        end -= 1;
    }
    &raw[..end]
}

#[inline]
fn decode_latin1(bytes: &[u8]) -> String {
    bytes.iter().map(|&b| char::from(b)).collect()
}
