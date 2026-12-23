#![allow(clippy::unwrap_used, clippy::expect_used)]

use ferrum_assets::{WayEdgeData, WayNodeData};
use ferrum_core::GameVersion;
use ferrum_scripting::{
    DialogInfoCatalog, EngineCommand, ScriptEvent, pack_instance, pack_instance_luau,
};
use ferrum_testkit::{DatBuilder, ScriptHarness};
use ferrum_ui::{UiAction, UiPatch};
use ferrum_vm::{
    DaedalusRegistry, DaedalusVm, DataType, ExecutionMode, Instruction, NullDispatcher, ScriptSlot,
    parse_dat,
};
use ferrum_world::WayNet;
use glam::Vec3;

fn make_test_waynet() -> WayNet {
    let nodes = vec![
        WayNodeData {
            name: "WP_START".into(),
            position: Vec3::new(0.0, 0.0, 0.0),
            direction: Vec3::NEG_Z,
            under_water: false,
            free_point: false,
        },
        WayNodeData {
            name: "WP_MID".into(),
            position: Vec3::new(10.0, 0.0, 0.0),
            direction: Vec3::NEG_Z,
            under_water: false,
            free_point: false,
        },
        WayNodeData {
            name: "WP_WORK".into(),
            position: Vec3::new(20.0, 0.0, 0.0),
            direction: Vec3::NEG_Z,
            under_water: false,
            free_point: false,
        },
        WayNodeData {
            name: "WP_SLEEP".into(),
            position: Vec3::new(120.0, 0.0, 0.0),
            direction: Vec3::X,
            under_water: false,
            free_point: false,
        },
    ];
    let edges = vec![
        WayEdgeData { from: 0, to: 1 },
        WayEdgeData { from: 1, to: 2 },
        WayEdgeData { from: 2, to: 3 },
    ];
    WayNet::from_world_data(&nodes, &edges)
}

fn harness(registry: Option<DaedalusRegistry>) -> ScriptHarness {
    let mut harness = ScriptHarness::boot(GameVersion::Gothic1).unwrap();
    harness.waynet = make_test_waynet();
    if let Some(registry) = registry {
        harness.vm_registry = registry;
    }
    harness
}

#[test]
fn two_npc_dialog_ai_out_order_id_barrier_enforces_strict_alternation() {
    let mut harness = harness(None);
    harness
        .run_scenario::<()>("living_world/dialog_barrier")
        .unwrap();
    let mut commands = Vec::new();
    let mut voice_ticks = Vec::new();
    for tick in 0..240 {
        harness.tick(&[]).unwrap();
        for command in harness.recorder.commands() {
            if let EngineCommand::PlayVoice { wav, .. } = command {
                voice_ticks.push((tick, wav.as_str().to_owned()));
            }
            commands.push(command.clone());
        }
    }
    let voices: Vec<&str> = voice_ticks.iter().map(|(_, wav)| wav.as_str()).collect();
    assert_eq!(
        voices,
        vec![
            "DIA_DIEGO_HELLO_11_00.WAV",
            "DIA_HERO_REPLY_15_01.WAV",
            "DIA_DIEGO_WELCOME_11_02.WAV",
        ]
    );
    assert!(
        voice_ticks[1].0 - voice_ticks[0].0 >= 60,
        "Hero spoke too early: ticks={voice_ticks:?}"
    );
    assert!(
        voice_ticks[2].0 - voice_ticks[1].0 >= 60,
        "Diego's 2nd line spoke too early: ticks={voice_ticks:?}"
    );
    assert!(commands.iter().any(|c| matches!(
        c,
        EngineCommand::PushUiPatch(UiPatch::SetSubtitle {
            speaker: None,
            text: None,
            ..
        })
    )));
    let morphs = commands
        .iter()
        .filter(|c| matches!(c, EngineCommand::StartMorph { anim, .. } if anim == "VISEME"))
        .count();
    assert_eq!(morphs, 3);
}

