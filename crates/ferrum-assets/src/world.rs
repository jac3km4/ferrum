//! `.ZEN` compiled world asset (BSP tree, sectors, static mesh, `WayNet`, VOB tree).

use std::collections::HashMap;

use bevy_asset::Asset;
use bevy_reflect::TypePath;
use bevy_transform::components::Transform;
use compact_str::CompactString;
use ferrum_core::{
    CM_TO_M, GameVersion, ObjectFlags, SectorId, SourceAabb, SourceDir, SourceMat3, SourcePlane,
    SourcePoint, WorldAabb, WorldPlane,
};
use glam::{Mat4, Vec3};

use crate::archive::{ArchiveReader, decode_latin1, open_archive};
use crate::cursor::ByteCursor;
use crate::error::{AssetError, CursorError};
use crate::mesh::{StaticMeshAsset, decode_msh_from_cursor, skip_msh_chunks};

const BSP_VERSION_G1: u32 = 0x0209_0000;
const BSP_VERSION_G2: u32 = 0x0409_0000;

const BSP_CHUNK_HEADER: u16 = 0xC000;
const BSP_CHUNK_POLYGONS: u16 = 0xC010;
const BSP_CHUNK_TREE: u16 = 0xC040;
const BSP_CHUNK_OUTDOORS: u16 = 0xC050;
const BSP_CHUNK_END: u16 = 0xC0FF;

/// Single node in a compiled world BSP tree.
#[derive(Clone, Debug)]
pub struct BspNode {
    pub plane: WorldPlane,
    pub bounds: WorldAabb,
    pub front: i32,
    pub back: i32,
    pub parent: i32,
    pub polygon_start: u32,
    pub polygon_count: u32,
}

/// Named room/portal sector parsed from BSP sector tables.
#[derive(Clone, Debug)]
pub struct BspSector {
    pub id: SectorId,
    pub name: CompactString,
    pub node_indices: Vec<u32>,
    pub portal_polygon_indices: Vec<u32>,
}

/// Decoded waypoint node inside a `.ZEN` `WayNet`.
#[derive(Clone, Debug)]
pub struct WayNodeData {
    pub name: CompactString,
    pub position: Vec3,
    pub direction: Vec3,
    pub under_water: bool,
    pub free_point: bool,
}

/// Undirected edge between two waypoint indices.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WayEdgeData {
    pub from: u32,
    pub to: u32,
}

/// Optional point/spot light parameters decoded from `zCVobLight:zCVob`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VobLightData {
    pub color: [u8; 4],
    /// Light attenuation range in world-space meters.
    pub range_meters: f32,
    pub is_static: bool,
}

/// Decoded trigger metadata from a `.ZEN` trigger/mover VOB subclass.
#[derive(Clone, Debug, PartialEq)]
pub struct VobTriggerData {
    pub kind: VobTriggerKind,
    pub target: CompactString,
    pub delay_secs: f32,
    pub script_function: Option<CompactString>,
    pub list_targets: Vec<(CompactString, f32)>,
    pub code_slaves: Vec<CompactString>,
    pub code_ordered: bool,
    pub code_failure_target: CompactString,
    pub change_level: Option<(CompactString, CompactString)>,
    pub stay_open_secs: f32,
    pub touch_damage: f32,
    pub repeat_delay_secs: f32,
    pub earthquake: Option<(f32, f32)>,
    pub start_enabled: bool,
    pub mover_keyframes: u32,
    pub mover_speed: f32,
}

/// Trigger archetype decoded from a `.ZEN` VOB class.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VobTriggerKind {
    Basic,
    Mover,
    TriggerList,
    CodeMaster,
    Script,
    TouchDamage,
    WorldStart,
    MessageFilter,
    ChangeLevel,
    Earthquake,
    Untouch,
    MoverController,
}

/// Decoded interactive-object (`Mobsi`) metadata from a `.ZEN` `oCMob*` VOB.
#[derive(Clone, Debug, PartialEq)]
pub struct VobMobsiData {
    /// `true` for interactive `oCMobInter` subclasses (`oCMobLadder`, `oCMobContainer`, ...).
    pub interactive: bool,
    pub focus_name: CompactString,
    pub state_count: u8,
    pub trigger_target: CompactString,
    pub use_with_item: CompactString,
    pub locked: bool,
    pub key_instance: CompactString,
    pub pick_sequence: CompactString,
    pub contents: CompactString,
}

/// Kinds of environment VOB metadata decoded from `.ZEN` zone classes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VobZoneKind {
    Music,
    MusicDefault,
    Fog,
    FogDefault,
}

/// Decoded acoustic/music or fog zone metadata from a `.ZEN` VOB.
#[derive(Clone, Debug, PartialEq)]
#[allow(clippy::struct_excessive_bools)]
pub struct VobZoneData {
    pub kind: VobZoneKind,
    pub enabled: bool,
    pub priority: i32,
    pub ellipsoid: bool,
    pub reverb: f32,
    pub volume: f32,
    pub loop_zone: bool,
    pub fog_range_center: f32,
    pub fog_inner_range_percent: f32,
    pub fog_color: [u8; 4],
    pub fade_out_sky: bool,
    pub override_color: bool,
}

/// Initial sky/weather controller state decoded from a `.ZEN` `SkyCtrl` section.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SkyControllerData {
    pub master_time: f32,
    pub rain_weight: f32,
    pub rain_start: f32,
    pub rain_stop: f32,
    pub rain_sct_timer: f32,
    pub rain_snd_vol: f32,
    pub day_ctr: f32,
    pub fade_scale: f32,
    pub render_lightning: bool,
    pub is_raining: bool,
    pub rain_ctr: i32,
}

