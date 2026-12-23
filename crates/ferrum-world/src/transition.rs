//! Multi-world transition requests and active-world state components.

use bevy_ecs::prelude::Resource;
use compact_str::CompactString;

/// Currently loaded `.ZEN` world and transfer startpoint.
#[derive(Resource, Clone, Debug, Default)]
pub struct ActiveWorld {
    pub name: CompactString,
    pub start_vob: Option<CompactString>,
}
