//! Exhaustive typed [`EngineCommand`] buffer drained once per tick in `SimSet::ApplyCommands`.

use bevy_ecs::prelude::{Entity, Resource};
use bevy_transform::components::Transform;
use compact_str::CompactString;
use ferrum_audio::TransitionTiming;
use ferrum_core::{ActorIntent, EquipSlot, WaypointId};
use ferrum_kinematics::ProjectileKind;
use ferrum_render::{CameraMode, FxAnchor};
use ferrum_ui::UiPatch;
use ferrum_vm::InstanceId;
use glam::Vec3;

/// Declarative orbit-camera rig override emitted by Luau camera policy scripts.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CameraRigSpec {
    pub mode: CompactString,
    pub min_distance: Option<f32>,
    pub max_distance: Option<f32>,
    pub desired_distance: Option<f32>,
    pub target_offset: Option<Vec3>,
    pub pitch: Option<f32>,
    pub yaw_offset: Option<f32>,
    pub collision: Option<bool>,
}

/// Engine/world setting mutation emitted by Luau console or menu orchestration.
#[derive(Debug, Clone, PartialEq)]
pub enum EngineSetting {
    Clock {
        day: Option<u32>,
        seconds_of_day: Option<f32>,
    },
    Weather {
        kind: CompactString,
        intensity: f32,
    },
    Gizmos {
        waynet: bool,
        bsp: bool,
        lights: bool,
    },
    RenderPreset(CompactString),
    RenderFeature {
        feature: CompactString,
        enabled: bool,
    },
    AppExit,
}

/// Deferred structural mutations emitted by Luau gameplay scripts during `SimSet::ScriptTick`.
#[derive(Debug, Clone)]
pub enum EngineCommand {
    // Lifecycle & Spatial
    SpawnActor {
        instance: InstanceId,
        transform: Transform,
        waypoint: Option<WaypointId>,
        guild: i32,
        is_human: bool,
    },
    SpawnItem {
        instance: InstanceId,
        transform: Transform,
        count: u32,
    },
    Despawn(Entity),
    Teleport {
        entity: Entity,
        pos: Vec3,
        yaw: f32,
    },

    // Relationships
    TransferInventory {
        item: Entity,
        new_owner: Entity,
    },
    DropItem {
        item: Entity,
        pos: Vec3,
    },
    EquipItem {
        actor: Entity,
        item: Entity,
        slot: EquipSlot,
    },
    UnequipItem {
        actor: Entity,
        item: Entity,
    },
    ConsumeItem {
        entity: Entity,
    },
    RemoveInventoryItem {
        owner: Entity,
        symbol: u32,
        count: u32,
    },
    TransferItemToVob {
        item: Entity,
        vob_id: u32,
    },
    GiveVobItem {
        vob_id: u32,
        item_symbol: u32,
        count: u32,
    },
    SetFocus {
        actor: Entity,
        target: Option<Entity>,
    },
    SetOccupying {
        actor: Entity,
        target: Option<Entity>,
    },
    SetVobState {
        vob_id: u32,
        state: u8,
        locked: Option<bool>,
    },
    SetLockpickActive {
        active: bool,
    },
    EnterLadder {
        actor: Entity,
        vob_id: u32,
    },
    ExitLadder {
        actor: Entity,
    },
    SetHealthBar {
        entity: Entity,
        hp: f32,
        max_hp: Option<f32>,
        unconscious: Option<bool>,
    },
    SetWeaponDrawn {
        actor: Entity,
        drawn: bool,
        slot: Option<CompactString>,
    },
    TriggerVob {
        target_name: CompactString,
        sender: Option<Entity>,
        kind: ferrum_core::TriggerKind,
    },

    // Kinematics & Navigation
    SetMoveIntent {
        entity: Entity,
        intent: ActorIntent,
    },
    LaunchProjectile {
        owner: Entity,
        origin: Vec3,
        velocity: Vec3,
        kind: ProjectileKind,
    },

    // Animation & Visuals
    PlayAnim {
        entity: Entity,
        name: CompactString,
        layer: Option<u8>,
        force: bool,
    },
    StopAnim {
        entity: Entity,
        layer: Option<u8>,
    },
    PushOverlay {
        entity: Entity,
        mds: CompactString,
        duration_ms: Option<u32>,
    },
    PopOverlay {
        entity: Entity,
        mds: CompactString,
    },
    StartMorph {
        entity: Entity,
        anim: CompactString,
        duration_ms: Option<u32>,
    },

    // Audio, FX & Camera
    PlaySfx {
        name: CompactString,
        pos: Option<Vec3>,
        range: Option<f32>,
    },
    PlayVoice {
        speaker: Entity,
        wav: CompactString,
    },
    StopVoice {
        speaker: Entity,
    },
    SpawnPfx {
        name: CompactString,
        anchor: FxAnchor,
    },
    SpawnVfx {
        name: CompactString,
        caster: Entity,
        target: Option<Entity>,
    },
    SetMusicTheme {
        theme: CompactString,
        transition: TransitionTiming,
    },
    SetMusicDirective {
        file: Option<CompactString>,
        volume: f32,
        timing: TransitionTiming,
        embellishment: Option<CompactString>,
    },
    SetMusicPolicy {
        zone_prefix: Option<CompactString>,
        default_prefix: Option<CompactString>,
        urgency: CompactString,
        volume: f32,
    },
    AdvanceTime {
        seconds: f32,
    },
    SetCameraMode {
        mode: CameraMode,
    },
    SetCameraRig {
        rig: CameraRigSpec,
    },
    SetEngineSetting {
        setting: EngineSetting,
    },

    // UI
    PushUiPatch(UiPatch),

    // Instance-keyed bootstrap commands (emitted during Daedalus constructors before Entity spawn)
    SetInstanceModelScript {
        instance: InstanceId,
        mds: CompactString,
    },
    SetInstanceBodyVisual {
        instance: InstanceId,
        body: CompactString,
        head: CompactString,
        body_tex: u16,
        body_color: u16,
        head_tex: u16,
        teeth_tex: u16,
    },
    SetInstanceScale {
        instance: InstanceId,
        scale: Vec3,
    },
    GiveInstanceItem {
        owner: InstanceId,
        item_symbol: u32,
        count: u32,
    },
    EquipInstanceItem {
        owner: InstanceId,
        item_symbol: u32,
    },
    PrintMessage {
        text: CompactString,
    },
    PushConsoleOutput {
        text: CompactString,
    },
    OpenMenuScreen {
        name: CompactString,
    },
    EvalConsoleScript {
        code: CompactString,
    },
}

/// Reusable per-tick buffer collecting [`EngineCommand`]s with zero per-frame reallocation.
#[derive(Resource, Debug, Default)]
pub struct CommandBuffer {
    commands: Vec<EngineCommand>,
}

impl CommandBuffer {
    pub fn push(&mut self, cmd: EngineCommand) {
        self.commands.push(cmd);
    }

    pub fn drain(&mut self) -> std::vec::Drain<'_, EngineCommand> {
        self.commands.drain(..)
    }

    pub fn commands_mut(&mut self) -> &mut Vec<EngineCommand> {
        &mut self.commands
    }

    pub fn len(&self) -> usize {
        self.commands.len()
    }

    pub fn is_empty(&self) -> bool {
        self.commands.is_empty()
    }
}
