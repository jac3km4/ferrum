//! `.MMB` vertex-delta morph mesh decoder (faces, blinking, lip-sync, bows).

use bevy_asset::Asset;
use bevy_reflect::TypePath;
use compact_str::CompactString;
use ferrum_core::SourcePoint;
use glam::Vec3;

use crate::cursor::ByteCursor;
use crate::error::AssetError;
use crate::mesh::{StaticMeshAsset, decode_mrm_section_with_mapping};

const MMB_CHUNK_HEADER: u16 = 0xE020;
const MMB_CHUNK_ANIMATIONS: u16 = 0xE030;
const MMB_CHUNK_PROTO: u16 = 0xB100;
const MMB_CHUNK_MORPH: u16 = 0xB1FF;

/// Named morph animation inside a `.MMB` file.
#[derive(Clone, Debug)]
pub struct MorphAnimation {
    pub name: CompactString,
    pub layer: i32,
    pub blend_in: f32,
    pub hold: f32,
    pub blend_out: f32,
    pub speed: f32,
    pub flags: u8,
    pub frame_count: u32,
    pub affected_vertices: Vec<u32>,
    /// Row-major `[frame * affected_vertices.len() + i]` world-space vertex deltas in meters.
    pub deltas: Vec<Vec3>,
}

/// Decoded `.MMB` morphable mesh asset.
#[derive(Asset, TypePath, Clone, Debug, Default)]
pub struct MorphMeshAsset {
    pub name: CompactString,
    pub base_mesh: StaticMeshAsset,
    /// Shared neutral vertex positions (world space, RH meters) indexed by `affected_vertices`.
    pub morph_positions: Vec<Vec3>,
    /// Per-submesh mapping from wedge vertex index to shared `morph_positions` index.
    pub submesh_pos_indices: Vec<Vec<u32>>,
    pub animations: Vec<MorphAnimation>,
}

/// Decodes a `.MMB` morph mesh file.
pub fn decode_mmb(bytes: &[u8]) -> Result<MorphMeshAsset, AssetError> {
    let mut c = ByteCursor::new(bytes);
    let mut asset = MorphMeshAsset::default();
    let mut saw_proto = false;

    while c.remaining() >= 6 {
        let chunk_type = c.read_u16()?;
        let chunk_size = c.read_u32()? as usize;
        let payload_start = c.pos();
        let chunk_end =
            payload_start
                .checked_add(chunk_size)
                .ok_or_else(|| AssetError::Malformed {
                    format: "MMB",
                    offset: payload_start,
                    message: "chunk size overflow".into(),
                })?;
        if chunk_end > c.len() {
            return Err(AssetError::Malformed {
                format: "MMB",
                offset: payload_start,
                message: format!(
                    "chunk 0x{chunk_type:04X} size {chunk_size} exceeds file length {}",
                    c.len()
                ),
            });
        }

        match chunk_type {
            MMB_CHUNK_HEADER => {
                let _version = c.read_u32()?;
                let name = c.read_zen_line(true)?;
                asset.name = CompactString::from(String::from_utf8_lossy(name).as_ref());
            }
            MMB_CHUNK_PROTO => {
                let section = c.read_bytes(chunk_size)?;
                let raw = decode_mrm_section_with_mapping(section)?;
                asset.base_mesh = raw.mesh;
                asset.morph_positions = raw.shared_positions;
                asset.submesh_pos_indices = raw.submesh_pos_indices;
                saw_proto = true;
            }
            MMB_CHUNK_MORPH => {
                let count = asset.morph_positions.len();
                let _ = c.guarded_capacity(count, 12)?;
                for pos in &mut asset.morph_positions {
                    let x = c.read_f32()?;
                    let y = c.read_f32()?;
                    let z = c.read_f32()?;
                    *pos = SourcePoint([x, y, z]).to_world();
                }
            }
            MMB_CHUNK_ANIMATIONS => {
                let anim_count = usize::from(c.read_u16()?);
                asset.animations.reserve(anim_count);
                for _ in 0..anim_count {
                    let raw_name = c.read_zen_line(false)?;
                    let name = CompactString::from(String::from_utf8_lossy(raw_name).as_ref());
                    let blend_in = c.read_f32()?;
                    let blend_out = c.read_f32()?;
                    let hold = c.read_f32()?;
                    let layer = c.read_i32()?;
                    let speed = c.read_f32()?;
                    let flags = c.read_u8()?;
                    let vertex_count = c.read_u32()? as usize;
                    let frame_count = c.read_u32()?;

                    let _ = c.guarded_capacity(vertex_count, 4)?;
                    let mut affected_vertices = Vec::with_capacity(vertex_count);
                    for _ in 0..vertex_count {
                        affected_vertices.push(c.read_u32()?);
                    }

                    let sample_count =
                        vertex_count
                            .checked_mul(frame_count as usize)
                            .ok_or_else(|| AssetError::Malformed {
                                format: "MMB",
                                offset: c.pos(),
                                message: "morph sample count overflow".into(),
                            })?;
                    let _ = c.guarded_capacity(sample_count, 12)?;
                    let mut deltas = Vec::with_capacity(sample_count);
                    for _ in 0..sample_count {
                        let dx = c.read_f32()?;
                        let dy = c.read_f32()?;
                        let dz = c.read_f32()?;
                        deltas.push(SourcePoint([dx, dy, dz]).to_world());
                    }

                    asset.animations.push(MorphAnimation {
                        name,
                        layer,
                        blend_in,
                        hold,
                        blend_out,
                        speed,
                        flags,
                        frame_count,
                        affected_vertices,
                        deltas,
                    });
                }
            }
            _ => {}
        }

        c.seek(chunk_end)?;
    }

    if c.remaining() > 0 {
        return Err(AssetError::Malformed {
            format: "MMB",
            offset: c.pos(),
            message: format!("truncated trailing chunk header ({} bytes)", c.remaining()),
        });
    }

    if !saw_proto {
        return Err(AssetError::Malformed {
            format: "MMB",
            offset: 0,
            message: "missing 0xB100 base MRM chunk".into(),
        });
    }

    Ok(asset)
}
