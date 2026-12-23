//! ECS systems for `SimSet::Animation` (timeline advance, root-motion extraction, frame-tag
//! observers) and `VisualSet::PoseUpload` (FK pose upload to Bevy `SkinnedMesh` joints and
//! `.MMB` morph vertex buffers).

use bevy_asset::{Assets, Handle};
use bevy_ecs::change_detection::DetectChanges;
use bevy_ecs::prelude::{Commands, Component, Entity, Local, Query, Res, ResMut};
use bevy_mesh::{Mesh, VertexAttributeValues};
use bevy_time::{Fixed, Time};
use bevy_transform::components::Transform;
use ferrum_assets::{AnimationClipAsset, ModelScriptAsset, MorphMeshAsset, SkeletonAsset};
use ferrum_core::{AnimTagReached, LogicalTransform, RootMotionDelta};
use glam::Vec3;

use crate::layer::{AnimController, ClipLibrary};
use crate::morph::MorphController;

/// Maps a skeletal actor's `BoneIndex` slots (`0..bone_count`) to Bevy joint entities.
///
/// Any rigid attachment (`ZS_RIGHTHAND`, `ZS_SWORD`, `ZS_BOW`, `BIP01 HEAD`, etc.) can be
/// attached directly as `ChildOf(joints.find_slot(skeleton, "ZS_RIGHTHAND"))`!
#[derive(Component, Clone, Debug, Default)]
pub struct SkeletonJoints {
    pub entities: Vec<Entity>,
}

impl SkeletonJoints {
    /// Looks up the Bevy joint `Entity` for a named bone or `ZS_*` slot.
    pub fn find_slot(&self, skeleton: &SkeletonAsset, slot_name: &str) -> Option<Entity> {
        let idx = skeleton.find_bone(slot_name)?;
        self.entities.get(idx.0 as usize).copied()
    }
}

/// Links a [`MorphController`] entity to its live Bevy submesh `Handle<Mesh>` instances so
/// `VisualSet::PoseUpload` can update `ATTRIBUTE_POSITION` in-place.
#[derive(Component, Clone, Debug, Default)]
pub struct MorphMeshTarget {
    pub submesh_handles: Vec<Handle<Mesh>>,
}

/// Advances all [`AnimController`] timelines in `FixedUpdate` (`SimSet::Animation`), triggers
/// [`AnimTagReached`] observers on exact frame crossings, and writes world-space
/// [`RootMotionDelta`] for `ferrum-kinematics`.
pub fn advance_skeletal_animations(
    mut commands: Commands,
    time: Res<Time<Fixed>>,
    scripts: Res<Assets<ModelScriptAsset>>,
    clips: Res<Assets<AnimationClipAsset>>,
    library: Res<ClipLibrary>,
    mut query: Query<(
        Entity,
        &mut AnimController,
        Option<&LogicalTransform>,
        Option<&mut RootMotionDelta>,
        Option<&SkeletonJoints>,
    )>,
) {
    let dt = time.delta_secs();
    if dt <= 0.0 {
        return;
    }

    for (entity, mut controller, logical, root_motion, joints) in &mut query {
        if joints.is_none() {
            continue;
        }
        let out = controller.step(dt, &scripts, &clips, &library);

        if let Some(mut rm) = root_motion
            && out.root_motion_local != Vec3::ZERO
        {
            let world_delta = if let Some(lt) = logical {
                lt.0.rotation * out.root_motion_local
            } else {
                out.root_motion_local
            };
            rm.0 = world_delta;
        }

        for ev in out.fired_events {
            commands.trigger(AnimTagReached {
                entity,
                tag: ev.tag_name,
                frame: ev.frame,
            });
        }
    }
}

/// Advances all [`MorphController`] tracks in `FixedUpdate` (`SimSet::Animation`).
pub fn advance_morph_animations(
    time: Res<Time<Fixed>>,
    morph_assets: Res<Assets<MorphMeshAsset>>,
    mut query: Query<&mut MorphController>,
) {
    let dt = time.delta_secs();
    if dt <= 0.0 {
        return;
    }

    for mut morph in &mut query {
        let Some(handle) = &morph.asset else {
            continue;
        };
        let Some(asset) = morph_assets.get(handle) else {
            continue;
        };
        morph.advance(asset, dt);
    }
}

/// Evaluates blended local bone poses and uploads them directly onto Bevy `SkinnedMesh` joint
/// entities in `Update` (`VisualSet::PoseUpload`).
pub fn upload_skeletal_poses(
    skeletons: Res<Assets<SkeletonAsset>>,
    clips: Res<Assets<AnimationClipAsset>>,
    mut controllers: Query<(&mut AnimController, &SkeletonJoints)>,
    mut joint_transforms: Query<&mut Transform>,
) {
    for (mut controller, joints) in &mut controllers {
        if !controller.pose_dirty && !controller.is_changed() {
            continue;
        }
        let Some(skel_handle) = &controller.skeleton else {
            continue;
        };
        let Some(skeleton) = skeletons.get(skel_handle) else {
            continue;
        };

        controller.evaluate_local_pose(skeleton, &clips);
        controller.pose_dirty = false;

        for (pose, &joint_entity) in controller.current_pose.iter().zip(&joints.entities) {
            if let Ok(mut tf) = joint_transforms.get_mut(joint_entity) {
                tf.translation = pose.translation;
                tf.rotation = pose.rotation;
            }
        }
    }
}

/// Evaluates dirty [`MorphController`] vertex deltas and updates Bevy `Mesh` `ATTRIBUTE_POSITION`
/// buffers in `Update` (`VisualSet::PoseUpload`).
pub fn upload_morph_meshes(
    morph_assets: Res<Assets<MorphMeshAsset>>,
    meshes: Option<ResMut<Assets<Mesh>>>,
    mut query: Query<(&mut MorphController, &MorphMeshTarget)>,
    mut shared_positions: Local<Vec<glam::Vec3>>,
) {
    let Some(mut meshes) = meshes else {
        return;
    };
    shared_positions.clear();

    for (mut morph, target) in &mut query {
        if !morph.dirty {
            continue;
        }
        let Some(asset_handle) = &morph.asset else {
            continue;
        };
        let Some(asset) = morph_assets.get(asset_handle) else {
            continue;
        };

        morph.evaluate_positions(asset, &mut shared_positions);
        morph.dirty = false;

        for (mesh_handle, pos_indices) in target
            .submesh_handles
            .iter()
            .zip(&asset.submesh_pos_indices)
        {
            let Some(mut mesh) = meshes.get_mut(mesh_handle) else {
                continue;
            };
            if let Some(VertexAttributeValues::Float32x3(positions)) =
                mesh.attribute_mut(Mesh::ATTRIBUTE_POSITION)
            {
                for (dst, &pi) in positions.iter_mut().zip(pos_indices) {
                    if let Some(&p) = shared_positions.get(pi as usize) {
                        *dst = p.to_array();
                    }
                }
            }
        }
    }
}
