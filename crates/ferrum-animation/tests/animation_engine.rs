#![allow(clippy::unwrap_used, clippy::expect_used)]

use bevy_asset::{AssetPlugin, Assets};
use bevy_ecs::prelude::{On, ResMut, Resource};
use bevy_transform::components::Transform;
use compact_str::CompactString;
use ferrum_animation::{
    ActiveOverlay, AnimController, AnimationPlugin, ClipLibrary, MorphController, OverlayStack,
    SkeletonJoints, extract_root_motion_delta,
};
use ferrum_assets::{
    AnimBlendDescriptor, AnimDescriptor, AnimEventTag, AnimSfxEvent, AnimationClipAsset,
    AnimationSample, AssetsPlugin, BoneData, MdsEventType, ModelScriptAsset, MorphAnimation,
    MorphMeshAsset, SkeletonAsset,
};
use ferrum_core::{AnimTagReached, BoneIndex, LogicalTransform, RootMotionDelta};
use ferrum_testkit::TestApp;
use glam::{Mat4, Quat, Vec3};

fn make_test_skeleton() -> SkeletonAsset {
    let root_local = Mat4::from_translation(Vec3::new(0.0, 1.0, 0.0));
    let hand_local = Mat4::from_translation(Vec3::new(0.3, 0.2, 0.0));
    let mut skel = SkeletonAsset {
        bones: vec![
            BoneData {
                name: CompactString::from("BIP01"),
                parent: None,
                local_bind: root_local,
                inverse_bind: Mat4::IDENTITY,
            },
            BoneData {
                name: CompactString::from("ZS_RIGHTHAND"),
                parent: Some(BoneIndex(0)),
                local_bind: hand_local,
                inverse_bind: Mat4::IDENTITY,
            },
        ],
        ..Default::default()
    };
    let wb = skel.compute_world_bind_poses();
    for (b, w) in skel.bones.iter_mut().zip(wb) {
        b.inverse_bind = w.inverse();
    }
    skel
}

fn make_linear_root_clip(name: &str, frames: u32, fps: f32, z_end: f32) -> AnimationClipAsset {
    let mut samples = Vec::with_capacity(frames as usize);
    for f in 0..frames {
        let frac = if frames > 1 {
            f as f32 / (frames - 1) as f32
        } else {
            0.0
        };
        samples.push(AnimationSample {
            rotation: Quat::IDENTITY,
            translation: Vec3::new(0.0, 1.0, frac * z_end),
        });
    }
    AnimationClipAsset {
        name: CompactString::from(name),
        next: CompactString::from(name),
        layer: 1,
        frame_count: frames,
        node_count: 1,
        fps,
        node_indices: vec![BoneIndex(0)],
        samples,
        ..Default::default()
    }
}

#[test]
fn overlay_stack_lifo_precedence_weapon_prefix_alias_and_timers() {
    let mut scripts = Assets::<ModelScriptAsset>::default();

    let base_handle = scripts.add(ModelScriptAsset {
        animations: vec![
            AnimDescriptor {
                name: CompactString::from("S_RUNL"),
                layer: 1,
                next: CompactString::from("S_RUNL"),
                fps: 25.0,
                ..Default::default()
            },
            AnimDescriptor {
                name: CompactString::from("S_1HRUNL"),
                layer: 1,
                next: CompactString::from("S_1HRUNL"),
                alias_of: Some(CompactString::from("S_RUNL")),
                fps: 25.0,
                ..Default::default()
            },
        ],
        ..Default::default()
    });

    let sprint_handle = scripts.add(ModelScriptAsset {
        animations: vec![AnimDescriptor {
            name: CompactString::from("S_RUNL"),
            layer: 1,
            next: CompactString::from("S_RUNL"),
            fps: 35.0,
            ..Default::default()
        }],
        ..Default::default()
    });

    let mut stack = OverlayStack {
        base: Some(base_handle),
        ..Default::default()
    };

    // Weapon-prefix fallback resolves S_RUNL -> S_1HRUNL -> alias target clip S_RUNL.
    let res = stack.resolve(&scripts, "S_RUNL", Some("1H")).unwrap();
    assert_eq!(res.descriptor.name, "S_1HRUNL");
    assert_eq!(res.clip_name, "S_RUNL");

    // Push timed sprint overlay on top (100 ms).
    stack.overlays.push(ActiveOverlay {
        name: CompactString::from("HUMANS_SPRINT"),
        script: sprint_handle,
        remaining_ms: Some(100),
    });
    let res_ov = stack.resolve(&scripts, "S_RUNL", None).unwrap();
    assert_eq!(res_ov.source_overlay, "HUMANS_SPRINT");
    assert!((res_ov.descriptor.fps - 35.0).abs() < 1e-5);

    // Tick 120 ms -> timed overlay expires and base script resumes.
    stack.tick_timers(120);
    let res_after = stack.resolve(&scripts, "S_RUNL", None).unwrap();
    assert!(res_after.source_overlay.is_empty());
    assert!((res_after.descriptor.fps - 25.0).abs() < 1e-5);
}

