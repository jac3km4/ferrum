#![allow(clippy::unwrap_used, clippy::expect_used)]

use compact_str::CompactString;
use ferrum_core::{FreePointId, GameVersion};
use ferrum_scripting::EngineCommand;
use ferrum_testkit::{DatBuilder, ScriptHarness};
use ferrum_vm::{
    DaedalusRegistry, DaedalusVm, DataType, ExecutionMode, Instruction, ScriptSlot, parse_dat,
};
use ferrum_world::{FreePoint, FreePointRegistry};
use glam::Vec3;

fn base_registry() -> DaedalusRegistry {
    let mut b = DatBuilder::new();
    let c_npc = b.add_class("C_NPC");
    b.add_instance_var("HERO", c_npc);
    b.add_instance_var("OTHER", c_npc);
    let (f, _, _) = b.declare_function("ZS_TEST_PERC", &[], &[], DataType::Void);
    b.set_function_body(f, &[Instruction::Rsr]);
    let script = parse_dat(&b.build()).unwrap();
    let mut registry = DaedalusRegistry::default();
    registry.insert(
        ScriptSlot::Gothic,
        DaedalusVm::new(script, ExecutionMode::Lenient),
    );
    registry
}

fn harness_with(registry: DaedalusRegistry, free_points: FreePointRegistry) -> ScriptHarness {
    let mut harness = ScriptHarness::boot(GameVersion::Gothic1).unwrap();
    harness.vm_registry = registry;
    harness.free_points = free_points;
    harness.clock.seconds_of_day = 10.0 * 3600.0;
    harness
}

#[test]
fn npc_gettarget_sets_other_and_returns_one_for_valid_target() {
    let mut harness = harness_with(base_registry(), FreePointRegistry::default());
    let (ret, other, dead_ret) = harness
        .run_scenario::<(i32, Option<f64>, i32)>("living_combat_ai/npc_gettarget")
        .unwrap();
    assert_eq!(ret, 1);
    assert_eq!(other, Some(20.0));
    assert_eq!(dead_ret, 0);
}

fn fight_registry() -> DaedalusRegistry {
    let mut b = DatBuilder::new();
    let c_npc = b.add_class("C_NPC");
    b.add_instance_var("HERO", c_npc);
    b.add_instance_var("OTHER", c_npc);
    let c_fight = b.add_class("C_FIGHTAI");
    let m_move = b.add_member(c_fight, "move", DataType::Int, 8);
    let (attack_id, _, _) = b.declare_function("NOOP", &[], &[], DataType::Void);
    b.set_function_body(attack_id, &[Instruction::Rsr]);
    b.add_instance_def(
        "FA_MY_W_FOCUS_1",
        c_fight,
        &[
            Instruction::PushI(6),
            Instruction::PushVv {
                symbol: m_move,
                index: 0,
            },
            Instruction::MovI,
            Instruction::PushI(0),
            Instruction::PushVv {
                symbol: m_move,
                index: 1,
            },
            Instruction::MovI,
            Instruction::Rsr,
        ],
    );
    let script = parse_dat(&b.build()).unwrap();
    let mut registry = DaedalusRegistry::default();
    registry.insert(
        ScriptSlot::Gothic,
        DaedalusVm::new(script.clone(), ExecutionMode::Lenient),
    );
    registry.insert(
        ScriptSlot::Fight,
        DaedalusVm::new(script, ExecutionMode::Lenient),
    );
    registry
}

#[test]
fn fight_ai_load_tables_keys_match_choose_move_lookups() {
    let mut harness = harness_with(fight_registry(), FreePointRegistry::default());
    let (has_key, chosen) = harness
        .run_scenario::<(bool, String)>("living_combat_ai/fight_ai_tables")
        .unwrap();
    assert!(has_key, "load_tables must strip trailing underscore keys");
    assert_eq!(chosen, "ATTACK");
}