impl Default for SkyControllerData {
    fn default() -> Self {
        Self {
            master_time: 0.0,
            rain_weight: 0.0,
            rain_start: 0.0,
            rain_stop: 0.0,
            rain_sct_timer: 0.0,
            rain_snd_vol: 0.0,
            day_ctr: 0.0,
            fade_scale: 1.0,
            render_lightning: false,
            is_raining: false,
            rain_ctr: 0,
        }
    }
}

/// Decoded world object (VOB) descriptor from a `.ZEN` `VobTree`.
#[derive(Clone, Debug)]
pub struct VobData {
    pub class_name: CompactString,
    pub name: CompactString,
    pub visual: CompactString,
    pub transform: Transform,
    pub bounds: WorldAabb,
    pub flags: ObjectFlags,
    /// Per-VOB depth bias (`zbias`) used to keep decals from z-fighting their base surfaces.
    pub z_bias: i32,
    pub light: Option<VobLightData>,
    pub trigger: Option<VobTriggerData>,
    pub mobsi: Option<VobMobsiData>,
    pub zone: Option<VobZoneData>,
    /// `oCItem` template name (e.g. `ITMI_GOLD`) resolved against `GOTHIC.DAT`.
    pub item_instance: Option<CompactString>,
    pub children: Vec<VobData>,
}

/// Decoded compiled level asset loaded from a `.ZEN` archive.
#[derive(Asset, TypePath, Clone, Debug, Default)]
pub struct WorldAsset {
    pub version: GameVersion,
    pub mesh: StaticMeshAsset,
    pub bsp_nodes: Vec<BspNode>,
    pub sectors: Vec<BspSector>,
    pub waypoints: Vec<WayNodeData>,
    pub way_edges: Vec<WayEdgeData>,
    pub root_vobs: Vec<VobData>,
    pub sky_controller: Option<SkyControllerData>,
}

/// Decodes a compiled `.ZEN` world archive for Gothic 1 or Gothic 2.
pub fn decode_zen(bytes: &[u8], version: GameVersion) -> Result<WorldAsset, AssetError> {
    let mut ar = open_archive(bytes)?;
    let root = ar
        .read_object_begin()?
        .ok_or_else(|| AssetError::Malformed {
            format: "ZEN",
            offset: 0,
            message: "missing root oCWorld:zCWorld object".into(),
        })?;
    if root.class_name != "oCWorld:zCWorld" {
        return Err(AssetError::Malformed {
            format: "ZEN",
            offset: 0,
            message: format!("expected root 'oCWorld:zCWorld', got '{}'", root.class_name),
        });
    }

    let is_xzen = ar.header().user.as_deref() == Some("XZEN");
    let mut detected_version = version;
    let mut mesh = StaticMeshAsset::default();
    let mut bsp_nodes = Vec::new();
    let mut sectors = Vec::new();
    let mut waypoints = Vec::new();
    let mut way_edges = Vec::new();
    let mut root_vobs = Vec::new();
    let mut sky_controller = None;

    while let Some(section) = ar.read_object_begin()? {
        match section.name.as_str() {
            "MeshAndBsp" => {
                let raw = ar.cursor_mut();
                let bsp_version = raw.read_u32()?;
                detected_version = match bsp_version {
                    BSP_VERSION_G1 => GameVersion::Gothic1,
                    BSP_VERSION_G2 => GameVersion::Gothic2,
                    _ => version,
                };
                let _raw_size = raw.read_u32()?;

                // Two-pass load: scan past Mesh to 0xB060, parse BspTree first to collect
                // leaf_polygons & sectors, then seek back and decode Mesh with leaf filtering.
                let mesh_offset = raw.pos();
                skip_msh_chunks(raw)?;

                let bsp = decode_bsp_tree(raw, bsp_version)?;
                let after_bsp = raw.pos();

                let mut sector_lookup = HashMap::with_capacity(bsp.sectors.len());
                for sec in &bsp.sectors {
                    sector_lookup.insert(sec.name.to_ascii_uppercase(), sec.id);
                }

                raw.seek(mesh_offset)?;
                mesh = decode_msh_from_cursor(
                    raw,
                    Some(&bsp.leaf_polygons),
                    Some(&sector_lookup),
                    is_xzen,
                )?;
                raw.seek(after_bsp)?;

                bsp_nodes = bsp.nodes;
                sectors = bsp.sectors;
                finish_object(&mut ar)?;
            }
            "VobTree" => {
                let root_count = ar.read_i32()?;
                if root_count < 0 {
                    return Err(AssetError::Malformed {
                        format: "ZEN",
                        offset: ar.cursor_pos(),
                        message: format!("negative VobTree root count {root_count}"),
                    });
                }
                let count = root_count as usize;
                root_vobs.reserve(count.min(1024));
                for _ in 0..count {
                    if let Some(vob) = parse_vob_tree(&mut ar, detected_version)? {
                        root_vobs.push(vob);
                    }
                }
                finish_object(&mut ar)?;
            }
            "WayNet" => {
                parse_waynet(&mut ar, &mut waypoints, &mut way_edges)?;
                finish_object(&mut ar)?;
            }
            "SkyCtrl" => {
                sky_controller = Some(parse_sky_controller(&mut ar, detected_version)?);
                finish_object(&mut ar)?;
            }
            "EndMarker" => {
                finish_object(&mut ar)?;
                break;
            }
            _ => {
                ar.skip_object()?;
            }
        }
    }

    Ok(WorldAsset {
        version: detected_version,
        mesh,
        bsp_nodes,
        sectors,
        waypoints,
        way_edges,
        root_vobs,
        sky_controller,
    })
}

