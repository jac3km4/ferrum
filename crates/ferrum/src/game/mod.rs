//! Live PBR game world: `.ZEN` spawning, static VOB meshes, `zCVobLight`s,
//! dynamic CSM sun, distance fog, free-fly camera, and `bevy_gizmos` debug overlays.

use std::collections::{HashMap, HashSet};
use std::f32::consts::FRAC_PI_2;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use bevy::camera::visibility::VisibilityRange;
use bevy::ecs::system::SystemParam;
use bevy::input::mouse::{AccumulatedMouseMotion, AccumulatedMouseScroll};
use bevy::light::cluster::GlobalClusterSettings;
use bevy::mesh::skinning::{SkinnedMesh, SkinnedMeshInverseBindposes};
use bevy::prelude::*;
use bevy::render::view::screenshot::{Screenshot, ScreenshotCaptured};
use bevy::state::state::{NextState, State};
use compact_str::CompactString;
use ferrum_animation::{
    ActiveOverlay, AnimController, ClipLibrary, MorphController, MorphMeshTarget, OverlayStack,
    SkeletonJoints, locomotion_clip_candidates,
};
use ferrum_assets::{
    AlphaFunc, AnimationClipAsset, CollisionMeshData, CutsceneLibraryAsset, MaterialDesc,
    ModelScriptAsset, MorphMeshAsset, SkeletonAsset, SkyControllerData, StaticMeshAsset, VobData,
    VobMobsiData, VobTriggerData, VobTriggerKind, VobZoneKind, chunk_static_mesh,
    decode_cutscene_lib, decode_fnt, decode_man, decode_mdh, decode_mdl, decode_mdm, decode_mds,
    decode_mmb, decode_mrm, decode_msb, decode_msh, decode_zen, tex_has_non_opaque_alpha,
};
use ferrum_audio::{
    AdaptiveMusicPlayer, MusicDirector, MusicTable, SfxPlayRequest, SfxTable, SpatialAudioQueue,
};
use ferrum_core::{
    Actor, ActorIntent, ActorVisual, AnimTagReached, AppState, EquippedBy, FocusedOn, GameVersion,
    InventoryOf, LandingImpact, LogicalTransform, MaterialGroup, ObjectFlags, Occupying,
    Persistent, PlayMode, PrevTransform, SectorChanged, SimSet, TriggerKind, VisualSet, WorldAabb,
    WorldClock, WorldItem, WorldItemMetadata, WorldObject,
};
use ferrum_kinematics::{
    CollisionMask, CollisionWorld, KinematicBody, LedgeTier, MotorState, MotorTuning, Projectile,
    ProjectileKind,
};
use ferrum_render::{
    AnimatedSurfaceTexture, AtmosphereState, AtmosphereView, CameraMode, CameraPresetTable,
    DistanceShadowCull, EnhancementsPreset, FerrumSkyMaterial, FerrumSurfaceMaterial,
    FerrumWaterMaterial, FlickeringLight, FxAnchor, MainSceneCamera, OrbitCamera, PfxEmitter,
    RenderEnhancements, SunLight, UvScrollMaterial, VfxInstance, WeatherRainField,
    build_precipitation_mesh, build_sky_material, build_surface_material, build_water_material,
    compute_mode_camera_transform, compute_orbit_camera_transform, discover_animated_tex_frames,
    is_warm_light_color, resolve_compiled_tex_name, skeleton_inverse_bindposes,
    submesh_to_bevy_mesh, submesh_to_skinned_bevy_mesh, sun_light_rotation,
};
use ferrum_save::{
    LoadRequest, SaveArchive, SaveMetadata, SaveRequest, VisitedWorldCache,
    capture_world_for_travel, downsample_rgba_to_thumbnail, read_save_file, restore_cached_world,
    solid_thumbnail, write_save_file,
};
use ferrum_scripting::{
    CommandBuffer, DaedalusRef, DaedalusRegistryResource, DaedalusVm, DialogInfoCatalog,
    DialogInfoCatalogResource, EngineCommand, ExecutionMode, InstanceEntityMap, InstanceId,
    LuauRuntime, NullDispatcher, ScriptConfig, ScriptEvent, ScriptEventQueue, ScriptSlot, SymbolId,
    TickContext, WorldReadView, instance_bits_from_entity_bits, load_camera_presets,
    load_music_table, parse_dat,
};
use ferrum_ui::{
    BitmapFontRegistry, ConsoleState, HudRuntime, UiAction, UiActionQueue, UiPanel, UiPatch,
    UiThemeAssets, UiThemeConfig, UiViewModel,
};
use ferrum_vfs::VfsRegistry;
use ferrum_world::{
    ActiveWorld, AudioZone, BspIndex, BspSectorTag, Container, FogZone, FreePointRegistry,
    InteractiveObject, Lockable, MobsiBounds, MobsiCollider, MobsiId, MoverState, SectorEntities,
    SectorTable, TriggerBehavior, TriggerOutput, TriggerOutputQueue, TriggerRuntime, TriggerState,
    TriggerVolume, VobId, VobIndex, WayNet, spawn_sector_entities,
};

