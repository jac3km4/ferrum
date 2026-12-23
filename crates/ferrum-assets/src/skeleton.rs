//! Skeletons (`.MDH`), soft-skinned models (`.MDM`/`.MDL`), and animations (`.MAN`).

use bevy_asset::Asset;
use bevy_reflect::TypePath;
use compact_str::CompactString;
use ferrum_core::{BoneIndex, SourceAabb, SourceMat4, SourcePoint, SourceQuat, WorldAabb};
use glam::{Mat4, Quat, Vec3};

use crate::cursor::ByteCursor;
use crate::error::AssetError;
use crate::mesh::{SubMeshData, decode_mrm_section, decode_mrm_section_with_mapping};

const MDH_CHUNK_HIERARCHY: u16 = 0xD100;
const MDH_CHUNK_END: u16 = 0xD120;

const MDM_CHUNK_NODES: u16 = 0xD020;
const MDM_CHUNK_SOFTSKINS: u16 = 0xD030;
const MDM_CHUNK_END: u16 = 0xD040;
const MDM_CHUNK_PROTO: u16 = 0xB100;

const SSM_CHUNK_END: u16 = 0xE110;
const SSM_CHUNK_PROTO: u16 = 0xB100;
const SSM_CHUNK_NODES: u16 = 0xB1FF;

const MAN_CHUNK_HEADER: u16 = 0xA020;
const MAN_CHUNK_SAMPLES: u16 = 0xA090;

const SAMPLE_ROTATION_RANGE: f32 = 65535.0;
const SAMPLE_ROTATION_SCALE: f32 = 2.1 / SAMPLE_ROTATION_RANGE;
const SAMPLE_ROTATION_MID: f32 = 32767.0;

/// Single bone in a [`SkeletonAsset`] hierarchy (world space, RH meters).
#[derive(Clone, Debug)]
pub struct BoneData {
    pub name: CompactString,
    pub parent: Option<BoneIndex>,
    pub local_bind: Mat4,
    pub inverse_bind: Mat4,
}

/// Decoded `.MDH` model hierarchy asset.
#[derive(Asset, TypePath, Clone, Debug, Default)]
pub struct SkeletonAsset {
    pub bones: Vec<BoneData>,
    pub bounds: WorldAabb,
    pub collision_bounds: WorldAabb,
    pub root_translation: Vec3,
    pub checksum: u32,
}

impl SkeletonAsset {
    /// Computes world-space bind-pose matrices for every bone in the hierarchy.
    pub fn compute_world_bind_poses(&self) -> Vec<Mat4> {
        let n = self.bones.len();
        let mut world = vec![Mat4::IDENTITY; n];
        let mut computed = vec![false; n];
        for i in 0..n {
            compute_bone_world_bind(i, &self.bones, &mut world, &mut computed, 0);
        }
        world
    }

    /// Finds a bone index by ASCII case-insensitive name.
    pub fn find_bone(&self, name: &str) -> Option<BoneIndex> {
        self.bones
            .iter()
            .position(|b| b.name.eq_ignore_ascii_case(name))
            .map(|i| BoneIndex(i as u16))
    }
}

/// Per-vertex skinning influence (up to 4 influences uploaded to Bevy `SkinnedMesh`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SkinInfluence {
    pub joint_indices: [u16; 4],
    pub joint_weights: [f32; 4],
}

/// Decoded `.MDM` / `.MDL` soft-skinned model asset.
#[derive(Asset, TypePath, Clone, Debug, Default)]
pub struct SkinnedModelAsset {
    pub skeleton: Option<SkeletonAsset>,
    pub submeshes: Vec<SubMeshData>,
    pub skin_influences: Vec<Vec<SkinInfluence>>,
    pub attachments: Vec<(CompactString, SubMeshData)>,
    pub checksum: u32,
    /// Maximum Euclidean deviation (meters) between per-bone local bind positions and the blended bind vertex.
    pub max_bind_pose_deviation: f32,
}

/// Single dequantized bone pose sample in Ferrum world space (RH meters).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct AnimationSample {
    pub rotation: Quat,
    pub translation: Vec3,
}

