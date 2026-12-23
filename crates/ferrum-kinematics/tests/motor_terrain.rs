#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::{ArenaBuilder, DT, build_ramp_world};
use ferrum_core::{ActorIntent, MaterialGroup};
use ferrum_kinematics::{
    KinematicBody, LedgeTier, MotorEvent, MotorState, MotorTuning, step_motor,
};
use glam::Vec3;

#[test]
fn motor_slopes_30_50_70_deg_classify_grounded_vs_sliding_and_recover() {
    let tuning = MotorTuning::default();

    // 30° ramp: walkable -> stays Grounded
    let world_30 = build_ramp_world(30.0);
    let mut body = KinematicBody::humanoid();
    let mut pos = Vec3::new(5.0, 15.0 * 30f32.to_radians().tan(), 0.0);
    for _ in 0..30 {
        let out = step_motor(
            pos,
            &mut body,
            ActorIntent::default(),
            Vec3::ZERO,
            tuning,
            &world_30,
            DT,
        );
        pos = out.new_position;
    }
    assert_eq!(body.state, MotorState::Grounded);

    // 50° ramp: steeper than slide_begin_cos -> transitions to Sliding and moves downhill (+X)
    let world_50 = build_ramp_world(50.0);
    let mut body = KinematicBody::humanoid();
    let start_x = 5.0;
    let mut pos = Vec3::new(start_x, 15.0 * 50f32.to_radians().tan(), 0.0);
    for _ in 0..20 {
        let out = step_motor(
            pos,
            &mut body,
            ActorIntent::default(),
            Vec3::ZERO,
            tuning,
            &world_50,
            DT,
        );
        pos = out.new_position;
    }
    assert_eq!(body.state, MotorState::Sliding);
    assert!(pos.x > start_x + 0.1, "expected downhill slide along +X");

    // 70° ramp: slides rapidly downhill and recovers to Grounded on the flat runout
    let world_70 = build_ramp_world(70.0);
    let mut body = KinematicBody::humanoid();
    let mut pos = Vec3::new(18.0, 2.0 * 70f32.to_radians().tan(), 0.0);
    let mut saw_sliding = false;
    for _ in 0..180 {
        let out = step_motor(
            pos,
            &mut body,
            ActorIntent::default(),
            Vec3::ZERO,
            tuning,
            &world_70,
            DT,
        );
        pos = out.new_position;
        if body.state == MotorState::Sliding {
            saw_sliding = true;
        }
    }
    assert!(saw_sliding, "70° ramp must enter Sliding");
    assert_eq!(
        body.state,
        MotorState::Grounded,
        "must recover to Grounded on flat runout"
    );
    assert!(pos.y.abs() < 0.05);
}

