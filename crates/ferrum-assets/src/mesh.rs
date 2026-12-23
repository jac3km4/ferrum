//! `.MSH` & `.MRM` static/multi-resolution mesh and material descriptors.

use std::collections::HashMap;

use bevy_asset::Asset;
use bevy_reflect::TypePath;
use compact_str::CompactString;
use ferrum_core::{
    GameVersion, MaterialGroup, SectorId, SourceAabb, SourceDir, SourcePoint, WorldAabb,
};
use glam::{Vec2, Vec3};

use crate::archive::{ArchiveReader, open_archive};
use crate::cursor::ByteCursor;
use crate::error::{AssetError, CursorError};

const MATERIAL_VERSION_G1: u16 = 17408;

const MESH_VERSION_G2: u16 = 265;
const MESH_CHUNK_MARKER: u16 = 0xB000;
const MESH_CHUNK_BBOX: u16 = 0xB010;
const MESH_CHUNK_MATERIAL: u16 = 0xB020;
const MESH_CHUNK_VERTICES: u16 = 0xB030;
const MESH_CHUNK_FEATURES: u16 = 0xB040;
const MESH_CHUNK_POLYGONS: u16 = 0xB050;
const MESH_CHUNK_END: u16 = 0xB060;

const MRM_CHUNK_MESH: u16 = 0xB100;
const MRM_CHUNK_END: u16 = 0xB1FF;
const MRM_VERSION_G2: u16 = 0x905;
const MRM_VERSION_G2_OTHER: u16 = 0x805;

/// Material alpha blending mode decoded from source material chunks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum AlphaFunc {
    #[default]
    Solid,
    AlphaTest,
    Transparent,
    Additive,
    Multiply,
    Multiply2,
}

/// Normalized material descriptor decoupled from rendering backend details.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MaterialDesc {
    pub name: CompactString,
    pub group: MaterialGroup,
    pub color: [u8; 4],
    pub texture: CompactString,
    pub texture_anim_fps: f32,
    pub uv_scroll: Vec2,
    pub alpha_func: AlphaFunc,
    pub disable_collision: bool,
    pub sector_name: Option<CompactString>,
}

/// One material-grouped renderable submesh already converted to world space (RH meters, CCW).
#[derive(Clone, Debug, Default)]
pub struct SubMeshData {
    pub material: MaterialDesc,
    pub positions: Vec<Vec3>,
    pub normals: Vec<Vec3>,
    pub uvs: Vec2List,
    pub colors: Vec<[f32; 4]>,
    pub indices: Vec<u32>,
}

/// Compact alias for UV coordinate buffers.
pub type Vec2List = Vec<Vec2>;

/// Per-triangle collision metadata preserved for footsteps and BSP sector queries.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CollisionTriangleMeta {
    pub material: MaterialGroup,
    pub sector: Option<SectorId>,
}

/// Collision triangle soup split cleanly into solid landscape and water surfaces.
#[derive(Clone, Debug, Default)]
pub struct CollisionMeshData {
    pub landscape_vertices: Vec<Vec3>,
    pub landscape_indices: Vec<[u32; 3]>,
    pub landscape_meta: Vec<CollisionTriangleMeta>,
    pub water_vertices: Vec<Vec3>,
    pub water_indices: Vec<[u32; 3]>,
}

/// Decoded static mesh asset (`.MSH` or `.MRM`).
#[derive(Asset, TypePath, Clone, Debug, Default)]
pub struct StaticMeshAsset {
    pub bounds: WorldAabb,
    pub submeshes: Vec<SubMeshData>,
    pub collision: CollisionMeshData,
}

/// One spatial chunk of a static world mesh, with positions rebased around [`center`](Self::center)
/// so transparent/water draw sorting has accurate per-chunk sort keys.
#[derive(Clone, Debug)]
pub struct StaticMeshChunk {
    pub center: Vec3,
    pub submesh: SubMeshData,
}

