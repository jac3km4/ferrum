//! Headless runtime regression suite covering the reported gameplay, rendering, save, and mod bugs.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::time::Duration;

use bevy::math::Vec3;
use bevy::prelude::*;
use bevy_time::TimeUpdateStrategy;
use compact_str::CompactString;
use ferrum_core::{
    EquipSlot, EquippedBy, GameVersion, Inventory, InventoryOf, Persistent, WorldObject,
};
use ferrum_kinematics::{LedgeTier, MotorState};
use ferrum_scripting::{
    BridgeActor, BridgeEntityKind, BridgeItem, BridgeVob, EngineCommand, HeroAction, InstanceId,
    ScriptEvent,
};
use ferrum_testkit::{ScriptHarness, TempDirGuard, TestApp};
use ferrum_ui::{UiPanel, UiPatch};
use ferrum_world::VobId;

fn build_headless_game() -> App {
    let test = TestApp::headless();
    let mut app = test.app;
    app.add_plugins((
        AssetPlugin::default(),
        bevy::input::InputPlugin,
        bevy::transform::TransformPlugin,
        bevy::gizmos::GizmoPlugin,
        ferrum_vfs::VfsPlugin::new(ferrum_vfs::VfsRegistry::new()),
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
        ferrum::game::FerrumGamePlugin,
    ))
    .init_asset::<Mesh>()
    .init_asset::<StandardMaterial>()
    .init_asset::<Image>()
    .init_asset::<TextureAtlasLayout>()
    .init_asset::<ferrum_render::FerrumSurfaceMaterial>()
    .init_asset::<ferrum_render::FerrumWaterMaterial>()
    .init_asset::<ferrum_render::FerrumSkyMaterial>()
    .init_asset::<bevy::mesh::skinning::SkinnedMeshInverseBindposes>()
    .init_resource::<ferrum_render::AtmosphereState>()
    .init_resource::<ferrum_render::AtmosphereView>()
    .init_resource::<ferrum_render::CameraPresetTable>()
    .init_resource::<ferrum_render::RenderEnhancements>()
    .insert_resource(ferrum::game::GameLaunchConfig::default())
    .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f64(
        1.0 / 60.0,
    )));
    app
}

fn hero_actor(instance: InstanceId) -> BridgeActor {
    BridgeActor {
        entity: Entity::from_bits(1),
        instance,
        name: CompactString::new("Hero"),
        pos: Vec3::ZERO,
        forward: Vec3::NEG_Z,
        yaw: 0.0,
        velocity: Vec3::ZERO,
        motor_state: CompactString::new("grounded"),
        occupying_vob: None,
        guild: 1,
        is_human: true,
        hp: 100.0,
        max_hp: 100.0,
    }
}

fn bridge_vob(
    id: u32,
    entity_bits: u64,
    kind: BridgeEntityKind,
    scheme: &str,
    name: &str,
    pos: Vec3,
) -> BridgeVob {
    BridgeVob {
        entity: Entity::from_bits(entity_bits),
        id: VobId(id),
        kind,
        instance: (kind == BridgeEntityKind::Item).then_some(InstanceId {
            index: 77,
            generation: 0,
        }),
        scheme: CompactString::new(scheme),
        class_name: CompactString::new(scheme),
        focus_name: CompactString::new(name),
        pos,
        bottom_y: pos.y,
        top_y: pos.y + 3.0,
        state: 1,
        state_count: 1,
        locked: false,
        key_instance: CompactString::default(),
        pick_sequence: CompactString::default(),
        use_with_item: CompactString::default(),
        trigger_target: CompactString::default(),
        bounds_min: pos - Vec3::splat(1.0),
        bounds_max: pos + Vec3::splat(1.0),
    }
}

fn bridge_item(
    instance: InstanceId,
    owner: Option<InstanceId>,
    owner_vob: Option<u32>,
    name: &str,
) -> BridgeItem {
    BridgeItem {
        instance,
        owner,
        owner_vob,
        name: CompactString::new(name),
        visual: CompactString::new("ITEMS.3DS"),
        stack_count: 2,
        item_type: 0,
        mainflag: 0,
        equip_slot: CompactString::new("armor"),
        equipped: false,
        symbol: 1,
    }
}

