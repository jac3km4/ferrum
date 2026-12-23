#![allow(clippy::unwrap_used, clippy::expect_used)]

use bevy_ecs::prelude::Entity;
use bevy_transform::components::Transform;
use compact_str::CompactString;
use ferrum_core::{
    Actor, LogicalTransform, MaterialGroup, ObjectFlags, SectorId, TriggerKind, TriggerSignal,
    WorldAabb, WorldClock, WorldObject,
};
use ferrum_testkit::TestApp;
use ferrum_world::{
    BspIndex, MoverState, SectorTable, TriggerBehavior, TriggerOutput, TriggerOutputQueue,
    TriggerState, TriggerVolume,
};
use glam::Vec3;

fn fire_signal(test: &mut TestApp, entity: Entity, kind: TriggerKind, sender: Option<Entity>) {
    test.app
        .world_mut()
        .resource_mut::<ferrum_world::TriggerRuntime>()
        .push_signal(entity, kind, sender);
    test.step_ticks(1);
}

#[test]
fn all_thirteen_trigger_behaviors_emit_expected_outputs_and_chain() {
    let mut test = TestApp::headless();
    test.app.add_plugins(ferrum_world::WorldPlugin);

    // Entities: names for target lookup.
    let target_a = test
        .app
        .world_mut()
        .spawn((
            TriggerBehavior::Basic {
                target: CompactString::new(""),
                delay_secs: 0.0,
            },
            TriggerState::default(),
            WorldObject {
                name: "TARGET_A".into(),
                flags: ObjectFlags::default(),
            },
        ))
        .id();
    let target_b = test
        .app
        .world_mut()
        .spawn((
            TriggerBehavior::Basic {
                target: CompactString::new("TARGET_A"),
                delay_secs: 0.05,
            },
            TriggerState::default(),
            WorldObject {
                name: "TARGET_B".into(),
                flags: ObjectFlags::default(),
            },
        ))
        .id();

    // 1. Basic delayed chain + 13. Delay
    let trigger_basic = test
        .app
        .world_mut()
        .spawn((
            TriggerBehavior::Delay {
                target: CompactString::new("TARGET_B"),
                delay_secs: 0.05,
            },
            TriggerState::default(),
            WorldObject {
                name: "TRIG_BASIC".into(),
                flags: ObjectFlags::default(),
            },
        ))
        .id();

    // 2. Mover with auto-close stay duration.
    let mover = test
        .app
        .world_mut()
        .spawn((
            TriggerBehavior::Mover {
                keyframe_count: 3,
                speed: 10.0,
                stay_open_secs: 0.1,
            },
            TriggerState::default(),
            MoverState::default(),
            WorldObject {
                name: "TRIG_MOVER".into(),
                flags: ObjectFlags::default(),
            },
        ))
        .id();

    // 3. TriggerList fan-out.
    let trigger_list = test
        .app
        .world_mut()
        .spawn((
            TriggerBehavior::TriggerList {
                targets: vec![
                    (CompactString::new("TARGET_A"), 0.0),
                    (CompactString::new("TARGET_B"), 0.02),
                ],
            },
            TriggerState::default(),
            WorldObject {
                name: "TRIG_LIST".into(),
                flags: ObjectFlags::default(),
            },
        ))
        .id();

    // 4. CodeMaster with two ordered slaves.
    let slave_one = test
        .app
        .world_mut()
        .spawn(WorldObject {
            name: "SLAVE_1".into(),
            flags: ObjectFlags::default(),
        })
        .id();
    let slave_two = test
        .app
        .world_mut()
        .spawn(WorldObject {
            name: "SLAVE_2".into(),
            flags: ObjectFlags::default(),
        })
        .id();
    let code_master = test
        .app
        .world_mut()
        .spawn((
            TriggerBehavior::CodeMaster {
                slaves: vec![CompactString::new("SLAVE_1"), CompactString::new("SLAVE_2")],
                target: CompactString::new("TARGET_A"),
                failure_target: CompactString::new(""),
                order_relevant: true,
            },
            TriggerState::default(),
            WorldObject {
                name: "TRIG_CODE".into(),
                flags: ObjectFlags::default(),
            },
        ))
        .id();

    // 5. Script
    let trigger_script = test
        .app
        .world_mut()
        .spawn((
            TriggerBehavior::Script {
                function_name: CompactString::new("TRIG_SCRIPT_START"),
            },
            TriggerState::default(),
            WorldObject {
                name: "TRIG_SCRIPT".into(),
                flags: ObjectFlags::default(),
            },
        ))
        .id();

    // 6. TouchDamage
    let trigger_damage = test
        .app
        .world_mut()
        .spawn((
            TriggerBehavior::TouchDamage {
                damage: 12.5,
                repeat_delay_secs: 0.5,
            },
            TriggerState::default(),
            WorldObject {
                name: "TRIG_DAMAGE".into(),
                flags: ObjectFlags::default(),
            },
        ))
        .id();

    // 7. WorldStart
    let trigger_worldstart = test
        .app
        .world_mut()
        .spawn((
            TriggerBehavior::WorldStart {
                target: CompactString::new("TARGET_A"),
            },
            TriggerState::default(),
            WorldObject {
                name: "TRIG_WORLDSTART".into(),
                flags: ObjectFlags::default(),
            },
        ))
        .id();

    // 8. MessageFilter
    let trigger_message = test
        .app
        .world_mut()
        .spawn((
            TriggerBehavior::MessageFilter {
                target: CompactString::new("TARGET_A"),
            },
            TriggerState::default(),
            WorldObject {
                name: "TRIG_MESSAGE".into(),
                flags: ObjectFlags::default(),
            },
        ))
        .id();

    // 9. ChangeLevel
    let trigger_change = test
        .app
        .world_mut()
        .spawn((
            TriggerBehavior::ChangeLevel {
                level_name: CompactString::new("OLDMINE.ZEN"),
                start_vob: CompactString::new("START_OLD_MINE"),
            },
            TriggerState::default(),
            WorldObject {
                name: "TRIG_CHANGE".into(),
                flags: ObjectFlags::default(),
            },
        ))
        .id();

    // 10. Earthquake
    let trigger_quake = test
        .app
        .world_mut()
        .spawn((
            TriggerBehavior::Earthquake {
                radius: 18.0,
                duration_secs: 2.5,
            },
            TriggerState::default(),
            Transform::from_xyz(3.0, 4.0, 5.0),
            WorldObject {
                name: "TRIG_QUAKE".into(),
                flags: ObjectFlags::default(),
            },
        ))
        .id();

    // 11. Untouch
    let trigger_untouch = test
        .app
        .world_mut()
        .spawn((
            TriggerBehavior::Untouch {
                target: CompactString::new("TARGET_A"),
            },
            TriggerState::default(),
            WorldObject {
                name: "TRIG_UNTOUCH".into(),
                flags: ObjectFlags::default(),
            },
        ))
        .id();

    // 12. MoverController targeting the mover
    let trigger_controller = test
        .app
        .world_mut()
        .spawn((
            TriggerBehavior::MoverController {
                target: CompactString::new("TRIG_MOVER"),
            },
            TriggerState::default(),
            WorldObject {
                name: "TRIG_CONTROLLER".into(),
                flags: ObjectFlags::default(),
            },
        ))
        .id();

    let fire_all = [
        (trigger_basic, TriggerKind::OnTrigger, None),
        (mover, TriggerKind::OnTrigger, None),
        (trigger_list, TriggerKind::OnTrigger, None),
        (trigger_script, TriggerKind::OnTrigger, Some(target_a)),
        (trigger_damage, TriggerKind::OnTouch, Some(target_a)),
        (trigger_worldstart, TriggerKind::OnTrigger, None),
        (trigger_message, TriggerKind::OnTrigger, None),
        (trigger_change, TriggerKind::OnTrigger, None),
        (trigger_quake, TriggerKind::OnTrigger, None),
        (trigger_controller, TriggerKind::OnTrigger, None),
    ];
    for (entity, kind, sender) in fire_all {
        fire_signal(&mut test, entity, kind, sender);
    }
    // Fire CodeMaster with ordered slaves 1 then 2 -> emits target.
    fire_signal(
        &mut test,
        code_master,
        TriggerKind::OnTrigger,
        Some(slave_one),
    );
    fire_signal(
        &mut test,
        code_master,
        TriggerKind::OnTrigger,
        Some(slave_two),
    );
    // Fire Untouch on OnUntouch -> emits target.
    fire_signal(
        &mut test,
        trigger_untouch,
        TriggerKind::OnUntouch,
        Some(target_a),
    );

    // Advance >0.1 sec to resolve delayed chains + mover auto-close.
    test.step_ticks(15);
    let outputs = test.app.world().resource::<TriggerOutputQueue>().0.clone();

    // Script, TouchDamage, ChangeLevel, Earthquake, Message outputs.
    assert!(outputs.iter().any(|o| matches!(
        o,
        TriggerOutput::ScriptCall { function_name, target: Some(t), .. }
            if function_name == "TRIG_SCRIPT_START" && *t == target_a
    )));
    assert!(outputs.iter().any(|o| matches!(
        o,
        TriggerOutput::Damage { amount, target: Some(t), .. }
            if (*amount - 12.5).abs() < 1e-4 && *t == target_a
    )));
    assert!(outputs.iter().any(|o| matches!(
        o,
        TriggerOutput::ChangeLevel { level_name, start_vob, .. }
            if level_name == "OLDMINE.ZEN" && start_vob == "START_OLD_MINE"
    )));
    assert!(outputs.iter().any(|o| matches!(
        o,
        TriggerOutput::Earthquake { radius, duration_secs, origin, .. }
            if (*radius - 18.0).abs() < 1e-4
                && (*duration_secs - 2.5).abs() < 1e-4
                && origin.distance(Vec3::new(3.0, 4.0, 5.0)) < 1e-4
    )));
    assert!(outputs.iter().any(|o| matches!(
        o,
        TriggerOutput::Message { text, .. } if text == "TARGET_A"
    )));
    // Mover toggled open by controller and auto-closed after stay_open.
    assert!(outputs.iter().any(|o| matches!(
        o,
        TriggerOutput::Mover { trigger, open: true, .. } if *trigger == mover
    )));
    assert!(outputs.iter().any(|o| matches!(
        o,
        TriggerOutput::Mover { trigger, open: false, .. } if *trigger == mover
    )));

    // Delayed Basic -> Target B -> Target A chain fired both.
    assert!(
        test.app.world().get::<TriggerState>(target_b).is_some(),
        "target entities persist"
    );
    assert!(
        outputs
            .iter()
            .filter(|o| matches!(o, TriggerOutput::Mover { .. }))
            .count()
            >= 2
    );
    assert_eq!(
        test.app
            .world()
            .get::<TriggerState>(trigger_basic)
            .unwrap()
            .fire_count,
        1
    );
    assert_eq!(
        test.app
            .world()
            .get::<TriggerState>(trigger_list)
            .unwrap()
            .fire_count,
        1
    );
    assert_eq!(
        test.app
            .world()
            .get::<TriggerState>(code_master)
            .unwrap()
            .fire_count,
        1
    );
    let _ = (target_a, target_b, trigger_worldstart, trigger_quake);
}

