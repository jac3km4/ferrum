#![allow(clippy::unwrap_used, clippy::expect_used)]

use ferrum_assets::decode_zen;
use ferrum_core::GameVersion;
use ferrum_world::{BspIndex, FreePointRegistry, PathScratch, SectorTable, WayNet};

#[test]
#[ignore = "requires local Gothic data in target/Gothic"]
fn corpus_build_world_zen_waynet_bsp_and_run_astar() {
    let vfs = ferrum_testkit::shared_gothic_vfs().unwrap();
    let world_bytes = vfs.read_by_basename("WORLD.ZEN").unwrap();
    let world = decode_zen(&world_bytes, GameVersion::Gothic1).unwrap();

    let sectors = SectorTable::from_bsp_sectors(&world.sectors);
    assert!(!sectors.is_empty());

    let bsp = BspIndex::from_world(world.bsp_nodes, &world.sectors);
    assert!(!bsp.nodes.is_empty());

    let waynet = WayNet::from_world_data(&world.waypoints, &world.way_edges);
    assert!(waynet.len() > 1000);

    let free_points = FreePointRegistry::from_world_vobs(&world.root_vobs);
    assert!(
        free_points.len() > 100,
        "expected >100 FreePoints in WORLD.ZEN"
    );

    // Pick two connected waypoints (start of Colony -> Old Camp) and solve A*.
    let start = waynet
        .find_by_name("WP_INTRO_FALL")
        .unwrap_or_else(|| waynet.nodes()[0].id);
    let goal = waynet
        .find_by_name("OCR_MAINGATE_INSIDE")
        .unwrap_or_else(|| waynet.neighbors(start).first().copied().unwrap());
    let mut scratch = PathScratch::default();
    let mut path = Vec::new();
    assert!(
        waynet.find_path(start, goal, &mut scratch, &mut path),
        "expected valid A* path across Colony WayNet"
    );
    assert!(path.len() >= 2);
}