mod camera;
mod commands;
mod hero;
mod interaction;
mod npc;
mod rig;
mod save;
mod world;

use camera::{
    cycle_camera_modes, draw_debug_gizmos, drive_free_fly_camera, drive_orbit_camera,
    follow_sky_dome, handle_render_enhancement_hotkeys, sync_atmosphere_view,
    sync_audio_listener_state, toggle_camera_mode, toggle_debug_gizmos,
};
use commands::{
    apply_living_world_commands, apply_pending_damage, flush_pending_trigger_vobs,
    forward_ui_actions_to_scripts, hot_reload_scripts, item_equip_slot, run_console_evals,
    tick_living_world_scripts,
};
pub use hero::climb_transition_clip;
use hero::{
    capture_hero_input_edges, drive_hero_animation, drive_hero_input, log_anim_tag_reached,
    spawn_animated_hero,
};
use interaction::{
    LockpickActive, UiProjectionTracker, game_ui_theme_config, load_menu_state,
    sync_ui_projection_events, sync_ui_theme_assets_system,
};
use npc::{
    ActorIdentity, NpcAnimState, NpcReaction, NpcRig, NpcRigSpec, NpcSkinnedAssetCache,
    OnDemandClipCache, create_luau_runtime, drive_npc_animation, drive_npc_locomotion_animation,
    initialize_vm_registry, insert_npc_anim_controller, load_on_demand_clips,
    run_world_startup_and_spawn_npcs, spawn_npc_entity, sync_npc_lod, sync_npc_skinning_lod,
};
pub use npc::{NPC_LOD_ENTER_METERS, NPC_LOD_EXIT_METERS};
use rig::{
    CachedMatHandle, CachedNpcPart, CachedSubMesh, CachedVobVisual, MaterialCache,
    MaterialLoaderCtx, PendingActorVisuals, PendingInstanceCommands, PendingNpcVisual,
    WorldAssetCache, cached_model_script_handle, cached_skeleton_handle,
    collision_from_visual_parts, equip_slot_from_item_flags, load_npc_body_parts,
    load_npc_head_parts, load_vob_visual, spawn_cached_part, spawn_npc_parts, visual_stem,
};
use save::{
    WorldNeedsRehydration, begin_world_transition, handle_save_load_keys, log_landing_impact,
    log_projectile_hit, log_sector_changed, normalize_world_name, on_load_request, on_save_request,
    perform_pending_save, process_world_load, rehydrate_restored_world,
};
use world::{
    HeroAnimAssets, ItemVisualCache, ItemVobSpec, MobVobSpec, TriggerVobSpec, WorldResources,
    load_cached_vob_visual, load_world_geometry, resolve_item_instance, spawn_world_item,
    spawn_world_scene,
};

/// Startup configuration telling the game which `.ZEN` world to load.
#[derive(Resource, Clone, Debug)]
pub struct GameLaunchConfig {
    pub world_name: String,
    pub version: GameVersion,
    pub scripts_dir: PathBuf,
    pub initial_archive: Option<ferrum_save::SaveArchive>,
}

impl Default for GameLaunchConfig {
    fn default() -> Self {
        Self {
            world_name: "WORLD.ZEN".to_string(),
            version: GameVersion::Gothic1,
            scripts_dir: PathBuf::from("scripts"),
            initial_archive: None,
        }
    }
}

/// Marker component for the animated kinematic Hero entity.
#[derive(Component, Debug, Default, Clone, Copy)]
pub struct Hero;

