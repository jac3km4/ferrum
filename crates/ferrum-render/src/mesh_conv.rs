//! Conversion from decoded `ferrum-assets` geometry and texture names into Bevy 0.20 meshes.

use bevy_asset::RenderAssetUsages;
use bevy_mesh::skinning::SkinnedMeshInverseBindposes;
use bevy_mesh::{Indices, Mesh, PrimitiveTopology, VertexAttributeValues};
use ferrum_assets::{SkeletonAsset, SkinInfluence, SubMeshData};

/// Converts a decoded world-space [`SubMeshData`] into a GPU-ready Bevy [`Mesh`].
pub fn submesh_to_bevy_mesh(sub: &SubMeshData) -> Mesh {
    let positions: Vec<[f32; 3]> = sub.positions.iter().map(|p| [p.x, p.y, p.z]).collect();
    let normals: Vec<[f32; 3]> = sub.normals.iter().map(|n| [n.x, n.y, n.z]).collect();
    let uvs: Vec<[f32; 2]> = sub.uvs.iter().map(|uv| [uv.x, uv.y]).collect();

    Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::default(),
    )
    .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
    .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, normals)
    .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, uvs)
    .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, sub.colors.clone())
    .with_inserted_indices(Indices::U32(sub.indices.clone()))
}

/// Converts a decoded soft-skinned [`SubMeshData`] and its per-vertex [`SkinInfluence`]s into a
/// GPU-ready Bevy `SkinnedMesh` [`Mesh`] with `ATTRIBUTE_JOINT_INDEX` and `ATTRIBUTE_JOINT_WEIGHT`.
pub fn submesh_to_skinned_bevy_mesh(sub: &SubMeshData, influences: &[SkinInfluence]) -> Mesh {
    let joint_indices: Vec<[u16; 4]> = influences.iter().map(|i| i.joint_indices).collect();
    let joint_weights: Vec<[f32; 4]> = influences.iter().map(|i| i.joint_weights).collect();

    let mut mesh = submesh_to_bevy_mesh(sub);
    mesh.insert_attribute(
        Mesh::ATTRIBUTE_JOINT_INDEX,
        VertexAttributeValues::Uint16x4(joint_indices),
    );
    mesh.insert_attribute(Mesh::ATTRIBUTE_JOINT_WEIGHT, joint_weights);
    let _ = mesh.generate_skinned_mesh_bounds();
    mesh
}

/// Builds Bevy's [`SkinnedMeshInverseBindposes`] asset directly from a decoded [`SkeletonAsset`].
pub fn skeleton_inverse_bindposes(skeleton: &SkeletonAsset) -> SkinnedMeshInverseBindposes {
    let mats: Vec<_> = skeleton.bones.iter().map(|b| b.inverse_bind).collect();
    SkinnedMeshInverseBindposes::from(mats)
}

/// Converts a raw material texture name (e.g. `"STONE_01.TGA"`) into its compiled VFS `.TEX`
/// basename (e.g. `"STONE_01-C.TEX"`).
pub fn resolve_compiled_tex_name(raw_name: &str) -> Option<String> {
    let trimmed = raw_name.trim();
    if trimmed.is_empty() {
        return None;
    }
    let stem = trimmed.rsplit_once('.').map_or(trimmed, |(base, _)| base);
    if stem.is_empty() {
        return None;
    }
    let upper = stem.to_ascii_uppercase();
    if upper.ends_with("-C") {
        Some(format!("{upper}.TEX"))
    } else {
        Some(format!("{upper}-C.TEX"))
    }
}

/// Discovers sequential `_A0`, `_A1`, ... animated texture frame names present in the VFS.
pub fn discover_animated_tex_frames(
    raw_name: &str,
    mut vfs_exists: impl FnMut(&str) -> bool,
) -> Vec<String> {
    let Some(first) = resolve_compiled_tex_name(raw_name) else {
        return Vec::new();
    };
    let Some(base_stem) = first.strip_suffix("-C.TEX") else {
        return if vfs_exists(&first) {
            vec![first]
        } else {
            Vec::new()
        };
    };

    let Some(prefix) = base_stem.strip_suffix("_A0") else {
        return if vfs_exists(&first) {
            vec![first]
        } else {
            Vec::new()
        };
    };

    let mut frames = Vec::new();
    for idx in 0u32..64 {
        let candidate = format!("{prefix}_A{idx}-C.TEX");
        if vfs_exists(&candidate) {
            frames.push(candidate);
        } else {
            break;
        }
    }
    frames
}