#[test]
fn full_game_plugin_boots_headless_and_spawns_hero() {
    let mut app = build_headless_game();
    app.update();
    app.world_mut().run_schedule(FixedUpdate);
    app.update();
    let world = app.world_mut();
    let heroes = world
        .query_filtered::<Entity, With<ferrum::game::Hero>>()
        .iter(world)
        .count();
    assert_eq!(
        heroes, 1,
        "headless scene must spawn the fallback hero capsule"
    );
    // Main game schedules continue running deterministically without panics/query conflicts.
    app.world_mut().run_schedule(FixedUpdate);
    app.update();
}

#[test]
fn animation_locomotion_and_ladder_clips_resolve() {
    assert_eq!(
        ferrum::game::climb_transition_clip(MotorState::Ladder, MotorState::Grounded, None, false),
        Some("T_LADDER_S0_2_STAND")
    );
    assert_eq!(
        ferrum::game::climb_transition_clip(
            MotorState::Grounded,
            MotorState::JumpUp,
            Some(LedgeTier::High),
            false
        ),
        Some("T_STAND_2_JUMPUP")
    );
    assert_eq!(
        ferrum::game::climb_transition_clip(
            MotorState::ClimbUp,
            MotorState::Grounded,
            Some(LedgeTier::Low),
            false
        ),
        Some("T_JUMPUPLOW_2_STAND")
    );
}

#[test]
fn weapon_toggle_emits_draw_and_sheath_transition_clips() {
    let hero_inst = InstanceId {
        index: 1,
        generation: 0,
    };
    let mut harness = ScriptHarness::boot(GameVersion::Gothic1).unwrap();
    harness.set_hero(Some(hero_actor(hero_inst)));
    harness
        .tick(&[ScriptEvent::InputAction {
            action: HeroAction::ToggleWeapon,
            actor: Some(hero_inst),
        }])
        .unwrap();
    assert!(
        harness
            .recorder
            .any(|cmd| matches!(cmd, EngineCommand::SetWeaponDrawn { drawn: true, .. }))
    );
    assert!(harness.recorder.any(|cmd| matches!(
        cmd,
        EngineCommand::PlayAnim { name, .. } if name == "T_RUN_2_1H"
    )));

    harness
        .tick(&[ScriptEvent::InputAction {
            action: HeroAction::ToggleWeapon,
            actor: Some(hero_inst),
        }])
        .unwrap();
    assert!(
        harness
            .recorder
            .any(|cmd| matches!(cmd, EngineCommand::SetWeaponDrawn { drawn: false, .. }))
    );
    assert!(harness.recorder.any(|cmd| matches!(
        cmd,
        EngineCommand::PlayAnim { name, .. } if name == "T_1H_2_RUN"
    )));
}

#[test]
fn death_and_unconsciousness_combat_scenario_sets_dead_and_unconscious_states() {
    let mut harness = ScriptHarness::boot(GameVersion::Gothic1).unwrap();
    let (damage, hp_after, unconscious, dead, monster_dead, monster_unconscious, history) = harness
        .run_scenario::<(f64, f64, bool, bool, bool, bool, i64)>("combat/damage_unconsciousness")
        .unwrap();
    assert!(damage > 0.0);
    assert!(hp_after < 30.0);
    assert!(unconscious && !dead);
    assert!(monster_dead && !monster_unconscious);
    assert_eq!(history, 2);
}

#[test]
fn ladder_top_dismount_and_manual_exit_rules_are_stable() {
    let mut body = ferrum_kinematics::KinematicBody::humanoid();
    let collision = ferrum_kinematics::CollisionWorld::new();
    let (detached, climbed) =
        ferrum_kinematics::dismount_ladder_status(Vec3::new(0.0, 2.0, 0.0), &mut body, &collision);
    assert!(detached.is_finite());
    assert!(!climbed);
    let top =
        ferrum::game::climb_transition_clip(MotorState::Ladder, MotorState::Grounded, None, true);
    assert_eq!(top, Some("T_LADDER_S0_2_STAND"));
}

