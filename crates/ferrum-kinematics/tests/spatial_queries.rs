#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::f32::consts::FRAC_PI_2;

use bevy_ecs::prelude::Entity;
use ferrum_core::{MaterialGroup, SectorId};
use ferrum_kinematics::{
    ActorEllipsoid, CollisionMask, CollisionWorld, Projectile, ProjectileKind, TriangleMeta,
    resolve_actor_overlap, resolve_actor_overlaps_broadphase, resolve_actor_overlaps_unified,
    step_projectile,
};
use glam::Vec3;
use parry3d::math::Pose;
use parry3d::shape::SharedShape;

fn quad_mesh(a: Vec3, b: Vec3, c: Vec3, d: Vec3) -> (Vec<Vec3>, Vec<[u32; 3]>) {
    (vec![a, b, c, d], vec![[0, 1, 2], [0, 2, 3]])
}

#[test]
fn collision_world_raycast_returns_o1_triangle_meta_and_layer() {
    let mut world = CollisionWorld::new();
    let (verts, idxs) = quad_mesh(
        Vec3::new(-5.0, 0.0, -5.0),
        Vec3::new(-5.0, 0.0, 5.0),
        Vec3::new(5.0, 0.0, 5.0),
        Vec3::new(5.0, 0.0, -5.0),
    );
    let meta = vec![
        TriangleMeta {
            material: MaterialGroup::Stone,
            sector: Some(SectorId(7)),
        },
        TriangleMeta {
            material: MaterialGroup::Wood,
            sector: Some(SectorId(9)),
        },
    ];
    world.set_landscape(verts, idxs, meta);

    let hit = world
        .raycast(
            Vec3::new(-1.0, 3.0, 1.0),
            Vec3::NEG_Y,
            10.0,
            CollisionMask::LANDSCAPE,
        )
        .expect("expected landscape hit");

    assert!((hit.toi - 3.0).abs() < 1e-4);
    assert!((hit.point.y).abs() < 1e-4);
    assert!(hit.normal.y > 0.99);
    assert_eq!(hit.material, MaterialGroup::Stone);
    assert_eq!(hit.sector, Some(SectorId(7)));
    assert_eq!(hit.layer, CollisionMask::LANDSCAPE);
    assert_eq!(hit.entity, None);

    // Second triangle (Wood / Sector 9)
    let hit2 = world
        .raycast(
            Vec3::new(2.0, 3.0, -2.0),
            Vec3::NEG_Y,
            10.0,
            CollisionMask::LANDSCAPE,
        )
        .expect("expected second triangle hit");
    assert_eq!(hit2.material, MaterialGroup::Wood);
    assert_eq!(hit2.sector, Some(SectorId(9)));
}

#[test]
fn collision_world_water_ray_rejects_water_above_solid_ceiling() {
    let mut world = CollisionWorld::new();
    // Water surface at y = 2.0
    let (w_verts, w_idxs) = quad_mesh(
        Vec3::new(-10.0, 2.0, -10.0),
        Vec3::new(-10.0, 2.0, 10.0),
        Vec3::new(10.0, 2.0, 10.0),
        Vec3::new(10.0, 2.0, -10.0),
    );
    world.set_water(w_verts, w_idxs);

    // Solid ceiling at y = 1.0 only over x > 0
    let (c_verts, c_idxs) = quad_mesh(
        Vec3::new(0.0, 1.0, -10.0),
        Vec3::new(10.0, 1.0, -10.0),
        Vec3::new(10.0, 1.0, 10.0),
        Vec3::new(0.0, 1.0, 10.0),
    );
    world.set_landscape(
        c_verts,
        c_idxs,
        vec![TriangleMeta::default(), TriangleMeta::default()],
    );

    // Open water (x = -3): water_ray finds surface at y = 2.0
    let open = world.water_ray(Vec3::new(-3.0, 0.0, 0.0), 5.0);
    assert!(open.is_some_and(|y| (y - 2.0).abs() < 1e-4));

    // Under ceiling (x = +3): solid ceiling at y = 1.0 blocks water at y = 2.0
    let blocked = world.water_ray(Vec3::new(3.0, 0.0, 0.0), 5.0);
    assert_eq!(blocked, None);
}

#[test]
fn collision_world_dynamic_trigger_actor_queries_and_los() {
    let mut world = CollisionWorld::new();
    let door = Entity::from_bits(10);
    let trigger = Entity::from_bits(20);
    let npc = Entity::from_bits(30);

    world.upsert_dynamic(
        door,
        Pose::from_translation(Vec3::new(0.0, 1.0, 0.0)),
        SharedShape::cuboid(0.25, 1.0, 1.0),
        MaterialGroup::Wood,
    );
    world.upsert_trigger(trigger, Vec3::new(4.0, 0.0, -1.0), Vec3::new(6.0, 2.0, 1.0));
    world.upsert_actor(
        npc,
        Vec3::new(2.0, 1.0, 0.0),
        0.35,
        0.5,
        ActorEllipsoid {
            center: Vec3::new(2.0, 1.0, 0.0),
            half_extents: Vec3::new(0.4, 0.9, 0.4),
            yaw: 0.0,
        },
    );

    // LOS blocked by dynamic door
    assert!(!world.has_los(
        Vec3::new(-2.0, 1.0, 0.0),
        Vec3::new(1.0, 1.0, 0.0),
        CollisionMask::SOLID,
    ));
    assert!(world.has_los(
        Vec3::new(-2.0, 3.0, 0.0),
        Vec3::new(1.0, 3.0, 0.0),
        CollisionMask::SOLID,
    ));

    // Sphere overlap finds door + npc near origin, not trigger at x=5
    let mut hits = Vec::new();
    world.overlap_sphere(
        Vec3::new(1.0, 1.0, 0.0),
        1.5,
        CollisionMask::DYNAMIC | CollisionMask::ACTOR | CollisionMask::TRIGGER,
        &mut hits,
    );
    assert!(hits.contains(&door));
    assert!(hits.contains(&npc));
    assert!(!hits.contains(&trigger));

    // Remove door -> LOS is now clear
    world.remove_dynamic(door);
    assert_eq!(world.dynamic_count(), 0);
    assert!(world.has_los(
        Vec3::new(-2.0, 1.0, 0.0),
        Vec3::new(1.0, 1.0, 0.0),
        CollisionMask::SOLID,
    ));
}