#[test]
fn ai_output_svm_resolves_text_and_voice_key_from_c_svm() {
    let mut b = DatBuilder::new();
    let cls_npc = b.add_class("C_NPC");
    let m_voice = b.add_member(cls_npc, "voice", DataType::Int, 1);
    let m_name = b.add_member(cls_npc, "name", DataType::String, 1);
    let s_name = b.add_string("NPC_DIEGO_NAME", vec!["Diego".to_string()], true);
    b.add_instance_def(
        "PC_DIEGO",
        cls_npc,
        &[
            Instruction::PushI(11),
            Instruction::PushV(m_voice),
            Instruction::MovI,
            Instruction::PushV(s_name),
            Instruction::PushV(m_name),
            Instruction::MovS,
            Instruction::Rsr,
        ],
    );
    let cls_svm = b.add_class("C_SVM");
    let m_dirty = b.add_member(cls_svm, "DIRTYTHIEF", DataType::String, 1);
    let s_text = b.add_string(
        "SVM_DIRTYTHIEF_TEXT",
        vec!["You dirty thief!".to_string()],
        true,
    );
    b.add_instance_def(
        "SVM_11",
        cls_svm,
        &[
            Instruction::PushV(s_text),
            Instruction::PushV(m_dirty),
            Instruction::MovS,
            Instruction::Rsr,
        ],
    );
    let script = parse_dat(&b.build()).unwrap();
    let mut vm = DaedalusVm::new(script, ExecutionMode::Lenient);
    let mut null = NullDispatcher;
    let speaker = vm.instantiate("PC_DIEGO", &mut null).unwrap();
    let mut registry = DaedalusRegistry::default();
    registry.insert(ScriptSlot::Gothic, vm);

    let mut harness = harness(Some(registry));
    let speaker_luau = pack_instance(speaker);
    harness
        .run_scenario_with::<()>("living_world/ai_output_svm", &format!("{speaker_luau}"))
        .unwrap();
    let commands = harness.recorder.commands();
    assert!(
        commands.iter().any(|c| matches!(
            c,
            EngineCommand::PlayVoice { wav, .. } if wav.as_str() == "SVM_11_DIRTYTHIEF.WAV"
        )),
        "expected SVM voice key command, got {commands:?}"
    );
    assert!(
        commands.iter().any(|c| matches!(
            c,
            EngineCommand::PushUiPatch(UiPatch::SetSubtitle {
                speaker: Some(speaker),
                text: Some(text),
                ..
            }) if speaker == "Diego" && text == "You dirty thief!"
        )),
        "expected resolved SVM subtitle text, got {commands:?}"
    );
    assert!(!commands.iter().any(|c| matches!(
        c,
        EngineCommand::PushUiPatch(UiPatch::SetSubtitle { text: Some(text), .. })
            if text.contains("DIRTYTHIEF")
    )));
}

#[test]
fn ai_stop_process_infos_infers_dialog_partner_barrier() {
    let mut harness = harness(None);
    harness
        .run_scenario::<()>("living_world/ai_stop_infos")
        .unwrap();
    let mut commands_by_tick = Vec::new();
    for _ in 0..120 {
        harness.tick(&[]).unwrap();
        commands_by_tick.push(harness.recorder.commands().to_vec());
    }
    let first_voice_tick = commands_by_tick
        .iter()
        .position(|cmds| {
            cmds.iter().any(|c| {
                matches!(c, EngineCommand::PlayVoice { wav, .. } if wav.as_str() == "HERO_LAST_LINE.WAV")
            })
        })
        .expect("hero line should play");
    let cleared_after = commands_by_tick
        .iter()
        .enumerate()
        .skip(first_voice_tick)
        .any(|(tick, cmds)| {
            tick > first_voice_tick
                && cmds.iter().any(|c| {
                    matches!(
                        c,
                        EngineCommand::PushUiPatch(UiPatch::SetSubtitle {
                            speaker: None,
                            text: None,
                            ..
                        })
                    )
                })
        });
    assert!(cleared_after);
    let dialog_closed_ui = commands_by_tick.iter().skip(first_voice_tick).any(|cmds| {
        cmds.iter().any(|c| {
            matches!(
                c,
                EngineCommand::PushUiPatch(UiPatch::SetDialogChoices(rows)) if rows.is_empty()
            )
        })
    });
    assert!(
        dialog_closed_ui,
        "expected dialog UI choices to be cleared when AI stop completed"
    );
}

