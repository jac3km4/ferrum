#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use bevy_ecs::prelude::Entity;
use common::{ArenaBuilder, DT, build_gentle_uphill, register_static_actor};
use ferrum_core::{ActorIntent, MaterialGroup};
use ferrum_kinematics::{
    CollisionWorld, KinematicBody, LadderAttach, LedgeTier, MotorState, MotorTuning,
    dismount_ladder, enter_ladder, step_motor,
};
use glam::Vec3;

#[test]
fn motor_walking_uphill_into_static_actor_never_step_up_phases_through() {
    let slope = 10.0f32.to_radians().tan();
    let npc_x = 1.3f32;
    let npc_pos = Vec3::new(npc_x, npc_x * slope, 0.0);
    let mut world = build_gentle_uphill();
    let _npc = register_static_actor(&mut world, npc_pos);

    let mut body = KinematicBody::humanoid();
    let mut pos = Vec3::new(0.0, 0.0, 0.0);
    let intent = ActorIntent {
        move_dir: Vec3::X,
        ..Default::default()
    };
    for _ in 0..120 {
        pos = step_motor(
            pos,
            &mut body,
            intent,
            Vec3::ZERO,
            MotorTuning::default(),
            &world,
            DT,
        )
        .new_position;
    }
    assert!(
        pos.x < npc_x - 0.72,
        "hero phase-through via step-up: hero x={} npc x={npc_x}",
        pos.x
    );
}

#[test]
fn motor_attack_lunge_root_motion_cannot_phase_through_static_actor() {
    let mut arena = ArenaBuilder::new();
    arena.add_quad(
        Vec3::new(-5.0, 0.0, -5.0),
        Vec3::new(-5.0, 0.0, 5.0),
        Vec3::new(5.0, 0.0, 5.0),
        Vec3::new(5.0, 0.0, -5.0),
        MaterialGroup::Stone,
    );
    let mut world = arena.build();
    let npc_x = 1.2f32;
    let _npc = register_static_actor(&mut world, Vec3::new(npc_x, 0.0, 0.0));

    let mut body = KinematicBody::humanoid();
    let mut pos = Vec3::new(0.4, 0.0, 0.0);
    // Simulate forward attack root-motion bursts pushing the hero into the NPC capsule.
    for _ in 0..20 {
        pos = step_motor(
            pos,
            &mut body,
            ActorIntent::default(),
            Vec3::new(0.16, 0.0, 0.0),
            MotorTuning::default(),
            &world,
            DT,
        )
        .new_position;
    }
    assert!(
        pos.x < npc_x - 0.72,
        "attack lunge phased through static actor: hero x={} npc x={npc_x}",
        pos.x
    );
}

#[test]
fn swim_nonzero_water_elevation_exits_smoothly_up_sloped_bank() {
    let water_y = 13.37f32;
    let slope = 30.0f32.to_radians().tan();
    let mut arena = ArenaBuilder::new();
    // Deep basin floor at y=11 from x=-5..4, then a 30° bank up to x=12.
    arena.add_quad(
        Vec3::new(-5.0, 11.0, -10.0),
        Vec3::new(-5.0, 11.0, 10.0),
        Vec3::new(4.0, 11.0, 10.0),
        Vec3::new(4.0, 11.0, -10.0),
        MaterialGroup::Earth,
    );
    let bank_y = 11.0 + 8.0 * slope;
    arena.add_quad(
        Vec3::new(4.0, 11.0, -10.0),
        Vec3::new(4.0, 11.0, 10.0),
        Vec3::new(12.0, bank_y, 10.0),
        Vec3::new(12.0, bank_y, -10.0),
        MaterialGroup::Earth,
    );
    arena.add_water_quad(
        Vec3::new(-5.0, water_y, -10.0),
        Vec3::new(-5.0, water_y, 10.0),
        Vec3::new(16.0, water_y, 10.0),
        Vec3::new(16.0, water_y, -10.0),
    );
    let world = arena.build();
    let tuning = MotorTuning::default();
    let mut body = KinematicBody::humanoid();
    body.state = MotorState::Swimming;
    let mut pos = Vec3::new(1.0, water_y - tuning.water_depth_chest, 0.0);
    let intent = ActorIntent {
        move_dir: Vec3::X,
        ..Default::default()
    };

    let mut reached_dry_bank = false;
    for _ in 0..1200 {
        pos = step_motor(pos, &mut body, intent, Vec3::ZERO, tuning, &world, DT).new_position;
        if matches!(body.state, MotorState::Grounded | MotorState::Wading) && pos.y > water_y + 0.2
        {
            reached_dry_bank = true;
            break;
        }
    }
    assert!(
        reached_dry_bank,
        "swimmer must exit elevated water onto the sloped bank, state={:?} pos={pos:?}",
        body.state
    );
    assert!(
        pos.x > 8.0,
        "expected actor to climb past shoreline, pos={pos:?}"
    );
}