#[test]
fn overlay_resolves_aniblend_transition_to_target_clip() {
    let mut scripts = Assets::<ModelScriptAsset>::default();
    let handle = scripts.add(ModelScriptAsset {
        animations: vec![AnimDescriptor {
            name: CompactString::from("S_HANG"),
            layer: 1,
            next: CompactString::from("S_HANG"),
            fps: 25.0,
            blend_in: 0.1,
            ..Default::default()
        }],
        blends: vec![AnimBlendDescriptor {
            name: CompactString::from("T_JUMPUP_2_HANG"),
            next: CompactString::from("S_HANG"),
            blend_in: 0.0,
            blend_out: 0.1,
        }],
        ..Default::default()
    });
    let stack = OverlayStack {
        base: Some(handle),
        ..Default::default()
    };
    let resolved = stack
        .resolve_exact(&scripts, "T_JUMPUP_2_HANG")
        .expect("aniBlend transition must resolve through its target clip");
    assert_eq!(resolved.descriptor.name, "S_HANG");
    assert_eq!(resolved.clip_name, "S_HANG");
    let blend = resolved.blend.expect("blend metadata is preserved");
    assert_eq!(blend.next, "S_HANG");
    assert!((blend.blend_out - 0.1).abs() < 1e-6);
}

#[test]
fn root_motion_delta_integrates_across_multiple_wraps_without_drift() {
    // 11 frames @ 10 fps = 1.1s duration, moves -2.0 m along Z per cycle.
    let clip = make_linear_root_clip("S_RUNL", 11, 10.0, -2.0);
    let dt = 0.05;
    let total_steps = 44; // 2.2 s = 2.0 full cycles
    let mut total_delta = Vec3::ZERO;
    for i in 0..total_steps {
        let t0 = i as f32 * dt;
        let t1 = (i + 1) as f32 * dt;
        total_delta += extract_root_motion_delta(&clip, t0, t1, true);
    }
    assert!(
        (total_delta - Vec3::new(0.0, 0.0, -4.0)).length() < 1e-4,
        "expected -4.0m over 2 full cycles, got {total_delta:?}"
    );
}

#[test]
fn morph_controller_blends_multiple_simultaneous_layers() {
    let asset = MorphMeshAsset {
        name: CompactString::from("HUM_HEAD_PONY"),
        morph_positions: vec![Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0)],
        animations: vec![
            MorphAnimation {
                name: CompactString::from("S_EYESBLINK"),
                layer: 1,
                blend_in: 0.0,
                hold: 1.0,
                blend_out: 0.0,
                speed: 10.0,
                flags: 0,
                frame_count: 1,
                affected_vertices: vec![0],
                deltas: vec![Vec3::new(0.0, -0.02, 0.0)],
            },
            MorphAnimation {
                name: CompactString::from("R_SMILE"),
                layer: 2,
                blend_in: 0.0,
                hold: 1.0,
                blend_out: 0.0,
                speed: 10.0,
                flags: 0,
                frame_count: 1,
                affected_vertices: vec![0, 1],
                deltas: vec![Vec3::new(0.01, 0.0, 0.0), Vec3::new(0.0, 0.05, 0.0)],
            },
        ],
        ..Default::default()
    };

    let mut ctrl = MorphController::default();
    ctrl.start(CompactString::from("S_EYESBLINK"), 1, None);
    ctrl.start(CompactString::from("R_SMILE"), 2, None);
    ctrl.advance(&asset, 0.1);

    let mut out = Vec::new();
    ctrl.evaluate_positions(&asset, &mut out);
    assert!((out[0] - Vec3::new(0.01, -0.02, 0.0)).length() < 1e-5);
    assert!((out[1] - Vec3::new(1.0, 0.05, 0.0)).length() < 1e-5);
}

#[derive(Resource, Default)]
struct RecordedTags(Vec<(CompactString, u32)>);