/// Decoded `.MAN` skeletal animation clip asset.
#[derive(Asset, TypePath, Clone, Debug, Default)]
pub struct AnimationClipAsset {
    pub name: CompactString,
    pub next: CompactString,
    pub layer: u32,
    pub frame_count: u32,
    pub node_count: u32,
    pub fps: f32,
    pub bounds: WorldAabb,
    pub checksum: u32,
    pub node_indices: Vec<BoneIndex>,
    /// Row-major `[frame * node_count + node]` dequantized world-space samples.
    pub samples: Vec<AnimationSample>,
}

impl AnimationClipAsset {
    /// Returns the total duration of the clip in seconds (`0.0` if empty or non-positive FPS).
    pub fn duration_secs(&self) -> f32 {
        if self.frame_count == 0 || self.fps <= 0.0 {
            0.0
        } else {
            self.frame_count as f32 / self.fps
        }
    }

    /// Returns the sample at `(frame, node_slot)` if in bounds.
    #[inline]
    pub fn sample(&self, frame: u32, node_slot: usize) -> Option<AnimationSample> {
        let idx = (frame as usize)
            .checked_mul(self.node_count as usize)?
            .checked_add(node_slot)?;
        self.samples.get(idx).copied()
    }
}

/// Decodes a `.MDH` skeleton hierarchy.
pub fn decode_mdh(bytes: &[u8]) -> Result<SkeletonAsset, AssetError> {
    let mut c = ByteCursor::new(bytes);
    decode_mdh_from_cursor(&mut c)
}

/// Decodes a `.MDM` soft-skinned mesh (handling chunk `0xD030` size quirk).
pub fn decode_mdm(
    bytes: &[u8],
    skeleton: Option<&SkeletonAsset>,
) -> Result<SkinnedModelAsset, AssetError> {
    let mut c = ByteCursor::new(bytes);
    decode_mdm_from_cursor(&mut c, skeleton)
}

/// Decodes a combined `.MDL` (`MDH` + `MDM`) model file.
pub fn decode_mdl(bytes: &[u8]) -> Result<SkinnedModelAsset, AssetError> {
    let mut c = ByteCursor::new(bytes);
    let skeleton = decode_mdh_from_cursor(&mut c)?;
    let mut model = decode_mdm_from_cursor(&mut c, Some(&skeleton))?;
    model.skeleton = Some(skeleton);
    Ok(model)
}

/// Decodes a `.MAN` compressed keyframe clip using exact conjugate x reflection quaternion mapping.
pub fn decode_man(bytes: &[u8]) -> Result<AnimationClipAsset, AssetError> {
    let mut c = ByteCursor::new(bytes);
    let mut clip = AnimationClipAsset::default();
    let mut sample_pos_min = 0.0f32;
    let mut sample_pos_scale = 0.0f32;
    let mut saw_header = false;
    let mut saw_samples = false;

    while c.remaining() >= 6 {
        let chunk_type = c.read_u16()?;
        let chunk_size = c.read_u32()? as usize;
        let payload_start = c.pos();
        let chunk_end =
            payload_start
                .checked_add(chunk_size)
                .ok_or_else(|| AssetError::Malformed {
                    format: "MAN",
                    offset: payload_start,
                    message: "chunk size overflow".into(),
                })?;
        if chunk_end > c.len() {
            return Err(AssetError::Malformed {
                format: "MAN",
                offset: payload_start,
                message: format!(
                    "chunk 0x{chunk_type:04X} size {chunk_size} exceeds file length {}",
                    c.len()
                ),
            });
        }

        match chunk_type {
            MAN_CHUNK_HEADER => {
                let _version = c.read_u16()?;
                clip.name = read_compact_line(&mut c, false)?;
                clip.layer = c.read_u32()?;
                clip.frame_count = c.read_u32()?;
                clip.node_count = c.read_u32()?;
                clip.fps = c.read_f32()?;
                let _fps_source = c.read_f32()?;
                sample_pos_min = c.read_f32()?;
                sample_pos_scale = c.read_f32()?;
                let min = SourcePoint([c.read_f32()?, c.read_f32()?, c.read_f32()?]);
                let max = SourcePoint([c.read_f32()?, c.read_f32()?, c.read_f32()?]);
                clip.bounds = SourceAabb { min, max }.to_world();
                clip.next = read_compact_line(&mut c, false)?;
                saw_header = true;
            }
            MAN_CHUNK_SAMPLES => {
                saw_samples = true;
                clip.checksum = c.read_u32()?;
                let node_count = clip.node_count as usize;
                let frame_count = clip.frame_count as usize;
                let _ = c.guarded_capacity(node_count, 4)?;
                let mut node_indices = Vec::with_capacity(node_count);
                for _ in 0..node_count {
                    let raw = c.read_u32()?;
                    node_indices.push(BoneIndex(raw as u16));
                }
                clip.node_indices = node_indices;

                let sample_count =
                    node_count
                        .checked_mul(frame_count)
                        .ok_or_else(|| AssetError::Malformed {
                            format: "MAN",
                            offset: c.pos(),
                            message: "sample count overflow".into(),
                        })?;
                let _ = c.guarded_capacity(sample_count, 12)?;
                let mut samples = Vec::with_capacity(sample_count);
                for _ in 0..sample_count {
                    let rotation = decode_man_quaternion(&mut c)?;
                    let translation =
                        decode_man_position(&mut c, sample_pos_scale, sample_pos_min)?;
                    samples.push(AnimationSample {
                        rotation,
                        translation,
                    });
                }
                clip.samples = samples;
            }
            _ => {}
        }

        c.seek(chunk_end)?;
    }

    if !saw_header || !saw_samples {
        return Err(AssetError::Malformed {
            format: "MAN",
            offset: 0,
            message: "missing required MAN header/samples chunk".into(),
        });
    }

    Ok(clip)
}