#[test]
fn state_machine_runs_init_loop_end_for_monster_start_aistate() {
    let mut b = DatBuilder::new();
    let mark = b.add_external("TestMark", &[DataType::Int], DataType::Void);
    let (init_fn, _, _) = b.declare_function("ZS_TEST", &[], &[], DataType::Void);
    let (loop_fn, _, _) = b.declare_function("ZS_TEST_LOOP", &[], &[], DataType::Int);
    let (end_fn, _, _) = b.declare_function("ZS_TEST_END", &[], &[], DataType::Void);
    b.set_function_body(
        init_fn,
        &[
            Instruction::PushI(1),
            Instruction::Be(mark),
            Instruction::Rsr,
        ],
    );
    b.set_function_body(
        loop_fn,
        &[
            Instruction::PushI(2),
            Instruction::Be(mark),
            Instruction::PushI(1),
            Instruction::Rsr,
        ],
    );
    b.set_function_body(
        end_fn,
        &[
            Instruction::PushI(3),
            Instruction::Be(mark),
            Instruction::Rsr,
        ],
    );
    let script = parse_dat(&b.build()).unwrap();
    let mut registry = DaedalusRegistry::default();
    registry.insert(
        ScriptSlot::Gothic,
        DaedalusVm::new(script, ExecutionMode::Lenient),
    );
    let mut harness = harness(Some(registry));
    harness
        .run_scenario::<()>("living_world/state_machine")
        .unwrap();
    for _ in 0..2 {
        harness.tick(&[]).unwrap();
    }
    let marks: Vec<i32> = harness
        .eval("return require('@tests/test_probe').marks")
        .unwrap();
    assert_eq!(marks, vec![1, 2, 3]);
    for _ in 0..10 {
        harness.tick(&[]).unwrap();
    }
    let marks_after: Vec<i32> = harness
        .eval("return require('@tests/test_probe').marks")
        .unwrap();
    assert_eq!(
        marks_after,
        vec![1, 2, 3],
        "state machine kept firing after _END"
    );
}

#[test]
fn wld_insert_npc_syncs_wp_and_derives_monster_talkability() {
    let mut b = DatBuilder::new();
    let cls_npc = b.add_class("C_NPC");
    let m_name = b.add_member(cls_npc, "name", DataType::String, 1);
    let _m_wp = b.add_member(cls_npc, "wp", DataType::String, 1);
    let m_guild = b.add_member(cls_npc, "guild", DataType::Int, 1);
    let m_voice = b.add_member(cls_npc, "voice", DataType::Int, 1);
    let m_state = b.add_member(cls_npc, "start_aistate", DataType::Int, 1);
    let s_name = b.add_string("NPC_MON_NAME", vec!["Scavenger".to_string()], true);
    let (npc_sym, _) = b.add_instance_def(
        "PC_MON_TEST",
        cls_npc,
        &[
            Instruction::PushV(s_name),
            Instruction::PushV(m_name),
            Instruction::MovS,
            Instruction::PushI(20),
            Instruction::PushV(m_guild),
            Instruction::MovI,
            Instruction::PushI(4),
            Instruction::PushV(m_voice),
            Instruction::MovI,
            Instruction::PushI(0),
            Instruction::PushV(m_state),
            Instruction::MovI,
            Instruction::Rsr,
        ],
    );
    let script = parse_dat(&b.build()).unwrap();
    let mut registry = DaedalusRegistry::default();
    registry.insert(
        ScriptSlot::Gothic,
        DaedalusVm::new(script, ExecutionMode::Lenient),
    );
    let mut harness = harness(Some(registry));
    harness
        .run_scenario_with::<()>("living_world/wld_insert_npc", &npc_sym.0.to_string())
        .unwrap();
    let (spawned, waypoint) = harness
        .recorder
        .commands()
        .iter()
        .find_map(|cmd| match cmd {
            EngineCommand::SpawnActor {
                instance,
                waypoint,
                guild,
                is_human,
                ..
            } => {
                assert_eq!((*guild, *is_human), (20, false));
                Some((*instance, *waypoint))
            }
            _ => None,
        })
        .expect("expected SpawnActor command");
    assert!(waypoint.is_some(), "expected resolved waypoint id");
    let vm = harness.vm_registry.get_mut(ScriptSlot::Gothic).unwrap();
    assert_eq!(vm.get_member_string(spawned, "wp", 0), Some("WP_START"));
}

