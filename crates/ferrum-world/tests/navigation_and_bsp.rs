#![allow(clippy::unwrap_used, clippy::expect_used)]

use bevy_ecs::prelude::Entity;
use compact_str::CompactString;
use ferrum_assets::{BspNode, BspSector, WayEdgeData, WayNodeData, parse_sector_name};
use ferrum_core::{FreePointId, SectorId, WaypointId, WorldAabb, WorldPlane};
use ferrum_world::{BspIndex, FreePoint, FreePointRegistry, PathScratch, SectorTable, WayNet};
use glam::Vec3;

#[test]
fn bsp_index_classifies_points_into_rooms_and_outdoors() {
    // Root splits X = 0: front (+X) is leaf 1 (OC_HUT), back (-X) is leaf 2 (outdoor / None).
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
                max: Vec3::new(10.0, 5.0, 5.0),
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
    let sectors = vec![BspSector {
        id: SectorId(0),
        name: CompactString::new("OC_HUT"),
        node_indices: vec![1],
        portal_polygon_indices: vec![],
    }];

    let table = SectorTable::from_bsp_sectors(&sectors);
    assert_eq!(table.lookup("oc_hut"), Some(SectorId(0)));
    assert_eq!(table.name_of(SectorId(0)), Some("OC_HUT"));
    assert_eq!(parse_sector_name("P:OC_HUT_OUTSIDE").as_deref(), Some("OC"));

    let bsp = BspIndex::from_world(nodes, &sectors);
    assert_eq!(bsp.sector_at(Vec3::new(5.0, 2.0, 0.0)), Some(SectorId(0)));
    assert_eq!(bsp.sector_at(Vec3::new(-5.0, 2.0, 0.0)), None);
    assert_eq!(bsp.sector_at(Vec3::new(50.0, 2.0, 0.0)), None);
}

#[test]
fn waynet_astar_finds_shortest_path_and_handles_disconnected_nodes() {
    let nodes = vec![
        WayNodeData {
            name: CompactString::new("WP_A"),
            position: Vec3::new(0.0, 0.0, 0.0),
            direction: Vec3::Z,
            under_water: false,
            free_point: false,
        },
        WayNodeData {
            name: CompactString::new("WP_B_DETOUR"),
            position: Vec3::new(5.0, 0.0, 10.0),
            direction: Vec3::Z,
            under_water: false,
            free_point: false,
        },
        WayNodeData {
            name: CompactString::new("WP_C_SHORT"),
            position: Vec3::new(5.0, 0.0, 0.0),
            direction: Vec3::Z,
            under_water: false,
            free_point: false,
        },
        WayNodeData {
            name: CompactString::new("WP_D"),
            position: Vec3::new(10.0, 0.0, 0.0),
            direction: Vec3::Z,
            under_water: false,
            free_point: false,
        },
        WayNodeData {
            name: CompactString::new("WP_ISLAND"),
            position: Vec3::new(100.0, 0.0, 0.0),
            direction: Vec3::Z,
            under_water: false,
            free_point: true,
        },
    ];
    let edges = vec![
        WayEdgeData { from: 0, to: 1 },
        WayEdgeData { from: 1, to: 3 },
        WayEdgeData { from: 0, to: 2 },
        WayEdgeData { from: 2, to: 3 },
    ];

    let net = WayNet::from_world_data(&nodes, &edges);
    assert_eq!(net.find_by_name("wp_a"), Some(WaypointId(0)));
    assert_eq!(net.nearest(Vec3::new(9.5, 0.0, 0.2)), Some(WaypointId(3)));

    let mut scratch = PathScratch::default();
    let mut path = Vec::new();
    assert!(net.find_path(WaypointId(0), WaypointId(3), &mut scratch, &mut path));
    assert_eq!(path, vec![WaypointId(0), WaypointId(2), WaypointId(3)]);

    // Disconnected island returns false and empties `path`.
    assert!(!net.find_path(WaypointId(0), WaypointId(4), &mut scratch, &mut path));
    assert_eq!(path, Vec::<WaypointId>::new());
}

#[test]
fn free_point_registry_enforces_exclusive_locks_and_prefix_radius_search() {
    let mut reg = FreePointRegistry::from_points(vec![
        FreePoint {
            id: FreePointId(0),
            name: CompactString::new("FP_STAND_GUARD_01"),
            name_upper: CompactString::new("FP_STAND_GUARD_01"),
            position: Vec3::new(2.0, 0.0, 0.0),
            direction: Vec3::Z,
        },
        FreePoint {
            id: FreePointId(1),
            name: CompactString::new("FP_STAND_GUARD_02"),
            name_upper: CompactString::new("FP_STAND_GUARD_02"),
            position: Vec3::new(5.0, 0.0, 0.0),
            direction: Vec3::Z,
        },
        FreePoint {
            id: FreePointId(2),
            name: CompactString::new("FP_SIT_CAMPFIRE"),
            name_upper: CompactString::new("FP_SIT_CAMPFIRE"),
            position: Vec3::new(1.0, 0.0, 0.0),
            direction: Vec3::Z,
        },
    ]);

    let npc_a = Entity::from_bits(10);
    let npc_b = Entity::from_bits(20);

    // Closest STAND point is 0 (at 2m), ignoring closer SIT point.
    assert_eq!(
        reg.find_nearest_free("STAND", Vec3::ZERO, 10.0, npc_a),
        Some(FreePointId(0))
    );
    assert!(reg.acquire(FreePointId(0), npc_a));
    assert!(!reg.acquire(FreePointId(0), npc_b));

    // npc_b automatically gets the second STAND point while npc_a holds 0.
    assert_eq!(
        reg.find_nearest_free("FP_STAND", Vec3::ZERO, 10.0, npc_b),
        Some(FreePointId(1))
    );
    // Out of radius returns None.
    assert_eq!(reg.find_nearest_free("STAND", Vec3::ZERO, 3.0, npc_b), None);

    reg.release_all_for(npc_a);
    assert_eq!(reg.holder_of(FreePointId(0)), None);
    assert_eq!(
        reg.find_nearest_free("STAND", Vec3::ZERO, 10.0, npc_b),
        Some(FreePointId(0))
    );
}