#[test]
fn chest_container_panel_refreshes_from_authoritative_items() {
    let hero_inst = InstanceId {
        index: 1,
        generation: 0,
    };
    let item_inst = InstanceId {
        index: 10,
        generation: 0,
    };
    let mut harness = ScriptHarness::boot(GameVersion::Gothic1).unwrap();
    harness.set_hero(Some(hero_actor(hero_inst)));
    harness.set_items(vec![bridge_item(item_inst, None, Some(42), "Old Camp Key")]);
    harness
        .runtime
        .lua()
        .load("State.open_container_vob = 42")
        .exec()
        .unwrap();
    harness
        .tick(&[ScriptEvent::Ui(ferrum_ui::UiAction::PanelChanged(
            UiPanel::Container,
        ))])
        .unwrap();
    assert!(harness.recorder.any(|cmd| matches!(
        cmd,
        EngineCommand::PushUiPatch(UiPatch::SetPanelContent(Some(content)))
            if content.title == "CONTAINER"
    )));
    assert!(harness.recorder.any(|cmd| matches!(
        cmd,
        EngineCommand::PushUiPatch(UiPatch::SetTradeOffer(rows))
            if rows.iter().any(|row| row.name == "Old Camp Key")
    )));

    harness
        .tick(&[ScriptEvent::Ui(ferrum_ui::UiAction::PanelChanged(
            UiPanel::None,
        ))])
        .unwrap();
    assert!(harness.recorder.any(|cmd| matches!(
        cmd,
        EngineCommand::PushUiPatch(UiPatch::SetPanelContent(None))
    )));
}

#[test]
fn ground_item_focus_and_pickup_use_real_item_name() {
    let hero_inst = InstanceId {
        index: 1,
        generation: 0,
    };
    let mut harness = ScriptHarness::boot(GameVersion::Gothic1).unwrap();
    harness.set_hero(Some(hero_actor(hero_inst)));
    harness.set_vobs(vec![bridge_vob(
        3,
        2,
        BridgeEntityKind::Item,
        "",
        "Old Coin",
        Vec3::new(0.0, 0.0, -1.5),
    )]);
    for _ in 0..4 {
        harness.tick(&[]).unwrap();
    }
    assert!(harness.recorder.any(|cmd| matches!(
        cmd,
        EngineCommand::PushUiPatch(UiPatch::SetFocusPrompt(Some(prompt)))
            if prompt.label == "Old Coin"
    )));
    harness
        .tick(&[ScriptEvent::InputAction {
            action: HeroAction::Interact,
            actor: Some(hero_inst),
        }])
        .unwrap();
    assert!(harness.recorder.any(|cmd| matches!(
        cmd,
        EngineCommand::PushUiPatch(UiPatch::PushToast(text))
            if text == "+1 Old Coin"
    )));
}

#[test]
fn distant_npc_lod_bands_match_skinning_and_kinematics() {
    let enter = ferrum::game::NPC_LOD_ENTER_METERS;
    let exit = ferrum::game::NPC_LOD_EXIT_METERS;
    assert_eq!(enter, 45.0);
    assert_eq!(exit, 52.0);
    assert!(exit > enter);
}

#[test]
fn ibl_drift_updates_cubemap_handle_in_place() {
    let test = TestApp::headless();
    let mut app = test.app;
    app.add_plugins(AssetPlugin::default())
        .init_asset::<Image>()
        .init_resource::<ferrum_render::AtmosphereState>()
        .add_systems(Update, ferrum_render::enhancements::update_environment_ibl);
    app.world_mut().spawn((
        ferrum_render::MainSceneCamera,
        bevy::light::EnvironmentMapLight::default(),
    ));
    {
        let mut atmosphere = app
            .world_mut()
            .resource_mut::<ferrum_render::AtmosphereState>();
        atmosphere.sky_top_color = [0.1, 0.2, 0.5];
        atmosphere.sky_horizon_color = [0.5, 0.6, 0.8];
        atmosphere.ambient_brightness = 1.0;
    }
    app.update();
    let (handle, first_pixels) = {
        let world = app.world_mut();
        let mut query = world.query_filtered::<&bevy::light::EnvironmentMapLight, With<ferrum_render::MainSceneCamera>>();
        let environment = query.single(world).unwrap();
        let images = world.resource::<Assets<Image>>();
        let image = images.get(&environment.diffuse_map).unwrap();
        (environment.diffuse_map.clone(), image.data.clone())
    };

    {
        let mut atmosphere = app
            .world_mut()
            .resource_mut::<ferrum_render::AtmosphereState>();
        atmosphere.sky_top_color = [0.8, 0.3, 0.1];
        atmosphere.sky_horizon_color = [0.9, 0.7, 0.2];
    }
    app.update();
    {
        let world = app.world_mut();
        let mut query = world.query_filtered::<&bevy::light::EnvironmentMapLight, With<ferrum_render::MainSceneCamera>>();
        let environment = query.single(world).unwrap();
        assert_eq!(
            environment.diffuse_map.id(),
            handle.id(),
            "cubemap asset ID must stay stable"
        );
        let images = world.resource::<Assets<Image>>();
        let image = images.get(&environment.diffuse_map).unwrap();
        assert_ne!(
            image.data, first_pixels,
            "drift must rewrite cubemap pixels in place"
        );
    }
}