/// Splits a decoded static mesh into spatial chunks of roughly `chunk_size` meters so the
/// renderer can frustum-cull and shadow-cull every chunk independently. Chunk positions are
/// rebased around their AABB center so each chunk entity can carry a real translation.
#[must_use]
pub fn chunk_static_mesh(mesh: &StaticMeshAsset, chunk_size: f32) -> Vec<StaticMeshChunk> {
    use std::collections::{BTreeMap, HashMap};

    let size = chunk_size.max(1.0);
    let mut out = Vec::new();
    for sub in &mesh.submeshes {
        if sub.indices.len() < 3 || sub.positions.is_empty() {
            continue;
        }
        let mut buckets: BTreeMap<(i32, i32), Vec<u32>> = BTreeMap::new();
        for tri in sub.indices.as_chunks::<3>().0 {
            let mut centroid = Vec3::ZERO;
            let mut valid = true;
            for &idx in tri {
                let Some(pos) = sub.positions.get(idx as usize) else {
                    valid = false;
                    break;
                };
                centroid += *pos;
            }
            if !valid {
                continue;
            }
            centroid /= 3.0;
            let key = (
                (centroid.x / size).floor() as i32,
                (centroid.z / size).floor() as i32,
            );
            buckets.entry(key).or_default().extend_from_slice(tri);
        }
        for tri_indices in buckets.into_values() {
            let mut remap: HashMap<u32, u32> = HashMap::new();
            let mut positions = Vec::new();
            let mut normals = Vec::new();
            let mut uvs = Vec::new();
            let mut colors = Vec::new();
            let mut indices = Vec::with_capacity(tri_indices.len());
            for old in tri_indices {
                let new = *remap.entry(old).or_insert_with(|| {
                    let idx = positions.len() as u32;
                    let old_idx = old as usize;
                    positions.push(sub.positions[old_idx]);
                    normals.push(sub.normals.get(old_idx).copied().unwrap_or(Vec3::ZERO));
                    uvs.push(sub.uvs.get(old_idx).copied().unwrap_or(Vec2::ZERO));
                    colors.push(sub.colors.get(old_idx).copied().unwrap_or([1.0; 4]));
                    idx
                });
                indices.push(new);
            }
            let mut min = Vec3::splat(f32::INFINITY);
            let mut max = Vec3::splat(f32::NEG_INFINITY);
            for pos in &positions {
                min = min.min(*pos);
                max = max.max(*pos);
            }
            let center = if positions.is_empty() {
                Vec3::ZERO
            } else {
                (min + max) * 0.5
            };
            if center != Vec3::ZERO {
                for pos in &mut positions {
                    *pos -= center;
                }
            }
            out.push(StaticMeshChunk {
                center,
                submesh: SubMeshData {
                    material: sub.material.clone(),
                    positions,
                    normals,
                    uvs,
                    colors,
                    indices,
                },
            });
        }
    }
    out
}

/// Decodes a single `zCMaterial` entry (prefixed by its name string) from an archive reader.
pub fn decode_material(reader: &mut impl ArchiveReader) -> Result<MaterialDesc, AssetError> {
    let _outer_name = reader.read_string()?;
    let obj = reader
        .read_object_begin()?
        .ok_or_else(|| AssetError::Malformed {
            format: "zCMaterial",
            offset: 0,
            message: "expected zCMaterial object begin".into(),
        })?;
    if obj.class_name != "zCMaterial" {
        return Err(AssetError::Malformed {
            format: "zCMaterial",
            offset: 0,
            message: format!("expected class zCMaterial, got '{}'", obj.class_name),
        });
    }

    let is_g1 = obj.version == MATERIAL_VERSION_G1;
    let name = reader.read_string()?;
    let group_raw = reader.read_enum()?;
    let group = map_material_group(group_raw);
    let color = reader.read_color()?;
    let _smooth_angle = reader.read_f32()?;
    let texture = reader.read_string()?;
    let _tex_scale = reader.read_string()?;
    let texture_anim_fps = reader.read_f32()?;
    let _tex_anim_map_mode = reader.read_enum()?;
    let tex_anim_map_dir = reader.read_string()?;
    let uv_scroll = parse_vec2_str(&tex_anim_map_dir);
    let disable_collision = reader.read_bool()?;
    let _disable_lightmap = reader.read_bool()?;
    let _dont_collapse = reader.read_bool()?;
    let _detail_object = reader.read_string()?;

    let alpha_raw = if is_g1 {
        0u32
    } else {
        let _detail_scale = reader.read_f32()?;
        let _force_occluder = reader.read_bool()?;
        let _env_map = reader.read_bool()?;
        let _env_map_strength = reader.read_f32()?;
        let _wave_mode = reader.read_enum()?;
        let _wave_speed = reader.read_enum()?;
        let _wave_max_amp = reader.read_f32()?;
        let _wave_grid_size = reader.read_f32()?;
        let _ignore_sun = reader.read_bool()?;
        reader.read_enum()?
    };

    let _default_mapping = reader.read_vec2()?;

    if reader.read_object_end().is_err() {
        reader.skip_object()?;
    }

    let alpha_func = map_alpha_func(alpha_raw, color[3]);
    let sector_name = parse_sector_name(&name);

    Ok(MaterialDesc {
        name: CompactString::from(name),
        group,
        color,
        texture: CompactString::from(texture),
        texture_anim_fps,
        uv_scroll,
        alpha_func,
        disable_collision,
        sector_name,
    })
}

