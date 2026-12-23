//! Canonical simulation and presentation schedule sets and application states.

use bevy_ecs::schedule::SystemSet;
use bevy_state::state::{States, SubStates};

/// Deterministic fixed-timestep simulation stages (`FixedUpdate`, 60 Hz default).
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub enum SimSet {
    /// Advance in-game world clock, day/night time, and active cooldown timers.
    Clock,
    /// Sample raw input / AI high-level intent into normalized `ActorIntent`.
    Input,
    /// Run scripting tick (AI queue, routines, perceptions, rules) via scoped ABI.
    ScriptTick,
    /// Drain & apply buffered `EngineCommand`s emitted during `ScriptTick` or observers.
    ApplyCommands,
    /// Advance animation timelines, resolve overlays, extract root motion, emit `AnimTagReached`.
    Animation,
    /// Run `parry3d` sweeps, kinematic motor steps, and projectile integration.
    Kinematics,
    /// Update BSP `InSector`, trigger AABB overlaps, acoustic zones, and focus candidates.
    WorldQueries,
}

/// Frame-rate independent presentation stages (`Update`).
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub enum VisualSet {
    /// Interpolate visual `Transform` from `(PrevTransform, Transform)` by fixed alpha.
    Interpolate,
    /// Evaluate final blended bone transforms & morph weights into GPU skinning buffers.
    PoseUpload,
    /// Update camera controller and obstruction raycast.
    Camera,
    /// Update PBR sun/moon, sky scattering, clouds, fog, rain, water uniforms, and PFX/VFX.
    Atmosphere,
    /// Sync 3D audio listener, spatial SFX emitters, and adaptive music transitions.
    Audio,
    /// Sync declarative UI widgets, subtitles, menus, 3D preview viewport, and console.
    Ui,
}

/// High-level application lifecycle state.
#[derive(States, Default, Clone, Copy, Eq, PartialEq, Debug, Hash)]
pub enum AppState {
    #[default]
    Boot,
    MainMenu,
    LoadingWorld,
    InGame,
    WorldTransition,
}

/// Active interaction mode while in `AppState::InGame`.
#[derive(SubStates, Default, Clone, Copy, Eq, PartialEq, Debug, Hash)]
#[source(AppState = AppState::InGame)]
pub enum PlayMode {
    #[default]
    Exploring,
    Dialog,
    Inventory,
    Document,
    PauseMenu,
    Cutscene,
}
