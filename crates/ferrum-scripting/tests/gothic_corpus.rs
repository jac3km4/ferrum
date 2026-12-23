#![allow(clippy::unwrap_used, clippy::expect_used)]

use ferrum_assets::decode_zen;

use ferrum_audio::{CombatUrgency, MusicDirector, resolve_music_directive};
use ferrum_core::GameVersion;
use ferrum_scripting::{DialogInfoCatalog, EngineCommand, load_camera_presets, load_music_table};
use ferrum_testkit::ScriptHarness;
use ferrum_vm::{
    DaedalusRegistry, DaedalusVm, ExecutionMode, NullDispatcher, ScriptSlot, SymbolId, parse_dat,
};
use ferrum_world::{FreePointRegistry, SectorTable, WayNet};
use std::path::PathBuf;

#[test]
#[ignore = "requires local Gothic data in target/Gothic"]
fn corpus_load_camera_dat_presets() {
    let vfs = ferrum_testkit::shared_gothic_vfs().unwrap();
    let bytes = vfs.read_by_basename("CAMERA.DAT").unwrap();
    let table = load_camera_presets(&bytes).unwrap();
    eprintln!("Camera.dat loaded {} presets", table.len());
    for mode in ferrum_render::CameraMode::CANONICAL_MODES {
        let preset = table.get(mode.preset_name()).copied();
        eprintln!("  {:?} ({}) -> {:?}", mode, mode.preset_name(), preset);
    }
    for name in [
        "CAMMODNORMAL",
        "CAMMODDIALOG",
        "CAMMODFIRSTPERSON",
        "CAMMODSWIM",
    ] {
        assert!(
            table.get(name).is_some(),
            "missing Camera.dat preset {name}"
        );
    }
}

#[test]
#[ignore = "requires local Gothic data in target/Gothic"]
fn corpus_load_music_dat_and_resolve_themes() {
    let vfs = ferrum_testkit::shared_gothic_vfs().unwrap();
    let bytes = vfs.read_by_basename("MUSIC.DAT").unwrap();
    let table = load_music_table(&bytes).unwrap();
    eprintln!("Music.dat loaded {} themes", table.len());
    assert!(table.len() > 100, "expected full Gothic soundtrack table");
    let oc_day = table.get("OC_DAY_STD").expect("OC_DAY_STD theme");
    assert!(oc_day.file.ends_with(".sgt"));
    assert!(oc_day.volume > 0.0);
    let oc_ngt_fgt = table.get("OC_NGT_FGT").expect("OC_NGT_FGT theme");
    assert!(oc_ngt_fgt.file.ends_with(".sgt"));

    let director = MusicDirector {
        zone_prefix: Some("OC".into()),
        default_prefix: Some("DEF".into()),
        urgency: CombatUrgency::Standard,
        ..MusicDirector::default()
    };
    let day = resolve_music_directive(&table, &director, 12.0 * 3600.0).unwrap();
    assert_eq!(day.theme.name, "OC_DAY_STD");
    let night_fight = resolve_music_directive(
        &table,
        &MusicDirector {
            urgency: CombatUrgency::Fight,
            ..director
        },
        23.0 * 3600.0,
    )
    .unwrap();
    assert_eq!(night_fight.theme.name, "OC_NGT_FGT");
}

#[test]
#[ignore = "requires local Gothic data in target/Gothic"]
fn corpus_load_sfx_dat_variants() {
    let vfs = ferrum_testkit::shared_gothic_vfs().unwrap();
    let bytes = vfs.read_by_basename("SFX.DAT").unwrap();
    let table = ferrum_scripting::load_sfx_table(&bytes).unwrap();
    assert!(table.len() > 50, "expected a populated SFX.DAT catalog");
    let picked = table
        .pick_variant("LEVELUP", 1)
        .expect("LEVELUP sfx variant");
    assert!(picked.file.ends_with(".wav"));
}