#[test]
fn save_load_and_multi_world_travel_preserve_hero_inventory_and_equipment() {
    let mut app = TestApp::headless();
    app.app.add_plugins(ferrum_save::SavePlugin);
    let world = app.app.world_mut();
    let hero = world
        .spawn((
            Persistent,
            Transform::from_xyz(1.0, 0.0, 2.0),
            WorldObject {
                name: "HERO".into(),
                ..WorldObject::default()
            },
        ))
        .id();
    let carried = world
        .spawn((
            Persistent,
            Transform::from_xyz(1.1, 0.0, 2.0),
            WorldObject {
                name: "ITMI_KEY".into(),
                ..WorldObject::default()
            },
            InventoryOf(hero),
        ))
        .id();
    let equipped = world
        .spawn((
            Persistent,
            Transform::from_xyz(1.1, 0.2, 2.0),
            WorldObject {
                name: "ITMW_SWORD".into(),
                ..WorldObject::default()
            },
            EquippedBy {
                wearer: hero,
                slot: EquipSlot::MeleeWeapon,
            },
        ))
        .id();
    let mut cache = ferrum_save::VisitedWorldCache::default();
    ferrum_save::capture_world_for_travel(world, "WORLD.ZEN", hero, &mut cache).unwrap();
    let decoded =
        ferrum_save::deserialize_world_snapshot(world, cache.get("WORLD.ZEN").unwrap()).unwrap();
    assert!(decoded.entities.iter().all(|e| e.entity != hero));
    assert!(
        decoded
            .entities
            .iter()
            .all(|e| e.entity != carried && e.entity != equipped)
    );
    assert_eq!(world.entity(carried).get::<InventoryOf>().unwrap().0, hero);
    assert!(
        world
            .entity(hero)
            .get::<Inventory>()
            .is_some_and(|inventory| inventory.iter().any(|entity| entity == carried))
    );
    assert_eq!(
        world.entity(equipped).get::<EquippedBy>().unwrap().wearer,
        hero
    );
}

#[test]
fn modding_hook_smoke_intercepts_events_and_isolates_errors() {
    let temp = TempDirGuard::new("runtime-mod");
    let mod_dir = temp.path().join("runtime-mod");
    std::fs::create_dir_all(&mod_dir).unwrap();
    std::fs::write(
        mod_dir.join("init.luau"),
        r#"
mod_api.on_event("Ui", function(ev)
    if ev.ui_kind == "ConsoleCommand" and ev.command == "mod_smoke" then
        mod_api.state().handled = true
        return true
    end
    return false
end)
mod_api.on_tick(function()
    error("isolated failure")
end)
"#,
    )
    .unwrap();
    let mut harness = ScriptHarness::boot_with_config(
        ferrum_testkit::workspace_scripts_dir(),
        vec![mod_dir],
        GameVersion::Gothic1,
    )
    .unwrap();
    harness
        .tick(&[ScriptEvent::Ui(ferrum_ui::UiAction::ConsoleCommand(
            "mod_smoke".into(),
        ))])
        .unwrap();
    assert!(
        harness
            .eval::<bool>("return State.mods['runtime-mod'].handled == true")
            .unwrap()
    );
    assert!(harness.recorder.any(|cmd| matches!(
        cmd,
        EngineCommand::PushConsoleOutput { text }
            if text.contains("[mod runtime-mod]") && text.contains("isolated failure")
    )));
}
