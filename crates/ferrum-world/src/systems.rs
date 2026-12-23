//! Thin Bevy ECS systems for live BSP `InSector` relationship tracking, `SectorChanged`
//! observers, and automatic `FreePointRegistry` lock release.

use bevy_ecs::prelude::{
    Added, Changed, Commands, Entity, On, Or, Query, Remove, Res, ResMut, With,
};
use bevy_transform::components::Transform;
use ferrum_core::{Actor, InSector, LogicalTransform, SectorChanged, SectorId};

use crate::sector::{BspIndex, BspSectorTag, SectorEntities, SectorTable};
use crate::waynet::FreePointRegistry;

/// Spawns one ECS entity (tagged with [`BspSectorTag`]) for every sector in [`SectorTable`]
/// and populates [`SectorEntities`].
pub fn spawn_sector_entities(
    commands: &mut Commands,
    table: &SectorTable,
    sector_entities: &mut SectorEntities,
) {
    sector_entities.clear();
    for (id, _name) in table.iter() {
        let entity = commands.spawn(BspSectorTag(id)).id();
        sector_entities.insert(id, entity);
    }
}

/// Keeps [`InSector`] relationships synchronized with [`BspIndex`] for all [`Actor`]
/// entities during `FixedUpdate` (`SimSet::WorldQueries`), emitting [`SectorChanged`]
/// whenever an entity crosses a BSP portal/sector boundary.
#[allow(clippy::type_complexity)]
pub fn track_entity_sectors(
    mut commands: Commands,
    bsp_index: Res<BspIndex>,
    sector_table: Res<SectorTable>,
    mut sector_entities: ResMut<SectorEntities>,
    sector_tags: Query<&BspSectorTag>,
    tracked: Query<
        (
            Entity,
            Option<&LogicalTransform>,
            &Transform,
            Option<&InSector>,
        ),
        (
            With<Actor>,
            Or<(
                Added<Actor>,
                Added<LogicalTransform>,
                Changed<LogicalTransform>,
                Changed<Transform>,
            )>,
        ),
    >,
) {
    if bsp_index.nodes.is_empty() {
        return;
    }

    // Lazily ensure sector entities exist if SectorTable was populated without calling spawn_sector_entities.
    if sector_entities.is_empty() && !sector_table.is_empty() {
        spawn_sector_entities(&mut commands, &sector_table, &mut sector_entities);
    }

    for (entity, logical, visual, current_in_sector) in &tracked {
        let pos = logical.map_or(visual.translation, |lt| lt.0.translation);
        let new_sector: Option<SectorId> = bsp_index.sector_at(pos);

        let current_sector: Option<SectorId> = current_in_sector
            .and_then(|in_sec| sector_tags.get(in_sec.0).ok())
            .map(|tag| tag.0);

        if new_sector == current_sector {
            continue;
        }

        match new_sector {
            Some(id) => {
                let sector_entity = if let Some(existing) = sector_entities.entity_of(id) {
                    existing
                } else {
                    let spawned = commands.spawn(BspSectorTag(id)).id();
                    sector_entities.insert(id, spawned);
                    spawned
                };
                commands.entity(entity).insert(InSector(sector_entity));
            }
            None => {
                commands.entity(entity).remove::<InSector>();
            }
        }

        commands.trigger(SectorChanged {
            entity,
            from: current_sector,
            to: new_sector,
        });
    }
}

/// Automatically releases any [`FreePointRegistry`] reservations when an [`Actor`] despawns.
pub fn release_freepoints_on_actor_remove(
    trigger: On<Remove<Actor>>,
    mut free_points: ResMut<FreePointRegistry>,
) {
    free_points.release_all_for(trigger.entity);
}