#[test]
fn motor_four_ledge_heights_step_up_low_mid_and_high_climb() {
    let tuning = MotorTuning::default();

    // 1. 45 cm step (< step_height 0.50m): walking forward steps right up without jumping!
    {
        let mut arena = ArenaBuilder::new();
        arena.add_quad(
            Vec3::new(-5.0, 0.0, -5.0),
            Vec3::new(-5.0, 0.0, 5.0),
            Vec3::new(5.0, 0.0, 5.0),
            Vec3::new(5.0, 0.0, -5.0),
            MaterialGroup::Stone,
        );
        arena.add_box(
            Vec3::new(0.5, 0.0, -3.0),
            Vec3::new(4.0, 0.45, 3.0),
            MaterialGroup::Stone,
        );
        let world = arena.build();
        let mut body = KinematicBody::humanoid();
        let mut pos = Vec3::new(0.0, 0.0, 0.0);
        let intent = ActorIntent {
            move_dir: Vec3::X,
            ..Default::default()
        };
        for _ in 0..30 {
            pos = step_motor(pos, &mut body, intent, Vec3::ZERO, tuning, &world, DT).new_position;
        }
        assert_eq!(body.state, MotorState::Grounded);
        assert!(
            (pos.y - 0.45).abs() < 0.02,
            "expected smooth step-up to 0.45m, got {}",
            pos.y
        );
    }

    // 2. 80 cm ledge -> Low climb
    // 3. 160 cm ledge -> Mid climb
    // 4. 240 cm ledge -> High JumpUp -> ClimbUp
    for (height, expected_tier) in [
        (0.80f32, LedgeTier::Low),
        (1.60f32, LedgeTier::Mid),
        (2.40f32, LedgeTier::High),
    ] {
        let mut arena = ArenaBuilder::new();
        arena.add_quad(
            Vec3::new(-5.0, 0.0, -5.0),
            Vec3::new(-5.0, 0.0, 5.0),
            Vec3::new(5.0, 0.0, 5.0),
            Vec3::new(5.0, 0.0, -5.0),
            MaterialGroup::Stone,
        );
        arena.add_box(
            Vec3::new(0.35, 0.0, -3.0),
            Vec3::new(4.0, height, 3.0),
            MaterialGroup::Stone,
        );
        let world = arena.build();
        let mut body = KinematicBody::humanoid();
        let mut pos = Vec3::new(0.0, 0.0, 0.0);

        let mut grabbed_tier = None;
        let mut observed_climb_tier = None;
        let mut saw_jump_up = false;

        // First tick: press jump facing +X
        let first = step_motor(
            pos,
            &mut body,
            ActorIntent {
                move_dir: Vec3::X,
                jump: true,
                ..Default::default()
            },
            Vec3::ZERO,
            tuning,
            &world,
            DT,
        );
        pos = first.new_position;
        if body.state == MotorState::JumpUp {
            saw_jump_up = true;
            assert_eq!(body.climb_tier, Some(LedgeTier::High));
        }
        if matches!(body.state, MotorState::JumpUp | MotorState::ClimbUp) {
            observed_climb_tier = body.climb_tier;
        }
        for ev in first.events {
            if let MotorEvent::LedgeGrab { tier, .. } = ev {
                grabbed_tier = Some(tier);
            }
        }

        // Subsequent ticks: let climb/jump-up complete
        for _ in 0..150 {
            let out = step_motor(
                pos,
                &mut body,
                ActorIntent::default(),
                Vec3::ZERO,
                tuning,
                &world,
                DT,
            );
            pos = out.new_position;
            if body.state == MotorState::JumpUp {
                saw_jump_up = true;
            }
            if matches!(body.state, MotorState::JumpUp | MotorState::ClimbUp) {
                observed_climb_tier = body.climb_tier;
            }
            for ev in out.events {
                if let MotorEvent::LedgeGrab { tier, .. } = ev {
                    grabbed_tier = Some(tier);
                }
            }
            if body.state == MotorState::Grounded && pos.y >= height - 0.05 {
                break;
            }
        }

        assert_eq!(grabbed_tier, Some(expected_tier));
        assert_eq!(observed_climb_tier, Some(expected_tier));
        if expected_tier == LedgeTier::High {
            assert!(saw_jump_up, "240cm ledge must pass through JumpUp");
        }
        assert_eq!(body.state, MotorState::Grounded);
        assert_eq!(
            body.climb_tier, None,
            "climb tier must clear once grounded after climb"
        );
        assert!(
            (pos.y - height).abs() < 0.05,
            "expected actor atop {height}m ledge, got {}",
            pos.y
        );
    }
}

