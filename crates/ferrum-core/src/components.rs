//! Shared pure ECS components and resources used across engine layers.

use bevy_camera::visibility::Visibility;
use bevy_ecs::prelude::{Component, ReflectComponent, Resource};
use bevy_reflect::Reflect;
use bevy_transform::components::Transform;
use glam::Vec3;
use serde::{Deserialize, Serialize};

use crate::ids::ObjectFlags;

/// Metadata shared by world objects originating from a level file or spawned dynamically.
#[derive(Component, Reflect, Debug, Clone, Default)]
#[reflect(Component)]
pub struct WorldObject {
    pub name: String,
    pub flags: ObjectFlags,
}

/// Persistence marker: only entities with `Persistent` are captured by `ferrum-save`.
#[derive(Component, Reflect, Debug, Default, Clone, Copy)]
#[reflect(Component)]
pub struct Persistent;

/// Previous fixed-tick transform used for smooth `Update` visual interpolation.
#[derive(Component, Debug, Clone, Copy, Default)]
pub struct PrevTransform(pub Transform);

/// Authoritative fixed-tick simulation transform interpolated into [`Transform`] during `Update`.
#[derive(Component, Debug, Clone, Copy, Default)]
pub struct LogicalTransform(pub Transform);

/// Reflected appearance metadata allowing save quickload to rebuild actor visuals.
#[derive(Component, Reflect, Default, Debug, Clone)]
#[reflect(Component)]
pub struct ActorVisual {
    pub skeleton_prefix: String,
    pub is_human: bool,
    pub body_stem: String,
    pub head_stem: String,
    pub body_tex: u16,
    pub body_color: u16,
    pub head_tex: u16,
    pub teeth_tex: u16,
}

/// Composable actor marker component (player hero, NPCs, creatures).
#[derive(Component, Reflect, Default, Debug, Clone, Copy)]
#[reflect(Component)]
#[require(
    Transform,
    PrevTransform,
    LogicalTransform,
    Visibility,
    WorldObject,
    Persistent,
    ActorIntent,
    RootMotionDelta
)]
pub struct Actor;

/// Composable world/inventory item component.
#[derive(Component, Reflect, Default, Debug, Clone, Copy)]
#[reflect(Component)]
#[require(Transform, Visibility, WorldObject, Persistent)]
pub struct WorldItem {
    pub stack_count: u32,
}

/// Immutable Daedalus item metadata cached once at spawn to avoid per-tick VM lookups.
#[derive(Component, Reflect, Default, Debug, Clone)]
#[reflect(Component)]
pub struct WorldItemMetadata {
    pub visual: String,
    pub visual_change: String,
    pub item_type: i32,
    pub mainflag: i32,
    pub flags: i32,
}

/// Normalized high-level locomotion & action intent produced by player input or AI.
#[derive(Component, Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct ActorIntent {
    /// Desired horizontal movement vector in world space (length clamped to `0..=1`).
    pub move_dir: Vec3,
    /// Desired yaw angular velocity in radians per second when stationary.
    pub turn_rate: f32,
    /// Optional absolute facing yaw target (radians) used while stationary.
    pub desired_yaw: Option<f32>,
    pub jump: bool,
    pub sprint: bool,
    pub sneak: bool,
    pub dive_delta: f32,
    /// Optional raw camera-independent climb axis (`+1` up, `-1` down) for ladder traversal.
    pub climb_input: Option<f32>,
    /// Optional explicit movement speed in m/s (e.g. NPC routine walking pace).
    pub speed: Option<f32>,
}

/// Per-tick world-space root-motion displacement extracted by `ferrum-animation`
/// and consumed by `ferrum-kinematics`.
#[derive(Component, Debug, Clone, Copy, Default, PartialEq)]
pub struct RootMotionDelta(pub Vec3);

/// Deterministic simulation world clock (`SimSet::Clock`).
#[derive(Resource, Reflect, Debug, Clone, Copy)]
pub struct WorldClock {
    /// Zero-based in-game day counter.
    pub day: u32,
    /// Seconds elapsed since midnight (`0.0..86_400.0`).
    pub seconds_of_day: f32,
    /// In-game seconds advanced per real simulation second.
    pub time_scale: f32,
    /// Monotonic fixed-timestep counter.
    pub tick: u64,
}

impl Default for WorldClock {
    fn default() -> Self {
        Self {
            day: 0,
            seconds_of_day: 8.0 * 3600.0,
            time_scale: 14.4,
            tick: 0,
        }
    }
}

impl WorldClock {
    /// Seconds in one full in-game day.
    pub const SECONDS_PER_DAY: f32 = 86_400.0;

    /// Advances the clock by `dt_secs` real simulation seconds.
    pub fn advance(&mut self, dt_secs: f32) {
        self.tick = self.tick.saturating_add(1);
        if !dt_secs.is_finite() || dt_secs <= 0.0 || !self.time_scale.is_finite() {
            return;
        }
        let delta = f64::from(dt_secs) * f64::from(self.time_scale.max(0.0));
        let total = f64::from(self.seconds_of_day) + delta;
        if !total.is_finite() {
            return;
        }
        let day_secs = f64::from(Self::SECONDS_PER_DAY);
        let days = (total / day_secs).floor();
        let day_delta = days.clamp(0.0, f64::from(u32::MAX)) as u32;
        self.day = self.day.saturating_add(day_delta);
        self.seconds_of_day = (total - days * day_secs).rem_euclid(day_secs) as f32;
    }

    /// Current hour of day (`0..24`).
    pub fn hour(self) -> u32 {
        (self.seconds_of_day / 3600.0) as u32 % 24
    }

    /// Current minute of the current hour (`0..60`).
    pub fn minute(self) -> u32 {
        ((self.seconds_of_day % 3600.0) / 60.0) as u32 % 60
    }
}