#[test]
fn animation_plugin_auto_transitions_fires_exact_tags_and_uploads_fk_poses() {
    let mut test_app = TestApp::headless();
    test_app
        .app
        .add_plugins((AssetPlugin::default(), AssetsPlugin, AnimationPlugin))
        .init_resource::<RecordedTags>()
        .add_observer(
            |trigger: On<AnimTagReached>, mut log: ResMut<RecordedTags>| {
                log.0.push((trigger.tag.clone(), trigger.frame));
            },
        );

    let skel_handle = test_app
        .app
        .world_mut()
        .resource_mut::<Assets<SkeletonAsset>>()
        .add(make_test_skeleton());

    let stand_clip = make_linear_root_clip("S_STAND", 10, 20.0, 0.0);
    let trans_clip = make_linear_root_clip("T_STAND_2_RUNL", 5, 20.0, -0.5); // 0.25 s
    let run_clip = make_linear_root_clip("S_RUNL", 10, 20.0, -2.0); // 0.50 s

    let (stand_h, trans_h, run_h) = {
        let mut clips = test_app
            .app
            .world_mut()
            .resource_mut::<Assets<AnimationClipAsset>>();
        (
            clips.add(stand_clip),
            clips.add(trans_clip),
            clips.add(run_clip),
        )
    };

    {
        let mut lib = test_app.app.world_mut().resource_mut::<ClipLibrary>();
        lib.insert("S_STAND", stand_h);
        lib.insert("T_STAND_2_RUNL", trans_h);
        lib.insert("S_RUNL", run_h);
    }

    let script_handle = test_app
        .app
        .world_mut()
        .resource_mut::<Assets<ModelScriptAsset>>()
        .add(ModelScriptAsset {
            animations: vec![
                AnimDescriptor {
                    name: CompactString::from("S_STAND"),
                    layer: 1,
                    next: CompactString::from("S_STAND"),
                    fps: 20.0,
                    ..Default::default()
                },
                AnimDescriptor {
                    name: CompactString::from("T_STAND_2_RUNL"),
                    layer: 1,
                    next: CompactString::from("S_RUNL"),
                    fps: 20.0,
                    tags: vec![AnimEventTag {
                        frame: 2,
                        kind: MdsEventType::OptimalFrame,
                        slot_a: CompactString::default(),
                        slot_b: CompactString::default(),
                        item: CompactString::default(),
                        fight_mode: None,
                        frames: vec![2],
                        attached: false,
                    }],
                    sfx: vec![AnimSfxEvent {
                        frame: 3,
                        name: CompactString::from("RUN_STEP"),
                        range: 500.0,
                        empty_slot: false,
                        ground_material: true,
                    }],
                    ..Default::default()
                },
                AnimDescriptor {
                    name: CompactString::from("S_RUNL"),
                    layer: 1,
                    next: CompactString::from("S_RUNL"),
                    fps: 20.0,
                    ..Default::default()
                },
            ],
            ..Default::default()
        });

    let world = test_app.app.world_mut();
    let j0 = world.spawn(Transform::default()).id();
    let j1 = world.spawn(Transform::default()).id();

    let mut ctrl = AnimController {
        skeleton: Some(skel_handle),
        overlays: OverlayStack {
            base: Some(script_handle),
            ..Default::default()
        },
        ..Default::default()
    };
    ctrl.request_play("S_STAND", None, true);

    let actor = world
        .spawn((
            ctrl,
            SkeletonJoints {
                entities: vec![j0, j1],
            },
            LogicalTransform(Transform::IDENTITY),
            RootMotionDelta::default(),
        ))
        .id();

    // Step 2 updates so FixedUpdate runs at least once and starts S_STAND.
    test_app.step_ticks(2);
    assert_eq!(
        test_app
            .app
            .world()
            .get::<AnimController>(actor)
            .unwrap()
            .active_on_layer(1),
        Some("S_STAND")
    );

    // Request S_RUNL -> should auto-insert T_STAND_2_RUNL first!
    test_app
        .app
        .world_mut()
        .get_mut::<AnimController>(actor)
        .unwrap()
        .request_play("S_RUNL", None, false);

    test_app.step_ticks(2);
    assert_eq!(
        test_app
            .app
            .world()
            .get::<AnimController>(actor)
            .unwrap()
            .active_on_layer(1),
        Some("T_STAND_2_RUNL")
    );

    // Advance enough ticks (25 ticks at 60 Hz ~= 0.42 s > 0.25 s) to cross frames 2 & 3 and chain to S_RUNL.
    test_app.step_ticks(25);

    let active = test_app
        .app
        .world()
        .get::<AnimController>(actor)
        .unwrap()
        .active_on_layer(1);
    assert_eq!(active, Some("S_RUNL"));

    // Verify exact frame-tag observers fired during T_STAND_2_RUNL.
    let tags = &test_app.app.world().resource::<RecordedTags>().0;
    assert!(
        tags.iter().any(|(t, f)| t == "DEF_OPT_FRAME" && *f == 2),
        "expected DEF_OPT_FRAME at frame 2, got {tags:?}"
    );
    assert!(
        tags.iter().any(|(t, f)| t == "SFX_GROUND" && *f == 3),
        "expected SFX_GROUND at frame 3, got {tags:?}"
    );

    // Verify RootMotionDelta was extracted along -Z.
    let rm = test_app
        .app
        .world()
        .get::<RootMotionDelta>(actor)
        .unwrap()
        .0;
    assert!(rm.z < -0.01, "expected negative Z root motion, got {rm:?}");

    // Verify FK pose upload stripped root XZ translation back to bind (0, 1, 0) on joint 0!
    let j0_tf = test_app.app.world().get::<Transform>(j0).unwrap();
    assert!(
        j0_tf.translation.x.abs() < 1e-4 && j0_tf.translation.z.abs() < 1e-4,
        "root XZ should be stripped, got {:?}",
        j0_tf.translation
    );
}