#[test]
fn perception_active_poll_and_damage_trigger_handlers() {
    let mut b = DatBuilder::new();
    let mark = b.add_external("TestMark", &[DataType::Int], DataType::Void);
    let (perceive_fn, _, _) = b.declare_function("ZS_PERCEIVE", &[], &[], DataType::Void);
    let (damage_fn, _, _) = b.declare_function("ZS_DAMAGED", &[], &[], DataType::Void);
    b.set_function_body(
        perceive_fn,
        &[
            Instruction::PushI(7),
            Instruction::Be(mark),
            Instruction::Rsr,
        ],
    );
    b.set_function_body(
        damage_fn,
        &[
            Instruction::PushI(8),
            Instruction::Be(mark),
            Instruction::Rsr,
        ],
    );
    let script = parse_dat(&b.build()).unwrap();
    let mut registry = DaedalusRegistry::default();
    registry.insert(
        ScriptSlot::Gothic,
        DaedalusVm::new(script, ExecutionMode::Lenient),
    );
    let mut harness = harness(Some(registry));
    harness
        .run_scenario::<()>("living_world/perception_handlers")
        .unwrap();
    let marks: Vec<i32> = harness
        .eval("return require('@tests/test_probe').marks")
        .unwrap();
    assert_eq!(marks, vec![7, 8]);
}

#[test]
fn routine_ta_min_far_lod_teleport_and_perception() {
    let mut harness = harness(None);
    harness
        .run_scenario::<()>("living_world/routine_setup")
        .unwrap();
    harness.clock.seconds_of_day = 23.5 * 3600.0;
    harness.tick(&[]).unwrap();
    assert!(harness.recorder.any(|c| matches!(
        c,
        EngineCommand::Teleport { pos, .. } if (pos.x - 120.0).abs() < 1e-3
    )));
    harness.clock.seconds_of_day = 9.0 * 3600.0;
    let (perc_near, perc_far) = harness
        .run_scenario::<(i32, i32)>("living_world/routine_perception")
        .unwrap();
    assert_eq!(perc_near, 1);
    assert_eq!(perc_far, 0);
}

