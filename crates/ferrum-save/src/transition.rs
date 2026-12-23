//! Multi-world travel helpers: snapshot the departing world into [`VisitedWorldCache`]
//! and restore a cached destination world delta with remapped entity relationships.

use bevy_ecs::entity::EntityHashMap;
use bevy_ecs::prelude::{Entity, World};
use bevy_transform::components::Transform;
use compact_str::CompactString;
use ferrum_core::{EquippedBy, InventoryOf, LogicalTransform, PrevTransform};

use crate::cache::VisitedWorldCache;
use crate::error::SaveError;
use crate::world_snap::{
    deserialize_world_snapshot, restore_persistent_world_with_map, snapshot_world_bytes_excluding,
};

/// Result of applying a destination world transition.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TravelOutcome {
    pub destination: CompactString,
    pub restored_from_cache: bool,
    pub restored_entities: usize,
}

/// Captures the current world's persistent entities (excluding `hero`) into `cache`.
pub fn capture_world_for_travel(
    world: &World,
    current_world: &str,
    hero: Entity,
    cache: &mut VisitedWorldCache,
) -> Result<Vec<u8>, SaveError> {
    // The hero and their carried/equipped items travel with the hero, never duplicated in
    // the departed world cache.
    let mut exclude = vec![hero];
    for entity in world.iter_entities() {
        let carried = entity.get::<InventoryOf>().is_some_and(|rel| rel.0 == hero);
        let equipped = entity
            .get::<EquippedBy>()
            .is_some_and(|rel| rel.wearer == hero);
        if carried || equipped {
            exclude.push(entity.id());
        }
    }
    let bytes = snapshot_world_bytes_excluding(world, &exclude)?;
    cache.store(CompactString::new(current_world), bytes.clone());
    Ok(bytes)
}

/// Restores `destination` from `cache` if it has been visited previously, and transfers
/// the hero to `hero_transform` when provided. Returns an outcome describing whether
/// cached entities were restored.
pub fn restore_cached_world(
    world: &mut World,
    destination: &str,
    cache: &VisitedWorldCache,
    hero: Option<Entity>,
    hero_transform: Option<Transform>,
) -> Result<TravelOutcome, SaveError> {
    let (restored_entities, restored_from_cache) = if let Some(bytes) = cache.get(destination) {
        let snapshot = deserialize_world_snapshot(world, bytes)?;
        let map: EntityHashMap<Entity> = restore_persistent_world_with_map(world, &snapshot)?;
        (map.len(), true)
    } else {
        (0, false)
    };

    if let Some(hero) = hero
        && let Some(transform) = hero_transform
    {
        if let Some(mut current) = world.get_mut::<Transform>(hero) {
            *current = transform;
        }
        if let Some(mut prev) = world.get_mut::<PrevTransform>(hero) {
            prev.0 = transform;
        }
        if let Some(mut logical) = world.get_mut::<LogicalTransform>(hero) {
            logical.0 = transform;
        }
    }

    Ok(TravelOutcome {
        destination: CompactString::new(destination),
        restored_from_cache,
        restored_entities,
    })
}
