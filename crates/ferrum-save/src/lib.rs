//! Bevy-idiomatic savegame system built on `bevy_world_serialization::DynamicWorld`.

pub mod cache;
pub mod error;
pub mod format;
pub mod thumbnail;
pub mod transition;
pub mod world_snap;

use std::path::PathBuf;

use bevy_app::{App, Plugin};
use bevy_ecs::prelude::Event;

pub use cache::VisitedWorldCache;
pub use error::SaveError;
pub use format::{
    FSAV_MAGIC, FSAV_SCHEMA_VERSION, SaveArchive, SaveMetadata, THUMBNAIL_HEIGHT, THUMBNAIL_WIDTH,
    decode_save_archive, encode_save_archive, read_save_file, write_save_file,
};
pub use thumbnail::{downsample_rgba_to_thumbnail, solid_thumbnail};
pub use transition::{TravelOutcome, capture_world_for_travel, restore_cached_world};
pub use world_snap::{
    deserialize_world_snapshot, deserialize_world_snapshot_with, restore_persistent_world,
    restore_persistent_world_with_map, snapshot_persistent_world,
    snapshot_persistent_world_excluding, snapshot_world_bytes, snapshot_world_bytes_excluding,
};

/// Event requesting an atomic save to `path`.
#[derive(Event, Clone, Debug)]
pub struct SaveRequest {
    pub path: PathBuf,
    pub title: String,
}

/// Event requesting a full world/VM/script restore from `path`.
#[derive(Event, Clone, Debug)]
pub struct LoadRequest {
    pub path: PathBuf,
}

/// Registers [`VisitedWorldCache`] and save/load resources.
#[derive(Debug, Default, Clone, Copy)]
pub struct SavePlugin;

impl Plugin for SavePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<VisitedWorldCache>();
        // Persistence allowlist: every component that must round-trip through DynamicWorld.
        app.register_type::<bevy_camera::visibility::Visibility>()
            .register_type::<bevy_transform::components::Transform>()
            .register_type::<ferrum_core::WorldObject>()
            .register_type::<ferrum_core::Persistent>()
            .register_type::<ferrum_core::WorldItem>()
            .register_type::<ferrum_core::WorldItemMetadata>()
            .register_type::<ferrum_core::InventoryOf>()
            .register_type::<ferrum_core::Inventory>()
            .register_type::<ferrum_core::EquippedBy>()
            .register_type::<ferrum_core::Equipment>()
            .register_type::<ferrum_core::WorldClock>()
            .register_type::<ferrum_scripting::DaedalusRef>()
            .register_type::<ferrum_world::InteractiveObject>()
            .register_type::<ferrum_world::Container>()
            .register_type::<ferrum_world::Lockable>()
            .register_type::<ferrum_world::MobsiCollider>()
            .register_type::<ferrum_world::MobsiId>()
            .register_type::<ferrum_world::TriggerState>()
            .register_type::<ferrum_world::MoverState>();
    }
}