/// Decodes a `.MSH` binary mesh into world space (RH meters, CCW winding).
pub fn decode_msh(bytes: &[u8], version: GameVersion) -> Result<StaticMeshAsset, AssetError> {
    let mut cursor = ByteCursor::new(bytes);
    decode_msh_from_cursor(&mut cursor, None, None, version == GameVersion::Gothic2)
}

/// Scans past a `.MSH` chunk sequence until `0xB060` (`END`) without decoding geometry.
pub(crate) fn skip_msh_chunks(cursor: &mut ByteCursor<'_>) -> Result<(), AssetError> {
    while cursor.remaining() >= 6 {
        let chunk_type = cursor.read_u16()?;
        let chunk_size = cursor.read_u32()? as usize;
        let payload_start = cursor.pos();
        let chunk_end =
            payload_start
                .checked_add(chunk_size)
                .ok_or(CursorError::UnexpectedEof {
                    offset: payload_start,
                    needed: chunk_size,
                    remaining: cursor.remaining(),
                })?;
        if chunk_end > cursor.len() {
            return Err(CursorError::UnexpectedEof {
                offset: payload_start,
                needed: chunk_size,
                remaining: cursor.remaining(),
            }
            .into());
        }
        cursor.seek(chunk_end)?;
        if chunk_type == MESH_CHUNK_END {
            return Ok(());
        }
    }
    Err(AssetError::Malformed {
        format: "MSH",
        offset: cursor.pos(),
        message: "missing 0xB060 mesh end chunk".into(),
    })
}

#[derive(Clone, Copy)]
struct MeshFeature {
    uv: Vec2,
    color: [f32; 4],
    normal: Vec3,
}

struct RawPolygon {
    material: u16,
    sector_index: i16,
    skip_render: bool,
    index_offset: usize,
    index_count: u8,
}

