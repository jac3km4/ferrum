#![allow(clippy::unwrap_used, clippy::expect_used)]

use bevy_ecs::prelude::{Entity, On, ResMut, Resource};
use bevy_transform::components::Transform;
use ferrum_core::{
    Actor, ActorIntent, CollisionImpact, LandingImpact, LogicalTransform, MaterialGroup,
    PrevTransform,
};
use ferrum_kinematics::{
    CollisionWorld, KinematicBody, KinematicsPlugin, MotorState, Projectile, ProjectileKind,
    TriangleMeta,
};
use ferrum_testkit::TestApp;
use glam::Vec3;
use parry3d::math::Pose;
use parry3d::shape::SharedShape;

#[derive(Resource, Default)]
struct RecordedLandings(Vec<(Entity, f32, MaterialGroup)>);

#[derive(Resource, Default)]
struct RecordedImpacts(Vec<(Entity, Option<Entity>, MaterialGroup)>);

#[test]
fn kinematics_plugin_steps_motor_triggers_landing_impact_and_interpolates() {
    let mut test = TestApp::headless();
    test.app
        .add_plugins(KinematicsPlugin::default())
        .init_resource::<RecordedLandings>();

    test.app.add_observer(
        |trigger: On<LandingImpact>, mut log: ResMut<RecordedLandings>| {
            log.0
                .push((trigger.entity, trigger.fall_height, trigger.material));
        },
    );

    // Flat stone floor at y = 0.0
    {
        let mut world = test.app.world_mut().resource_mut::<CollisionWorld>();
        world.set_landscape(
            vec![
                Vec3::new(-10.0, 0.0, -10.0),
                Vec3::new(-10.0, 0.0, 10.0),
                Vec3::new(10.0, 0.0, 10.0),
                Vec3::new(10.0, 0.0, -10.0),
            ],
            vec![[0, 1, 2], [0, 2, 3]],
            vec![
                TriangleMeta {
                    material: MaterialGroup::Stone,
                    sector: None,
                },
                TriangleMeta {
                    material: MaterialGroup::Stone,
                    sector: None,
                },
            ],
        );
    }

    let mut body = KinematicBody::humanoid();
    body.state = MotorState::InAir;
    body.fall_start_y = 4.0;
    let start_tf = Transform::from_xyz(0.0, 4.0, 0.0);

    let hero = test
        .app
        .world_mut()
        .spawn((
            Actor,
            body,
            start_tf,
            PrevTransform(start_tf),
            LogicalTransform(start_tf),
        ))
        .id();

    test.step_ticks(120);

    let logical = test.app.world().get::<LogicalTransform>(hero).unwrap().0;
    let visual = *test.app.world().get::<Transform>(hero).unwrap();
    let final_body = *test.app.world().get::<KinematicBody>(hero).unwrap();
    assert_eq!(final_body.state, MotorState::Grounded);
    assert!(logical.translation.y.abs() < 0.05);
    assert!(visual.translation.y.abs() < 0.05);

    let landings = &test.app.world().resource::<RecordedLandings>().0;
    assert_eq!(landings.len(), 1);
    assert_eq!(landings[0].0, hero);
    assert!((landings[0].1 - 4.0).abs() < 0.25);
    assert_eq!(landings[0].2, MaterialGroup::Stone);
}