fn parse_sky_controller(
    ar: &mut impl ArchiveReader,
    version: GameVersion,
) -> Result<SkyControllerData, AssetError> {
    let master_time = ar.read_f32()?;
    let rain_weight = ar.read_f32()?;
    let rain_start = ar.read_f32()?;
    let rain_stop = ar.read_f32()?;
    let rain_sct_timer = ar.read_f32()?;
    let rain_snd_vol = ar.read_f32()?;
    let day_ctr = ar.read_f32()?;
    let mut data = SkyControllerData {
        master_time,
        rain_weight,
        rain_start,
        rain_stop,
        rain_sct_timer,
        rain_snd_vol,
        day_ctr,
        ..SkyControllerData::default()
    };
    if version == GameVersion::Gothic2 {
        data.fade_scale = ar.read_f32()?;
        data.render_lightning = ar.read_bool()?;
        data.is_raining = ar.read_bool()?;
        data.rain_ctr = ar.read_i32()?;
    }
    Ok(data)
}

fn finish_object(ar: &mut impl ArchiveReader) -> Result<(), AssetError> {
    if ar.read_object_end().is_err() {
        ar.skip_object()?;
    }
    Ok(())
}

struct DecodedBsp {
    nodes: Vec<BspNode>,
    sectors: Vec<BspSector>,
    leaf_polygons: Vec<u32>,
}

fn decode_bsp_tree(
    cursor: &mut ByteCursor<'_>,
    bsp_version: u32,
) -> Result<DecodedBsp, AssetError> {
    let mut polygon_indices: Vec<u32> = Vec::new();
    let mut nodes: Vec<BspNode> = Vec::new();
    let mut leaf_polygons: Vec<u32> = Vec::new();
    let mut sectors: Vec<BspSector> = Vec::new();
    let mut leaf_node_indices: Vec<usize> = Vec::new();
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
        let mut c = ByteCursor::new(chunk_slice);

        match chunk_type {
            BSP_CHUNK_HEADER => {
                let _unk = c.read_u16()?;
                let _mode = c.read_u32()?;
            }
            BSP_CHUNK_POLYGONS => {
                let count = c.read_u32()? as usize;
                let cap = c.guarded_capacity(count, 4)?;
                polygon_indices = Vec::with_capacity(cap);
                for _ in 0..count {
                    polygon_indices.push(c.read_u32()?);
                }
            }
            BSP_CHUNK_TREE => {
                let node_count = c.read_u32()? as usize;
                let leaf_count = c.read_u32()? as usize;
                let node_cap = c.guarded_capacity(node_count, 32)?;
                nodes = Vec::with_capacity(node_cap);
                leaf_node_indices.clear();
                leaf_node_indices.reserve(leaf_count.min(node_cap));

                if node_count > 0 {
                    parse_bsp_nodes_iterative(
                        &mut c,
                        &mut nodes,
                        &mut leaf_node_indices,
                        bsp_version == BSP_VERSION_G1,
                        node_count == 1,
                    )?;
                }

                for &leaf_idx in &leaf_node_indices {
                    if let Some(node) = nodes.get(leaf_idx) {
                        let start = node.polygon_start as usize;
                        let count = node.polygon_count as usize;
                        let end =
                            start
                                .checked_add(count)
                                .ok_or_else(|| AssetError::Malformed {
                                    format: "BSP",
                                    offset: payload_start,
                                    message: "leaf polygon range overflow".into(),
                                })?;
                        let slice = polygon_indices.get(start..end).ok_or_else(|| {
                            AssetError::Malformed {
                                format: "BSP",
                                offset: payload_start,
                                message: format!(
                                    "leaf polygon range {start}..{end} out of bounds (len {})",
                                    polygon_indices.len()
                                ),
                            }
                        })?;
                        leaf_polygons.extend_from_slice(slice);
                    }
                }
                leaf_polygons.sort_unstable();
                leaf_polygons.dedup();
            }
            BSP_CHUNK_OUTDOORS => {
                let sector_count = c.read_u32()? as usize;
                let sec_cap = c.guarded_capacity(sector_count, 9)?;
                sectors = Vec::with_capacity(sec_cap);
                for i in 0..sector_count {
                    let name = decode_latin1(c.read_terminated_str()?);
                    let node_count = c.read_u32()? as usize;
                    let poly_count = c.read_u32()? as usize;
                    let n_cap = c.guarded_capacity(node_count, 4)?;
                    let mut node_indices = Vec::with_capacity(n_cap);
                    for _ in 0..node_count {
                        node_indices.push(c.read_u32()?);
                    }
                    let p_cap = c.guarded_capacity(poly_count, 4)?;
                    let mut portal_polygon_indices = Vec::with_capacity(p_cap);
                    for _ in 0..poly_count {
                        portal_polygon_indices.push(c.read_u32()?);
                    }
                    sectors.push(BspSector {
                        id: SectorId(i as u32),
                        name: CompactString::from(name),
                        node_indices,
                        portal_polygon_indices,
                    });
                }
            }
            BSP_CHUNK_END => {
                saw_end = true;
                break;
            }
            _ => {}
        }
    }

    if !saw_end {
        return Err(AssetError::Malformed {
            format: "BSP",
            offset: cursor.pos(),
            message: "truncated BSP tree: missing 0xC0FF end chunk".into(),
        });
    }

    // `BspSector::node_indices` in `.ZEN` are ordinals into the leaf-node list, not direct
    // indices into `nodes` (the BSP tree contains internal split nodes too). Resolve them
    // before exposing sectors to `BspIndex::from_world`/`sector_at`.
    if !leaf_node_indices.is_empty() {
        for sector in &mut sectors {
            for node_idx in &mut sector.node_indices {
                if let Some(&mapped) = leaf_node_indices.get(*node_idx as usize)
                    && let Ok(mapped) = u32::try_from(mapped)
                {
                    *node_idx = mapped;
                }
            }
        }
    }

    Ok(DecodedBsp {
        nodes,
        sectors,
        leaf_polygons,
    })
}