#[test]
fn projectile_sweep_never_tunnels_through_thin_2cm_wall() {
    let mut world = CollisionWorld::new();
    let wall = Entity::from_bits(99);
    // 2 cm thick wall at x = 0.0
    world.upsert_dynamic(
        wall,
        Pose::from_translation(Vec3::new(0.0, 1.0, 0.0)),
        SharedShape::cuboid(0.01, 2.0, 5.0),
        MaterialGroup::Stone,
    );

    let owner = Entity::from_bits(1);
    let mut pos = Vec3::new(-2.0, 1.0, 0.0);
    let mut proj = Projectile {
        owner,
        kind: ProjectileKind::Arrow,
        velocity: Vec3::new(240.0, 0.0, 0.0), // 4 m per 1/60s tick (200x wall thickness!)
        gravity: 0.0,
        lifetime_secs: 5.0,
    };

    let hit = step_projectile(&mut pos, &mut proj, &world, 1.0 / 60.0)
        .expect("high-speed arrow must hit 2cm wall without tunneling");
    assert_eq!(hit.entity, Some(wall));
    assert_eq!(hit.material, MaterialGroup::Stone);
    assert!((pos.x - (-0.01)).abs() < 1e-3);
    assert_eq!(proj.velocity, Vec3::ZERO);
}

#[test]
fn oriented_ellipsoid_respects_yaw_and_broadphase_separates_pair() {
    // Elongated ellipsoid: half_extents = (1.0, 1.0, 0.3)
    let a = ActorEllipsoid {
        center: Vec3::ZERO,
        half_extents: Vec3::new(1.0, 1.0, 0.3),
        yaw: 0.0, // long axis along X
    };
    let b = ActorEllipsoid {
        center: Vec3::new(0.0, 0.0, 0.7),
        half_extents: Vec3::new(1.0, 1.0, 0.3),
        yaw: 0.0, // short axes facing along Z: 0.3 + 0.3 = 0.6 < 0.7 -> no overlap
    };
    assert!(resolve_actor_overlap(a, b).is_none());

    // Rotate `a` by 90 deg so its long axis (1.0) aligns with Z: 1.0 + 0.3 = 1.3 > 0.7 -> overlap 0.6
    let a_rot = ActorEllipsoid {
        yaw: FRAC_PI_2,
        ..a
    };
    let push = resolve_actor_overlap(a_rot, b).expect("rotated ellipsoid must overlap");
    assert!(push.z < -0.59 && push.z > -0.61);
    assert!(push.x.abs() < 1e-4);

    // Broadphase separates symmetrically
    let e1 = Entity::from_bits(1);
    let e2 = Entity::from_bits(2);
    let mut out = Vec::new();
    resolve_actor_overlaps_broadphase(&[(e1, a_rot), (e2, b)], &mut out);
    assert_eq!(out.len(), 2);
    let d1 = out.iter().find(|(e, _)| *e == e1).unwrap().1;
    let d2 = out.iter().find(|(e, _)| *e == e2).unwrap().1;
    assert!((d1 + d2).length() < 1e-5);
    assert!((d1.z - (-0.3)).abs() < 1e-3);
}

#[test]
fn unified_ellipsoid_broadphase_applies_separation_exactly_once() {
    let a = Entity::from_bits(0xE11);
    let b = Entity::from_bits(0xE12);
    let ell = |x: f32| ActorEllipsoid {
        center: Vec3::new(x, 1.0, 0.0),
        half_extents: Vec3::new(0.5, 1.0, 0.5),
        yaw: 0.0,
    };
    // Centers 0.6 apart with combined radii 1.0 -> 0.4 penetration split 0.2 / -0.2.
    let mut out = Vec::new();
    resolve_actor_overlaps_unified(&[(a, ell(0.0)), (b, ell(0.6))], &[], &mut out);
    let da = out.iter().find(|(e, _)| *e == a).unwrap().1;
    let db = out.iter().find(|(e, _)| *e == b).unwrap().1;
    assert!((da.x + 0.2).abs() < 1e-4, "first actor push was {da:?}");
    assert!((db.x - 0.2).abs() < 1e-4, "second actor push was {db:?}");

    // Kinematic-vs-static applies the full pushout once to the kinematic actor.
    let mut out = Vec::new();
    resolve_actor_overlaps_unified(&[(a, ell(0.0))], &[(b, ell(0.6))], &mut out);
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].0, a);
    assert!((out[0].1.x + 0.4).abs() < 1e-4, "push was {:?}", out[0].1);
}
