//! Allowlisted Bevy 0.20 `DynamicWorld` persistence extraction and entity-remapped restore.

use std::any::TypeId;

use bevy_asset::{AssetPath, LoadFromPath, UntypedHandle};
use bevy_camera::visibility::Visibility;
use bevy_ecs::entity::EntityHashMap;
use bevy_ecs::prelude::{Entity, World};
use bevy_ecs::reflect::AppTypeRegistry;
use bevy_reflect::TypeRegistry;
use bevy_transform::components::Transform;
use bevy_world_serialization::serde::WorldDeserializer;
use bevy_world_serialization::{DynamicWorld, DynamicWorldBuilder};
use ferrum_core::{
    Actor, ActorVisual, EquippedBy, InventoryOf, LogicalTransform, Occupying, Persistent,
    PrevTransform, WorldItem, WorldItemMetadata, WorldObject,
};
use ferrum_scripting::DaedalusRef;
use ferrum_world::{
    Container, InteractiveObject, Lockable, MobsiBounds, MobsiCollider, MobsiId, MoverState,
    TriggerState,
};
use serde::de::DeserializeSeed;

use crate::error::SaveError;

/// Placeholder [`LoadFromPath`] used while decoding world snapshots that only contain
/// allowlisted, handle-free persistence components.
struct NullAssetLoader;

impl LoadFromPath for NullAssetLoader {
    fn load_from_path_erased(
        &mut self,
        type_id: TypeId,
        _path: AssetPath<'static>,
    ) -> UntypedHandle {
        UntypedHandle::default_for_type(type_id)
    }
}

/// Extracts only `With<Persistent>` entities and allowlisted components into a [`DynamicWorld`].
pub fn snapshot_persistent_world(world: &World) -> Result<DynamicWorld, SaveError> {
    snapshot_persistent_world_excluding(world, &[])
}

/// Extracts persistent entities while omitting any entity ids listed in `exclude`
/// (for example the Hero transferring between worlds).
pub fn snapshot_persistent_world_excluding(
    world: &World,
    exclude: &[Entity],
) -> Result<DynamicWorld, SaveError> {
    let entities: Vec<Entity> = world
        .iter_entities()
        .filter(|entity| entity.contains::<Persistent>() && !exclude.contains(&entity.id()))
        .map(|entity| entity.id())
        .collect();
    let registry_arc = world
        .get_resource::<AppTypeRegistry>()
        .ok_or_else(|| SaveError::WorldRestore("AppTypeRegistry resource missing".into()))?;
    let registry = registry_arc.read();
    let snapshot = DynamicWorldBuilder::from_world(world, &registry)
        .deny_all()
        .allow_component::<Persistent>()
        .allow_component::<Actor>()
        .allow_component::<ActorVisual>()
        .allow_component::<Transform>()
        .allow_component::<Visibility>()
        .allow_component::<WorldObject>()
        .allow_component::<WorldItem>()
        .allow_component::<WorldItemMetadata>()
        .allow_component::<DaedalusRef>()
        .allow_component::<InteractiveObject>()
        .allow_component::<Lockable>()
        .allow_component::<Container>()
        .allow_component::<MobsiBounds>()
        .allow_component::<MobsiCollider>()
        .allow_component::<MobsiId>()
        .allow_component::<TriggerState>()
        .allow_component::<MoverState>()
        .allow_component::<InventoryOf>()
        .allow_component::<EquippedBy>()
        .allow_component::<Occupying>()
        .extract_entities(entities.into_iter())
        .remove_empty_entities()
        .build();
    Ok(snapshot)
}

/// Serializes the persistent entities of `world` into RON `DynamicWorld` bytes.
pub fn snapshot_world_bytes(world: &World) -> Result<Vec<u8>, SaveError> {
    snapshot_world_bytes_excluding(world, &[])
}

/// Serializes persistent entities of `world` excluding `exclude` into RON `DynamicWorld` bytes.
pub fn snapshot_world_bytes_excluding(
    world: &World,
    exclude: &[Entity],
) -> Result<Vec<u8>, SaveError> {
    let snapshot = snapshot_persistent_world_excluding(world, exclude)?;
    let registry_arc = world
        .get_resource::<AppTypeRegistry>()
        .ok_or_else(|| SaveError::WorldRestore("AppTypeRegistry resource missing".into()))?;
    let registry = registry_arc.read();
    let ron = snapshot
        .serialize(&registry)
        .map_err(|err| SaveError::Serialize(format!("world snapshot: {err}")))?;
    Ok(ron.into_bytes())
}

/// Deserializes RON `DynamicWorld` bytes using the world's registered reflection types.
pub fn deserialize_world_snapshot(world: &World, bytes: &[u8]) -> Result<DynamicWorld, SaveError> {
    let registry_arc = world
        .get_resource::<AppTypeRegistry>()
        .ok_or_else(|| SaveError::WorldRestore("AppTypeRegistry resource missing".into()))?;
    let registry = registry_arc.read();
    deserialize_world_snapshot_with(bytes, &registry)
}