#[test]
fn jump_into_concave_wall_corner_never_embeds_or_stalls() {
    let mut arena = ArenaBuilder::new();
    arena.add_quad(
        Vec3::new(-10.0, 0.0, -10.0),
        Vec3::new(-10.0, 0.0, 10.0),
        Vec3::new(10.0, 0.0, 10.0),
        Vec3::new(10.0, 0.0, -10.0),
        MaterialGroup::Stone,
    );
    arena.add_box(
        Vec3::new(2.0, 0.0, -4.0),
        Vec3::new(4.0, 3.0, 4.0),
        MaterialGroup::Stone,
    );
    arena.add_box(
        Vec3::new(-4.0, 0.0, 2.0),
        Vec3::new(4.0, 3.0, 4.0),
        MaterialGroup::Stone,
    );
    let world = arena.build();
    let tuning = MotorTuning::default();
    let mut body = KinematicBody::humanoid();
    let mut pos = Vec3::ZERO;
    for tick in 0..240 {
        let intent = ActorIntent {
            move_dir: Vec3::new(1.0, 0.0, 1.0).normalize(),
            jump: tick == 0,
            ..Default::default()
        };
        pos = step_motor(pos, &mut body, intent, Vec3::ZERO, tuning, &world, DT).new_position;
        assert!(pos.is_finite(), "position must stay finite");
        assert!(
            pos.x < 2.0 - body.capsule_radius + 0.1,
            "embedded in +X wall: pos={pos:?}"
        );
        assert!(
            pos.z < 2.0 - body.capsule_radius + 0.1,
            "embedded in +Z wall: pos={pos:?}"
        );
    }
    assert_eq!(
        body.state,
        MotorState::Grounded,
        "actor must settle on the ground without wedging, pos={pos:?}"
    );
    assert!(pos.y.abs() < 0.05);
}

#[test]
fn jump_under_low_overhang_aborts_mantle_without_clipping() {
    let mut arena = ArenaBuilder::new();
    arena.add_quad(
        Vec3::new(-5.0, 0.0, -5.0),
        Vec3::new(-5.0, 0.0, 5.0),
        Vec3::new(5.0, 0.0, 5.0),
        Vec3::new(5.0, 0.0, -5.0),
        MaterialGroup::Stone,
    );
    // 0.8m ledge with a low overhang over its landing area.
    arena.add_box(
        Vec3::new(0.0, 0.0, -3.0),
        Vec3::new(4.0, 0.8, 3.0),
        MaterialGroup::Stone,
    );
    arena.add_quad(
        Vec3::new(0.0, 1.4, -3.0),
        Vec3::new(4.0, 1.4, -3.0),
        Vec3::new(4.0, 1.4, 3.0),
        Vec3::new(0.0, 1.4, 3.0),
        MaterialGroup::Wood,
    );
    arena.add_box(
        Vec3::new(0.0, 1.4, -3.0),
        Vec3::new(4.0, 5.0, 3.0),
        MaterialGroup::Wood,
    );
    let world = arena.build();
    let tuning = MotorTuning::default();
    let mut body = KinematicBody::humanoid();
    let mut pos = Vec3::new(-0.45, 0.0, 0.0);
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
    assert_ne!(
        body.state,
        MotorState::ClimbUp,
        "overhang clearance must reject mantling into the slab"
    );
    for _ in 0..180 {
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
        assert_ne!(body.state, MotorState::ClimbUp);
        assert_ne!(body.state, MotorState::JumpUp);
        assert!(!pos.y.is_nan());
    }
    assert_eq!(body.state, MotorState::Grounded, "pos={pos:?}");
    assert!(
        pos.y < 0.45,
        "overhang must not allow standing atop the low ledge, pos={pos:?}"
    );
}

#[test]
fn jump_up_aborts_when_ceiling_blocks_before_hang_height() {
    let mut arena = ArenaBuilder::new();
    arena.add_quad(
        Vec3::new(-5.0, 0.0, -5.0),
        Vec3::new(-5.0, 0.0, 5.0),
        Vec3::new(5.0, 0.0, 5.0),
        Vec3::new(5.0, 0.0, -5.0),
        MaterialGroup::Stone,
    );
    arena.add_box(
        Vec3::new(-3.0, 2.0, -3.0),
        Vec3::new(3.0, 2.2, 3.0),
        MaterialGroup::Stone,
    );
    let world = arena.build();
    let tuning = MotorTuning::default();
    let mut body = KinematicBody::humanoid();
    body.state = MotorState::JumpUp;
    body.climb_tier = Some(LedgeTier::High);
    body.climb_target = Some(Vec3::new(6.0, 3.0, 0.0));
    body.velocity = Vec3::new(0.0, 5.0, 0.0);
    body.fall_start_y = 0.0;
    let mut pos = Vec3::ZERO;
    let mut aborted_to = None;
    for _ in 0..30 {
        pos = step_motor(
            pos,
            &mut body,
            ActorIntent::default(),
            Vec3::ZERO,
            tuning,
            &world,
            DT,
        )
        .new_position;
        if body.state != MotorState::JumpUp {
            aborted_to = Some(body.state);
            break;
        }
    }
    assert_eq!(
        aborted_to,
        Some(MotorState::InAir),
        "ceiling-blocked JumpUp must abort into InAir, pos={pos:?}"
    );
    assert_eq!(body.climb_target, None);
}

