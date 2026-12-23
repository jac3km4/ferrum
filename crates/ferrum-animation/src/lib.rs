//! Skeletal, overlay, root-motion, and morph animation subsystem.

pub mod events;
pub mod layer;
pub mod morph;
pub mod overlay;
pub mod root_motion;
pub mod systems;

use bevy_app::{App, FixedUpdate, Plugin, Update};
use bevy_ecs::schedule::IntoScheduleConfigs;
use ferrum_core::{SimSet, VisualSet};

pub use events::{
    AnimEventKind, FiredAnimEvent, event_type_tag_name, scan_crossed_events,
    scan_crossed_events_reverse,
};
pub use layer::{
    AnimController, AnimLayer, AnimPlayRequest, AnimStepOutput, BoneBlendKind, BonePose,
    ClipLibrary, MAX_BONES, locomotion_clip_candidates, shortest_arc_slerp,
};
pub use morph::{ActiveMorph, MorphController};
pub use overlay::{ActiveOverlay, OverlayStack, ResolvedAnim};
pub use root_motion::{
    ROOT_MOTION_EPSILON, clip_has_root_motion, extract_root_motion_delta, root_node_slot,
    sample_root_translation, strip_root_translation,
};
pub use systems::{
    MorphMeshTarget, SkeletonJoints, advance_morph_animations, advance_skeletal_animations,
    upload_morph_meshes, upload_skeletal_poses,
};

/// Registers skeletal timeline advancement, root-motion extraction, frame-tag observers,
/// morph evaluation, and FK pose upload systems.
#[derive(Debug, Default, Clone, Copy)]
pub struct AnimationPlugin;

impl Plugin for AnimationPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<ClipLibrary>()
            .add_systems(
                FixedUpdate,
                (advance_skeletal_animations, advance_morph_animations).in_set(SimSet::Animation),
            )
            .add_systems(
                Update,
                (upload_skeletal_poses, upload_morph_meshes).in_set(VisualSet::PoseUpload),
            );
    }
}