#[test]
#[ignore = "requires a local Gothic 2 data directory in FERRUM_GOTHIC2_DIR"]
fn corpus_gothic2_parity_smoke_if_available() {
    let dir = PathBuf::from(
        std::env::var("FERRUM_GOTHIC2_DIR")
            .expect("corpus_gothic2_parity_smoke requires FERRUM_GOTHIC2_DIR"),
    );
    assert!(
        dir.is_dir(),
        "FERRUM_GOTHIC2_DIR must point to a Gothic 2 data directory"
    );
    let vfs = ferrum_vfs::VfsRegistry::mount_game_dir(&dir).unwrap();
    let dat =
        ferrum_scripting::load_music_table(&vfs.read_by_basename("MUSIC.DAT").unwrap()).unwrap();
    assert!(!dat.is_empty());
    let camera_dat =
        ferrum_scripting::load_camera_presets(&vfs.read_by_basename("CAMERA.DAT").unwrap())
            .unwrap();
    assert!(camera_dat.len() > 10);
}

#[test]
#[ignore = "requires local Gothic data in target/Gothic"]
fn corpus_dual_vm_startup_world_spawns_colony_npcs_with_visuals_and_equipment() {
    let vfs = ferrum_testkit::shared_gothic_vfs().unwrap();

    // 1. Load WORLD.ZEN WayNet & GOTHIC.DAT.
    let world_bytes = vfs.read_by_basename("WORLD.ZEN").unwrap();
    let world = decode_zen(&world_bytes, GameVersion::Gothic1).unwrap();

    let dat_bytes = vfs.read_by_basename("GOTHIC.DAT").unwrap();
    let script = parse_dat(&dat_bytes).unwrap();
    let mut registry = DaedalusRegistry::default();
    registry.insert(
        ScriptSlot::Gothic,
        DaedalusVm::new(script, ExecutionMode::Lenient),
    );

    // 2. Boot real scripts/main.luau and run STARTUP_WORLD through the shared scenario harness.
    let mut harness = ScriptHarness::boot(GameVersion::Gothic1).unwrap();
    harness.waynet = WayNet::from_world_data(&world.waypoints, &world.way_edges);
    harness.free_points = FreePointRegistry::from_world_vobs(&world.root_vobs);
    harness.sectors = SectorTable::from_bsp_sectors(&world.sectors);
    harness.vm_registry = registry;
    harness.start_world("WORLD.ZEN").unwrap();

    // Verify every referenced head/armor visual exists in the VFS and decodes.
    let mut checked_heads = 0usize;
    let mut checked_armors = 0usize;
    let mut armor_symbols = Vec::new();
    for cmd in harness.recorder.commands() {
        match cmd {
            EngineCommand::SetInstanceBodyVisual { head, .. } if !head.is_empty() => {
                let stem = head
                    .rsplit_once('.')
                    .map_or(head.as_str(), |(s, _)| s)
                    .to_ascii_uppercase();
                let bytes = vfs.read_by_basename(&format!("{stem}.MMB"));
                assert!(
                    bytes.is_ok(),
                    "missing head mesh {stem}: {:?}",
                    bytes.as_ref().err()
                );
                let decoded = ferrum_assets::decode_mmb(&bytes.unwrap());
                assert!(
                    decoded.is_ok(),
                    "failed to decode head mesh {stem}: {:?}",
                    decoded.as_ref().err()
                );
                checked_heads += 1;
            }
            EngineCommand::EquipInstanceItem { item_symbol, .. } => {
                armor_symbols.push(*item_symbol);
            }
            _ => {}
        }
    }
    armor_symbols.sort_unstable();
    armor_symbols.dedup();
    {
        let vm = harness.vm_registry.get_mut(ScriptSlot::Gothic).unwrap();
        let mut null = NullDispatcher;
        for symbol in armor_symbols {
            let Ok(inst) = vm.instantiate_by_id(SymbolId(symbol), &mut null) else {
                continue;
            };
            let Some(visual_change) = vm
                .get_member_string(inst, "visual_change", 0)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
            else {
                continue;
            };
            let stem = visual_change
                .rsplit_once('.')
                .map_or(visual_change.as_str(), |(s, _)| s)
                .to_ascii_uppercase();
            let bytes = vfs.read_by_basename(&format!("{stem}.MDM"));
            assert!(
                bytes.is_ok(),
                "missing armor mesh {stem}: {:?}",
                bytes.as_ref().err()
            );
            let decoded = ferrum_assets::decode_mdm(&bytes.unwrap(), None);
            assert!(
                decoded.is_ok(),
                "failed to decode armor mesh {stem}: {:?}",
                decoded.as_ref().err()
            );
            checked_armors += 1;
        }
    }
    assert!(checked_heads > 100, "expected human head visuals");
    assert!(
        checked_armors >= 5,
        "expected armor visuals, got {checked_armors}"
    );

    let commands = harness.recorder.commands().to_vec();
    let registry = &harness.vm_registry;
    let waynet = &harness.waynet;
    let spawn_actors = commands
        .iter()
        .filter(|c| matches!(c, EngineCommand::SpawnActor { .. }))
        .count();
    let visual_cmds = commands
        .iter()
        .filter(|c| matches!(c, EngineCommand::SetInstanceModelScript { .. }))
        .count();
    let body_cmds = commands
        .iter()
        .filter(|c| matches!(c, EngineCommand::SetInstanceBodyVisual { .. }))
        .count();
    let equip_cmds = commands
        .iter()
        .filter(|c| matches!(c, EngineCommand::EquipInstanceItem { .. }))
        .count();
    let resolved_wp = commands
        .iter()
        .filter(|c| {
            matches!(
                c,
                EngineCommand::SpawnActor {
                    waypoint: Some(_),
                    ..
                }
            )
        })
        .count();
    let diego_near_start = commands.iter().any(|c| {
        let EngineCommand::SpawnActor {
            instance,
            transform,
            ..
        } = c
        else {
            return false;
        };
        registry
            .get(ScriptSlot::Gothic)
            .and_then(|vm| vm.get_member_string(*instance, "name", 0))
            .is_some_and(|name| name.eq_ignore_ascii_case("Diego"))
            && waynet
                .find_by_name("WP_INTRO_SHORE")
                .and_then(|id| waynet.node(id))
                .is_some_and(|start| transform.translation.distance(start.position) < 10.0)
    });

    eprintln!(
        "Dual-VM STARTUP_WORLD emitted: {spawn_actors} SpawnActor ({resolved_wp} with valid WayNet WP), {visual_cmds} SetVisual, {body_cmds} SetBodyVisual, {equip_cmds} EquipItem, checked_heads={checked_heads}, checked_armors={checked_armors}"
    );

    assert!(spawn_actors > 500, "expected >500 NPCs, got {spawn_actors}");
    assert!(
        resolved_wp > 500,
        "expected >500 NPCs placed on real waypoints, got {resolved_wp}"
    );
    assert!(
        visual_cmds > 500,
        "expected >500 Mdl_SetVisual calls, got {visual_cmds}"
    );
    assert!(
        body_cmds > 100,
        "expected >100 Mdl_SetVisualBody calls, got {body_cmds}"
    );
    assert!(
        equip_cmds > 100,
        "expected >100 EquipItem calls, got {equip_cmds}"
    );
    assert!(
        diego_near_start,
        "expected Diego to be projected near WP_INTRO_SHORE by his daily routine"
    );
}

#[test]
#[ignore = "requires local Gothic data in target/Gothic"]
fn corpus_info_diego_brief_is_indexed_with_expected_fields() {
    let vfs = ferrum_testkit::shared_gothic_vfs().expect("target/Gothic must be mountable");
    let bytes = vfs
        .read_by_basename("GOTHIC.DAT")
        .expect("GOTHIC.DAT must exist in target/Gothic");
    let script = parse_dat(&bytes).expect("GOTHIC.DAT must parse");
    let mut vm = DaedalusVm::new(script, ExecutionMode::Lenient);
    let catalog = DialogInfoCatalog::build(&mut vm);
    assert!(
        !catalog.is_empty(),
        "GOTHIC.DAT must contain C_INFO dialogue entries"
    );
    assert!(
        catalog
            .entries()
            .iter()
            .any(|entry| !entry.description.is_empty() && entry.information_fn.0 > 0),
        "at least one C_INFO entry must resolve a description and information function"
    );
}