fn parse_bsp_nodes_iterative(
    c: &mut ByteCursor<'_>,
    nodes: &mut Vec<BspNode>,
    leaf_node_indices: &mut Vec<usize>,
    is_g1: bool,
    root_is_leaf: bool,
) -> Result<(), AssetError> {
    // Explicit stack of (parent_index, is_front_child, is_leaf) so deep BSP trees never overflow stack.
    let mut stack: Vec<(i32, Option<bool>, bool)> = vec![(-1, None, root_is_leaf)];

    while let Some((parent_idx, is_front, is_leaf)) = stack.pop() {
        let self_idx = nodes.len();
        let self_idx_i32 = i32::try_from(self_idx).map_err(|_| AssetError::Malformed {
            format: "BSP",
            offset: c.pos(),
            message: format!("BSP node index {self_idx} exceeds i32::MAX"),
        })?;
        if let Some(front) = is_front
            && parent_idx >= 0
            && let Some(parent_node) = nodes.get_mut(parent_idx as usize)
        {
            if front {
                parent_node.front = self_idx_i32;
            } else {
                parent_node.back = self_idx_i32;
            }
        }

        let min = SourcePoint([c.read_f32()?, c.read_f32()?, c.read_f32()?]);
        let max = SourcePoint([c.read_f32()?, c.read_f32()?, c.read_f32()?]);
        let bounds = SourceAabb { min, max }.to_world();
        let polygon_start = c.read_u32()?;
        let polygon_count = c.read_u32()?;

        if is_leaf {
            nodes.push(BspNode {
                plane: WorldPlane::default(),
                bounds,
                front: -1,
                back: -1,
                parent: parent_idx,
                polygon_start,
                polygon_count,
            });
            leaf_node_indices.push(self_idx);
        } else {
            let flags = c.read_u8()?;
            let dist = c.read_f32()?;
            let nx = c.read_f32()?;
            let ny = c.read_f32()?;
            let nz = c.read_f32()?;
            if is_g1 {
                let _lod = c.read_u8()?;
            }

            let plane = SourcePlane {
                normal: SourceDir([nx, ny, nz]),
                distance: dist,
            }
            .to_world();

            nodes.push(BspNode {
                plane,
                bounds,
                front: -1,
                back: -1,
                parent: parent_idx,
                polygon_start,
                polygon_count,
            });

            // Push back child first so LIFO pops front child first (matching preorder stream order).
            if (flags & 0x02) != 0 {
                stack.push((self_idx_i32, Some(false), (flags & 0x08) != 0));
            }
            if (flags & 0x01) != 0 {
                stack.push((self_idx_i32, Some(true), (flags & 0x04) != 0));
            }
        }
    }

    Ok(())
}

const MAX_VOB_TREE_DEPTH: usize = 128;

fn parse_vob_tree(
    ar: &mut impl ArchiveReader,
    version: GameVersion,
) -> Result<Option<VobData>, AssetError> {
    parse_vob_tree_at_depth(ar, version, 0)
}

