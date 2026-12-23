#![allow(clippy::unwrap_used, clippy::expect_used)]

use ferrum_assets::{VobData, decode_zen};
use ferrum_core::{ActorIntent, GameVersion};
use ferrum_kinematics::{
    CollisionMask, CollisionWorld, KinematicBody, MotorState, MotorTuning, step_motor,
};
use glam::Vec3;

fn find_startpoint(vobs: &[VobData]) -> Option<Vec3> {
    for vob in vobs {
        if vob.class_name.as_str() == "zCVobStartpoint:zCVob" {
            return Some(vob.transform.translation);
        }
        if let Some(found) = find_startpoint(&vob.children) {
            return Some(found);
        }
    }
    None
}

#[test]
#[ignore = "requires local Gothic data in target/Gothic"]
fn corpus_world_zen_collision_world_and_hero_grounding() {
    let vfs = ferrum_testkit::shared_gothic_vfs().unwrap();
    let bytes = vfs.read_by_basename("WORLD.ZEN").unwrap();
    let world = decode_zen(&bytes, GameVersion::Gothic1).unwrap();

    let mut col = CollisionWorld::new();
    col.load_mesh_data(&world.mesh.collision);

    assert!(col.has_landscape());
    assert!(col.landscape_triangle_count() > 50_000);
    assert!(col.has_water());

    let start = find_startpoint(&world.root_vobs).expect("WORLD.ZEN must have a zCVobStartpoint");
    let ground_hit = col
        .raycast(
            start + Vec3::Y * 5.0,
            Vec3::NEG_Y,
            30.0,
            CollisionMask::LANDSCAPE,
        )
        .expect("startpoint must have landscape ground below it");

    // Drop a humanoid motor slightly above ground and step until grounded.
    let mut body = KinematicBody::humanoid();
    body.state = MotorState::InAir;
    let mut pos = ground_hit.point + Vec3::Y * 1.0;
    body.fall_start_y = pos.y;
    let tuning = MotorTuning::default();

    for _ in 0..90 {
        let out = step_motor(
            pos,
            &mut body,
            ActorIntent::default(),
            Vec3::ZERO,
            tuning,
            &col,
            1.0 / 60.0,
        );
        pos = out.new_position;
    }

    assert_eq!(body.state, MotorState::Grounded);
    assert!((pos.y - ground_hit.point.y).abs() < 0.1);
}