#[test]
fn motor_water_basin_transitions_grounded_wading_swimming_diving() {
    let mut arena = ArenaBuilder::new();
    // Sloping floor: x=0 at y=0.5 down to x=14 at y=-3.0 (gentle ~14° slope)
    arena.add_quad(
        Vec3::new(0.0, 0.5, -10.0),
        Vec3::new(0.0, 0.5, 10.0),
        Vec3::new(14.0, -3.0, 10.0),
        Vec3::new(14.0, -3.0, -10.0),
        MaterialGroup::Earth,
    );
    // Water surface at y = 0.0 covering the basin
    arena.add_water_quad(
        Vec3::new(-2.0, 0.0, -10.0),
        Vec3::new(-2.0, 0.0, 10.0),
        Vec3::new(16.0, 0.0, 10.0),
        Vec3::new(16.0, 0.0, -10.0),
    );
    let world = arena.build();
    let tuning = MotorTuning::default();
    let mut body = KinematicBody::humanoid();
    let mut pos = Vec3::new(0.5, 0.375, 0.0);

    let mut saw_grounded = false;
    let mut saw_wading = false;
    let mut saw_swimming = false;
    let mut saw_splash = false;

    // Walk into the basin along +X
    for _ in 0..240 {
        let out = step_motor(
            pos,
            &mut body,
            ActorIntent {
                move_dir: Vec3::X,
                ..Default::default()
            },
            Vec3::ZERO,
            tuning,
            &world,
            DT,
        );
        pos = out.new_position;
        match body.state {
            MotorState::Grounded => saw_grounded = true,
            MotorState::Wading => saw_wading = true,
            MotorState::Swimming => saw_swimming = true,
            _ => {}
        }
        if out
            .events
            .iter()
            .any(|e| matches!(e, MotorEvent::Splash { .. }))
        {
            saw_splash = true;
        }
        if saw_swimming && pos.x > 10.0 {
            break;
        }
    }

    assert!(saw_grounded, "must start Grounded on dry bank");
    assert!(saw_wading, "must transition to Wading past knee depth");
    assert!(saw_swimming, "must transition to Swimming past chest depth");
    assert!(saw_splash, "must emit Splash event entering deep water");

    // Dive downward
    let swim_y = pos.y;
    for _ in 0..30 {
        pos = step_motor(
            pos,
            &mut body,
            ActorIntent {
                move_dir: Vec3::X,
                dive_delta: -1.0,
                ..Default::default()
            },
            Vec3::ZERO,
            tuning,
            &world,
            DT,
        )
        .new_position;
    }
    assert_eq!(body.state, MotorState::Diving);
    assert!(pos.y < swim_y - 0.5, "diving must descend below swim depth");
}

#[test]
fn motor_water_shallow_shelf_transitions_back_to_wading_or_grounded() {
    let mut arena = ArenaBuilder::new();
    // Deep basin floor at y=-2 for x<5, shallow shelf at y=-0.35 for x>=5.
    arena.add_quad(
        Vec3::new(-5.0, -2.0, -6.0),
        Vec3::new(-5.0, -2.0, 6.0),
        Vec3::new(5.0, -2.0, 6.0),
        Vec3::new(5.0, -2.0, -6.0),
        MaterialGroup::Earth,
    );
    arena.add_quad(
        Vec3::new(5.0, -0.35, -6.0),
        Vec3::new(5.0, -0.35, 6.0),
        Vec3::new(14.0, -0.35, 6.0),
        Vec3::new(14.0, -0.35, -6.0),
        MaterialGroup::Earth,
    );
    // Water surface at y=0 covering both deep basin and shallow shelf.
    arena.add_water_quad(
        Vec3::new(-5.0, 0.0, -6.0),
        Vec3::new(-5.0, 0.0, 6.0),
        Vec3::new(14.0, 0.0, 6.0),
        Vec3::new(14.0, 0.0, -6.0),
    );
    let world = arena.build();
    let tuning = MotorTuning::default();
    let mut body = KinematicBody::humanoid();
    body.state = MotorState::Swimming;
    let mut pos = Vec3::new(2.0, -2.0, 0.0);
    let mut saw_exit = false;
    for _ in 0..180 {
        let out = step_motor(
            pos,
            &mut body,
            ActorIntent {
                move_dir: Vec3::X,
                ..Default::default()
            },
            Vec3::ZERO,
            tuning,
            &world,
            DT,
        );
        pos = out.new_position;
        if matches!(body.state, MotorState::Wading | MotorState::Grounded) && pos.x > 5.0 {
            saw_exit = true;
            break;
        }
    }
    assert!(
        saw_exit,
        "swimmer must exit onto shallow shelf, state={:?} pos={pos:?}",
        body.state
    );
    assert!(
        (pos.y - (-0.35)).abs() < 0.05,
        "expected actor standing on shelf y=-0.35, got {}",
        pos.y
    );
}

