#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use common::{ArenaBuilder, DT};
use ferrum_core::{ActorIntent, MaterialGroup};
use ferrum_kinematics::{KinematicBody, MotorTuning, step_motor};
use glam::Vec3;

#[test]
fn property_motor_outputs_remain_finite_and_above_floor_for_sampled_inputs() {
    let mut arena = ArenaBuilder::new();
    arena.add_quad(
        Vec3::new(-100.0, 0.0, -100.0),
        Vec3::new(-100.0, 0.0, 100.0),
        Vec3::new(100.0, 0.0, 100.0),
        Vec3::new(100.0, 0.0, -100.0),
        MaterialGroup::Stone,
    );
    let arena_world = arena.build();
    let mut rng = 0x9E37_79B9_7F4A_7C15u64;
    for _ in 0..128 {
        rng ^= rng << 13;
        rng ^= rng >> 7;
        rng ^= rng << 17;
        let angle = ((rng & 0xFFFF) as f32 / 65535.0) * std::f32::consts::TAU;
        let speed = 0.25 + ((rng >> 16 & 0xFF) as f32 / 255.0) * 5.0;
        let intent = ActorIntent {
            move_dir: Vec3::new(angle.cos(), 0.0, angle.sin()),
            sprint: (rng >> 24) & 1 == 1,
            jump: (rng >> 25) & 1 == 1,
            sneak: (rng >> 26) & 1 == 1,
            ..Default::default()
        };
        let mut body = KinematicBody::humanoid();
        let mut pos = Vec3::new(0.0, 0.0, 0.0);
        for _ in 0..16 {
            let step = step_motor(
                pos,
                &mut body,
                intent,
                Vec3::ZERO,
                MotorTuning::default(),
                &arena_world,
                DT,
            );
            pos = step.new_position;
            assert!(pos.is_finite(), "non-finite position {pos}");
            assert!(speed.is_finite());
            assert!(pos.y >= -2.5, "tunneled below floor: {pos}");
        }
    }
}
