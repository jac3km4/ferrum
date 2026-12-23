//! Flat, orthogonal Bevy `#[require(...)]` archetypes for world objects and zones.

use bevy_camera::visibility::Visibility;
use std::collections::HashMap;

use bevy_ecs::prelude::{Component, Entity, ReflectComponent, Resource};
use bevy_reflect::Reflect;
use bevy_transform::components::Transform;
use compact_str::CompactString;
use ferrum_core::{Persistent, WorldAabb, WorldObject};
use glam::Vec3;

/// Interactive world object (`MobInter` equivalent: bed, chest, bench, anvil, ladder, lever).
#[derive(Component, Reflect, Default, Debug, Clone)]
#[reflect(Component)]
#[require(Transform, Visibility, WorldObject, Persistent)]
pub struct InteractiveObject {
    pub scheme: String,
    /// Localized focus name decoded from the `oCMob*` VOB (`focusName`).
    pub focus_name: String,
    pub state_count: u8,
    pub state: u8,
    pub trigger_target: String,
    pub use_with_item: String,
}

/// World-space bounds and orientation derived from a `oCMob*` VOB for ladder/chest use.
#[derive(Component, Reflect, Default, Debug, Clone, Copy)]
#[reflect(Component)]
pub struct MobsiBounds {
    pub bottom_y: f32,
    pub top_y: f32,
    pub anchor_pos: Vec3,
    pub facing_yaw: f32,
}

/// Collision collider entity backing an interactive Mobsi VOB so gameplay/kinematics can
/// ignore the object itself during focus raycasts and ladder sweeps.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Eq)]
#[reflect(Component)]
pub struct MobsiCollider(pub Entity);

/// Stable interaction/Lua id assigned to a spawned interactive `oCMob*` entity.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Eq)]
#[reflect(Component)]
pub struct MobsiId(pub u32);

/// Lock state attached to lockable containers and doors.
#[derive(Component, Reflect, Default, Debug, Clone)]
#[reflect(Component)]
pub struct Lockable {
    pub locked: bool,
    pub key_instance: String,
    pub pick_sequence: String,
}

/// Container archetype (chests, crates) composing [`InteractiveObject`] and [`Lockable`].
#[derive(Component, Reflect, Default, Debug, Clone, Copy)]
#[reflect(Component)]
#[require(InteractiveObject, Lockable)]
pub struct Container;

/// Spatial trigger volume component.
#[derive(Component, Default, Debug, Clone)]
#[require(Transform, WorldObject)]
pub struct TriggerVolume {
    pub bounds: WorldAabb,
}

/// Acoustic / music zone volume component.
#[derive(Component, Default, Debug, Clone)]
#[require(Transform, WorldObject)]
pub struct AudioZone {
    pub bounds: WorldAabb,
    pub priority: i32,
    pub theme_prefix: CompactString,
    pub is_default: bool,
}

/// Atmospheric fog zone volume component.
#[derive(Component, Default, Debug, Clone)]
#[require(Transform, WorldObject)]
pub struct FogZone {
    pub bounds: WorldAabb,
    pub inner_range: f32,
    pub outer_range: f32,
    pub color: [u8; 4],
    pub fade_out_sky: bool,
    pub override_color: bool,
}

/// Stable per-world id for an interactive .ZEN VOB, world item, or trigger entity.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct VobId(pub u32);

/// Persistent world-scoped map assigning stable [`VobId`]s to VOB/item entities.
///
/// Unlike legacy per-tick numbering, ids survive entity ordering changes and are resolved
/// directly when applying commands or building script bridge snapshots.
#[derive(Resource, Debug, Default, Clone)]
pub struct VobIndex {
    by_entity: HashMap<Entity, VobId>,
    by_id: HashMap<VobId, Entity>,
    next: u32,
}

impl VobIndex {
    /// Registers `entity`, preferring `preferred` when it is unused.
    pub fn register(&mut self, entity: Entity, preferred: Option<VobId>) -> VobId {
        if let Some(id) = self.by_entity.get(&entity) {
            return *id;
        }
        let id = preferred
            .filter(|id| !self.by_id.contains_key(id))
            .unwrap_or_else(|| {
                if self.next == 0 {
                    self.next = 1;
                }
                while self.by_id.contains_key(&VobId(self.next)) {
                    self.next = self.next.saturating_add(1);
                }
                let id = VobId(self.next);
                self.next = self.next.saturating_add(1);
                id
            });
        self.by_entity.insert(entity, id);
        self.by_id.insert(id, entity);
        id
    }

    /// Returns the stable id for `entity`, if registered.
    #[must_use]
    pub fn id_for(&self, entity: Entity) -> Option<VobId> {
        self.by_entity.get(&entity).copied()
    }

    /// Resolves a stable id back to its live entity.
    #[must_use]
    pub fn entity_for(&self, id: VobId) -> Option<Entity> {
        self.by_id.get(&id).copied()
    }

    /// Removes `entity` from the index.
    pub fn remove(&mut self, entity: Entity) {
        if let Some(id) = self.by_entity.remove(&entity) {
            self.by_id.remove(&id);
        }
    }

    /// Number of indexed entities.
    #[must_use]
    pub fn len(&self) -> usize {
        self.by_entity.len()
    }

    /// Returns true when no entities are indexed.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.by_entity.is_empty()
    }
}