/// Decodes a `.MSH` stream starting at `cursor.pos()`, optionally filtering by BSP `leaf_polygons`.
pub(crate) fn decode_msh_from_cursor(
    cursor: &mut ByteCursor<'_>,
    leaf_polygons: Option<&[u32]>,
    sector_lookup: Option<&HashMap<CompactString, SectorId>>,
    force_wide_indices: bool,
) -> Result<StaticMeshAsset, AssetError> {
    let mut mesh_version: u16 = 9;
    let mut bounds = WorldAabb::default();
    let mut materials: Vec<MaterialDesc> = Vec::new();
    let mut vertices: Vec<Vec3> = Vec::new();
    let mut features: Vec<MeshFeature> = Vec::new();
    let mut polygons: Vec<RawPolygon> = Vec::new();
    let mut poly_vertex_indices: Vec<u32> = Vec::new();
    let mut poly_feature_indices: Vec<u32> = Vec::new();
    let mut saw_end = false;

    while cursor.remaining() > 0 {
        let chunk_type = cursor.read_u16()?;
        let chunk_size = cursor.read_u32()? as usize;
        let payload_start = cursor.pos();
        let chunk_end =
            payload_start
                .checked_add(chunk_size)
                .ok_or(CursorError::UnexpectedEof {
                    offset: payload_start,
                    needed: chunk_size,
                    remaining: cursor.remaining(),
                })?;
        if chunk_end > cursor.len() {
            return Err(CursorError::UnexpectedEof {
                offset: payload_start,
                needed: chunk_size,
                remaining: cursor.remaining(),
            }
            .into());
        }

        let chunk_slice = cursor.read_bytes(chunk_size)?;
        let mut chunk_cur = ByteCursor::new(chunk_slice);

        match chunk_type {
            MESH_CHUNK_MARKER => {
                mesh_version = chunk_cur.read_u16()?;
            }
            MESH_CHUNK_BBOX => {
                let min = SourcePoint([
                    chunk_cur.read_f32()?,
                    chunk_cur.read_f32()?,
                    chunk_cur.read_f32()?,
                ]);
                let max = SourcePoint([
                    chunk_cur.read_f32()?,
                    chunk_cur.read_f32()?,
                    chunk_cur.read_f32()?,
                ]);
                bounds = SourceAabb { min, max }.to_world();
            }
            MESH_CHUNK_MATERIAL => {
                let mut mat_ar = open_archive(chunk_slice)?;
                let mat_count = mat_ar.read_embedded_u32()? as usize;
                let remaining = chunk_slice.len().saturating_sub(mat_ar.cursor_pos());
                if mat_count.checked_mul(16).is_none_or(|n| n > remaining) {
                    return Err(CursorError::InvalidCount {
                        offset: payload_start + mat_ar.cursor_pos(),
                        count: mat_count,
                        min_item_size: 16,
                    }
                    .into());
                }
                materials = Vec::with_capacity(mat_count);
                for _ in 0..mat_count {
                    materials.push(decode_material(&mut mat_ar)?);
                }
                if mesh_version == MESH_VERSION_G2 && mat_ar.cursor_pos() < chunk_slice.len() {
                    let alpha_test = mat_ar.read_embedded_u8()? != 0;
                    if alpha_test {
                        for mat in &mut materials {
                            if mat.alpha_func == AlphaFunc::Solid {
                                mat.alpha_func = AlphaFunc::AlphaTest;
                            }
                        }
                    }
                }
            }
            MESH_CHUNK_VERTICES => {
                let count = chunk_cur.read_u32()? as usize;
                let cap = chunk_cur.guarded_capacity(count, 12)?;
                vertices = Vec::with_capacity(cap);
                for _ in 0..count {
                    let x = chunk_cur.read_f32()?;
                    let y = chunk_cur.read_f32()?;
                    let z = chunk_cur.read_f32()?;
                    vertices.push(SourcePoint([x, y, z]).to_world());
                }
            }
            MESH_CHUNK_FEATURES => {
                let count = chunk_cur.read_u32()? as usize;
                let cap = chunk_cur.guarded_capacity(count, 24)?;
                features = Vec::with_capacity(cap);
                for _ in 0..count {
                    let tex_u = chunk_cur.read_f32()?;
                    let tex_v = chunk_cur.read_f32()?;
                    let [b, g, r, a] = chunk_cur.read_array::<4>()?;
                    let nx = chunk_cur.read_f32()?;
                    let ny = chunk_cur.read_f32()?;
                    let nz = chunk_cur.read_f32()?;
                    features.push(MeshFeature {
                        uv: Vec2::new(tex_u, tex_v),
                        color: [
                            f32::from(r) / 255.0,
                            f32::from(g) / 255.0,
                            f32::from(b) / 255.0,
                            f32::from(a) / 255.0,
                        ],
                        normal: SourceDir([nx, ny, nz]).to_world_normalized(),
                    });
                }
            }
            MESH_CHUNK_POLYGONS => {
                let poly_count = chunk_cur.read_u32()? as usize;
                let cap = chunk_cur.guarded_capacity(poly_count, 24)?;
                polygons = Vec::with_capacity(cap);
                let wide_indices = (mesh_version == MESH_VERSION_G2) || force_wide_indices;

                for _ in 0..poly_count {
                    let material = chunk_cur.read_u16()?;
                    let _lightmap = chunk_cur.read_i16()?;
                    chunk_cur.skip(16)?; // plane_distance + plane_normal

                    let (is_portal, is_outdoor, is_ghost_occluder, sector_index) =
                        if mesh_version == MESH_VERSION_G2 {
                            let flags = chunk_cur.read_u8()?;
                            let sector = chunk_cur.read_i16()?;
                            (
                                flags & 0b0000_0011,
                                (flags & 0b0010_0000) != 0,
                                (flags & 0b0100_0000) != 0,
                                sector,
                            )
                        } else {
                            let flags1 = chunk_cur.read_u8()?;
                            let _flags2 = chunk_cur.read_u8()?;
                            let sector = chunk_cur.read_i16()?;
                            (
                                flags1 & 0b0000_0011,
                                (flags1 & 0b0010_0000) != 0,
                                (flags1 & 0b0100_0000) != 0,
                                sector,
                            )
                        };

                    let vertex_count = chunk_cur.read_u8()?;
                    let index_offset = poly_vertex_indices.len();
                    let pair_size = if wide_indices { 8 } else { 6 };
                    let _ = chunk_cur.guarded_capacity(usize::from(vertex_count), pair_size)?;

                    for _ in 0..vertex_count {
                        let vi = if wide_indices {
                            chunk_cur.read_u32()?
                        } else {
                            u32::from(chunk_cur.read_u16()?)
                        };
                        let fi = chunk_cur.read_u32()?;
                        poly_vertex_indices.push(vi);
                        poly_feature_indices.push(fi);
                    }

                    polygons.push(RawPolygon {
                        material,
                        sector_index,
                        skip_render: vertex_count < 3
                            || is_portal != 0
                            || is_ghost_occluder
                            || is_outdoor,
                        index_offset,
                        index_count: vertex_count,
                    });
                }
            }
            MESH_CHUNK_END => {
                saw_end = true;
                break;
            }
            _ => {}
        }
    }

    if !saw_end {
        return Err(AssetError::Malformed {
            format: "MSH",
            offset: cursor.pos(),
            message: "truncated MSH: missing 0xB060 end chunk".into(),
        });
    }

    // Build material-grouped submeshes + collision soup.
    let mut submeshes: Vec<SubMeshData> = materials
        .iter()
        .cloned()
        .map(|material| SubMeshData {
            material,
            ..SubMeshData::default()
        })
        .collect();
    let mut vert_maps: Vec<HashMap<(u32, u32), u32>> = vec![HashMap::new(); submeshes.len()];
    let mut collision = CollisionMeshData::default();
    let mut land_vert_map: HashMap<u32, u32> = HashMap::new();
    let mut water_vert_map: HashMap<u32, u32> = HashMap::new();

    for (poly_idx, poly) in polygons.iter().enumerate() {
        if let Some(leaf_list) = leaf_polygons
            && leaf_list.binary_search(&(poly_idx as u32)).is_err()
        {
            continue;
        }
        if poly.skip_render {
            continue;
        }

        let mat_idx = usize::from(poly.material);
        let Some(sub) = submeshes.get_mut(mat_idx) else {
            return Err(AssetError::Malformed {
                format: "MSH",
                offset: 0,
                message: format!(
                    "polygon {poly_idx} material index {mat_idx} out of bounds (len {})",
                    materials.len()
                ),
            });
        };
        let vmap = &mut vert_maps[mat_idx];
        let mat = &materials[mat_idx];

        let root_off = poly.index_offset;
        let count = usize::from(poly.index_count);

        // Validate indices up front.
        for k in 0..count {
            let vi = poly_vertex_indices[root_off + k] as usize;
            let fi = poly_feature_indices[root_off + k] as usize;
            if vi >= vertices.len() || fi >= features.len() {
                return Err(AssetError::Malformed {
                    format: "MSH",
                    offset: 0,
                    message: format!(
                        "polygon {poly_idx} vertex/feature index ({vi}, {fi}) out of bounds"
                    ),
                });
            }
        }

        let sector_id = resolve_polygon_sector(poly.sector_index, mat, sector_lookup);

        // Fan-triangulate (0, k, k+1) preserving source order; Z-reflection already maps
        // ZenGin LH front faces into RH CCW winding matching the reflected normals.
        for k in 1..(count - 1) {
            let tri = [0u32, k as u32, (k + 1) as u32];

            for &local in &tri {
                let vi = poly_vertex_indices[root_off + local as usize];
                let fi = poly_feature_indices[root_off + local as usize];
                let out_idx = *vmap.entry((vi, fi)).or_insert_with(|| {
                    let next = sub.positions.len() as u32;
                    let feat = features[fi as usize];
                    sub.positions.push(vertices[vi as usize]);
                    sub.normals.push(feat.normal);
                    sub.uvs.push(feat.uv);
                    sub.colors.push(feat.color);
                    next
                });
                sub.indices.push(out_idx);
            }

            if !mat.disable_collision {
                let mut col_tri = [0u32; 3];
                if mat.group == MaterialGroup::Water {
                    for (slot, &local) in col_tri.iter_mut().zip(&tri) {
                        let vi = poly_vertex_indices[root_off + local as usize];
                        *slot = *water_vert_map.entry(vi).or_insert_with(|| {
                            let next = collision.water_vertices.len() as u32;
                            collision.water_vertices.push(vertices[vi as usize]);
                            next
                        });
                    }
                    collision.water_indices.push(col_tri);
                } else {
                    for (slot, &local) in col_tri.iter_mut().zip(&tri) {
                        let vi = poly_vertex_indices[root_off + local as usize];
                        *slot = *land_vert_map.entry(vi).or_insert_with(|| {
                            let next = collision.landscape_vertices.len() as u32;
                            collision.landscape_vertices.push(vertices[vi as usize]);
                            next
                        });
                    }
                    collision.landscape_indices.push(col_tri);
                    collision.landscape_meta.push(CollisionTriangleMeta {
                        material: mat.group,
                        sector: sector_id,
                    });
                }
            }
        }
    }

    submeshes.retain(|s| !s.indices.is_empty());

    Ok(StaticMeshAsset {
        bounds,
        submeshes,
        collision,
    })
}