#[test]
fn motor_low_obstacle_blocks_walking_and_jump_against_wall_lands_cleanly() {
    let tuning = MotorTuning::default();

    // Waist-high wall (0.9m) must block walking (step_height is 0.5m).
    {
        let mut arena = ArenaBuilder::new();
        arena.add_quad(
            Vec3::new(-5.0, 0.0, -5.0),
            Vec3::new(-5.0, 0.0, 5.0),
            Vec3::new(5.0, 0.0, 5.0),
            Vec3::new(5.0, 0.0, -5.0),
            MaterialGroup::Stone,
        );
        arena.add_box(
            Vec3::new(1.0, 0.0, -3.0),
            Vec3::new(3.0, 0.9, 3.0),
            MaterialGroup::Wood,
        );
        let world = arena.build();
        let mut body = KinematicBody::humanoid();
        let mut pos = Vec3::new(0.0, 0.0, 0.0);
        for _ in 0..90 {
            pos = step_motor(
                pos,
                &mut body,
                ActorIntent {
                    move_dir: Vec3::X,
                    ..Default::default()
                },
                Vec3::ZERO,
                tuning,
                &world,
                DT,
            )
            .new_position;
        }
        assert_eq!(body.state, MotorState::Grounded);
        assert!(
            pos.x < 1.0 - body.capsule_radius + 0.08,
            "waist-high wall should block walking, got x={} pos={pos:?}",
            pos.x
        );
    }

    // Jumping into a 3m wall must not leave the actor floating/stuck in geometry.
    {
        let mut arena = ArenaBuilder::new();
        arena.add_quad(
            Vec3::new(-5.0, 0.0, -5.0),
            Vec3::new(-5.0, 0.0, 5.0),
            Vec3::new(5.0, 0.0, 5.0),
            Vec3::new(5.0, 0.0, -5.0),
            MaterialGroup::Stone,
        );
        // Taller than jump_up_height so a mid-air ledge grab cannot mantle over it.
        arena.add_box(
            Vec3::new(1.0, 0.0, -3.0),
            Vec3::new(3.0, 5.0, 3.0),
            MaterialGroup::Stone,
        );
        let world = arena.build();
        let mut body = KinematicBody::humanoid();
        let mut pos = Vec3::new(0.0, 0.0, 0.0);
        for tick in 0..150 {
            pos = step_motor(
                pos,
                &mut body,
                ActorIntent {
                    move_dir: Vec3::X,
                    jump: tick == 0,
                    ..Default::default()
                },
                Vec3::ZERO,
                tuning,
                &world,
                DT,
            )
            .new_position;
        }
        assert_eq!(
            body.state,
            MotorState::Grounded,
            "jumping into wall must settle back on ground, pos={pos:?}"
        );
        assert!(pos.y.abs() < 0.05, "expected grounded y≈0, got {}", pos.y);
        assert!(
            pos.x < 1.0 - body.capsule_radius + 0.08,
            "must not penetrate wall, got x={}",
            pos.x
        );
        assert!(pos.x.is_finite() && pos.y.is_finite() && pos.z.is_finite());
    }
}

#[test]
fn motor_fall_from_height_enters_falling_and_emits_landing_impact() {
    let mut arena = ArenaBuilder::new();
    arena.add_quad(
        Vec3::new(-10.0, 0.0, -10.0),
        Vec3::new(-10.0, 0.0, 10.0),
        Vec3::new(10.0, 0.0, 10.0),
        Vec3::new(10.0, 0.0, -10.0),
        MaterialGroup::Wood,
    );
    let world = arena.build();
    let tuning = MotorTuning::default();
    let mut body = KinematicBody::humanoid();
    body.state = MotorState::InAir;
    body.fall_start_y = 6.0;
    let mut pos = Vec3::new(0.0, 6.0, 0.0);

    let mut saw_falling = false;
    let mut landing = None;

    for _ in 0..180 {
        let out = step_motor(
            pos,
            &mut body,
            ActorIntent::default(),
            Vec3::ZERO,
            tuning,
            &world,
            DT,
        );
        pos = out.new_position;
        if body.state == MotorState::Falling {
            saw_falling = true;
        }
        for ev in out.events {
            if let MotorEvent::Landed {
                fall_height,
                material,
            } = ev
            {
                landing = Some((fall_height, material));
            }
        }
        if landing.is_some() {
            break;
        }
    }

    assert!(saw_falling, "6m drop must transition to Falling");
    let (fall_h, mat) = landing.expect("must emit Landed event");
    assert!((fall_h - 6.0).abs() < 0.25);
    assert_eq!(mat, MaterialGroup::Wood);
    assert_eq!(body.state, MotorState::Grounded);
}