fn build_intro_dialog_dat(important_permanent: bool) -> Vec<u8> {
    let mut b = DatBuilder::new();
    let cls_npc = b.add_class("C_NPC");
    let g_self = b.add_instance_var("SELF", cls_npc);
    let g_other = b.add_instance_var("OTHER", cls_npc);
    let _g_hero = b.add_instance_var("HERO", cls_npc);
    let (_hero_sym, _) = b.add_instance_def("PC_HERO", cls_npc, &[Instruction::Rsr]);
    let (diego_sym, _) = b.add_instance_def("PC_THIEF", cls_npc, &[Instruction::Rsr]);

    let c_info = b.add_class("C_INFO");
    let m_npc = b.add_member(c_info, "npc", DataType::Int, 1);
    let m_nr = b.add_member(c_info, "nr", DataType::Int, 1);
    let m_important = b.add_member(c_info, "important", DataType::Int, 1);
    let m_permanent = b.add_member(c_info, "permanent", DataType::Int, 1);
    let m_condition = b.add_member(c_info, "condition", DataType::Int, 1);
    let m_information = b.add_member(c_info, "information", DataType::Int, 1);
    let m_description = b.add_member(c_info, "description", DataType::String, 1);

    let ext_output = b.add_external(
        "AI_Output",
        &[DataType::Instance, DataType::Instance, DataType::String],
        DataType::Void,
    );
    let ext_stop = b.add_external("AI_StopProcessInfos", &[DataType::Instance], DataType::Void);
    let ext_knows_info = b.add_external(
        "Npc_KnowsInfo",
        &[DataType::Instance, DataType::Int],
        DataType::Int,
    );

    let intro_line = b.add_string("INTRO_LINE", vec!["DIA_DIEGO_INTRO".to_string()], true);
    let end_label = b.add_string("END_LABEL", vec!["END".to_string()], true);
    let empty_label = b.add_string("EMPTY_LABEL", vec![String::new()], true);

    let (cond_true, _, _) = b.declare_function("COND_TRUE", &[], &[], DataType::Int);
    b.set_function_body(cond_true, &[Instruction::PushI(1), Instruction::Rsr]);

    let (cond_knows_intro, _, _) = b.declare_function("COND_KNOWS_INTRO", &[], &[], DataType::Int);

    let (intro_info_fn, _, _) = b.declare_function("INTRO_INFO", &[], &[], DataType::Void);
    b.set_function_body(
        intro_info_fn,
        &[
            Instruction::PushVi(g_self),
            Instruction::PushVi(g_other),
            Instruction::PushV(intro_line),
            Instruction::Be(ext_output),
            Instruction::Rsr,
        ],
    );

    let (exit_info_fn, _, _) = b.declare_function("EXIT_INFO", &[], &[], DataType::Void);
    b.set_function_body(
        exit_info_fn,
        &[
            Instruction::PushVi(g_self),
            Instruction::Be(ext_stop),
            Instruction::Rsr,
        ],
    );

    let (intro_info_sym, _) = b.add_instance_def(
        "INFO_DIEGO_GAMESTART",
        c_info,
        &[
            Instruction::PushI(diego_sym.0.cast_signed()),
            Instruction::PushV(m_npc),
            Instruction::MovI,
            Instruction::PushI(1),
            Instruction::PushV(m_nr),
            Instruction::MovI,
            Instruction::PushI(1),
            Instruction::PushV(m_important),
            Instruction::MovI,
            Instruction::PushI(i32::from(important_permanent)),
            Instruction::PushV(m_permanent),
            Instruction::MovI,
            Instruction::PushI(cond_true.0.cast_signed()),
            Instruction::PushV(m_condition),
            Instruction::MovI,
            Instruction::PushI(intro_info_fn.0.cast_signed()),
            Instruction::PushV(m_information),
            Instruction::MovI,
            Instruction::PushV(empty_label),
            Instruction::PushV(m_description),
            Instruction::MovS,
            Instruction::Rsr,
        ],
    );

    b.set_function_body(
        cond_knows_intro,
        &[
            Instruction::PushVi(g_other),
            Instruction::PushI(intro_info_sym.0.cast_signed()),
            Instruction::Be(ext_knows_info),
            Instruction::Rsr,
        ],
    );

    let _ = b.add_instance_def(
        "INFO_DIEGO_EXIT",
        c_info,
        &[
            Instruction::PushI(diego_sym.0.cast_signed()),
            Instruction::PushV(m_npc),
            Instruction::MovI,
            Instruction::PushI(999),
            Instruction::PushV(m_nr),
            Instruction::MovI,
            Instruction::PushI(0),
            Instruction::PushV(m_important),
            Instruction::MovI,
            Instruction::PushI(1),
            Instruction::PushV(m_permanent),
            Instruction::MovI,
            Instruction::PushI(cond_knows_intro.0.cast_signed()),
            Instruction::PushV(m_condition),
            Instruction::MovI,
            Instruction::PushI(exit_info_fn.0.cast_signed()),
            Instruction::PushV(m_information),
            Instruction::MovI,
            Instruction::PushV(end_label),
            Instruction::PushV(m_description),
            Instruction::MovS,
            Instruction::Rsr,
        ],
    );

    b.build()
}

