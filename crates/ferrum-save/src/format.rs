//! Versioned compressed savegame container (`FSAV`).

use std::collections::HashMap;
use std::path::Path;

use compact_str::CompactString;
use ferrum_core::GameVersion;
use ferrum_vm::VmSnapshot;
use serde::{Deserialize, Serialize};

use crate::error::SaveError;

/// Four-byte magic identifier for Ferrum save archives.
pub const FSAV_MAGIC: &[u8; 4] = b"FSAV";
/// Current save archive schema version.
pub const FSAV_SCHEMA_VERSION: u32 = 1;
/// Width of a camera thumbnail capture stored in save archives.
pub const THUMBNAIL_WIDTH: u32 = 256;
/// Height of a camera thumbnail capture stored in save archives.
pub const THUMBNAIL_HEIGHT: u32 = 144;

/// Human-readable savegame header metadata shown in the load/save menu.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SaveMetadata {
    pub title: String,
    pub world_name: CompactString,
    pub game_version: GameVersion,
    pub in_game_day: u32,
    pub in_game_hour: u32,
    pub in_game_minute: u32,
    pub play_time_secs: u64,
    /// Seconds elapsed since midnight for exact clock restoration.
    pub seconds_of_day: f32,
    /// In-game seconds per real simulation second.
    pub time_scale: f32,
    /// Wall-clock timestamp (Unix seconds) when the save was created.
    pub saved_at_unix_secs: u64,
    /// Saved hero world-space translation (meters).
    pub hero_position: [f32; 3],
    /// Saved hero yaw rotation (radians).
    pub hero_yaw: f32,
}

/// Complete in-memory representation of a savegame archive.
#[derive(Clone, Debug, Default)]
pub struct SaveArchive {
    pub metadata: SaveMetadata,
    pub thumbnail_rgba: Vec<u8>,
    pub vm_snapshot: VmSnapshot,
    pub luau_state: Vec<u8>,
    /// Serialized Bevy `DynamicWorld` bytes per visited world (e.g. `"WORLD.ZEN"`).
    pub worlds: HashMap<CompactString, Vec<u8>>,
}

/// Encodes a [`SaveArchive`] into compressed `FSAV` bytes.
///
/// Binary layout:
/// - 4-byte magic `FSAV`
/// - `u32` little-endian schema version
/// - `u32` little-endian uncompressed body length
/// - zlib-compressed body:
///   - RON metadata record
///   - thumbnail RGBA bytes
///   - RON `VmSnapshot`
///   - Luau state table bytes
///   - per-world `(world name, DynamicWorld RON bytes)` records in name order
pub fn encode_save_archive(archive: &SaveArchive) -> Result<Vec<u8>, SaveError> {
    let mut body = Vec::new();

    let metadata = ron::ser::to_string(&archive.metadata)
        .map_err(|err| SaveError::Serialize(format!("save metadata: {err}")))?;
    write_blob(&mut body, metadata.as_bytes())?;
    write_blob(&mut body, &archive.thumbnail_rgba)?;

    let vm = ron::ser::to_string(&archive.vm_snapshot)
        .map_err(|err| SaveError::Serialize(format!("vm snapshot: {err}")))?;
    write_blob(&mut body, vm.as_bytes())?;
    write_blob(&mut body, &archive.luau_state)?;

    let mut world_names: Vec<&CompactString> = archive.worlds.keys().collect();
    world_names.sort_unstable_by(|a, b| a.as_str().cmp(b.as_str()));
    let count = u32::try_from(world_names.len())
        .map_err(|_| SaveError::Serialize("too many worlds in save archive".into()))?;
    body.extend_from_slice(&count.to_le_bytes());
    for name in world_names {
        let bytes = archive
            .worlds
            .get(name)
            .ok_or_else(|| SaveError::Serialize("world disappeared during encoding".into()))?;
        write_blob(&mut body, name.as_bytes())?;
        write_blob(&mut body, bytes)?;
    }

    let raw_len = u32::try_from(body.len())
        .map_err(|_| SaveError::Serialize("save archive body exceeds 4 GiB".into()))?;
    let compressed = miniz_oxide::deflate::compress_to_vec_zlib(&body, 6);

    let mut out = Vec::with_capacity(12 + compressed.len());
    out.extend_from_slice(FSAV_MAGIC);
    out.extend_from_slice(&FSAV_SCHEMA_VERSION.to_le_bytes());
    out.extend_from_slice(&raw_len.to_le_bytes());
    out.extend_from_slice(&compressed);
    Ok(out)
}

/// Maximum allowed uncompressed save archive body (guards against inflate bombs).
const MAX_SAVE_BODY_BYTES: usize = 256 * 1024 * 1024;

