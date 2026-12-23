#![allow(clippy::unwrap_used, clippy::expect_used)]

use bevy_ecs::prelude::Entity;
use compact_str::CompactString;
use ferrum_core::GameVersion;
use ferrum_scripting::{
    BridgeActor, BridgeEntityKind, BridgeItem, BridgeVob, EngineCommand, HeroAction, ScriptEvent,
    entity_from_instance_bits, pack_instance,
};
use ferrum_testkit::ScriptHarness;
use ferrum_ui::UiPatch;
use ferrum_vm::InstanceId;
use ferrum_world::VobId;
use glam::Vec3;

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

fn vob(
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
        instance: if kind == BridgeEntityKind::Item {
            Some(InstanceId {
                index: 77,
                generation: 0,
            })
        } else {
            None
        },
        scheme: CompactString::new(scheme),
        class_name: CompactString::new(scheme),
        focus_name: CompactString::new(name),
        pos,
        bottom_y: pos.y,
        top_y: pos.y + 3.0,
        state: 0,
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

#[test]
fn focus_tick_publishes_vob_prompt_from_bridge_snapshot() {
    let hero_inst = InstanceId {
        index: 1,
        generation: 0,
    };
    let mut harness = ScriptHarness::boot(GameVersion::Gothic1).unwrap();
    harness.set_hero(Some(hero_actor(hero_inst)));
    harness.set_vobs(vec![vob(
        7,
        2,
        BridgeEntityKind::Vob,
        "CHESTBIG_OC_01",
        "Old Chest",
        Vec3::new(0.0, 0.0, -2.0),
    )]);
    for _ in 0..4 {
        harness.tick(&[]).unwrap();
    }
    assert!(
        harness.recorder.any(|cmd| matches!(
            cmd,
            EngineCommand::PushUiPatch(UiPatch::SetFocusPrompt(Some(prompt)))
                if prompt.label == "Old Chest" && prompt.action_hint.as_deref() == Some("[F] Open")
        )),
        "expected focus prompt command, got {:?}",
        harness.recorder.commands()
    );
}

#[test]
fn interact_action_emits_item_pickup_ladder_and_no_rust_mirroring() {
    let hero_inst = InstanceId {
        index: 1,
        generation: 0,
    };
    let item_inst = InstanceId {
        index: 77,
        generation: 0,
    };
    let mut harness = ScriptHarness::boot(GameVersion::Gothic1).unwrap();
    harness.set_hero(Some(hero_actor(hero_inst)));
    harness.set_vobs(vec![vob(
        3,
        2,
        BridgeEntityKind::Item,
        "",
        "Gold",
        Vec3::new(0.0, 0.0, -1.5),
    )]);
    harness
        .tick(&[ScriptEvent::InputAction {
            action: HeroAction::Interact,
            actor: Some(hero_inst),
        }])
        .unwrap();
    assert!(harness.recorder.any(|cmd| matches!(
        cmd,
        EngineCommand::TransferInventory { item, new_owner }
            if *item == entity_from_instance_bits(pack_instance(item_inst))
                && *new_owner == entity_from_instance_bits(pack_instance(hero_inst))
    )));
    assert!(harness.recorder.any(|cmd| matches!(
        cmd,
        EngineCommand::PlayAnim { name, .. } if name == "T_PLUNDER"
    )));

    harness.set_vobs(vec![vob(
        9,
        3,
        BridgeEntityKind::Vob,
        "LADDER",
        "Ladder",
        Vec3::new(0.0, 0.0, -1.5),
    )]);
    harness
        .tick(&[ScriptEvent::InputAction {
            action: HeroAction::Interact,
            actor: Some(hero_inst),
        }])
        .unwrap();
    assert!(
        harness
            .recorder
            .any(|cmd| matches!(cmd, EngineCommand::EnterLadder { vob_id: 9, .. }))
    );
}

fn owned_item(
    instance: InstanceId,
    owner: InstanceId,
    name: &str,
    item_type: i32,
    slot: &str,
) -> BridgeItem {
    BridgeItem {
        instance,
        owner: Some(owner),
        owner_vob: None,
        name: CompactString::new(name),
        visual: CompactString::new("ITEMS.3DS"),
        stack_count: 1,
        item_type,
        symbol: 0,
        mainflag: if item_type == 8 || item_type == 32 {
            item_type
        } else {
            0
        },
        equip_slot: CompactString::new(slot),
        equipped: false,
    }
}

#[test]
fn inventory_ui_actions_emit_consume_equip_and_transfer_commands() {
    use ferrum_ui::{UiAction, UiPatch};

    let hero_inst = InstanceId {
        index: 1,
        generation: 0,
    };
    let food = InstanceId {
        index: 10,
        generation: 0,
    };
    let sword = InstanceId {
        index: 11,
        generation: 0,
    };
    let mut harness = ScriptHarness::boot(GameVersion::Gothic1).unwrap();
    harness.set_hero(Some(hero_actor(hero_inst)));
    harness.set_items(vec![
        owned_item(food, hero_inst, "Apple", 8, "armor"),
        owned_item(sword, hero_inst, "Sword", 1, "melee"),
    ]);
    harness
        .tick(&[ScriptEvent::Ui(UiAction::InventoryClick(0))])
        .unwrap();
    assert!(harness.recorder.any(|cmd| matches!(
        cmd,
        EngineCommand::ConsumeItem { entity }
            if *entity == entity_from_instance_bits(pack_instance(food))
    )));
    assert!(harness.recorder.any(|cmd| matches!(
        cmd,
        EngineCommand::PushUiPatch(UiPatch::PushToast(text)) if text == "Consumed Apple"
    )));

    harness
        .tick(&[ScriptEvent::Ui(UiAction::InventoryClick(1))])
        .unwrap();
    assert!(harness.recorder.any(|cmd| matches!(
        cmd,
        EngineCommand::EquipItem { item, slot, .. }
            if *item == entity_from_instance_bits(pack_instance(sword))
                && *slot == ferrum_core::EquipSlot::MeleeWeapon
    )));
}

#[test]
fn console_and_menu_actions_emit_engine_commands() {
    use ferrum_scripting::EngineSetting;
    use ferrum_ui::UiAction;

    let mut harness = ScriptHarness::boot(GameVersion::Gothic1).unwrap();
    harness
        .tick(&[ScriptEvent::Ui(UiAction::ConsoleCommand(
            "time 18 45".into(),
        ))])
        .unwrap();
    assert!(harness.recorder.any(|cmd| matches!(
        cmd,
        EngineCommand::SetEngineSetting {
            setting: EngineSetting::Clock {
                seconds_of_day: Some(seconds),
                ..
            }
        } if (*seconds - (18.0 * 3600.0 + 45.0 * 60.0)).abs() < 1e-3
    )));
    assert!(harness.recorder.any(|cmd| matches!(
        cmd,
        EngineCommand::PushConsoleOutput { text } if text == "Time set to 18:45"
    )));

    harness
        .tick(&[ScriptEvent::Ui(UiAction::ConsoleCommand(
            "gfx preset classic".into(),
        ))])
        .unwrap();
    assert!(harness.recorder.any(|cmd| matches!(
        cmd,
        EngineCommand::SetEngineSetting {
            setting: EngineSetting::RenderPreset(name)
        } if name == "classic"
    )));

    harness
        .tick(&[ScriptEvent::Ui(UiAction::ConsoleCommand(
            "return 40 + 2".into(),
        ))])
        .unwrap();
    assert!(harness.recorder.any(|cmd| matches!(
        cmd,
        EngineCommand::EvalConsoleScript { code } if code == "return 40 + 2"
    )));

    harness
        .tick(&[ScriptEvent::Ui(UiAction::MenuSelect(
            "MENU_ITEM_OPTIONS".into(),
        ))])
        .unwrap();
    assert!(harness.recorder.any(|cmd| matches!(
        cmd,
        EngineCommand::OpenMenuScreen { name } if name == "MENU_OPTIONS"
    )));
}

#[test]
fn panel_events_drive_camera_panel_content_hud_and_music() {
    use ferrum_scripting::BridgeAudioZone;
    use ferrum_ui::{UiAction, UiPanel, UiPatch};

    let hero_inst = InstanceId {
        index: 1,
        generation: 0,
    };
    let mut harness = ScriptHarness::boot(GameVersion::Gothic1).unwrap();
    harness.set_hero(Some(hero_actor(hero_inst)));
    harness.set_items(vec![owned_item(
        InstanceId {
            index: 10,
            generation: 0,
        },
        hero_inst,
        "Apple",
        8,
        "armor",
    )]);
    harness.set_audio_zones(vec![
        BridgeAudioZone {
            min: Vec3::new(-100.0, -100.0, -100.0),
            max: Vec3::new(100.0, 100.0, 100.0),
            prefix: CompactString::new("OC"),
            priority: 1,
            is_default: false,
        },
        BridgeAudioZone {
            min: Vec3::ZERO,
            max: Vec3::ZERO,
            prefix: CompactString::new("DEF"),
            priority: 0,
            is_default: true,
        },
    ]);

    harness
        .tick(&[ScriptEvent::Ui(UiAction::PanelChanged(UiPanel::Dialog))])
        .unwrap();
    assert!(harness.recorder.any(|cmd| matches!(
        cmd,
        EngineCommand::SetCameraMode {
            mode: ferrum_render::CameraMode::Dialog
        }
    )));

    harness
        .tick(&[ScriptEvent::Ui(UiAction::PanelChanged(UiPanel::Inventory))])
        .unwrap();
    assert!(harness.recorder.any(|cmd| matches!(
        cmd,
        EngineCommand::SetCameraMode {
            mode: ferrum_render::CameraMode::ThirdPerson
        }
    )));
    assert!(harness.recorder.any(|cmd| matches!(
        cmd,
        EngineCommand::PushUiPatch(UiPatch::SetPanelContent(Some(content)))
            if content.title == "INVENTORY"
    )));

    for _ in 0..2 {
        harness.tick(&[]).unwrap();
    }
    assert!(harness.recorder.any(|cmd| matches!(
        cmd,
        EngineCommand::PushUiPatch(UiPatch::SetStatBar(bar)) if bar.id == "hp"
    )));

    for _ in 0..11 {
        harness.tick(&[]).unwrap();
    }
    assert!(harness.recorder.any(|cmd| matches!(
        cmd,
        EngineCommand::SetMusicPolicy { zone_prefix: Some(zone), .. } if zone == "OC"
    )));
}

#[test]
fn mod_hooks_cover_lifecycle_events_externals_commands_rules_and_isolation() {
    use ferrum_scripting::EngineCommand;
    use ferrum_testkit::TempDirGuard;
    use ferrum_ui::UiAction;

    let temp = TempDirGuard::new("mod-hook");
    let mod_root = temp.path().join("testmod");
    std::fs::create_dir_all(mod_root.join("lib")).unwrap();
    std::fs::write(
        mod_root.join("lib/util.luau"),
        "return { value = \"from-util\" }\n",
    )
    .unwrap();
    std::fs::write(
        mod_root.join("init.luau"),
        r#"
mod_api.on_world_startup(function(world)
    local state = mod_api.state()
    state.world = world
    state.ticks = 0
    state.errored = false
end)

mod_api.on_tick(function(_dt, _sim_time)
    local state = mod_api.state()
    state.ticks = (state.ticks or 0) + 1
    if state.ticks == 1 then
        state.util = require("@mod/testmod/lib/util").value
        state.boom = true
    elseif state.boom and not state.errored then
        state.errored = true
        error("intentional mod failure")
    end
end)

mod_api.on_event("Ui", function(ev)
    if ev.ui_kind == "ConsoleCommand" and ev.command == "mod_takeover" then
        mod_api.state().consumed = true
        return true
    end
    return false
end)

mod_api.wrap_external("HLP_ISVALIDITEM", function(args, next_fn)
    return next_fn(args) + 41
end)

mod_api.register_command("mping", function(args)
    return "pong:" .. (args.words[2] or "")
end)

mod_api.extend_rules(function(rules)
    rules.mod_tag = "custom-rules"
    return rules
end)
"#,
    )
    .unwrap();
    std::fs::write(temp.path().join("leak.luau"), "return 99\n").unwrap();

    let scripts_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../scripts");
    let mut harness =
        ScriptHarness::boot_with_config(scripts_dir, vec![mod_root.clone()], GameVersion::Gothic1)
            .unwrap();
    harness.start_world("WORLD.ZEN").unwrap();
    assert_eq!(
        harness
            .eval::<String>("return State.mods.testmod.world")
            .unwrap(),
        "WORLD.ZEN"
    );
    assert_eq!(
        harness
            .eval::<String>("return require('@core/actors').active_rules().mod_tag")
            .unwrap(),
        "custom-rules"
    );

    harness.tick(&[]).unwrap();
    assert_eq!(
        harness
            .eval::<String>("return State.mods.testmod.util")
            .unwrap(),
        "from-util"
    );
    harness.tick(&[]).unwrap();
    assert!(
        harness.recorder.any(|cmd| matches!(
            cmd,
            EngineCommand::PushConsoleOutput { text }
                if text.contains("[mod testmod] on_tick error")
                    && text.contains("intentional mod failure")
        )),
        "expected isolated mod error output, got {:?}",
        harness.recorder.commands()
    );

    harness
        .tick(&[ScriptEvent::Ui(UiAction::ConsoleCommand("mping hi".into()))])
        .unwrap();
    assert!(harness.recorder.any(|cmd| matches!(
        cmd,
        EngineCommand::PushConsoleOutput { text } if text == "pong:hi"
    )));

    harness
        .tick(&[ScriptEvent::Ui(UiAction::ConsoleCommand(
            "mod_takeover".into(),
        ))])
        .unwrap();
    assert!(
        harness
            .eval::<bool>("return State.mods.testmod.consumed == true")
            .unwrap()
    );
    assert!(
        !harness
            .recorder
            .any(|cmd| matches!(cmd, EngineCommand::EvalConsoleScript { .. }))
    );

    let wrapped: i64 = harness
        .eval_scoped("return __ferrum_dispatch_external('HLP_ISVALIDITEM', {0})")
        .unwrap();
    assert_eq!(wrapped, 41);

    let escape = harness.eval_scoped::<i64>("return require('@mod/testmod/../leak')");
    let error = escape.expect_err("mod require outside root must be rejected");
    assert!(
        error.to_string().contains("outside"),
        "unexpected traversal error: {error}"
    );
}

fn copy_dir_all(src: &std::path::Path, dst: &std::path::Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let path = entry.path();
        let target = dst.join(entry.file_name());
        if path.is_dir() {
            copy_dir_all(&path, &target)?;
        } else {
            std::fs::copy(&path, &target)?;
        }
    }
    Ok(())
}