/// Decodes a raw 3x`u16` `.MAN` quantized quaternion into Ferrum world space (RH).
///
/// Exposed for unit-test verification of the conjugate x Z-reflection identity.
pub fn dequantize_man_quaternion(raw: [u16; 3]) -> Quat {
    let rx = (f32::from(raw[0]) - SAMPLE_ROTATION_MID) * SAMPLE_ROTATION_SCALE;
    let ry = (f32::from(raw[1]) - SAMPLE_ROTATION_MID) * SAMPLE_ROTATION_SCALE;
    let rz = (f32::from(raw[2]) - SAMPLE_ROTATION_MID) * SAMPLE_ROTATION_SCALE;
    let len_sq = rx * rx + ry * ry + rz * rz;
    let (qx, qy, qz, qw) = if len_sq > 1.0 {
        let inv = len_sq.sqrt().recip();
        (rx * inv, ry * inv, rz * inv, 0.0)
    } else {
        (rx, ry, rz, (1.0 - len_sq).sqrt())
    };
    // ZenGin .MAN stores the conjugated/transposed quaternion relative to standard column-vector
    // convention; composing conjugate `(-qx, -qy, -qz, qw)` with Z-reflection `SourceQuat::to_world`
    // yields `(+qx, +qy, -qz, +qw)`.
    SourceQuat([-qx, -qy, -qz, qw]).to_world()
}

fn decode_man_quaternion(c: &mut ByteCursor<'_>) -> Result<Quat, AssetError> {
    let raw = [c.read_u16()?, c.read_u16()?, c.read_u16()?];
    Ok(dequantize_man_quaternion(raw))
}

fn decode_man_position(c: &mut ByteCursor<'_>, scale: f32, min: f32) -> Result<Vec3, AssetError> {
    let px = f32::from(c.read_u16()?) * scale + min;
    let py = f32::from(c.read_u16()?) * scale + min;
    let pz = f32::from(c.read_u16()?) * scale + min;
    Ok(SourcePoint([px, py, pz]).to_world())
}

