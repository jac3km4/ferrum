#![allow(clippy::unwrap_used, clippy::expect_used)]

use ferrum_assets::WayNodeData;
use ferrum_core::GameVersion;
use ferrum_scripting::{ENGINE_ABI_SIGNATURES, EngineCommand, emit_definitions};
use ferrum_testkit::{DatBuilder, ScriptHarness};
use ferrum_vm::{
    DaedalusRegistry, DaedalusVm, DataType, ExecutionMode, Instruction, ScriptSlot, parse_dat,
};
use ferrum_world::WayNet;
use glam::Vec3;

fn build_synthetic_startup_dat() -> Vec<u8> {
    let mut b = DatBuilder::new();
    let cls_npc = b.add_class("C_NPC");
    let m_name = b.add_member(cls_npc, "name", DataType::String, 1);
    let g_self = b.add_instance_var("SELF", cls_npc);
    let s_diego = b.add_string("$DIEGO", vec!["Diego".to_string()], true);
    let s_wp = b.add_string("$WP", vec!["WP_OLD_CAMP".to_string()], true);
    let s_mds = b.add_string("$MDS", vec!["HUMANS.MDS".to_string()], true);
    let ext_insert_npc = b.add_external(
        "Wld_InsertNpc",
        &[DataType::Int, DataType::String],
        DataType::Void,
    );
    let ext_set_visual = b.add_external(
        "Mdl_SetVisual",
        &[DataType::Instance, DataType::String],
        DataType::Void,
    );
    let (diego_sym, _) = b.add_instance_def(
        "VLK_500_DIEGO",
        cls_npc,
        &[
            Instruction::PushV(s_diego),
            Instruction::PushV(m_name),
            Instruction::MovS,
            Instruction::PushVi(g_self),
            Instruction::PushV(s_mds),
            Instruction::Be(ext_set_visual),
            Instruction::Rsr,
        ],
    );
    let (startup_fn, _, _) = b.declare_function("STARTUP_WORLD", &[], &[], DataType::Void);
    b.set_function_body(
        startup_fn,
        &[
            Instruction::PushI(diego_sym.0.cast_signed()),
            Instruction::PushV(s_wp),
            Instruction::Be(ext_insert_npc),
            Instruction::Rsr,
        ],
    );
    b.build()
}

#[test]
fn scoped_dual_vm_bridge_executes_nested_daedalus_and_luau_cleanly() {
    let mut harness = ScriptHarness::boot(GameVersion::Gothic1).unwrap();
    let scenario = harness
        .runtime
        .lua()
        .load(include_str!(
            "../../../scripts/tests/scenarios/scripting_bridge/startup_bridge.luau"
        ))
        .eval::<mlua::Function>()
        .unwrap();
    scenario.call::<()>(()).unwrap();

    let outside_err = harness
        .runtime
        .lua()
        .load("return engine.clock.day()")
        .eval::<i32>();
    assert!(outside_err.is_err());

    let script = parse_dat(&build_synthetic_startup_dat()).unwrap();
    let mut registry = DaedalusRegistry::default();
    registry.insert(
        ScriptSlot::Gothic,
        DaedalusVm::new(script, ExecutionMode::Strict),
    );
    harness.vm_registry = registry;
    harness.waynet = WayNet::from_world_data(
        &[WayNodeData {
            name: "WP_OLD_CAMP".into(),
            position: Vec3::new(12.0, 3.0, -7.5),
            direction: Vec3::NEG_Z,
            under_water: false,
            free_point: false,
        }],
        &[],
    );

    harness.start_world("WORLD").unwrap();
    assert!(harness.recorder.any(|c| matches!(
        c,
        EngineCommand::SetInstanceModelScript { mds, .. } if mds == "HUMANS.MDS"
    )));
    assert!(harness.recorder.any(|c| matches!(
        c,
        EngineCommand::SpawnActor { transform, waypoint: Some(_), .. }
            if (transform.translation - Vec3::new(12.0, 3.0, -7.5)).length() < 1e-4
    )));

    let snap = harness.runtime.snapshot_state().unwrap();
    harness
        .runtime
        .lua()
        .load("State.last_npc_name = 'CORRUPTED'")
        .exec()
        .unwrap();
    harness.runtime.restore_state(&snap).unwrap();
    let restored: String = harness
        .runtime
        .lua()
        .load("return State.last_npc_name")
        .eval()
        .unwrap();
    assert_eq!(restored, "Diego");
}

#[test]
fn typegen_emits_strict_engine_d_luau_declarations() {
    let emitted = emit_definitions(ENGINE_ABI_SIGNATURES);
    assert!(emitted.starts_with("--!strict\n"));
    assert!(emitted.contains("declare engine: EngineApi"));
    assert!(emitted.contains("find_waypoint: (name: string) -> (WaypointId?, vector?, vector?),"));
    assert!(emitted.contains("waypoint_name: (id: WaypointId) -> string?,"));
    assert!(emitted.contains(
        "spawn_actor: (inst: InstanceId, pos: vector, yaw: number, waypoint: WaypointId?, guild: number?, is_human: boolean?) -> (),"
    ));
}