#[test]
fn auto_discovers_adjacent_mods_and_loads_startup_config() {
    use ferrum_testkit::TempDirGuard;

    let temp = TempDirGuard::new("mod-auto");
    let scripts_src = ferrum_testkit::workspace_scripts_dir();
    let scripts_dir = temp.path().join("scripts");
    copy_dir_all(&scripts_src, &scripts_dir).unwrap();
    let auto_mod = temp.path().join("mods/auto");
    std::fs::create_dir_all(&auto_mod).unwrap();
    std::fs::write(
        auto_mod.join("init.luau"),
        "mod_api.state().auto_loaded = true\n",
    )
    .unwrap();

    let harness =
        ScriptHarness::boot_with_config(scripts_dir, Vec::new(), GameVersion::Gothic1).unwrap();
    assert!(
        harness
            .eval::<bool>("return State.mods.auto.auto_loaded == true")
            .unwrap()
    );
    let config = harness.runtime.gameplay_config();
    assert_eq!(config.hero.skeleton, "HUMANS.MDH");
    assert_eq!(config.item_categories.melee, 2);
    assert_eq!(config.item_categories.shield, 262_144);
    assert_eq!(
        config.mobsi_schemes.get("oCMobDoor").map(String::as_str),
        Some("DOOR")
    );
    assert_eq!(config.mobsi_chest_big, "CHESTBIG");
    assert!(config.hero.core_clips.iter().any(|clip| clip == "S_RUN"));
}