fn decode_mdh_from_cursor(c: &mut ByteCursor<'_>) -> Result<SkeletonAsset, AssetError> {
    let mut skeleton = SkeletonAsset::default();
    let mut saw_hierarchy = false;
    let mut saw_end = false;

    while c.remaining() >= 6 {
        let chunk_type = c.read_u16()?;
        let chunk_size = c.read_u32()? as usize;
        let payload_start = c.pos();
        let chunk_end =
            payload_start
                .checked_add(chunk_size)
                .ok_or_else(|| AssetError::Malformed {
                    format: "MDH",
                    offset: payload_start,
                    message: "chunk size overflow".into(),
                })?;
        if chunk_end > c.len() {
            return Err(AssetError::Malformed {
                format: "MDH",
                offset: payload_start,
                message: format!(
                    "chunk 0x{chunk_type:04X} size {chunk_size} exceeds file length {}",
                    c.len()
                ),
            });
        }

        match chunk_type {
            MDH_CHUNK_HIERARCHY => {
                let _version = c.read_u32()?;
                let node_count = usize::from(c.read_u16()?);
                let _ = c.guarded_capacity(node_count, 66)?;
                let mut bones = Vec::with_capacity(node_count);
                for _ in 0..node_count {
                    let name = read_compact_line(c, false)?;
                    let parent_raw = c.read_i16()?;
                    let parent = if parent_raw < 0 {
                        None
                    } else {
                        Some(BoneIndex(parent_raw as u16))
                    };
                    let mut m = [0.0f32; 16];
                    for entry in &mut m {
                        *entry = c.read_f32()?;
                    }
                    let local_bind = SourceMat4::from_row_major(m).to_world_mat4();
                    bones.push(BoneData {
                        name,
                        parent,
                        local_bind,
                        inverse_bind: Mat4::IDENTITY,
                    });
                }

                let b_min = SourcePoint([c.read_f32()?, c.read_f32()?, c.read_f32()?]);
                let b_max = SourcePoint([c.read_f32()?, c.read_f32()?, c.read_f32()?]);
                skeleton.bounds = SourceAabb {
                    min: b_min,
                    max: b_max,
                }
                .to_world();

                let c_min = SourcePoint([c.read_f32()?, c.read_f32()?, c.read_f32()?]);
                let c_max = SourcePoint([c.read_f32()?, c.read_f32()?, c.read_f32()?]);
                skeleton.collision_bounds = SourceAabb {
                    min: c_min,
                    max: c_max,
                }
                .to_world();

                let root_tr = SourcePoint([c.read_f32()?, c.read_f32()?, c.read_f32()?]).to_world();
                skeleton.root_translation = root_tr;
                skeleton.checksum = c.read_u32()?;

                // Root nodes compose with `root_translation`: M_local[root] = M_node[root] * T(root_tr).
                let root_tr_mat = Mat4::from_translation(root_tr);
                for bone in &mut bones {
                    if bone.parent.is_none() {
                        bone.local_bind *= root_tr_mat;
                    }
                }

                skeleton.bones = bones;
                let world_bind = skeleton.compute_world_bind_poses();
                for (bone, world_mat) in skeleton.bones.iter_mut().zip(world_bind) {
                    // Singular bind matrices occur in malformed or intentionally zero-scaled
                    // MDH data; never produce NaN/inf that poisons downstream skinning.
                    bone.inverse_bind = if world_mat.determinant().abs() > 1e-8 {
                        world_mat.inverse()
                    } else {
                        Mat4::IDENTITY
                    };
                }

                saw_hierarchy = true;
                c.seek(chunk_end)?;
            }
            MDH_CHUNK_END => {
                saw_end = true;
                c.seek(chunk_end)?;
                break;
            }
            _ => {
                c.seek(chunk_end)?;
            }
        }
    }

    if !saw_hierarchy || !saw_end {
        return Err(AssetError::Malformed {
            format: "MDH",
            offset: 0,
            message: "missing required MDH hierarchy/end chunk".into(),
        });
    }

    Ok(skeleton)
}

fn decode_mdm_from_cursor(
    c: &mut ByteCursor<'_>,
    skeleton: Option<&SkeletonAsset>,
) -> Result<SkinnedModelAsset, AssetError> {
    let world_bind = skeleton.map(SkeletonAsset::compute_world_bind_poses);
    let mut model = SkinnedModelAsset::default();
    let mut attachment_names: Vec<CompactString> = Vec::new();
    let mut attachments_seen = 0usize;
    let mut saw_any_chunk = false;

    while c.remaining() >= 6 {
        let chunk_type = c.read_u16()?;
        let chunk_size = c.read_u32()? as usize;
        let payload_start = c.pos();
        saw_any_chunk = true;

        match chunk_type {
            MDM_CHUNK_NODES => {
                let chunk_end = checked_chunk_end("MDM", payload_start, chunk_size, c.len())?;
                let node_count = usize::from(c.read_u16()?);
                attachment_names.reserve(node_count);
                for _ in 0..node_count {
                    attachment_names.push(read_compact_line(c, true)?);
                }
                c.seek(chunk_end)?;
            }
            MDM_CHUNK_PROTO => {
                let chunk_end = checked_chunk_end("MDM", payload_start, chunk_size, c.len())?;
                let section = c.read_bytes(chunk_size)?;
                let mrm = decode_mrm_section(section)?;
                let bone_name = attachment_names
                    .get(attachments_seen)
                    .cloned()
                    .unwrap_or_default();
                attachments_seen += 1;
                for submesh in mrm.submeshes {
                    model.attachments.push((bone_name.clone(), submesh));
                }
                c.seek(chunk_end)?;
            }
            MDM_CHUNK_SOFTSKINS => {
                // Quirk: ZenGin's `0xD030` chunk_size does NOT include the SoftSkinMesh bodies!
                // Read them directly from the outer stream without seeking back to payload_start + chunk_size.
                model.checksum = c.read_u32()?;
                let mesh_count = usize::from(c.read_u16()?);
                for _ in 0..mesh_count {
                    decode_soft_skin_mesh(c, world_bind.as_deref(), &mut model)?;
                }
            }
            MDM_CHUNK_END => {
                let chunk_end = checked_chunk_end("MDM", payload_start, chunk_size, c.len())?;
                c.seek(chunk_end)?;
                break;
            }
            _ => {
                let chunk_end = checked_chunk_end("MDM", payload_start, chunk_size, c.len())?;
                c.seek(chunk_end)?;
            }
        }
    }

    if !saw_any_chunk {
        return Err(AssetError::Malformed {
            format: "MDM",
            offset: 0,
            message: "empty or truncated MDM stream".into(),
        });
    }

    Ok(model)
}