/// Edge-triggered hero key presses latched in `Update` so `FixedUpdate` never misses them.
#[derive(Resource, Debug, Default)]
pub(crate) struct HeroInputLatch {
    pub(crate) jump: bool,
}

/// Tracks the Hero's weapon slot attachments (`ZS_SWORD` / `ZS_RIGHTHAND`), attack swing, and facial blink timer.
#[derive(Component, Debug, Default)]
pub(crate) struct HeroRigState {
    pub(crate) weapon_entity: Option<Entity>,
    pub(crate) sheath_slot: Option<Entity>,
    pub(crate) hand_slot: Option<Entity>,
    pub(crate) head_entity: Option<Entity>,
    pub(crate) weapon_drawn: bool,
    pub(crate) weapon_applied: bool,
    pub(crate) weapon_mode: CompactString,
    pub(crate) weapon_swap_timer: f32,
    pub(crate) blink_timer: f32,
    pub(crate) prev_motor_state: MotorState,
    pub(crate) prev_climb_tier: Option<LedgeTier>,
    pub(crate) last_requested_clip: Option<CompactString>,
    pub(crate) last_weapon_prefix: Option<CompactString>,
    pub(crate) ladder_top_y: Option<f32>,
    pub(crate) climb_finish_lock: bool,
}

/// Links an actor root to the morphable head entity that holds its [`MorphController`].
#[derive(Component, Debug, Clone, Copy, Default)]
pub(crate) struct MorphAnchor(pub(crate) Option<Entity>);

/// Currently active gameplay camera mode selected via `F4`/`F6` or Lua commands.
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ActiveCameraMode(pub(crate) CameraMode);

/// Maps declarative modal UI state to the canonical [`PlayMode`] substate.
pub(super) fn derive_play_mode(ui_vm: &UiViewModel, console: Option<&ConsoleState>) -> PlayMode {
    if console.is_some_and(|state| state.open) {
        return PlayMode::PauseMenu;
    }
    match ui_vm.active_panel {
        UiPanel::None => PlayMode::Exploring,
        UiPanel::Dialog => PlayMode::Dialog,
        UiPanel::Inventory | UiPanel::Container | UiPanel::Trade => PlayMode::Inventory,
        UiPanel::CharacterSheet | UiPanel::QuestLog => PlayMode::Document,
        UiPanel::Menu => PlayMode::PauseMenu,
    }
}

/// Returns true when live modal UI, the developer console, or lockpicking should block
/// direct hero/camera gameplay input. Reads live resources directly (no `NextState` delay).
pub(super) fn gameplay_input_blocked(
    ui_vm: &UiViewModel,
    console: Option<&ConsoleState>,
    lockpicking: bool,
) -> bool {
    if lockpicking {
        return true;
    }
    derive_play_mode(ui_vm, console) != PlayMode::Exploring
}

/// Keeps the canonical [`PlayMode`] substate synchronized with modal UI state.
pub(super) fn sync_play_mode_from_ui(
    ui_vm: Res<UiViewModel>,
    console: Option<Res<ConsoleState>>,
    current: Option<Res<State<PlayMode>>>,
    mut next: Option<ResMut<NextState<PlayMode>>>,
) {
    let Some(next) = next.as_deref_mut() else {
        return;
    };
    let target = derive_play_mode(&ui_vm, console.as_deref());
    if current
        .as_deref()
        .is_none_or(|state| *state.get() != target)
    {
        next.set(target);
    }
}

impl Default for ActiveCameraMode {
    fn default() -> Self {
        Self(CameraMode::ThirdPerson)
    }
}

/// Tracks the last camera mode whose preset was applied to the orbit rig.
#[derive(Resource, Debug, Default)]
pub(crate) struct AppliedCameraMode(pub(crate) Option<CameraMode>);

/// Marker for the camera-following procedural sky dome entity.
#[derive(Component, Debug)]
pub(crate) struct SkyDome;

/// Marker for entities that belong to the currently loaded `.ZEN` world and should
/// be despawned/reloaded during multi-world travel.
#[derive(Component, Debug, Default, Clone, Copy)]
pub(crate) struct WorldScoped;

