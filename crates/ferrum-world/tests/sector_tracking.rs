#![allow(clippy::unwrap_used, clippy::expect_used)]

use bevy_ecs::prelude::{Entity, On, ResMut, Resource};
use bevy_ecs::relationship::RelationshipTarget;
use bevy_transform::components::Transform;
use compact_str::CompactString;
use ferrum_assets::{BspNode, BspSector};
use ferrum_core::{
    Actor, InSector, LogicalTransform, SectorChanged, SectorId, SectorOccupants, WorldAabb,
    WorldPlane,
};
use ferrum_testkit::TestApp;
use ferrum_world::{BspIndex, SectorEntities, SectorTable, WorldPlugin};
use glam::Vec3;

#[derive(Resource, Default)]
struct RecordedSectorChanges(Vec<(Entity, Option<SectorId>, Option<SectorId>)>);

fn build_two_room_bsp() -> (SectorTable, BspIndex) {
    // Split plane at x = 0: front (x >= 0) = HUT_A (SectorId 0), back (x < 0) = HUT_B (SectorId 1)
    let nodes = vec![
        BspNode {
            plane: WorldPlane {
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
        BspNode {
            plane: WorldPlane::default(),
            bounds: WorldAabb {
                min: Vec3::new(0.0, 0.0, -5.0),
                max: Vec3::new(8.0, 4.0, 5.0),
            },
            front: -1,
            back: -1,
            parent: 0,
            polygon_start: 0,
            polygon_count: 0,
        },
        BspNode {
            plane: WorldPlane::default(),
            bounds: WorldAabb {
                min: Vec3::new(-8.0, 0.0, -5.0),
                max: Vec3::new(0.0, 4.0, 5.0),
            },
            front: -1,
            back: -1,
            parent: 0,
            polygon_start: 0,
            polygon_count: 0,
        },
    ];

    let sectors = vec![
        BspSector {
            id: SectorId(0),
            name: CompactString::new("OLD_CAMP_HUT_A"),
            node_indices: vec![1],
            portal_polygon_indices: vec![],
        },
        BspSector {
            id: SectorId(1),
            name: CompactString::new("OLD_CAMP_HUT_B"),
            node_indices: vec![2],
            portal_polygon_indices: vec![],
        },
    ];

    let table = SectorTable::from_bsp_sectors(&sectors);
    let index = BspIndex::from_world(nodes, &sectors);
    (table, index)
}

#[test]
fn world_plugin_tracks_in_sector_relationship_and_triggers_sector_changed() {
    let mut test = TestApp::headless();
    test.app
        .add_plugins(WorldPlugin)
        .init_resource::<RecordedSectorChanges>();

    test.app.add_observer(
        |trigger: On<SectorChanged>, mut log: ResMut<RecordedSectorChanges>| {
            log.0.push((trigger.entity, trigger.from, trigger.to));
        },
    );

    let (table, index) = build_two_room_bsp();
    test.app.insert_resource(table);
    test.app.insert_resource(index);

    // Spawn actor inside HUT_A (x = +3.0)
    let hero = test
        .app
        .world_mut()
        .spawn((
            Actor,
            Transform::from_xyz(3.0, 1.0, 0.0),
            LogicalTransform(Transform::from_xyz(3.0, 1.0, 0.0)),
        ))
        .id();

    test.step_ticks(2);

    // Verify InSector relationship & SectorOccupants reverse index
    let hut_a_entity = test
        .app
        .world()
        .resource::<SectorEntities>()
        .entity_of(SectorId(0))
        .expect("HUT_A entity must be spawned");
    assert_eq!(
        test.app.world().get::<InSector>(hero),
        Some(&InSector(hut_a_entity))
    );
    let occupants = test
        .app
        .world()
        .get::<SectorOccupants>(hut_a_entity)
        .unwrap();
    assert!(occupants.iter().any(|e| e == hero));

    // Move hero into HUT_B (x = -3.0)
    test.app
        .world_mut()
        .get_mut::<LogicalTransform>(hero)
        .unwrap()
        .0
        .translation = Vec3::new(-3.0, 1.0, 0.0);
    test.step_ticks(2);

    // Move hero outdoors (x = 50.0)
    test.app
        .world_mut()
        .get_mut::<LogicalTransform>(hero)
        .unwrap()
        .0
        .translation = Vec3::new(50.0, 1.0, 0.0);
    test.step_ticks(2);

    assert!(test.app.world().get::<InSector>(hero).is_none());

    let log = &test.app.world().resource::<RecordedSectorChanges>().0;
    assert_eq!(
        log.as_slice(),
        &[
            (hero, None, Some(SectorId(0))),
            (hero, Some(SectorId(0)), Some(SectorId(1))),
            (hero, Some(SectorId(1)), None),
        ]
    );
}