fn parse_vob_tree_at_depth(
    ar: &mut impl ArchiveReader,
    version: GameVersion,
    depth: usize,
) -> Result<Option<VobData>, AssetError> {
    if depth > MAX_VOB_TREE_DEPTH {
        return Err(AssetError::Malformed {
            format: "ZEN",
            offset: 0,
            message: format!("VOB tree nesting exceeds {MAX_VOB_TREE_DEPTH} levels"),
        });
    }
    let hdr = ar
        .read_object_begin()?
        .ok_or_else(|| AssetError::Malformed {
            format: "ZEN",
            offset: 0,
            message: "expected VOB object in VobTree".into(),
        })?;

    if hdr.is_null() || hdr.is_reference() {
        finish_object(ar)?;
        let child_count = ar.read_i32()?;
        for _ in 0..child_count.max(0) {
            let _ = parse_vob_tree_at_depth(ar, version, depth + 1)?;
        }
        return Ok(None);
    }

    let is_save = ar.header().save_game;
    let packed = ar.read_i32()? != 0;

    let mut flags = ObjectFlags::empty();
    let mut name = String::new();
    let mut visual = String::new();
    let mut z_bias = 0i32;
    let mut has_visual_object = true;
    let mut has_ai_object = true;
    let mut has_event_manager_object = false;

    let (bounds, pos, rot_world) = if packed {
        let raw_len = if version == GameVersion::Gothic1 {
            74
        } else {
            83
        };
        let raw = ar.read_raw(raw_len)?;
        let mut bc = ByteCursor::new(&raw);

        let bmin = SourcePoint([bc.read_f32()?, bc.read_f32()?, bc.read_f32()?]);
        let bmax = SourcePoint([bc.read_f32()?, bc.read_f32()?, bc.read_f32()?]);
        let bounds = SourceAabb {
            min: bmin,
            max: bmax,
        }
        .to_world();

        let pos = SourcePoint([bc.read_f32()?, bc.read_f32()?, bc.read_f32()?]).to_world();
        let mut m = [0.0f32; 9];
        for slot in &mut m {
            *slot = bc.read_f32()?;
        }
        let rot_world = SourceMat3::from_row_major(m).to_world();

        let bit0 = bc.read_u8()?;
        let bit1 = if version == GameVersion::Gothic1 {
            u16::from(bc.read_u8()?)
        } else {
            bc.read_u16()?
        };

        if (bit0 & 0b0000_0001) != 0 {
            flags |= ObjectFlags::SHOW_VISUAL;
        }
        if (bit0 & 0b0000_1000) != 0 {
            flags |= ObjectFlags::COLLIDE_STATIC;
        }
        if (bit0 & 0b0001_0000) != 0 {
            flags |= ObjectFlags::COLLIDE_DYNAMIC;
        }
        if (bit0 & 0b0010_0000) != 0 {
            flags |= ObjectFlags::STATIC_OBJECT;
        }

        let has_preset_name = (bit1 & 0x0001) != 0;
        let has_vob_name = (bit1 & 0x0002) != 0;
        let has_visual_name = (bit1 & 0x0004) != 0;
        has_visual_object = (bit1 & 0x0008) != 0;
        has_ai_object = (bit1 & 0x0010) != 0;
        has_event_manager_object = ((bit1 & 0x0020) != 0) && is_save;
        if version == GameVersion::Gothic2 {
            z_bias = i32::from((bit1 & 0x3E00) >> 9);
        }

        if has_preset_name {
            let _preset = ar.read_string()?;
        }
        if has_vob_name {
            name = ar.read_string()?;
        }
        if has_visual_name {
            visual = ar.read_string()?;
        }
        (bounds, pos, rot_world)
    } else {
        let _preset = ar.read_string()?;
        let bounds = ar.read_source_aabb()?.to_world();
        let rot_world = ar.read_source_mat3()?.to_world();
        let pos = ar.read_source_vec3()?.to_world();
        name = ar.read_string()?;
        visual = ar.read_string()?;
        if ar.read_bool()? {
            flags |= ObjectFlags::SHOW_VISUAL;
        }
        let _cam_align = ar.read_enum()?;
        if version == GameVersion::Gothic1 {
            if ar.read_bool()? {
                flags |= ObjectFlags::COLLIDE_STATIC;
            }
            if ar.read_bool()? {
                flags |= ObjectFlags::COLLIDE_DYNAMIC;
            }
            if ar.read_bool()? {
                flags |= ObjectFlags::STATIC_OBJECT;
            }
            let _dyn_shadow = ar.read_enum()?;
        } else {
            let _ani_mode = ar.read_enum()?;
            let _ani_strength = ar.read_f32()?;
            let _far_clip = ar.read_f32()?;
            if ar.read_bool()? {
                flags |= ObjectFlags::COLLIDE_STATIC;
            }
            if ar.read_bool()? {
                flags |= ObjectFlags::COLLIDE_DYNAMIC;
            }
            if ar.read_bool()? {
                flags |= ObjectFlags::STATIC_OBJECT;
            }
            let _dyn_shadow = ar.read_enum()?;
            z_bias = ar.read_i32()?;
            let _ambient = ar.read_bool()?;
        }
        (bounds, pos, rot_world)
    };

    if has_visual_object && ar.read_object_begin()?.is_some() {
        ar.skip_object()?;
    }
    if has_ai_object && ar.read_object_begin()?.is_some() {
        ar.skip_object()?;
    }
    if has_event_manager_object && ar.read_object_begin()?.is_some() {
        ar.skip_object()?;
    }

    let base_class = hdr.class_name.split(':').next().unwrap_or("").to_string();

    let light = if hdr.class_name == "zCVobLight:zCVob" {
        let _preset = ar.read_string()?;
        let _light_type = ar.read_enum()?;
        let range_cm = ar.read_f32()?;
        let color = ar.read_color()?;
        let _cone_angle = ar.read_f32()?;
        let is_static = ar.read_bool()?;
        Some(VobLightData {
            color,
            range_meters: (range_cm * CM_TO_M).max(0.0),
            is_static,
        })
    } else {
        None
    };

    let trigger = if light.is_none() {
        parse_vob_trigger(ar, &base_class, version)?
    } else {
        None
    };
    let zone = if light.is_none() && trigger.is_none() {
        parse_vob_zone(ar, &base_class, version)?
    } else {
        None
    };
    let mobsi = if light.is_none() && trigger.is_none() && zone.is_none() {
        parse_vob_mobsi(ar, &base_class)?
    } else {
        None
    };
    let item_instance = if light.is_none()
        && trigger.is_none()
        && zone.is_none()
        && mobsi.is_none()
        && base_class == "oCItem"
    {
        let name = ar.read_string()?;
        (!name.is_empty()).then(|| CompactString::from(name))
    } else {
        None
    };

    finish_object(ar)?;

    // Preserve full local transform (scale and mirroring included) rather than projecting
    // the linear part onto a pure rotation.
    let transform = if rot_world.determinant().abs() > 1e-4 {
        Transform::from_matrix(Mat4::from_mat3_translation(rot_world, pos))
    } else {
        Transform::from_translation(pos)
    };

    let child_count = ar.read_i32()?;
    if child_count < 0 {
        return Err(AssetError::Malformed {
            format: "ZEN",
            offset: 0,
            message: format!("negative VOB child count {child_count}"),
        });
    }
    let mut children = Vec::with_capacity((child_count as usize).min(256));
    for _ in 0..child_count {
        if let Some(child) = parse_vob_tree_at_depth(ar, version, depth + 1)? {
            children.push(child);
        }
    }

    Ok(Some(VobData {
        class_name: CompactString::from(hdr.class_name),
        name: CompactString::from(name),
        visual: CompactString::from(visual),
        transform,
        bounds,
        flags,
        z_bias,
        light,
        trigger,
        mobsi,
        zone,
        item_instance,
        children,
    }))
}