/// Decodes a `.MRM` multi-resolution mesh into world space (RH meters, CCW winding).
pub fn decode_mrm(bytes: &[u8]) -> Result<StaticMeshAsset, AssetError> {
    let mut cursor = ByteCursor::new(bytes);
    let mut decoded: Option<StaticMeshAsset> = None;
    let mut saw_end = false;

    while cursor.remaining() > 0 {
        let chunk_type = cursor.read_u16()?;
        let chunk_size = cursor.read_u32()? as usize;
        let payload_start = cursor.pos();
        let chunk_end =
            payload_start
                .checked_add(chunk_size)
                .ok_or(CursorError::UnexpectedEof {
                    offset: payload_start,
                    needed: chunk_size,
                    remaining: cursor.remaining(),
                })?;
        if chunk_end > cursor.len() {
            return Err(CursorError::UnexpectedEof {
                offset: payload_start,
                needed: chunk_size,
                remaining: cursor.remaining(),
            }
            .into());
        }

        let chunk_slice = cursor.read_bytes(chunk_size)?;
        match chunk_type {
            MRM_CHUNK_MESH => {
                decoded = Some(decode_mrm_section(chunk_slice)?);
            }
            MRM_CHUNK_END => {
                saw_end = true;
                break;
            }
            _ => {}
        }
    }

    if !saw_end {
        return Err(AssetError::Malformed {
            format: "MRM",
            offset: cursor.pos(),
            message: "truncated MRM: missing 0xB1FF end chunk".into(),
        });
    }

    decoded.ok_or(AssetError::Malformed {
        format: "MRM",
        offset: 0,
        message: "MRM missing 0xB100 mesh chunk".into(),
    })
}