#[test]
fn wld_detectnpc_matches_guild_and_state_and_sets_other() {
    let mut harness = harness_with(base_registry(), FreePointRegistry::default());
    let (ret, other, miss) = harness
        .run_scenario::<(i32, Option<f64>, i32)>("living_combat_ai/wld_detectnpc")
        .unwrap();
    assert_eq!(ret, 1);
    assert_eq!(other, Some(20.0));
    assert_eq!(miss, 0);
}

fn guild_registry() -> DaedalusRegistry {
    let mut b = DatBuilder::new();
    let c_npc = b.add_class("C_NPC");
    b.add_instance_var("HERO", c_npc);
    b.add_instance_var("OTHER", c_npc);
    let mut matrix = vec![2i32; 256];
    matrix[1] = 0;
    matrix[16] = 3;
    b.add_int("GIL_ATTITUDES", matrix, false);
    let script = parse_dat(&b.build()).unwrap();
    let mut registry = DaedalusRegistry::default();
    registry.insert(
        ScriptSlot::Gothic,
        DaedalusVm::new(script, ExecutionMode::Lenient),
    );
    registry
}

#[test]
fn wld_exchangeguildattitudes_loads_gil_attitudes_matrix() {
    let mut harness = harness_with(guild_registry(), FreePointRegistry::default());
    let (a01, a10, a22, npc_att) = harness
        .run_scenario::<(i32, i32, i32, i32)>("living_combat_ai/wld_exchangeguildattitudes")
        .unwrap();
    assert_eq!((a01, a10, a22, npc_att), (0, 3, 2, 3));
}

#[test]
fn monster_perceives_hero_via_assessenemy_chases_and_attacks() {
    let mut harness = harness_with(base_registry(), FreePointRegistry::default());
    let (count, last_perc, sender) = harness
        .run_scenario::<(i32, i32, i32)>("living_combat_ai/monster_perception_attack")
        .unwrap();
    assert_eq!(count, 1);
    assert_eq!(last_perc, 2);
    assert_eq!(sender, 20);
    assert!(harness.recorder.any(|c| matches!(
        c,
        EngineCommand::PlayAnim { name, .. } if name == "S_FISTATTACK"
    )));
    assert!(harness.recorder.any(|c| matches!(
        c,
        EngineCommand::SetHealthBar { hp, .. } if *hp >= 0.0
    )));
}

#[test]
fn roaming_monster_acquires_distinct_freepoint_and_moves() {
    let free_points = FreePointRegistry::from_points(vec![
        FreePoint {
            id: FreePointId(0),
            name: CompactString::new("FP_ROAM_01"),
            name_upper: CompactString::new("FP_ROAM_01"),
            position: Vec3::new(1.0, 0.0, 0.0),
            direction: Vec3::NEG_Z,
        },
        FreePoint {
            id: FreePointId(1),
            name: CompactString::new("FP_ROAM_02"),
            name_upper: CompactString::new("FP_ROAM_02"),
            position: Vec3::new(5.0, 0.0, 0.0),
            direction: Vec3::NEG_Z,
        },
    ]);
    let mut harness = harness_with(base_registry(), free_points);
    let (first, acquired, second) = harness
        .run_scenario::<(i32, bool, i32)>("living_combat_ai/roaming_monster_freepoint")
        .unwrap();
    assert_eq!(first, 0);
    assert!(acquired);
    assert_ne!(first, second);
    assert!(
        harness
            .recorder
            .any(|c| matches!(c, EngineCommand::SetMoveIntent { .. }))
    );
}

#[test]
fn perception_tick_all_respects_cooldown_after_in_range_miss() {
    let mut harness = harness_with(base_registry(), FreePointRegistry::default());
    let (first, second, third, events) = harness
        .run_scenario::<(f64, f64, f64, i32)>("living_combat_ai/perception_cooldown")
        .unwrap();
    assert!((first - 1.0).abs() < 1e-4);
    assert!(
        (second - 1.0).abs() < 1e-4,
        "tick within cooldown must not re-poll (mark_fired changed: {second})"
    );
    assert!((third - 2.2).abs() < 1e-4, "cooldown expiry must re-poll");
    assert_eq!(
        events, 0,
        "out-of-range hero must not fire perception events"
    );
}
