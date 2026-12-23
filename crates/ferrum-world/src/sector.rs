//! BSP tree sector tables and portal material name parsing.

use std::collections::HashMap;

use bevy_ecs::prelude::{Component, Entity, Resource};
use compact_str::CompactString;
use ferrum_assets::{BspNode, BspSector};
use ferrum_core::SectorId;
use glam::Vec3;

/// Marker component on each spawned BSP sector entity, linking `Entity` back to [`SectorId`].
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct BspSectorTag(pub SectorId);

/// Maps [`SectorId`] to its spawned ECS sector [`Entity`] so [`ferrum_core::InSector`]
/// relationships always point to valid Bevy entities.
#[derive(Resource, Clone, Debug, Default)]
pub struct SectorEntities {
    by_id: HashMap<SectorId, Entity>,
}

impl SectorEntities {
    /// Registers a spawned sector entity for `id`.
    pub fn insert(&mut self, id: SectorId, entity: Entity) {
        self.by_id.insert(id, entity);
    }

    /// Looks up the ECS entity representing `id`, if spawned.
    pub fn entity_of(&self, id: SectorId) -> Option<Entity> {
        self.by_id.get(&id).copied()
    }

    /// Clears all registered sector entities.
    pub fn clear(&mut self) {
        self.by_id.clear();
    }

    /// Number of tracked sector entities.
    pub fn len(&self) -> usize {
        self.by_id.len()
    }

    /// Returns `true` when no sector entities are registered.
    pub fn is_empty(&self) -> bool {
        self.by_id.is_empty()
    }
}

/// Immutable mapping between [`SectorId`] and canonical room/sector names for the loaded world.
#[derive(Resource, Clone, Debug, Default)]
pub struct SectorTable {
    by_name: HashMap<CompactString, SectorId>,
    names: Vec<CompactString>,
}

impl SectorTable {
    /// Builds a sector lookup table from decoded `.ZEN` BSP sectors.
    pub fn from_bsp_sectors(sectors: &[BspSector]) -> Self {
        let mut by_name = HashMap::with_capacity(sectors.len());
        let mut names = Vec::with_capacity(sectors.len());
        for sector in sectors {
            by_name.insert(sector.name.to_ascii_uppercase(), sector.id);
            names.push(sector.name.clone());
        }
        Self { by_name, names }
    }

    /// Resolves a case-insensitive sector name to its [`SectorId`].
    pub fn lookup(&self, name: &str) -> Option<SectorId> {
        self.by_name
            .get(name.to_ascii_uppercase().as_str())
            .copied()
    }

    /// Returns the name of a [`SectorId`], if valid.
    pub fn name_of(&self, id: SectorId) -> Option<&str> {
        self.names.get(id.0 as usize).map(CompactString::as_str)
    }

    /// Number of registered sectors.
    pub fn len(&self) -> usize {
        self.names.len()
    }

    /// Returns `true` when no sectors are loaded.
    pub fn is_empty(&self) -> bool {
        self.names.is_empty()
    }

    /// Iterates over all `(SectorId, &str)` entries in this table.
    pub fn iter(&self) -> impl Iterator<Item = (SectorId, &str)> + '_ {
        self.names
            .iter()
            .enumerate()
            .map(|(i, name)| (SectorId(i as u32), name.as_str()))
    }
}

/// Immutable compiled BSP spatial index for point-in-sector and visibility queries.
#[derive(Resource, Clone, Debug, Default)]
pub struct BspIndex {
    pub nodes: Vec<BspNode>,
    node_to_sector: Vec<Option<SectorId>>,
}

impl BspIndex {
    /// Builds a [`BspIndex`] from decoded `.ZEN` BSP nodes and sector lists.
    pub fn from_world(nodes: Vec<BspNode>, sectors: &[BspSector]) -> Self {
        let mut node_to_sector = vec![None; nodes.len()];
        for sector in sectors {
            for &node_idx in &sector.node_indices {
                if let Some(slot) = node_to_sector.get_mut(node_idx as usize) {
                    *slot = Some(sector.id);
                }
            }
        }
        Self {
            nodes,
            node_to_sector,
        }
    }

    /// Classifies a world-space point into the containing BSP sector, if any.
    pub fn sector_at(&self, point: Vec3) -> Option<SectorId> {
        if self.nodes.is_empty() {
            return None;
        }

        let mut idx = 0usize;
        for _ in 0..self.nodes.len() {
            let node = self.nodes.get(idx)?;
            let is_leaf = node.front < 0 && node.back < 0;
            if is_leaf {
                if node.bounds.contains(point) {
                    return self.node_to_sector.get(idx).copied().flatten();
                }
                return None;
            }

            let d = node.plane.signed_distance(point);
            let next = if d >= 0.0 { node.front } else { node.back };
            if next >= 0 && (next as usize) < self.nodes.len() {
                idx = next as usize;
            } else {
                return self.node_to_sector.get(idx).copied().flatten();
            }
        }

        None
    }
}