/// Deserializes RON `DynamicWorld` bytes using an explicit [`TypeRegistry`].
pub fn deserialize_world_snapshot_with(
    bytes: &[u8],
    registry: &TypeRegistry,
) -> Result<DynamicWorld, SaveError> {
    let text = std::str::from_utf8(bytes)
        .map_err(|err| SaveError::Corrupt(format!("world snapshot is not UTF-8: {err}")))?;
    let mut de = ron::de::Deserializer::from_str(text)
        .map_err(|err| SaveError::Serialize(format!("world snapshot: {err}")))?;
    let mut loader = NullAssetLoader;
    let snapshot = WorldDeserializer {
        type_registry: registry,
        load_from_path: &mut loader,
    }
    .deserialize(&mut de)
    .map_err(|err| SaveError::Serialize(format!("world snapshot: {err}")))?;
    de.end()
        .map_err(|err| SaveError::Serialize(format!("world snapshot trailing data: {err}")))?;
    Ok(snapshot)
}

/// Applies a [`DynamicWorld`] snapshot back into `world` with automatic `MapEntities` remapping.
pub fn restore_persistent_world(
    world: &mut World,
    snapshot: &DynamicWorld,
) -> Result<(), SaveError> {
    restore_persistent_world_with_map(world, snapshot).map(|_| ())
}

/// Applies a [`DynamicWorld`] snapshot back into `world` and returns the old-to-new entity map.
pub fn restore_persistent_world_with_map(
    world: &mut World,
    snapshot: &DynamicWorld,
) -> Result<EntityHashMap<Entity>, SaveError> {
    let registry_arc = world
        .get_resource::<AppTypeRegistry>()
        .cloned()
        .ok_or_else(|| SaveError::WorldRestore("AppTypeRegistry resource missing".into()))?;
    let registry = registry_arc.read();
    let mut entity_map = EntityHashMap::default();
    snapshot
        .write_to_world_with(world, &mut entity_map, &registry)
        .map_err(|err| SaveError::WorldRestore(err.to_string()))?;
    drop(registry);
    // Restored entities resume fixed-step simulation from their saved transform.
    let restored_transforms: Vec<(Entity, Transform)> = entity_map
        .values()
        .filter_map(|&entity| {
            world.get::<Actor>(entity)?;
            world
                .get::<Transform>(entity)
                .copied()
                .map(|transform| (entity, transform))
        })
        .collect();
    for (entity, transform) in restored_transforms {
        world
            .entity_mut(entity)
            .insert((PrevTransform(transform), LogicalTransform(transform)));
    }
    rehydrate_relationships(world, &entity_map);
    Ok(entity_map)
}

/// Re-inserts persisted relationship components after `DynamicWorld` restore so Bevy's
/// relationship hooks rebuild reverse-target collections (`Inventory`, `Equipment`, `OccupiedBy`).
/// Only the snapshot's restored entities are scanned, never the entire live world.
fn rehydrate_relationships(world: &mut World, entity_map: &EntityHashMap<Entity>) {
    let entities: Vec<Entity> = entity_map.values().copied().collect();
    let inventory: Vec<(Entity, InventoryOf)> = entities
        .iter()
        .filter_map(|&entity| {
            world
                .get::<InventoryOf>(entity)
                .copied()
                .map(|rel| (entity, rel))
        })
        .collect();
    for (entity, rel) in inventory {
        world.entity_mut(entity).insert(rel);
    }
    let equipped: Vec<(Entity, EquippedBy)> = entities
        .iter()
        .filter_map(|&entity| {
            world
                .get::<EquippedBy>(entity)
                .copied()
                .map(|rel| (entity, rel))
        })
        .collect();
    for (entity, rel) in equipped {
        world.entity_mut(entity).insert(rel);
    }
    let occupying: Vec<(Entity, Occupying)> = entities
        .iter()
        .filter_map(|&entity| {
            world
                .get::<Occupying>(entity)
                .copied()
                .map(|rel| (entity, rel))
        })
        .collect();
    for (entity, rel) in occupying {
        world.entity_mut(entity).insert(rel);
    }
    // `MobsiCollider` stores a plain Entity handle (not a Bevy relationship), so remap it
    // explicitly into the restored entity arena.
    let colliders: Vec<(Entity, MobsiCollider)> = entities
        .iter()
        .filter_map(|&entity| {
            world.get::<MobsiCollider>(entity).map(|collider| {
                (
                    entity,
                    MobsiCollider(entity_map.get(&collider.0).copied().unwrap_or(collider.0)),
                )
            })
        })
        .collect();
    for (entity, collider) in colliders {
        world.entity_mut(entity).insert(collider);
    }
}