#[derive(Clone, Copy)]
struct RawSkinWeight {
    weight: f32,
    local_pos: Vec3,
    node_index: u8,
}

fn decode_soft_skin_mesh(
    c: &mut ByteCursor<'_>,
    world_bind: Option<&[Mat4]>,
    out_model: &mut SkinnedModelAsset,
) -> Result<(), AssetError> {
    let mut raw_mrm = None;
    let mut vertex_weights: Vec<Vec<RawSkinWeight>> = Vec::new();

    while c.remaining() >= 6 {
        let chunk_type = c.read_u16()?;
        let chunk_size = c.read_u32()? as usize;
        let payload_start = c.pos();
        let chunk_end = checked_chunk_end("SoftSkinMesh", payload_start, chunk_size, c.len())?;

        match chunk_type {
            SSM_CHUNK_PROTO => {
                let section = c.read_bytes(chunk_size)?;
                raw_mrm = Some(decode_mrm_section_with_mapping(section)?);
            }
            SSM_CHUNK_NODES => {
                let weight_buffer_size = c.read_u32()? as usize;
                let weight_buffer_end =
                    c.pos().checked_add(weight_buffer_size).ok_or_else(|| {
                        AssetError::Malformed {
                            format: "SoftSkinMesh",
                            offset: c.pos(),
                            message: "weight buffer size overflow".into(),
                        }
                    })?;
                if weight_buffer_end > chunk_end {
                    return Err(AssetError::Malformed {
                        format: "SoftSkinMesh",
                        offset: c.pos(),
                        message: "weight buffer exceeds 0xB1FF chunk bounds".into(),
                    });
                }

                let vert_count = raw_mrm.as_ref().map_or(0, |m| m.shared_positions.len());
                vertex_weights = Vec::with_capacity(vert_count);
                for _ in 0..vert_count {
                    let count = c.read_u32()? as usize;
                    let _ = c.guarded_capacity(count, 17)?;
                    let mut list = Vec::with_capacity(count);
                    for _ in 0..count {
                        let weight = c.read_f32()?;
                        let lx = c.read_f32()?;
                        let ly = c.read_f32()?;
                        let lz = c.read_f32()?;
                        let node_index = c.read_u8()?;
                        list.push(RawSkinWeight {
                            weight,
                            local_pos: SourcePoint([lx, ly, lz]).to_world(),
                            node_index,
                        });
                    }
                    vertex_weights.push(list);
                }
                c.seek(weight_buffer_end)?;
            }
            SSM_CHUNK_END => {
                c.seek(chunk_end)?;
                break;
            }
            _ => {}
        }

        c.seek(chunk_end)?;
    }

    let Some(raw) = raw_mrm else {
        return Ok(());
    };

    let vert_count = raw.shared_positions.len();
    let mut shared_influences = vec![SkinInfluence::default(); vert_count];
    let mut bind_positions = raw.shared_positions.clone();

    for (vi, raw_list) in vertex_weights.iter().enumerate() {
        if raw_list.is_empty() {
            shared_influences[vi] = SkinInfluence {
                joint_indices: [0, 0, 0, 0],
                joint_weights: [1.0, 0.0, 0.0, 0.0],
            };
            continue;
        }

        // Keep top-4 influences by weight descending and renormalize.
        let mut sorted = raw_list.clone();
        sorted.sort_by(|a, b| b.weight.total_cmp(&a.weight));
        sorted.truncate(4);

        let weight_sum: f32 = sorted.iter().map(|w| w.weight.max(0.0)).sum();
        let mut influence = SkinInfluence::default();
        let mut p_bind = Vec3::ZERO;
        let mut bone_world_positions = [Vec3::ZERO; 4];
        let mut valid_world_count = 0usize;

        for (slot, entry) in sorted.iter().enumerate() {
            let norm_w = if weight_sum > 0.0 {
                entry.weight.max(0.0) / weight_sum
            } else if slot == 0 {
                1.0
            } else {
                0.0
            };
            influence.joint_indices[slot] = u16::from(entry.node_index);
            influence.joint_weights[slot] = norm_w;

            if let Some(wb) = world_bind
                && let Some(&mat) = wb.get(usize::from(entry.node_index))
            {
                let wp = mat.transform_point3(entry.local_pos);
                p_bind += wp * norm_w;
                bone_world_positions[valid_world_count] = wp;
                valid_world_count += 1;
            }
        }

        shared_influences[vi] = influence;
        if world_bind.is_some() && valid_world_count > 0 {
            bind_positions[vi] = p_bind;
            for &wp in &bone_world_positions[..valid_world_count] {
                let dev = (wp - p_bind).length();
                if dev > out_model.max_bind_pose_deviation {
                    out_model.max_bind_pose_deviation = dev;
                }
            }
        }
    }

    for (mut submesh, pos_indices) in raw.mesh.submeshes.into_iter().zip(raw.submesh_pos_indices) {
        let mut influences = Vec::with_capacity(submesh.positions.len());
        for (w_idx, &pos_idx) in pos_indices.iter().enumerate() {
            let pi = pos_idx as usize;
            if let Some(&inf) = shared_influences.get(pi) {
                influences.push(inf);
            } else {
                influences.push(SkinInfluence {
                    joint_indices: [0, 0, 0, 0],
                    joint_weights: [1.0, 0.0, 0.0, 0.0],
                });
            }
            if world_bind.is_some()
                && let Some(&bp) = bind_positions.get(pi)
                && let Some(dst) = submesh.positions.get_mut(w_idx)
            {
                *dst = bp;
            }
        }
        out_model.submeshes.push(submesh);
        out_model.skin_influences.push(influences);
    }

    Ok(())
}