/// Pending multi-world travel request produced by triggers, scripts, or quick-load.
#[derive(Resource, Default, Debug)]
pub(crate) struct WorldTravelIntent {
    pub(crate) destination: Option<String>,
    pub(crate) start_vob: Option<String>,
    pub(crate) archive: Option<SaveArchive>,
}

/// Prepared destination load consumed by [`process_world_load`].
#[derive(Resource, Default, Debug)]
pub(crate) struct PendingWorldLoad {
    pub(crate) destination: String,
    pub(crate) start_vob: Option<String>,
    pub(crate) cached_bytes: Option<Vec<u8>>,
    pub(crate) archive: Option<SaveArchive>,
    pub(crate) skip_reload: bool,
}

/// Latest downsampled camera thumbnail and pending save awaiting capture.
#[derive(Resource, Debug)]
pub(crate) struct SaveThumbnail {
    pub(crate) rgba: Vec<u8>,
    pub(crate) ready: bool,
    pub(crate) pending: Option<SaveRequest>,
    pub(crate) pending_since: Option<std::time::Instant>,
}

impl Default for SaveThumbnail {
    fn default() -> Self {
        Self {
            rgba: solid_thumbnail([40, 62, 92]),
            ready: false,
            pending: None,
            pending_since: None,
        }
    }
}

/// Marker component for the free-fly debug camera.
#[derive(Component, Debug)]
pub(crate) struct FreeFlyCamera {
    pub(crate) move_speed: f32,
    pub(crate) fast_multiplier: f32,
    pub(crate) sensitivity: f32,
}

impl Default for FreeFlyCamera {
    fn default() -> Self {
        Self {
            move_speed: 14.0,
            fast_multiplier: 4.0,
            sensitivity: 0.0025,
        }
    }
}

/// Loaded `OU.BIN` / `OU.CSL` dialogue subtitle & voice-clip lookup table.
#[derive(Resource, Default, Debug)]
pub(crate) struct CutsceneLibraryResource(pub(crate) CutsceneLibraryAsset);

/// Cached mesh/material handles used by spawned projectile and particle visuals.
#[derive(Resource, Clone, Debug)]
pub(crate) struct CombatFxAssets {
    projectile_mesh: Handle<Mesh>,
    pfx_mesh: Handle<Mesh>,
    projectile_mat: Handle<StandardMaterial>,
    spell_mat: Handle<StandardMaterial>,
}

/// Minimal per-actor health resource updated by `ApplyDamage` commands.
#[derive(Component, Clone, Copy, Debug)]
pub struct CombatHealth {
    pub hp: f32,
    pub max_hp: f32,
    pub unconscious: bool,
}

impl CombatHealth {
    fn new(hp: f32) -> Self {
        Self {
            hp,
            max_hp: hp.max(1.0),
            unconscious: false,
        }
    }
}

/// Deferred console REPL lines queued for sandboxed evaluation after script commands apply.
#[derive(Resource, Default, Debug)]
pub(crate) struct PendingConsoleEvals(pub(crate) Vec<CompactString>);

/// Deferred named trigger activations resolved against `WorldObject::name` in `ApplyCommands`.
#[derive(Resource, Default, Debug)]
pub(crate) struct PendingTriggerVobs(pub(crate) Vec<(String, Option<Entity>, TriggerKind)>);

/// Deferred damage applications resolved against [`CombatHealth`] in `ApplyCommands`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct PendingDamageEntry {
    pub(crate) entity: Entity,
    pub(crate) amount: f32,
    pub(crate) attacker: Option<Entity>,
}

#[derive(Resource, Default, Debug)]
pub(crate) struct PendingDamage(pub(crate) Vec<PendingDamageEntry>);

/// Toggleable `bevy_gizmos` debug overlay flags (`F1` `WayNet`, `F10` BSP leaves, `F3` VOB lights).
#[derive(Resource, Default, Debug)]
pub(crate) struct DebugGizmos {
    pub(crate) show_waynet: bool,
    pub(crate) show_bsp: bool,
    pub(crate) show_lights: bool,
}

/// Prevents a long OS stall from triggering a `FixedUpdate` catch-up spiral of death.
pub(super) fn cap_virtual_time(time: Option<ResMut<Time<Virtual>>>) {
    if let Some(mut time) = time {
        time.set_max_delta(std::time::Duration::from_millis(50));
    }
}