/// Decodes compressed `FSAV` bytes into a [`SaveArchive`].
pub fn decode_save_archive(bytes: &[u8]) -> Result<SaveArchive, SaveError> {
    if bytes.len() < 12 || &bytes[..4] != FSAV_MAGIC {
        return Err(SaveError::InvalidMagic);
    }
    let version = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]);
    if version != FSAV_SCHEMA_VERSION {
        return Err(SaveError::UnsupportedSchema {
            found: version,
            expected: FSAV_SCHEMA_VERSION,
        });
    }
    let expected_len = u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]) as usize;
    if expected_len > MAX_SAVE_BODY_BYTES {
        return Err(SaveError::Corrupt(format!(
            "save body length {expected_len} exceeds maximum {MAX_SAVE_BODY_BYTES}"
        )));
    }
    let body = miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(&bytes[12..], expected_len)
        .map_err(|err| SaveError::Corrupt(format!("zlib inflate: {err:?}")))?;
    if body.len() != expected_len {
        return Err(SaveError::Corrupt(format!(
            "body length {} does not match header {expected_len}",
            body.len()
        )));
    }

    let mut cursor = BodyCursor::new(&body);
    let metadata_bytes = cursor.read_blob()?;
    let metadata: SaveMetadata = ron::de::from_bytes(metadata_bytes)
        .map_err(|err| SaveError::Serialize(format!("save metadata: {err}")))?;
    let thumbnail_rgba = cursor.read_blob()?.to_vec();
    let vm_bytes = cursor.read_blob()?;
    let vm_snapshot: VmSnapshot = ron::de::from_bytes(vm_bytes)
        .map_err(|err| SaveError::Serialize(format!("vm snapshot: {err}")))?;
    let luau_state = cursor.read_blob()?.to_vec();

    let world_count = cursor.read_u32()? as usize;
    let mut worlds = HashMap::with_capacity(world_count.min(64));
    for _ in 0..world_count {
        let name_bytes = cursor.read_blob()?;
        let name = std::str::from_utf8(name_bytes)
            .map_err(|err| SaveError::Corrupt(format!("world name is not UTF-8: {err}")))?;
        let world_bytes = cursor.read_blob()?.to_vec();
        worlds.insert(CompactString::new(name), world_bytes);
    }
    if cursor.remaining() != 0 {
        return Err(SaveError::Corrupt(format!(
            "{} trailing bytes after save body",
            cursor.remaining()
        )));
    }

    Ok(SaveArchive {
        metadata,
        thumbnail_rgba,
        vm_snapshot,
        luau_state,
        worlds,
    })
}

/// Writes a [`SaveArchive`] atomically to `path` (write temp file then rename).
pub fn write_save_file(path: &Path, archive: &SaveArchive) -> Result<(), SaveError> {
    let bytes = encode_save_archive(archive)?;
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }
    // Unique sibling temp path avoids collisions when two writes race for the same save.
    let tmp = path.with_extension(format!("fsav.tmp.{}", std::process::id()));
    {
        use std::io::Write;
        let mut file = std::fs::File::create(&tmp)?;
        file.write_all(&bytes)?;
        file.sync_all()?;
    }
    std::fs::rename(&tmp, path)?;
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
        && let Ok(dir) = std::fs::File::open(parent)
    {
        let _ = dir.sync_all();
    }
    Ok(())
}

/// Reads and decodes a [`SaveArchive`] from `path`.
pub fn read_save_file(path: &Path) -> Result<SaveArchive, SaveError> {
    let bytes = std::fs::read(path)?;
    decode_save_archive(&bytes)
}

fn write_blob(out: &mut Vec<u8>, bytes: &[u8]) -> Result<(), SaveError> {
    let len = u32::try_from(bytes.len())
        .map_err(|_| SaveError::Serialize("archive section exceeds 4 GiB".into()))?;
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(bytes);
    Ok(())
}

struct BodyCursor<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> BodyCursor<'a> {
    const fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    const fn remaining(&self) -> usize {
        self.data.len().saturating_sub(self.pos)
    }

    fn read_u32(&mut self) -> Result<u32, SaveError> {
        let end = self
            .pos
            .checked_add(4)
            .filter(|&end| end <= self.data.len())
            .ok_or_else(|| SaveError::Corrupt("truncated u32 in save body".into()))?;
        let b = &self.data[self.pos..end];
        self.pos = end;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn read_blob(&mut self) -> Result<&'a [u8], SaveError> {
        let len = self.read_u32()? as usize;
        let end = self
            .pos
            .checked_add(len)
            .filter(|&end| end <= self.data.len())
            .ok_or_else(|| SaveError::Corrupt("truncated section in save body".into()))?;
        let blob = &self.data[self.pos..end];
        self.pos = end;
        Ok(blob)
    }
}