#[test]
fn kinematics_plugin_registers_static_npc_actor_colliders_that_block_hero() {
    let mut test = TestApp::headless();
    test.app.add_plugins(KinematicsPlugin::default());
    {
        let mut world = test.app.world_mut().resource_mut::<CollisionWorld>();
        world.set_landscape(
            vec![
                Vec3::new(-10.0, 0.0, -10.0),
                Vec3::new(-10.0, 0.0, 10.0),
                Vec3::new(10.0, 0.0, 10.0),
                Vec3::new(10.0, 0.0, -10.0),
            ],
            vec![[0, 1, 2], [0, 2, 3]],
            vec![
                TriangleMeta {
                    material: MaterialGroup::Stone,
                    sector: None,
                },
                TriangleMeta {
                    material: MaterialGroup::Stone,
                    sector: None,
                },
            ],
        );
    }

    // Static NPC/monster actor at x=1.0 (no KinematicBody).
    let npc_tf = Transform::from_xyz(1.0, 0.0, 0.0);
    test.app.world_mut().spawn((
        Actor,
        npc_tf,
        PrevTransform(npc_tf),
        LogicalTransform(npc_tf),
    ));

    // Hero motor moving into it along +X.
    let hero_tf = Transform::from_xyz(0.0, 0.0, 0.0);
    let hero = test
        .app
        .world_mut()
        .spawn((
            Actor,
            KinematicBody::humanoid(),
            ActorIntent {
                move_dir: Vec3::X,
                ..Default::default()
            },
            ferrum_core::RootMotionDelta::default(),
            hero_tf,
            PrevTransform(hero_tf),
            LogicalTransform(hero_tf),
        ))
        .id();

    test.step_ticks(60);
    let x = test
        .app
        .world()
        .get::<LogicalTransform>(hero)
        .unwrap()
        .0
        .translation
        .x;
    assert!(
        x > 0.05 && x < 0.6,
        "hero should stop against static NPC collider, got x={x}"
    );
}

#[test]
fn kinematics_plugin_steps_projectile_triggers_collision_impact_and_despawns() {
    let mut test = TestApp::headless();
    test.app
        .add_plugins(KinematicsPlugin::default())
        .init_resource::<RecordedImpacts>();

    test.app.add_observer(
        |trigger: On<CollisionImpact>, mut log: ResMut<RecordedImpacts>| {
            log.0
                .push((trigger.entity, trigger.hit_entity, trigger.material));
        },
    );

    let wall = test.app.world_mut().spawn_empty().id();
    {
        let mut world = test.app.world_mut().resource_mut::<CollisionWorld>();
        world.upsert_dynamic(
            wall,
            Pose::from_translation(Vec3::new(0.0, 1.0, 0.0)),
            SharedShape::cuboid(0.05, 2.0, 4.0),
            MaterialGroup::Metal,
        );
    }

    let owner = test.app.world_mut().spawn_empty().id();
    let start_tf = Transform::from_xyz(-3.0, 1.0, 0.0);
    let arrow = test
        .app
        .world_mut()
        .spawn((
            Projectile {
                owner,
                kind: ProjectileKind::Arrow,
                velocity: Vec3::new(60.0, 0.0, 0.0),
                gravity: 0.0,
                lifetime_secs: 2.0,
            },
            start_tf,
            PrevTransform(start_tf),
            LogicalTransform(start_tf),
        ))
        .id();

    test.step_ticks(15);

    let impacts = &test.app.world().resource::<RecordedImpacts>().0;
    assert_eq!(impacts.len(), 1);
    assert_eq!(impacts[0].0, arrow);
    assert_eq!(impacts[0].1, Some(wall));
    assert_eq!(impacts[0].2, MaterialGroup::Metal);
    assert!(test.app.world().get_entity(arrow).is_err());
}

#[test]
fn stationary_grounded_actor_sleeps_without_collision_sweeps() {
    let mut test = TestApp::headless();
    test.app.add_plugins(KinematicsPlugin::default());
    let tf = Transform::from_xyz(0.0, 0.0, 0.0);
    let mut body = KinematicBody::humanoid();
    body.state = MotorState::Grounded;
    let actor = test
        .app
        .world_mut()
        .spawn((
            Actor,
            body,
            ActorIntent::default(),
            ferrum_core::RootMotionDelta::default(),
            tf,
            PrevTransform(tf),
            LogicalTransform(tf),
        ))
        .id();
    // No landscape collision is loaded; a sweeping motor would drop out of Grounded.
    test.step_ticks(10);
    let body = test.app.world().get::<KinematicBody>(actor).unwrap();
    assert_eq!(body.state, MotorState::Grounded);
}
