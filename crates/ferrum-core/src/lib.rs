//! Mathematical and ECS foundation for the Ferrum engine.
//!
//! `ferrum-core` defines canonical coordinate-space conversions, strongly typed
//! domain identifiers, deterministic simulation/presentation schedule sets,
//! flat ECS archetypes, first-class relationships, and reactive domain events.

pub mod components;
pub mod events;
pub mod ids;
pub mod relations;
pub mod schedule;
pub mod space;

use bevy_app::{App, FixedUpdate, Plugin, Update};
use bevy_ecs::prelude::{IntoScheduleConfigs, Res, ResMut};
use bevy_state::app::AppExtStates;
use bevy_state::state::State;
use bevy_time::{Fixed, Time};

pub use components::{
    Actor, ActorIntent, ActorVisual, LogicalTransform, Persistent, PrevTransform, RootMotionDelta,
    WorldClock, WorldItem, WorldItemMetadata, WorldObject,
};
pub use events::{
    AnimTagReached, CollisionImpact, LandingImpact, SectorChanged, TriggerKind, TriggerSignal,
};
pub use ids::{
    BoneIndex, EquipSlot, FreePointId, GameVersion, MaterialGroup, ObjectFlags, SectorId,
    WaypointId,
};
pub use relations::{
    Equipment, EquippedBy, FocusedBy, FocusedOn, InSector, Inventory, InventoryOf, OccupiedBy,
    Occupying, SectorOccupants,
};
pub use schedule::{AppState, PlayMode, SimSet, VisualSet};
pub use space::{
    CM_TO_M, M_TO_CM, SourceAabb, SourceDir, SourceMat3, SourceMat4, SourcePlane, SourcePoint,
    SourceQuat, WorldAabb, WorldPlane,
};

/// Registers Ferrum's canonical schedules, states, clock resource, and reflected types.
#[derive(Debug, Default, Clone, Copy)]
pub struct CorePlugin;

impl Plugin for CorePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<WorldClock>()
            .init_state::<AppState>()
            .add_sub_state::<PlayMode>()
            .register_type::<WorldObject>()
            .register_type::<Persistent>()
            .register_type::<Actor>()
            .register_type::<ActorVisual>()
            .register_type::<WorldItem>()
            .register_type::<WorldItemMetadata>()
            .register_type::<WorldClock>()
            .register_type::<InventoryOf>()
            .register_type::<Inventory>()
            .register_type::<EquippedBy>()
            .register_type::<Equipment>()
            .register_type::<Occupying>()
            .register_type::<OccupiedBy>()
            .configure_sets(
                FixedUpdate,
                (
                    SimSet::Clock,
                    SimSet::Input,
                    SimSet::ScriptTick,
                    SimSet::ApplyCommands,
                    SimSet::Animation,
                    SimSet::Kinematics,
                    SimSet::WorldQueries,
                )
                    .chain(),
            )
            .configure_sets(
                Update,
                (
                    VisualSet::Interpolate,
                    VisualSet::PoseUpload,
                    VisualSet::Camera,
                    VisualSet::Atmosphere,
                    VisualSet::Audio,
                    VisualSet::Ui,
                )
                    .chain(),
            )
            .add_systems(
                FixedUpdate,
                tick_world_clock
                    .in_set(SimSet::Clock)
                    .run_if(world_clock_running),
            );
    }
}

fn world_clock_running(
    state: Res<State<AppState>>,
    play_mode: Option<Res<State<PlayMode>>>,
) -> bool {
    *state.get() == AppState::InGame
        && play_mode.is_none_or(|mode| *mode.get() != PlayMode::PauseMenu)
}

fn tick_world_clock(mut clock: ResMut<WorldClock>, time: Res<Time<Fixed>>) {
    clock.advance(time.delta_secs());
}