#[derive(Clone, Copy)]
struct SubMeshRange {
    triangles_off: usize,
    triangles_count: usize,
    wedges_off: usize,
    wedges_count: usize,
}

/// Decoded `.MRM` section together with shared vertex positions and per-submesh wedge->vertex mapping.
pub(crate) struct RawMrmSection {
    pub mesh: StaticMeshAsset,
    pub shared_positions: Vec<Vec3>,
    pub submesh_pos_indices: Vec<Vec<u32>>,
}

/// Decodes the inner payload of an `.MRM` `0xB100` section (reused by `.MDM` and `.MMB`).
pub(crate) fn decode_mrm_section(section: &[u8]) -> Result<StaticMeshAsset, AssetError> {
    Ok(decode_mrm_section_with_mapping(section)?.mesh)
}

/// Decodes an `.MRM` `0xB100` section while retaining shared vertex positions and wedge-to-position indices.
pub(crate) fn decode_mrm_section_with_mapping(section: &[u8]) -> Result<RawMrmSection, AssetError> {
    let mut c = ByteCursor::new(section);
    let version = c.read_u16()?;
    let content_size = c.read_u32()? as usize;
    let content_offset = c.pos();
    let content_slice = c.read_bytes(content_size)?;

    let submesh_count = usize::from(c.read_u8()?);
    let vertices_off = c.read_u32()? as usize;
    let vertices_count = c.read_u32()? as usize;
    let _normals_off = c.read_u32()? as usize;
    let _normals_count = c.read_u32()? as usize;

    let _ = c.guarded_capacity(submesh_count, 80)?;
    let mut ranges = Vec::with_capacity(submesh_count);
    for _ in 0..submesh_count {
        let triangles_off = c.read_u32()? as usize;
        let triangles_count = c.read_u32()? as usize;
        let wedges_off = c.read_u32()? as usize;
        let wedges_count = c.read_u32()? as usize;
        // Skip remaining 8 (offset, count) pairs (colors, planes, wedge_map, updates, edges...).
        c.skip(8 * 8)?;
        ranges.push(SubMeshRange {
            triangles_off,
            triangles_count,
            wedges_off,
            wedges_count,
        });
    }

    let mat_archive_start = c.pos();
    let mut mat_ar = open_archive(&section[mat_archive_start..])?;
    let mut materials = Vec::with_capacity(submesh_count);
    for _ in 0..submesh_count {
        materials.push(decode_material(&mut mat_ar)?);
    }
    let after_mats = mat_archive_start + mat_ar.cursor_pos();
    c.seek(after_mats)?;

    if version == MRM_VERSION_G2 || version == MRM_VERSION_G2_OTHER {
        let alpha_test = c.read_u8()? != 0;
        if alpha_test {
            for mat in &mut materials {
                if mat.alpha_func == AlphaFunc::Solid {
                    mat.alpha_func = AlphaFunc::AlphaTest;
                }
            }
        }
    }

    let min = SourcePoint([c.read_f32()?, c.read_f32()?, c.read_f32()?]);
    let max = SourcePoint([c.read_f32()?, c.read_f32()?, c.read_f32()?]);
    let bounds = SourceAabb { min, max }.to_world();

    // Decode shared vertex positions from content_slice.
    let mut pos_cur = ByteCursor::new(content_slice);
    pos_cur.seek(vertices_off)?;
    let pos_cap = pos_cur.guarded_capacity(vertices_count, 12)?;
    let mut shared_positions = Vec::with_capacity(pos_cap);
    for _ in 0..vertices_count {
        let x = pos_cur.read_f32()?;
        let y = pos_cur.read_f32()?;
        let z = pos_cur.read_f32()?;
        shared_positions.push(SourcePoint([x, y, z]).to_world());
    }

    let mut submeshes = Vec::with_capacity(submesh_count);
    let mut submesh_pos_indices = Vec::with_capacity(submesh_count);
    let mut collision = CollisionMeshData::default();
    let mut land_vert_map: HashMap<u32, u32> = HashMap::new();
    let mut water_vert_map: HashMap<u32, u32> = HashMap::new();

    for (range, mat) in ranges.into_iter().zip(materials) {
        let mut w_cur = ByteCursor::new(content_slice);
        w_cur.seek(range.wedges_off)?;
        let w_cap = w_cur.guarded_capacity(range.wedges_count, 24)?;

        let mut positions = Vec::with_capacity(w_cap);
        let mut normals = Vec::with_capacity(w_cap);
        let mut uvs = Vec::with_capacity(w_cap);
        let mut colors = Vec::with_capacity(w_cap);
        let mut wedge_pos_indices = Vec::with_capacity(w_cap);

        for _ in 0..range.wedges_count {
            let nx = w_cur.read_f32()?;
            let ny = w_cur.read_f32()?;
            let nz = w_cur.read_f32()?;
            let u = w_cur.read_f32()?;
            let v = w_cur.read_f32()?;
            let pos_idx = usize::from(w_cur.read_u16()?);
            let _pad = w_cur.read_u16()?;

            let Some(&world_pos) = shared_positions.get(pos_idx) else {
                return Err(AssetError::Malformed {
                    format: "MRM",
                    offset: content_offset + range.wedges_off,
                    message: format!(
                        "wedge position index {pos_idx} out of bounds (len {})",
                        shared_positions.len()
                    ),
                });
            };
            positions.push(world_pos);
            normals.push(SourceDir([nx, ny, nz]).to_world_normalized());
            uvs.push(Vec2::new(u, v));
            colors.push([1.0, 1.0, 1.0, 1.0]);
            wedge_pos_indices.push(pos_idx as u32);
        }

        let mut t_cur = ByteCursor::new(content_slice);
        t_cur.seek(range.triangles_off)?;
        let t_cap = t_cur.guarded_capacity(range.triangles_count, 6)?;
        let mut indices = Vec::with_capacity(t_cap * 3);

        for _ in 0..range.triangles_count {
            let w0 = u32::from(t_cur.read_u16()?);
            let w1 = u32::from(t_cur.read_u16()?);
            let w2 = u32::from(t_cur.read_u16()?);
            if w0 as usize >= range.wedges_count
                || w1 as usize >= range.wedges_count
                || w2 as usize >= range.wedges_count
            {
                return Err(AssetError::Malformed {
                    format: "MRM",
                    offset: content_offset + range.triangles_off,
                    message: format!(
                        "triangle wedge index ({w0}, {w1}, {w2}) out of bounds (len {})",
                        range.wedges_count
                    ),
                });
            }

            let tri = [w0, w1, w2];
            indices.extend_from_slice(&tri);

            if !mat.disable_collision {
                let mut col_tri = [0u32; 3];
                if mat.group == MaterialGroup::Water {
                    for (slot, &w_idx) in col_tri.iter_mut().zip(&tri) {
                        let vi = wedge_pos_indices[w_idx as usize];
                        *slot = *water_vert_map.entry(vi).or_insert_with(|| {
                            let next = collision.water_vertices.len() as u32;
                            collision.water_vertices.push(shared_positions[vi as usize]);
                            next
                        });
                    }
                    collision.water_indices.push(col_tri);
                } else {
                    for (slot, &w_idx) in col_tri.iter_mut().zip(&tri) {
                        let vi = wedge_pos_indices[w_idx as usize];
                        *slot = *land_vert_map.entry(vi).or_insert_with(|| {
                            let next = collision.landscape_vertices.len() as u32;
                            collision
                                .landscape_vertices
                                .push(shared_positions[vi as usize]);
                            next
                        });
                    }
                    collision.landscape_indices.push(col_tri);
                    collision.landscape_meta.push(CollisionTriangleMeta {
                        material: mat.group,
                        sector: None,
                    });
                }
            }
        }

        if !indices.is_empty() {
            submeshes.push(SubMeshData {
                material: mat,
                positions,
                normals,
                uvs,
                colors,
                indices,
            });
            submesh_pos_indices.push(wedge_pos_indices);
        }
    }

    Ok(RawMrmSection {
        mesh: StaticMeshAsset {
            bounds,
            submeshes,
            collision,
        },
        shared_positions,
        submesh_pos_indices,
    })
}