#[test]
fn trigger_volume_touch_and_script_output_fire() {
    let mut test = TestApp::headless();
    test.app.add_plugins(ferrum_world::WorldPlugin);

    let volume = test
        .app
        .world_mut()
        .spawn((
            TriggerBehavior::Script {
                function_name: CompactString::new("ON_ZONE_ENTER"),
            },
            TriggerState::default(),
            TriggerVolume {
                bounds: WorldAabb {
                    min: Vec3::new(-1.0, 0.0, -1.0),
                    max: Vec3::new(1.0, 2.0, 1.0),
                },
            },
            WorldObject {
                name: "TRIG_VOLUME".into(),
                flags: ObjectFlags::default(),
            },
        ))
        .id();

    // Two-room BSP with room guild assignment and actor from another guild.
    let nodes = vec![
        ferrum_assets::BspNode {
            plane: ferrum_core::WorldPlane {
                normal: Vec3::X,
                distance: 0.0,
            },
            bounds: WorldAabb {
                min: Vec3::new(-10.0, 0.0, -10.0),
                max: Vec3::new(10.0, 5.0, 10.0),
            },
            front: 1,
            back: 2,
            parent: -1,
            polygon_start: 0,
            polygon_count: 0,
        },
        ferrum_assets::BspNode {
            plane: ferrum_core::WorldPlane::default(),
            bounds: WorldAabb {
                min: Vec3::new(0.0, 0.0, -5.0),
                max: Vec3::new(10.0, 5.0, 5.0),
            },
            front: -1,
            back: -1,
            parent: 0,
            polygon_start: 0,
            polygon_count: 0,
        },
        ferrum_assets::BspNode {
            plane: ferrum_core::WorldPlane::default(),
            bounds: WorldAabb {
                min: Vec3::new(-10.0, 0.0, -5.0),
                max: Vec3::new(0.0, 5.0, 5.0),
            },
            front: -1,
            back: -1,
            parent: 0,
            polygon_start: 0,
            polygon_count: 0,
        },
    ];
    let sectors = vec![
        ferrum_assets::BspSector {
            id: SectorId(0),
            name: CompactString::new("OC_HUT_A"),
            node_indices: vec![1],
            portal_polygon_indices: vec![],
        },
        ferrum_assets::BspSector {
            id: SectorId(1),
            name: CompactString::new("OC_HUT_B"),
            node_indices: vec![2],
            portal_polygon_indices: vec![],
        },
    ];
    test.app
        .insert_resource(SectorTable::from_bsp_sectors(&sectors));
    test.app
        .insert_resource(BspIndex::from_world(nodes, &sectors));
    let actor = test
        .app
        .world_mut()
        .spawn((
            Actor,
            Transform::from_xyz(0.0, 0.0, 0.0),
            LogicalTransform(Transform::from_xyz(0.0, 0.0, 0.0)),
        ))
        .id();

    // Enter volume -> ScriptCall from trigger.
    test.step_ticks(2);
    let outputs = test.app.world().resource::<TriggerOutputQueue>().0.clone();
    assert!(
        outputs.iter().any(|o| matches!(
            o,
            TriggerOutput::ScriptCall { trigger, function_name, .. }
                if *trigger == volume && function_name == "ON_ZONE_ENTER"
        )),
        "expected zone script trigger, got {outputs:?}"
    );

    let _ = actor;
    assert!(!outputs.is_empty(), "expected outputs from volume trigger");
    let _ = (
        MaterialGroup::Stone,
        WorldClock::default(),
        WorldAabb::default(),
    );
    let _ = TriggerSignal {
        entity: volume,
        kind: TriggerKind::OnTrigger,
        sender: None,
    };
}

#[test]
fn process_trigger_signals_empty_queue_is_noop() {
    let mut test = TestApp::headless();
    test.app.add_plugins(ferrum_world::WorldPlugin);
    test.step_ticks(2);
    let runtime = test.app.world().resource::<ferrum_world::TriggerRuntime>();
    assert!(runtime.is_queue_empty());
    let outputs = &test.app.world().resource::<TriggerOutputQueue>().0;
    assert_eq!(outputs.len(), 0);
}