/// Registers world spawning, kinematic hero controller, orbit/free-fly cameras,
/// sector observers, living-world script ticks, and gizmo overlays.
#[derive(Debug, Default, Clone, Copy)]
pub struct FerrumGamePlugin;

impl Plugin for FerrumGamePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<DebugGizmos>()
            .insert_resource(game_ui_theme_config())
            .init_resource::<ActiveCameraMode>()
            .init_resource::<AppliedCameraMode>()
            .init_resource::<CutsceneLibraryResource>()
            .init_resource::<PendingTriggerVobs>()
            .init_resource::<PendingDamage>()
            .init_resource::<LockpickActive>()
            .init_resource::<UiProjectionTracker>()
            .init_resource::<WorldNeedsRehydration>()
            .init_resource::<OnDemandClipCache>()
            .init_resource::<NpcSkinnedAssetCache>()
            .init_resource::<PendingActorVisuals>()
            .init_resource::<PendingInstanceCommands>()
            .init_resource::<WorldAssetCache>()
            .init_resource::<MaterialCache>()
            .init_resource::<ItemVisualCache>()
            .init_resource::<WorldTravelIntent>()
            .init_resource::<PendingWorldLoad>()
            .init_resource::<SaveThumbnail>()
            .init_resource::<HeroInputLatch>()
            .init_resource::<ActiveWorld>()
            .init_resource::<CommandBuffer>()
            .init_resource::<PendingConsoleEvals>()
            .init_resource::<ScriptEventQueue>()
            .init_resource::<InstanceEntityMap>()
            .init_resource::<DialogInfoCatalogResource>()
            .add_observer(log_sector_changed)
            .add_observer(log_landing_impact)
            .add_observer(log_projectile_hit)
            .add_observer(log_anim_tag_reached)
            .add_observer(on_save_request)
            .add_observer(on_load_request)
            .add_systems(Startup, (spawn_world_scene, load_menu_state).chain())
            .add_systems(Startup, cap_virtual_time)
            .add_systems(
                Update,
                sync_play_mode_from_ui.before(capture_hero_input_edges),
            )
            .add_systems(FixedUpdate, drive_hero_input.in_set(SimSet::Input))
            .add_systems(
                FixedUpdate,
                tick_living_world_scripts.in_set(SimSet::ScriptTick),
            )
            .add_systems(
                FixedUpdate,
                (
                    apply_living_world_commands,
                    flush_pending_trigger_vobs,
                    apply_pending_damage,
                )
                    .chain()
                    .in_set(SimSet::ApplyCommands),
            )
            .add_systems(
                FixedUpdate,
                run_console_evals
                    .in_set(SimSet::ApplyCommands)
                    .after(apply_living_world_commands),
            )
            .add_systems(
                FixedUpdate,
                (
                    sync_npc_lod,
                    drive_npc_locomotion_animation,
                    drive_npc_animation,
                    drive_hero_animation,
                    load_on_demand_clips,
                )
                    .chain()
                    .in_set(SimSet::Animation)
                    .before(ferrum_animation::advance_skeletal_animations),
            )
            .add_systems(Update, sync_npc_skinning_lod)
            .add_systems(
                Update,
                (
                    capture_hero_input_edges,
                    toggle_camera_mode.before(drive_orbit_camera),
                    handle_render_enhancement_hotkeys,
                    cycle_camera_modes.in_set(VisualSet::Camera),
                    drive_orbit_camera.in_set(VisualSet::Camera),
                    drive_free_fly_camera.in_set(VisualSet::Camera),
                    follow_sky_dome
                        .in_set(VisualSet::Camera)
                        .after(drive_orbit_camera)
                        .after(drive_free_fly_camera),
                    sync_atmosphere_view
                        .in_set(VisualSet::Camera)
                        .after(drive_orbit_camera)
                        .after(drive_free_fly_camera),
                    sync_audio_listener_state
                        .in_set(VisualSet::Camera)
                        .after(drive_orbit_camera)
                        .after(drive_free_fly_camera),
                    handle_save_load_keys,
                    hot_reload_scripts,
                    begin_world_transition,
                    process_world_load.after(begin_world_transition),
                    rehydrate_restored_world.after(process_world_load),
                    perform_pending_save,
                    toggle_debug_gizmos,
                    draw_debug_gizmos,
                ),
            )
            .add_systems(
                Update,
                (sync_ui_theme_assets_system,)
                    .in_set(VisualSet::Ui)
                    .before(ferrum_ui::sync_hud)
                    .before(ferrum_ui::sync_bitmap_hud_text),
            )
            .add_systems(
                Update,
                (sync_ui_projection_events, forward_ui_actions_to_scripts)
                    .chain()
                    .after(VisualSet::Ui),
            );
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use std::time::Duration;

    use bevy_time::TimeUpdateStrategy;

    use super::*;
    use crate::game::hero::climb_transition_clip;

    fn build_headless_game_app(vfs: VfsRegistry, launch: GameLaunchConfig) -> App {
        let test = ferrum_testkit::TestApp::headless();
        let mut app = test.app;
        app.add_plugins((
            AssetPlugin::default(),
            bevy::input::InputPlugin,
            bevy::transform::TransformPlugin,
            bevy::gizmos::GizmoPlugin,
            ferrum_vfs::VfsPlugin::new(vfs),
        ))
        .add_plugins((
            ferrum_assets::AssetsPlugin,
            ferrum_world::WorldPlugin,
            ferrum_kinematics::KinematicsPlugin::default(),
            ferrum_animation::AnimationPlugin,
            ferrum_audio::AudioPlugin,
            ferrum_ui::UiPlugin,
            ferrum_scripting::ScriptingPlugin::default(),
            ferrum_save::SavePlugin,
            FerrumGamePlugin,
        ))
        .init_asset::<Mesh>()
        .init_asset::<StandardMaterial>()
        .init_asset::<Image>()
        .init_asset::<TextureAtlasLayout>()
        .init_asset::<FerrumSurfaceMaterial>()
        .init_asset::<FerrumWaterMaterial>()
        .init_asset::<FerrumSkyMaterial>()
        .init_asset::<SkinnedMeshInverseBindposes>()
        .init_resource::<AtmosphereState>()
        .init_resource::<AtmosphereView>()
        .init_resource::<CameraPresetTable>()
        .init_resource::<RenderEnhancements>()
        .insert_resource(launch)
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f64(
            1.0 / 60.0,
        )));
        app
    }

    fn assert_valid_hierarchies(world: &mut World) {
        let mut query = world.query::<(
            Entity,
            &ChildOf,
            Has<Visibility>,
            Has<InheritedVisibility>,
            Has<ViewVisibility>,
            Has<Transform>,
            Has<GlobalTransform>,
        )>();
        let entries: Vec<_> = query
            .iter(world)
            .map(
                |(entity, child_of, has_vis, has_inh, has_view, has_tf, has_gtf)| {
                    (
                        entity,
                        child_of.parent(),
                        has_vis,
                        has_inh,
                        has_view,
                        has_tf,
                        has_gtf,
                    )
                },
            )
            .collect();
        for (entity, parent, has_vis, has_inh, has_view, has_tf, has_gtf) in entries {
            if has_vis {
                assert!(
                    world.get::<Visibility>(parent).is_some(),
                    "B0004: entity {entity:?} has Visibility but parent {parent:?} lacks Visibility"
                );
            }
            if has_inh {
                assert!(
                    world.get::<InheritedVisibility>(parent).is_some(),
                    "B0004: entity {entity:?} has InheritedVisibility but parent {parent:?} lacks InheritedVisibility"
                );
            }
            if has_view {
                assert!(
                    world.get::<ViewVisibility>(parent).is_some(),
                    "B0004: entity {entity:?} has ViewVisibility but parent {parent:?} lacks ViewVisibility"
                );
            }
            if has_tf {
                assert!(
                    world.get::<Transform>(parent).is_some(),
                    "B0004: entity {entity:?} has Transform but parent {parent:?} lacks Transform"
                );
            }
            if has_gtf {
                assert!(
                    world.get::<GlobalTransform>(parent).is_some(),
                    "B0004: entity {entity:?} has GlobalTransform but parent {parent:?} lacks GlobalTransform"
                );
            }
        }
    }

    #[test]
    fn full_game_schedules_validate_without_query_conflicts_or_hierarchy_mismatches() {
        let mut app = build_headless_game_app(VfsRegistry::new(), GameLaunchConfig::default());
        app.update();
        app.world_mut().run_schedule(FixedUpdate);
        app.update();
        app.world_mut().run_schedule(FixedUpdate);
        assert_valid_hierarchies(app.world_mut());
    }

    #[test]
    #[ignore = "requires local Gothic data in target/Gothic"]
    fn corpus_world_zen_boot_has_no_query_conflicts_or_b0004_hierarchy_mismatches() {
        let scripts_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .ancestors()
            .nth(2)
            .map(PathBuf::from)
            .unwrap_or_default()
            .join("scripts");
        let vfs = ferrum_testkit::shared_gothic_vfs().unwrap().clone();
        let launch = GameLaunchConfig {
            world_name: "WORLD.ZEN".to_string(),
            version: GameVersion::Gothic1,
            scripts_dir,
            initial_archive: None,
        };
        let mut app = build_headless_game_app(vfs, launch);
        for _ in 0..3 {
            app.update();
            app.world_mut().run_schedule(FixedUpdate);
        }
        let world = app.world_mut();
        assert_eq!(
            world
                .query_filtered::<Entity, With<Hero>>()
                .iter(world)
                .count(),
            1
        );
        assert!(
            world
                .query_filtered::<Entity, With<SkeletonJoints>>()
                .iter(world)
                .count()
                >= 1
        );
        assert!(
            world
                .query_filtered::<Entity, With<NpcRig>>()
                .iter(world)
                .count()
                > 0
        );
        let skinned_count = world
            .query_filtered::<Entity, With<SkinnedMesh>>()
            .iter(world)
            .count();
        assert!(
            skinned_count > 0,
            "world boot must spawn skinned hero/NPC meshes"
        );
        assert_eq!(
            world
                .query_filtered::<Entity, (
                    With<SkinnedMesh>,
                    Without<bevy::camera::visibility::DynamicSkinnedMeshBounds>,
                )>()
                .iter(world)
                .count(),
            0,
            "every skinned hero/NPC mesh must carry DynamicSkinnedMeshBounds"
        );
        assert!(
            world
                .query_filtered::<Entity, With<WorldItem>>()
                .iter(world)
                .count()
                > 0
        );
        assert_valid_hierarchies(world);
    }

    #[test]
    fn climb_transition_clip_maps_tiers_and_pull_up_finish() {
        assert_eq!(
            climb_transition_clip(
                MotorState::Grounded,
                MotorState::ClimbUp,
                Some(LedgeTier::Low),
                false
            ),
            Some("T_STAND_2_JUMPUPLOW")
        );
        assert_eq!(
            climb_transition_clip(
                MotorState::InAir,
                MotorState::ClimbUp,
                Some(LedgeTier::Mid),
                true
            ),
            Some("T_JUMP_2_HANG")
        );
        assert_eq!(
            climb_transition_clip(
                MotorState::Grounded,
                MotorState::ClimbUp,
                Some(LedgeTier::Mid),
                true
            ),
            Some("T_STAND_2_JUMPUPMID")
        );
        assert_eq!(
            climb_transition_clip(
                MotorState::Grounded,
                MotorState::JumpUp,
                Some(LedgeTier::High),
                false
            ),
            Some("T_STAND_2_JUMPUP")
        );
        assert_eq!(
            climb_transition_clip(
                MotorState::JumpUp,
                MotorState::ClimbUp,
                Some(LedgeTier::High),
                false
            ),
            Some("T_JUMPUP_2_HANG")
        );
        assert_eq!(
            climb_transition_clip(
                MotorState::ClimbUp,
                MotorState::Grounded,
                Some(LedgeTier::High),
                false
            ),
            Some("T_HANG_2_STAND")
        );
        assert_eq!(
            climb_transition_clip(
                MotorState::ClimbUp,
                MotorState::ClimbUp,
                Some(LedgeTier::Low),
                false
            ),
            None
        );
        assert_eq!(
            climb_transition_clip(
                MotorState::ClimbUp,
                MotorState::Grounded,
                Some(LedgeTier::Low),
                false
            ),
            Some("T_JUMPUPLOW_2_STAND")
        );
    }

    #[test]
    fn climb_input_tracks_w_s_independently_of_camera_yaw() {
        for yaw in [0.0, 2.2, std::f32::consts::PI] {
            let test = ferrum_testkit::TestApp::headless();
            let mut app = test.app;
            app.insert_resource(ActiveCameraMode::default())
                .insert_resource(UiViewModel::default())
                .insert_resource(ButtonInput::<KeyCode>::default())
                .init_resource::<HeroInputLatch>()
                .add_systems(Update, drive_hero_input);
            app.world_mut().spawn((Hero, ActorIntent::default()));
            app.world_mut().spawn(OrbitCamera {
                yaw,
                ..OrbitCamera::default()
            });

            app.world_mut()
                .resource_mut::<ButtonInput<KeyCode>>()
                .press(KeyCode::KeyW);
            app.update();
            let climb_w = app
                .world_mut()
                .query_filtered::<&ActorIntent, With<Hero>>()
                .single(app.world())
                .unwrap()
                .climb_input;
            assert_eq!(climb_w, Some(1.0), "W must climb up at yaw {yaw}");

            {
                let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
                keys.release(KeyCode::KeyW);
                keys.clear();
                keys.press(KeyCode::KeyS);
            }
            app.update();
            let climb_s = app
                .world_mut()
                .query_filtered::<&ActorIntent, With<Hero>>()
                .single(app.world())
                .unwrap()
                .climb_input;
            assert_eq!(climb_s, Some(-1.0), "S must climb down at yaw {yaw}");
        }
    }

    #[test]
    fn modal_dialog_gates_hero_input_and_emits_input_actions_when_exploring() {
        let test = ferrum_testkit::TestApp::headless();
        let mut app = test.app;
        app.init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<ButtonInput<MouseButton>>()
            .init_resource::<UiViewModel>()
            .init_resource::<HeroInputLatch>()
            .init_resource::<ScriptEventQueue>()
            .add_systems(Update, capture_hero_input_edges);
        app.world_mut()
            .spawn((Hero, DaedalusRef::default(), KinematicBody::humanoid()));

        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::Digit1);
        app.update();
        let actions: Vec<_> = app
            .world_mut()
            .resource_mut::<ScriptEventQueue>()
            .drain()
            .collect();
        assert!(actions.iter().any(|event| matches!(
            event,
            ScriptEvent::InputAction {
                action: ferrum_scripting::HeroAction::ToggleWeapon,
                ..
            }
        )));

        {
            let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
            keys.clear();
            keys.press(KeyCode::KeyF);
        }
        app.update();
        let actions: Vec<_> = app
            .world_mut()
            .resource_mut::<ScriptEventQueue>()
            .drain()
            .collect();
        assert!(actions.iter().any(|event| matches!(
            event,
            ScriptEvent::InputAction {
                action: ferrum_scripting::HeroAction::Interact,
                ..
            }
        )));

        app.world_mut()
            .resource_mut::<UiViewModel>()
            .apply_patch(UiPatch::SetActivePanel(UiPanel::Dialog));
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .clear();
        app.world_mut()
            .resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::Digit1);
        app.update();
        assert!(
            app.world().resource::<ScriptEventQueue>().is_empty(),
            "Digit1 in dialog must not emit InputAction"
        );

        let input_test = ferrum_testkit::TestApp::headless();
        let mut input_app = input_test.app;
        input_app
            .insert_resource(ActiveCameraMode::default())
            .init_resource::<ButtonInput<KeyCode>>()
            .init_resource::<UiViewModel>()
            .init_resource::<HeroInputLatch>()
            .add_systems(Update, drive_hero_input);
        input_app.world_mut().spawn((
            Hero,
            ActorIntent {
                move_dir: Vec3::X,
                jump: true,
                sprint: true,
                ..ActorIntent::default()
            },
        ));
        input_app.world_mut().resource_mut::<HeroInputLatch>().jump = true;
        input_app
            .world_mut()
            .resource_mut::<UiViewModel>()
            .apply_patch(UiPatch::SetActivePanel(UiPanel::Dialog));
        input_app.update();
        assert!(!input_app.world().resource::<HeroInputLatch>().jump);
        let mut intents = input_app
            .world_mut()
            .query_filtered::<&ActorIntent, With<Hero>>();
        let intent = intents.single(input_app.world()).unwrap();
        assert_eq!(intent.move_dir, Vec3::ZERO);
        assert!(!intent.jump && !intent.sprint);
    }
}