fn map_material_group(raw: u32) -> MaterialGroup {
    match raw {
        1 => MaterialGroup::Metal,
        2 => MaterialGroup::Stone,
        3 => MaterialGroup::Wood,
        4 => MaterialGroup::Earth,
        5 => MaterialGroup::Water,
        6 => MaterialGroup::Snow,
        _ => MaterialGroup::Undefined,
    }
}

fn map_alpha_func(raw: u32, alpha_byte: u8) -> AlphaFunc {
    match raw {
        2 => AlphaFunc::Transparent,
        3 | 4 => AlphaFunc::Additive,
        5 => AlphaFunc::Multiply,
        6 => AlphaFunc::Multiply2,
        _ => {
            // Raw `0` covers Gothic 1 (no alphaFunc field) and G2 `AlphaFunction::None`.
            // `color[3] == 0` is a known G1 quirk (e.g. `OW_DIRTDECAL.TGA`), so only
            // translucent values promote to alpha blending.
            if (1..255).contains(&alpha_byte) {
                AlphaFunc::Transparent
            } else {
                AlphaFunc::Solid
            }
        }
    }
}

fn parse_vec2_str(s: &str) -> Vec2 {
    let mut parts = s.split_ascii_whitespace();
    let x = parts
        .next()
        .and_then(|t| t.parse::<f32>().ok())
        .unwrap_or(0.0);
    let y = parts
        .next()
        .and_then(|t| t.parse::<f32>().ok())
        .unwrap_or(0.0);
    Vec2::new(x, y)
}

/// Parses a sector name from a `:`-delimited portal/sector material name (e.g. `P:ROOMA_ROOMB`).
pub fn parse_sector_name(mat_name: &str) -> Option<CompactString> {
    let (_, after_colon) = mat_name.split_once(':')?;
    let trimmed = after_colon.trim();
    if trimmed.is_empty() {
        return None;
    }
    let room = trimmed.split('_').next().unwrap_or(trimmed);
    if room.is_empty() {
        None
    } else {
        Some(CompactString::from(room.to_ascii_uppercase()))
    }
}

fn resolve_polygon_sector(
    sector_index: i16,
    mat: &MaterialDesc,
    sector_lookup: Option<&HashMap<CompactString, SectorId>>,
) -> Option<SectorId> {
    if let Some(lookup) = sector_lookup
        && let Some(ref sec_name) = mat.sector_name
        && let Some(&id) = lookup.get(sec_name)
    {
        return Some(id);
    }
    if sector_index >= 0 && sector_index != i16::MAX {
        Some(SectorId(sector_index as u32))
    } else {
        None
    }
}
