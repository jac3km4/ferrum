//! Visited-world snapshot cache preserved across level transitions.

use std::collections::HashMap;

use bevy_ecs::prelude::Resource;
use compact_str::CompactString;

/// Retains serialized persistent world snapshots for worlds visited in the current playthrough.
#[derive(Resource, Clone, Debug, Default)]
pub struct VisitedWorldCache {
    snapshots: HashMap<CompactString, Vec<u8>>,
}

impl VisitedWorldCache {
    fn normalize_name(world_name: &str) -> CompactString {
        CompactString::new(world_name.to_ascii_uppercase())
    }

    pub fn store(&mut self, world_name: CompactString, snapshot: Vec<u8>) {
        self.snapshots
            .insert(Self::normalize_name(world_name.as_str()), snapshot);
    }

    pub fn get(&self, world_name: &str) -> Option<&[u8]> {
        self.snapshots
            .get(Self::normalize_name(world_name).as_str())
            .map(Vec::as_slice)
    }

    pub fn remove(&mut self, world_name: &str) -> Option<Vec<u8>> {
        self.snapshots
            .remove(Self::normalize_name(world_name).as_str())
    }

    pub fn contains(&self, world_name: &str) -> bool {
        self.snapshots
            .contains_key(Self::normalize_name(world_name).as_str())
    }

    pub fn len(&self) -> usize {
        self.snapshots.len()
    }

    pub fn is_empty(&self) -> bool {
        self.snapshots.is_empty()
    }

    pub fn clear(&mut self) {
        self.snapshots.clear();
    }

    pub fn iter(&self) -> impl Iterator<Item = (&CompactString, &Vec<u8>)> {
        self.snapshots.iter()
    }
}
