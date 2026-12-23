//! World subsystem: BSP sectors, `WayNet` A*, `FreePoint`s, VOB archetypes, and triggers.

pub mod archetype;
pub mod sector;
pub mod systems;
pub mod transition;
pub mod trigger;
pub mod waynet;

use bevy_app::{App, FixedUpdate, Plugin};
use bevy_ecs::schedule::IntoScheduleConfigs;
use ferrum_core::SimSet;

pub use archetype::{
    AudioZone, Container, FogZone, InteractiveObject, Lockable, MobsiBounds, MobsiCollider,
    MobsiId, TriggerVolume, VobId, VobIndex,
};
pub use sector::{BspIndex, BspSectorTag, SectorEntities, SectorTable};
pub use systems::{
    release_freepoints_on_actor_remove, spawn_sector_entities, track_entity_sectors,
};
pub use transition::ActiveWorld;
pub use trigger::{
    MoverState, TriggerBehavior, TriggerOutput, TriggerOutputQueue, TriggerRuntime, TriggerState,
    TriggerVolumeContacts, detect_trigger_volumes, enqueue_trigger_signal, process_trigger_signals,
};
pub use waynet::{FreePoint, FreePointRegistry, PathScratch, WayNet, WayNode};

/// Registers world resources, reflected persistence components, and spatial/trigger systems.
#[derive(Debug, Default, Clone, Copy)]
pub struct WorldPlugin;

impl Plugin for WorldPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<SectorTable>()
            .init_resource::<SectorEntities>()
            .init_resource::<BspIndex>()
            .init_resource::<WayNet>()
            .init_resource::<FreePointRegistry>()
            .init_resource::<VobIndex>()
            .init_resource::<TriggerRuntime>()
            .init_resource::<TriggerOutputQueue>()
            .init_resource::<TriggerVolumeContacts>()
            .register_type::<InteractiveObject>()
            .register_type::<Lockable>()
            .register_type::<Container>()
            .register_type::<MobsiBounds>()
            .register_type::<MobsiCollider>()
            .register_type::<MobsiId>()
            .register_type::<TriggerState>()
            .register_type::<MoverState>()
            .add_observer(release_freepoints_on_actor_remove)
            .add_observer(enqueue_trigger_signal)
            .add_systems(
                FixedUpdate,
                (
                    track_entity_sectors,
                    detect_trigger_volumes,
                    process_trigger_signals,
                    trigger::advance_movers,
                )
                    .chain()
                    .in_set(SimSet::WorldQueries),
            );
    }
}