#[test]
fn airborne_capsule_rim_snag_resolves_to_grounded() {
    let mut arena = ArenaBuilder::new();
    arena.add_quad(
        Vec3::new(-5.0, 0.0, -5.0),
        Vec3::new(-5.0, 0.0, 5.0),
        Vec3::new(5.0, 0.0, 5.0),
        Vec3::new(5.0, 0.0, -5.0),
        MaterialGroup::Earth,
    );
    // Platform edge at x=0; falling with center at x=-0.15 misses the center ray but the
    // capsule rim catches the top edge.
    arena.add_box(
        Vec3::new(0.0, 0.0, -3.0),
        Vec3::new(2.0, 1.0, 3.0),
        MaterialGroup::Stone,
    );
    let world = arena.build();
    let tuning = MotorTuning::default();
    let mut body = KinematicBody::humanoid();
    body.state = MotorState::Falling;
    body.fall_start_y = 2.2;
    body.velocity = Vec3::new(0.0, -4.0, 0.0);
    let mut pos = Vec3::new(-0.15, 2.2, 0.0);
    for _ in 0..120 {
        pos = step_motor(
            pos,
            &mut body,
            ActorIntent::default(),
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
        "rim snag must settle onto a support, pos={pos:?}"
    );
    assert!(
        (pos.y - 1.0).abs() < 0.05 || pos.y.abs() < 0.05,
        "expected landing on platform or floor, pos={pos:?}"
    );
}

#[test]
fn ladder_climb_up_reaches_top_platform_and_dismounts() {
    let mut arena = ArenaBuilder::new();
    // Ground floor at y=0 and upper platform at y=2.0 extending forward (-Z).
    arena.add_quad(
        Vec3::new(-2.0, 0.0, 0.5),
        Vec3::new(2.0, 0.0, 0.5),
        Vec3::new(2.0, 0.0, 4.0),
        Vec3::new(-2.0, 0.0, 4.0),
        MaterialGroup::Stone,
    );
    arena.add_box(
        Vec3::new(-2.0, 0.0, -3.0),
        Vec3::new(2.0, 2.0, 0.0),
        MaterialGroup::Stone,
    );
    let world = arena.build();
    let ladder_entity = Entity::from_bits(77);
    let ladder = LadderAttach {
        entity: ladder_entity,
        collider: None,
        anchor_xz: Vec3::new(0.0, 0.0, 0.0),
        bottom_y: 0.0,
        top_y: 2.0,
        facing_yaw: 0.0,
    };
    let mut body = KinematicBody::humanoid();
    let mut pos = enter_ladder(&mut body, ladder, Vec3::new(0.0, 0.0, 0.5));
    assert_eq!(body.state, MotorState::Ladder);
    assert!((pos.z - 0.42).abs() < 1e-4);

    // Pressing W (camera forward = -Z) climbs up the ladder to the platform.
    let intent = ActorIntent {
        move_dir: Vec3::NEG_Z,
        ..Default::default()
    };
    for _ in 0..180 {
        pos = step_motor(
            pos,
            &mut body,
            intent,
            Vec3::ZERO,
            MotorTuning::default(),
            &world,
            DT,
        )
        .new_position;
        if body.state == MotorState::Grounded {
            break;
        }
    }
    assert_eq!(body.state, MotorState::Grounded);
    assert!(body.ladder.is_none());
    assert!(
        (pos.y - 2.0).abs() < 0.1,
        "expected top platform y~2, got {}",
        pos.y
    );
    assert!(
        pos.z < 0.0,
        "expected step-off forward onto platform, got z={}",
        pos.z
    );

    // Dismounting from a ladder in open air detaches cleanly into InAir.
    let mut body2 = KinematicBody::humanoid();
    let pos2 = enter_ladder(&mut body2, ladder, Vec3::new(0.0, 0.5, 0.5));
    let detached = dismount_ladder(pos2, &mut body2, &CollisionWorld::new());
    assert!(body2.ladder.is_none());
    assert!(matches!(
        body2.state,
        MotorState::InAir | MotorState::Grounded
    ));
    assert!(detached.z > pos2.z);
}