fn dialog_harness(
    important_permanent: bool,
) -> (ScriptHarness, ferrum_vm::InstanceId, ferrum_vm::InstanceId) {
    let script = parse_dat(&build_intro_dialog_dat(important_permanent)).unwrap();
    let mut vm = DaedalusVm::new(script, ExecutionMode::Lenient);
    let mut null = NullDispatcher;
    let hero_inst = vm.instantiate("PC_HERO", &mut null).unwrap();
    let diego_inst = vm.instantiate("PC_THIEF", &mut null).unwrap();
    vm.set_global_instance("HERO", Some(hero_inst));
    let catalog = DialogInfoCatalog::build(&mut vm);
    let mut registry = DaedalusRegistry::default();
    registry.insert(ScriptSlot::Gothic, vm);
    let mut harness = harness(Some(registry));
    harness.dialog_infos = Some(catalog);
    harness
        .run_scenario_with::<()>(
            "living_world/dialog_setup",
            &format!(
                "{}, {}",
                pack_instance_luau(hero_inst),
                pack_instance_luau(diego_inst)
            ),
        )
        .unwrap();
    (harness, hero_inst, diego_inst)
}

#[test]
fn important_intro_dialog_exits_cleanly_without_reopening() {
    let (mut harness, hero_inst, _diego) = dialog_harness(false);
    let intro_sym = {
        let vm = harness
            .vm_registry
            .get_mut(ScriptSlot::Gothic)
            .unwrap()
            .script()
            .clone();
        vm.find_symbol("INFO_DIEGO_GAMESTART").unwrap()
    };
    let mut saw_end_choice = false;
    for _ in 0..140 {
        harness.tick(&[]).unwrap();
        if harness.recorder.any(|c| {
            matches!(
                c,
                EngineCommand::PushUiPatch(UiPatch::SetDialogChoices(rows))
                    if rows.iter().any(|r| r.label == "END")
            )
        }) {
            saw_end_choice = true;
            break;
        }
    }
    assert!(saw_end_choice);
    let knows: i32 = harness
        .run_scenario_with(
            "living_world/npc_knows_info",
            &format!("{}, {}", pack_instance_luau(hero_inst), intro_sym.0),
        )
        .unwrap();
    assert_eq!(knows, 1, "completed intro info must be known to the hero");
    let choose_end = [ScriptEvent::Ui(UiAction::DialogChoose(0))];
    let mut dialog_closed_ui = false;
    for i in 0..10 {
        let events = if i == 0 { &choose_end[..] } else { &[] };
        harness.tick(events).unwrap();
        if harness.recorder.any(|c| {
            matches!(
                c,
                EngineCommand::PushUiPatch(UiPatch::SetDialogChoices(rows)) if rows.is_empty()
            )
        }) {
            dialog_closed_ui = true;
        }
    }
    assert!(
        dialog_closed_ui,
        "choosing END must clear dialog UI choices"
    );
    for _ in 0..90 {
        harness.tick(&[]).unwrap();
        assert!(
            !harness.recorder.any(|c| matches!(
                c,
                EngineCommand::PlayVoice { .. }
                    | EngineCommand::PushUiPatch(UiPatch::SetDialogChoices(_))
            )),
            "dialog must not reopen after END"
        );
    }
}

#[test]
fn permanent_important_dialog_runs_once_per_session_and_shows_choices() {
    let (mut harness, hero_inst, diego_inst) = dialog_harness(true);
    harness
        .eval_scoped::<()>(&format!(
            "require('@ai/dialog').start({}, {})",
            pack_instance_luau(diego_inst),
            pack_instance_luau(hero_inst)
        ))
        .unwrap();
    let mut saw_end_choice = false;
    let mut intro_voices = 0usize;
    for _ in 0..140 {
        harness.tick(&[]).unwrap();
        intro_voices += harness
            .recorder
            .commands()
            .iter()
            .filter(|c| {
                matches!(
                    c,
                    EngineCommand::PlayVoice { wav, .. }
                        if wav.as_str() == "DIA_DIEGO_INTRO.WAV"
                )
            })
            .count();
        if harness.recorder.any(|c| {
            matches!(
                c,
                EngineCommand::PushUiPatch(UiPatch::SetDialogChoices(rows))
                    if rows.iter().any(|r| r.label == "END")
            )
        }) {
            saw_end_choice = true;
            break;
        }
    }
    assert!(saw_end_choice);
    assert_eq!(
        intro_voices, 1,
        "permanent important dialog must run only once"
    );
}