fn read_archive_raw_u8(ar: &mut impl ArchiveReader) -> Result<u8, AssetError> {
    let raw = ar.read_raw(1)?;
    Ok(raw.first().copied().unwrap_or(0))
}

struct VTriggerBase {
    target: CompactString,
    fire_delay: f32,
    start_enabled: bool,
}

fn read_vtrigger_base(ar: &mut impl ArchiveReader) -> Result<VTriggerBase, AssetError> {
    let target = CompactString::from(ar.read_string()?);
    let flags = read_archive_raw_u8(ar)?;
    let _filter_flags = read_archive_raw_u8(ar)?;
    let _vob_target = ar.read_string()?;
    let _max_activation_count = ar.read_i32()?;
    let _retrigger_delay = ar.read_f32()?;
    let _damage_threshold = ar.read_f32()?;
    let fire_delay = ar.read_f32()?;
    Ok(VTriggerBase {
        target,
        fire_delay,
        start_enabled: (flags & 1) != 0,
    })
}

fn empty_trigger(kind: VobTriggerKind) -> VobTriggerData {
    VobTriggerData {
        kind,
        target: CompactString::new(""),
        delay_secs: 0.0,
        script_function: None,
        list_targets: Vec::new(),
        code_slaves: Vec::new(),
        code_ordered: false,
        code_failure_target: CompactString::new(""),
        change_level: None,
        stay_open_secs: 0.0,
        touch_damage: 0.0,
        repeat_delay_secs: 0.0,
        earthquake: None,
        start_enabled: true,
        mover_keyframes: 0,
        mover_speed: 0.0,
    }
}

fn parse_vob_trigger(
    ar: &mut impl ArchiveReader,
    base_class: &str,
    version: GameVersion,
) -> Result<Option<VobTriggerData>, AssetError> {
    match base_class {
        "zCTriggerWorldStart" => {
            let mut t = empty_trigger(VobTriggerKind::WorldStart);
            t.target = CompactString::from(ar.read_string()?);
            let _fire_once = ar.read_bool()?;
            Ok(Some(t))
        }
        "zCTriggerUntouch" => {
            let mut t = empty_trigger(VobTriggerKind::Untouch);
            t.target = CompactString::from(ar.read_string()?);
            Ok(Some(t))
        }
        "zCMover" => {
            let base = read_vtrigger_base(ar)?;
            let _behavior = ar.read_enum()?;
            let _touch_blocker_damage = ar.read_f32()?;
            let stay_open_secs = ar.read_f32()?;
            let _locked = ar.read_bool()?;
            let _auto_link = ar.read_bool()?;
            if version == GameVersion::Gothic2 {
                let _auto_rotate = ar.read_bool()?;
            }
            let keyframe_count = ar.read_u16()?;
            let mut mover_speed = 0.0f32;
            if keyframe_count > 0 {
                mover_speed = ar.read_f32()?;
                let _lerp_mode = ar.read_enum()?;
                let _speed_mode = ar.read_enum()?;
                let _samples = ar.read_raw(keyframe_count as usize * 28)?;
            }
            let _sfx_open_start = ar.read_string()?;
            let _sfx_open_end = ar.read_string()?;
            let _sfx_moving = ar.read_string()?;
            let _sfx_close_start = ar.read_string()?;
            let _sfx_close_end = ar.read_string()?;
            let _sfx_lock = ar.read_string()?;
            let _sfx_unlock = ar.read_string()?;
            let _sfx_use_locked = ar.read_string()?;
            let mut t = empty_trigger(VobTriggerKind::Mover);
            t.target = base.target;
            t.delay_secs = base.fire_delay;
            t.start_enabled = base.start_enabled;
            t.stay_open_secs = stay_open_secs;
            t.mover_keyframes = u32::from(keyframe_count);
            t.mover_speed = mover_speed;
            Ok(Some(t))
        }
        "zCTriggerList" => {
            let base = read_vtrigger_base(ar)?;
            let _mode = ar.read_enum()?;
            let count = ar.read_u8()?;
            let mut targets = Vec::with_capacity(count as usize);
            for _ in 0..count {
                let name = CompactString::from(ar.read_string()?);
                let delay = ar.read_f32()?;
                targets.push((name, delay));
            }
            let mut t = empty_trigger(VobTriggerKind::TriggerList);
            t.target = base.target;
            t.delay_secs = base.fire_delay;
            t.start_enabled = base.start_enabled;
            t.list_targets = targets;
            Ok(Some(t))
        }
        "oCTriggerScript" => {
            let base = read_vtrigger_base(ar)?;
            let function = CompactString::from(ar.read_string()?);
            let mut t = empty_trigger(VobTriggerKind::Script);
            t.target = base.target;
            t.delay_secs = base.fire_delay;
            t.start_enabled = base.start_enabled;
            t.script_function = Some(function);
            Ok(Some(t))
        }
        "oCTriggerChangeLevel" => {
            let base = read_vtrigger_base(ar)?;
            let level_name = CompactString::from(ar.read_string()?);
            let start_vob = CompactString::from(ar.read_string()?);
            let mut t = empty_trigger(VobTriggerKind::ChangeLevel);
            t.target = base.target;
            t.delay_secs = base.fire_delay;
            t.start_enabled = base.start_enabled;
            t.change_level = Some((level_name, start_vob));
            Ok(Some(t))
        }
        "zCTrigger" | "oCTrigger" | "oCCSTrigger" | "zCZoneTrigger" => {
            let base = read_vtrigger_base(ar)?;
            let mut t = empty_trigger(VobTriggerKind::Basic);
            t.target = base.target;
            t.delay_secs = base.fire_delay;
            t.start_enabled = base.start_enabled;
            Ok(Some(t))
        }
        "zCMessageFilter" => {
            let target = CompactString::from(ar.read_string()?);
            let _on_trigger = ar.read_enum()?;
            let _on_untrigger = ar.read_enum()?;
            let mut t = empty_trigger(VobTriggerKind::MessageFilter);
            t.target = target;
            Ok(Some(t))
        }
        "zCCodeMaster" => {
            let target = CompactString::from(ar.read_string()?);
            let ordered = ar.read_bool()?;
            let _first_false_is_failure = ar.read_bool()?;
            let failure_target = CompactString::from(ar.read_string()?);
            let _untriggered_cancels = ar.read_bool()?;
            let count = ar.read_u8()?;
            let mut slaves = Vec::with_capacity(count as usize);
            for _ in 0..count {
                slaves.push(CompactString::from(ar.read_string()?));
            }
            let mut t = empty_trigger(VobTriggerKind::CodeMaster);
            t.target = target;
            t.code_ordered = ordered;
            t.code_failure_target = failure_target;
            t.code_slaves = slaves;
            Ok(Some(t))
        }
        "zCMoverController" => {
            let target = CompactString::from(ar.read_string()?);
            let _message = ar.read_enum()?;
            let _key = ar.read_i32()?;
            let mut t = empty_trigger(VobTriggerKind::MoverController);
            t.target = target;
            Ok(Some(t))
        }
        "oCTouchDamage" => {
            let damage = ar.read_f32()?;
            for _ in 0..8 {
                let _flag = ar.read_bool()?;
            }
            let repeat_delay_secs = ar.read_f32()?;
            let _volume_scale = ar.read_f32()?;
            let _collision = ar.read_enum()?;
            let mut t = empty_trigger(VobTriggerKind::TouchDamage);
            t.touch_damage = damage;
            t.repeat_delay_secs = repeat_delay_secs;
            Ok(Some(t))
        }
        "zCEarthquake" => {
            let radius = ar.read_f32()? * CM_TO_M;
            let duration = ar.read_f32()?;
            let _amplitude = ar.read_source_vec3()?;
            let mut t = empty_trigger(VobTriggerKind::Earthquake);
            t.earthquake = Some((radius, duration));
            Ok(Some(t))
        }
        _ => Ok(None),
    }
}

