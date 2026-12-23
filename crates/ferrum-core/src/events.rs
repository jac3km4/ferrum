//! Reactive domain events dispatched via Bevy 0.20 `On<EntityEvent>` observers.

use bevy_ecs::prelude::{Entity, EntityEvent};
use compact_str::CompactString;
use glam::Vec3;
use serde::{Deserialize, Serialize};

use crate::ids::{MaterialGroup, SectorId};

/// Kind of trigger signal propagated through the world trigger graph.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TriggerKind {
    OnTrigger,
    OnUntrigger,
    OnTouch,
    OnUntouch,
    OnDamage,
}

/// Emitted by `ferrum-animation` on the exact frame an animation event tag fires.
#[derive(EntityEvent, Debug, Clone)]
pub struct AnimTagReached {
    pub entity: Entity,
    pub tag: CompactString,
    pub frame: u32,
}

/// Emitted by `ferrum-world` when a trigger activates, deactivates, or receives touch/damage.
#[derive(EntityEvent, Debug, Clone, Copy)]
pub struct TriggerSignal {
    pub entity: Entity,
    pub kind: TriggerKind,
    pub sender: Option<Entity>,
}

/// Emitted by `ferrum-world` when an entity crosses a BSP portal/sector boundary.
#[derive(EntityEvent, Debug, Clone, Copy)]
pub struct SectorChanged {
    pub entity: Entity,
    pub from: Option<SectorId>,
    pub to: Option<SectorId>,
}

/// Emitted by `ferrum-kinematics` when a projectile or swept body impacts geometry or an actor.
#[derive(EntityEvent, Debug, Clone, Copy)]
pub struct CollisionImpact {
    pub entity: Entity,
    pub hit_entity: Option<Entity>,
    pub point: Vec3,
    pub normal: Vec3,
    pub material: MaterialGroup,
}

/// Emitted by `ferrum-kinematics` when an actor lands after falling.
#[derive(EntityEvent, Debug, Clone, Copy)]
pub struct LandingImpact {
    pub entity: Entity,
    pub fall_height: f32,
    pub material: MaterialGroup,
}
