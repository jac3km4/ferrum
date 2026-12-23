//! Collision and kinematics crate backed by `parry3d` 0.31 (`glam`-native).

pub mod collision;
pub mod combat;
pub mod ellipsoid;
pub mod layers;
pub mod motor;
pub mod projectile;
pub mod systems;

use bevy_app::{App, FixedUpdate, Plugin, Update};
use bevy_ecs::schedule::IntoScheduleConfigs;
use bevy_time::{Fixed, Time};
use ferrum_core::{SimSet, VisualSet};

pub use collision::{CollisionWorld, RayHit, SweepHit};
pub use combat::{WeaponArc, WeaponArcHit, query_weapon_arc};
pub use ellipsoid::{
    ActorEllipsoid, resolve_actor_overlap, resolve_actor_overlaps_broadphase,
    resolve_actor_overlaps_unified,
};
pub use layers::{CollisionMask, TriangleMeta};
pub use motor::{
    GRAVITY, KinematicBody, LadderAttach, LedgeTier, MotorEvent, MotorOutcome, MotorState,
    MotorTuning, dismount_ladder, dismount_ladder_status, enter_ladder, probe_ledge, step_motor,
    step_motor_excluding,
};
pub use projectile::{Projectile, ProjectileKind, step_projectile};
pub use systems::{
    interpolate_kinematic_transforms, step_kinematic_motors, step_projectiles,
    sync_static_actor_colliders,
};

/// Registers [`CollisionWorld`] and kinematic fixed-timestep + interpolation systems.
#[derive(Debug, Clone, Copy)]
pub struct KinematicsPlugin {
    pub fixed_hz: f64,
}

impl Default for KinematicsPlugin {
    fn default() -> Self {
        Self { fixed_hz: 60.0 }
    }
}

impl Plugin for KinematicsPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(Time::<Fixed>::from_hz(self.fixed_hz))
            .init_resource::<CollisionWorld>()
            .add_systems(
                FixedUpdate,
                (
                    sync_static_actor_colliders,
                    step_kinematic_motors,
                    step_projectiles,
                )
                    .chain()
                    .in_set(SimSet::Kinematics),
            )
            .add_systems(
                Update,
                interpolate_kinematic_transforms.in_set(VisualSet::Interpolate),
            );
    }
}