fn parse_vob_zone(
    ar: &mut impl ArchiveReader,
    base_class: &str,
    version: GameVersion,
) -> Result<Option<VobZoneData>, AssetError> {
    let empty_zone = |kind: VobZoneKind| VobZoneData {
        kind,
        enabled: true,
        priority: 0,
        ellipsoid: false,
        reverb: 0.0,
        volume: 0.0,
        loop_zone: false,
        fog_range_center: 0.0,
        fog_inner_range_percent: 0.0,
        fog_color: [255, 255, 255, 255],
        fade_out_sky: false,
        override_color: false,
    };
    match base_class {
        "oCZoneMusic" | "oCZoneMusicDefault" => {
            let kind = if base_class == "oCZoneMusicDefault" {
                VobZoneKind::MusicDefault
            } else {
                VobZoneKind::Music
            };
            let enabled = ar.read_bool()?;
            let priority = ar.read_i32()?;
            let ellipsoid = ar.read_bool()?;
            let reverb = ar.read_f32()?;
            let volume = ar.read_f32()?;
            let loop_zone = ar.read_bool()?;
            if ar.header().save_game {
                let _local_enabled = ar.read_bool()?;
                let _day_entrance_done = ar.read_bool()?;
                let _night_entrance_done = ar.read_bool()?;
            }
            Ok(Some(VobZoneData {
                kind,
                enabled,
                priority,
                ellipsoid,
                reverb,
                volume,
                loop_zone,
                ..empty_zone(kind)
            }))
        }
        "zCZoneZFog" | "zCZoneZFogDefault" => {
            let kind = if base_class == "zCZoneZFogDefault" {
                VobZoneKind::FogDefault
            } else {
                VobZoneKind::Fog
            };
            let fog_range_center = ar.read_f32()? * CM_TO_M;
            let fog_inner_range_percent = ar.read_f32()?;
            let fog_color = ar.read_color()?;
            let (fade_out_sky, override_color) = if version == GameVersion::Gothic2 {
                (ar.read_bool()?, ar.read_bool()?)
            } else {
                (false, false)
            };
            Ok(Some(VobZoneData {
                kind,
                fog_range_center,
                fog_inner_range_percent,
                fog_color,
                fade_out_sky,
                override_color,
                ..empty_zone(kind)
            }))
        }
        _ => Ok(None),
    }
}

/// Returns whether a `.ZEN` VOB base class spawns a real interactive `oCMobInter`.
#[must_use]
pub fn is_interactive_mobsi_class(base_class: &str) -> bool {
    matches!(
        base_class,
        "oCMobInter"
            | "oCMobBed"
            | "oCMobBench"
            | "oCMobLadder"
            | "oCMobDoor"
            | "oCMobContainer"
            | "oCMobFire"
            | "oCMobSwitch"
            | "oCMobWheel"
    )
}