fn compute_bone_world_bind(
    idx: usize,
    bones: &[BoneData],
    world: &mut [Mat4],
    computed: &mut [bool],
    depth: usize,
) -> Mat4 {
    if computed[idx] {
        return world[idx];
    }
    if depth >= bones.len() {
        // Cycle guard for malformed files.
        computed[idx] = true;
        world[idx] = bones[idx].local_bind;
        return world[idx];
    }
    let mat = match bones[idx].parent {
        Some(parent) if (parent.0 as usize) < bones.len() => {
            let p_mat =
                compute_bone_world_bind(parent.0 as usize, bones, world, computed, depth + 1);
            p_mat * bones[idx].local_bind
        }
        _ => bones[idx].local_bind,
    };
    world[idx] = mat;
    computed[idx] = true;
    mat
}

fn checked_chunk_end(
    format: &'static str,
    payload_start: usize,
    chunk_size: usize,
    file_len: usize,
) -> Result<usize, AssetError> {
    let chunk_end = payload_start
        .checked_add(chunk_size)
        .ok_or_else(|| AssetError::Malformed {
            format,
            offset: payload_start,
            message: "chunk size overflow".into(),
        })?;
    if chunk_end > file_len {
        return Err(AssetError::Malformed {
            format,
            offset: payload_start,
            message: format!("chunk size {chunk_size} exceeds file length {file_len}"),
        });
    }
    Ok(chunk_end)
}

fn read_compact_line(c: &mut ByteCursor<'_>, skip_ws: bool) -> Result<CompactString, AssetError> {
    let raw = c.read_zen_line(skip_ws)?;
    Ok(CompactString::from(String::from_utf8_lossy(raw).as_ref()))
}
