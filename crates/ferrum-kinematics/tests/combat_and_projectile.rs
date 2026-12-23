#![allow(clippy::unwrap_used, clippy::expect_used)]

use bevy_ecs::prelude::Entity;
use ferrum_kinematics::{ActorEllipsoid, CollisionWorld, WeaponArc, query_weapon_arc};
use glam::Vec3;

fn register_actor(world: &mut CollisionWorld, entity: Entity, feet: Vec3) {
    let center = feet + Vec3::Y;
    world.upsert_actor(
        entity,
        center,
        0.35,
        0.5,
        ActorEllipsoid {
            center,
            half_extents: Vec3::new(0.4, 0.9, 0.4),
            yaw: 0.0,
        },
    );
}

#[test]
fn weapon_arc_filters_angle_range_height_and_sorts_nearest_first() {
    let mut world = CollisionWorld::new();
    let attacker = Entity::from_bits(1);
    let front_near = Entity::from_bits(2);
    let front_mid = Entity::from_bits(3);
    let side_edge = Entity::from_bits(4);
    let behind = Entity::from_bits(5);
    let too_far = Entity::from_bits(6);
    let above = Entity::from_bits(7);

    register_actor(&mut world, front_near, Vec3::new(0.0, 0.0, -1.5));
    register_actor(&mut world, front_mid, Vec3::new(0.8, 0.0, -3.0));
    // 44 degrees right of forward: inside an 90 degree total (45 half-angle) arc.
    register_actor(&mut world, side_edge, Vec3::new(2.0, 0.0, -2.0));
    register_actor(&mut world, behind, Vec3::new(0.0, 0.0, 2.5));
    register_actor(&mut world, too_far, Vec3::new(0.0, 0.0, -6.0));
    // Actor center will be 4+ m above arc origin.
    register_actor(&mut world, above, Vec3::new(0.0, 4.5, -1.0));

    let mut arc = WeaponArc::new(Vec3::new(0.0, 1.0, 0.0), Vec3::NEG_Z, 4.0, 90.0);
    arc.exclude = Some(attacker);
    let mut hits = Vec::new();
    query_weapon_arc(&world, &arc, &mut hits);

    let ids: Vec<Entity> = hits.iter().map(|h| h.entity).collect();
    assert_eq!(ids, vec![front_near, side_edge, front_mid]);
    assert!(hits[1].angle_degrees > 40.0 && hits[1].angle_degrees <= 45.1);
    assert!(hits.windows(2).all(|w| w[0].distance <= w[1].distance));

    // Narrow 30-degree cone drops the 45-degree side target.
    arc.arc_degrees = 30.0;
    query_weapon_arc(&world, &arc, &mut hits);
    assert_eq!(
        hits.iter().map(|h| h.entity).collect::<Vec<_>>(),
        vec![front_near, front_mid]
    );

    // Even if attacker collider is registered, `exclude` keeps self out.
    register_actor(&mut world, attacker, Vec3::ZERO);
    arc.exclude = Some(attacker);
    arc.arc_degrees = 360.0;
    query_weapon_arc(&world, &arc, &mut hits);
    assert!(!hits.iter().any(|h| h.entity == attacker));
}