fn parse_vob_mobsi(
    ar: &mut impl ArchiveReader,
    base_class: &str,
) -> Result<Option<VobMobsiData>, AssetError> {
    let interactive = is_interactive_mobsi_class(base_class);
    let movable = interactive || matches!(base_class, "oCMob" | "oCMobLockable");
    if !movable {
        return Ok(None);
    }

    let focus_name = CompactString::from(ar.read_string()?);
    let _hp = ar.read_i32()?;
    let _damage = ar.read_i32()?;
    let _moveable = ar.read_bool()?;
    let _takeable = ar.read_bool()?;
    let _focus_override = ar.read_bool()?;
    let _material = ar.read_enum()?;
    let _visual_destroyed = ar.read_string()?;
    let _owner = ar.read_string()?;
    let _owner_guild = ar.read_string()?;
    let _destroyed = ar.read_bool()?;

    if !interactive {
        return Ok(Some(VobMobsiData {
            interactive: false,
            focus_name,
            state_count: 0,
            trigger_target: CompactString::new(""),
            use_with_item: CompactString::new(""),
            locked: false,
            key_instance: CompactString::new(""),
            pick_sequence: CompactString::new(""),
            contents: CompactString::new(""),
        }));
    }

    let state_count = ar.read_i32()?.clamp(0, 255) as u8;
    let trigger_target = CompactString::from(ar.read_string()?);
    let use_with_item = CompactString::from(ar.read_string()?);
    let _condition_function = ar.read_string()?;
    let _on_state_change_function = ar.read_string()?;
    let _rewind = ar.read_bool()?;

    let mut locked = false;
    let mut key_instance = CompactString::new("");
    let mut pick_sequence = CompactString::new("");
    let mut contents = CompactString::new("");
    match base_class {
        "oCMobDoor" => {
            locked = ar.read_bool()?;
            key_instance = CompactString::from(ar.read_string()?);
            pick_sequence = CompactString::from(ar.read_string()?);
        }
        "oCMobContainer" => {
            locked = ar.read_bool()?;
            key_instance = CompactString::from(ar.read_string()?);
            pick_sequence = CompactString::from(ar.read_string()?);
            contents = CompactString::from(ar.read_string()?);
        }
        "oCMobFire" => {
            let _slot = ar.read_string()?;
            let _vob_tree = ar.read_string()?;
        }
        _ => {}
    }

    Ok(Some(VobMobsiData {
        interactive: true,
        focus_name,
        state_count,
        trigger_target,
        use_with_item,
        locked,
        key_instance,
        pick_sequence,
        contents,
    }))
}

fn parse_waynet(
    ar: &mut impl ArchiveReader,
    waypoints: &mut Vec<WayNodeData>,
    way_edges: &mut Vec<WayEdgeData>,
) -> Result<(), AssetError> {
    let Some(hdr) = ar.read_object_begin()? else {
        return Ok(());
    };
    if hdr.is_null() {
        finish_object(ar)?;
        return Ok(());
    }

    let mut index_cache: HashMap<u32, u32> = HashMap::new();
    let _waynet_ver = ar.read_i32()?;
    let count_points = ar.read_i32()?;
    if count_points < 0 {
        return Err(AssetError::Malformed {
            format: "WayNet",
            offset: 0,
            message: format!("negative waypoint count {count_points}"),
        });
    }
    waypoints.reserve((count_points as usize).min(4096));

    for _ in 0..count_points {
        if let Some(idx) = read_or_resolve_waypoint(ar, waypoints, &mut index_cache, true)? {
            waypoints[idx as usize].free_point = true;
        }
    }

    let count_edges = ar.read_i32()?;
    if count_edges < 0 {
        return Err(AssetError::Malformed {
            format: "WayNet",
            offset: 0,
            message: format!("negative edge count {count_edges}"),
        });
    }
    way_edges.reserve((count_edges as usize).min(8192));

    for _ in 0..count_edges {
        let from = read_or_resolve_waypoint(ar, waypoints, &mut index_cache, false)?;
        let to = read_or_resolve_waypoint(ar, waypoints, &mut index_cache, false)?;
        if let (Some(a), Some(b)) = (from, to) {
            way_edges.push(WayEdgeData { from: a, to: b });
        }
    }

    finish_object(ar)?;
    Ok(())
}

fn read_or_resolve_waypoint(
    ar: &mut impl ArchiveReader,
    waypoints: &mut Vec<WayNodeData>,
    cache: &mut HashMap<u32, u32>,
    free_point: bool,
) -> Result<Option<u32>, AssetError> {
    let Some(hdr) = ar.read_object_begin()? else {
        return Ok(None);
    };
    if hdr.is_null() {
        finish_object(ar)?;
        return Ok(None);
    }
    if hdr.is_reference() {
        finish_object(ar)?;
        return Ok(cache.get(&hdr.index).copied());
    }

    let name = ar.read_string()?;
    let _water_depth = ar.read_i32()?;
    let under_water = ar.read_bool()?;
    let position = ar.read_source_vec3()?.to_world();
    let raw_dir = ar.read_source_vec3()?;
    let direction = SourceDir(raw_dir.0).to_world_normalized();
    finish_object(ar)?;

    let out_idx = waypoints.len() as u32;
    waypoints.push(WayNodeData {
        name: CompactString::from(name),
        position,
        direction,
        under_water,
        free_point,
    });
    cache.insert(hdr.index, out_idx);
    Ok(Some(out_idx))
}
