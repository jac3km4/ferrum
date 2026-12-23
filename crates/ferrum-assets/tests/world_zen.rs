#![allow(clippy::unwrap_used, clippy::expect_used)]

use ferrum_assets::decode_zen;
use ferrum_core::{GameVersion, ObjectFlags};
use ferrum_testkit::push_chunk;
use glam::Vec3;

fn push_binary_obj(
    out: &mut Vec<u8>,
    name: &str,
    class_name: &str,
    version: u16,
    index: u32,
    body: impl FnOnce(&mut Vec<u8>),
) {
    let start = out.len();
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&version.to_le_bytes());
    out.extend_from_slice(&index.to_le_bytes());
    out.extend_from_slice(name.as_bytes());
    out.push(0);
    out.extend_from_slice(class_name.as_bytes());
    out.push(0);
    body(out);
    let len = (out.len() - start) as u32;
    out[start..start + 4].copy_from_slice(&len.to_le_bytes());
}

fn build_synthetic_g1_zen() -> Vec<u8> {
    let mut out =
        b"ZenGin Archive\nver 1\nzCArchiverGeneric\nBINARY\nsaveGame 0\nEND\nobjects 10\nEND\n\n"
            .to_vec();

    push_binary_obj(&mut out, "%", "oCWorld:zCWorld", 64513, 0, |w| {
        // 1. MeshAndBsp
        push_binary_obj(w, "MeshAndBsp", "", 0, 1, |mb| {
            mb.extend_from_slice(&0x0209_0000u32.to_le_bytes()); // G1 BSP version
            let size_pos = mb.len();
            mb.extend_from_slice(&0u32.to_le_bytes());
            let body_start = mb.len();

            // Minimal G1 MSH (1 triangle)
            let mut marker = Vec::new();
            marker.extend_from_slice(&9u16.to_le_bytes());
            marker.extend_from_slice(&[0u8; 16]);
            marker.extend_from_slice(b"WORLD_MESH\0");
            push_chunk(mb, 0xB000, &marker);

            let mut bbox = Vec::new();
            for f in [0.0f32, 0.0, 0.0, 100.0, 100.0, 100.0] {
                bbox.extend_from_slice(&f.to_le_bytes());
            }
            push_chunk(mb, 0xB010, &bbox);

            // 1 material
            let mut mats = b"ZenGin Archive\nver 1\nzCArchiverGeneric\nBINARY\nsaveGame 0\nEND\nobjects 1\nEND\n\n".to_vec();
            mats.extend_from_slice(&1u32.to_le_bytes());
            mats.extend_from_slice(b"GROUND\0");
            push_binary_obj(&mut mats, "%", "zCMaterial", 17408, 0, |m| {
                m.extend_from_slice(b"GROUND\0");
                m.push(4); // Earth
                m.extend_from_slice(&[0xFF, 0xFF, 0xFF, 0xFF]);
                m.extend_from_slice(&60.0f32.to_le_bytes());
                m.extend_from_slice(b"EARTH.TGA\0");
                m.extend_from_slice(b"1 1\0");
                m.extend_from_slice(&0.0f32.to_le_bytes());
                m.push(0);
                m.extend_from_slice(b"0 0\0");
                m.push(0);
                m.push(0);
                m.push(0);
                m.push(0);
                m.extend_from_slice(&1.0f32.to_le_bytes());
                m.extend_from_slice(&1.0f32.to_le_bytes());
            });
            push_chunk(mb, 0xB020, &mats);

            // 3 vertices
            let mut verts = Vec::new();
            verts.extend_from_slice(&3u32.to_le_bytes());
            for [x, y, z] in [[0.0f32, 0.0, 0.0], [100.0, 0.0, 0.0], [0.0, 0.0, 100.0]] {
                verts.extend_from_slice(&x.to_le_bytes());
                verts.extend_from_slice(&y.to_le_bytes());
                verts.extend_from_slice(&z.to_le_bytes());
            }
            push_chunk(mb, 0xB030, &verts);

            // 3 features
            let mut feats = Vec::new();
            feats.extend_from_slice(&3u32.to_le_bytes());
            for _ in 0..3 {
                feats.extend_from_slice(&0.0f32.to_le_bytes());
                feats.extend_from_slice(&0.0f32.to_le_bytes());
                feats.extend_from_slice(&[0xFF, 0xFF, 0xFF, 0xFF]);
                feats.extend_from_slice(&0.0f32.to_le_bytes());
                feats.extend_from_slice(&1.0f32.to_le_bytes());
                feats.extend_from_slice(&0.0f32.to_le_bytes());
            }
            push_chunk(mb, 0xB040, &feats);

            // 2 polygons; only polygon 0 is referenced by BSP leaf!
            let mut polys = Vec::new();
            polys.extend_from_slice(&2u32.to_le_bytes());
            for _ in 0..2 {
                polys.extend_from_slice(&0u16.to_le_bytes());
                polys.extend_from_slice(&(-1i16).to_le_bytes());
                polys.extend_from_slice(&[0u8; 16]);
                polys.push(0);
                polys.push(0);
                polys.extend_from_slice(&0i16.to_le_bytes());
                polys.push(3);
                for i in 0..3u16 {
                    polys.extend_from_slice(&i.to_le_bytes());
                    polys.extend_from_slice(&u32::from(i).to_le_bytes());
                }
            }
            push_chunk(mb, 0xB050, &polys);
            push_chunk(mb, 0xB060, &[]);

            // Minimal G1 BSP tree: 1 root leaf referencing polygon 0 + 1 sector
            let mut bsp_hdr = Vec::new();
            bsp_hdr.extend_from_slice(&2u16.to_le_bytes());
            bsp_hdr.extend_from_slice(&1u32.to_le_bytes());
            push_chunk(mb, 0xC000, &bsp_hdr);

            let mut bsp_polys = Vec::new();
            bsp_polys.extend_from_slice(&1u32.to_le_bytes());
            bsp_polys.extend_from_slice(&0u32.to_le_bytes()); // leaf poly = 0
            push_chunk(mb, 0xC010, &bsp_polys);

            let mut bsp_tree = Vec::new();
            bsp_tree.extend_from_slice(&1u32.to_le_bytes()); // node_count = 1 (root is leaf)
            bsp_tree.extend_from_slice(&1u32.to_le_bytes()); // leaf_count = 1
            for f in [0.0f32, 0.0, 0.0, 100.0, 100.0, 100.0] {
                bsp_tree.extend_from_slice(&f.to_le_bytes());
            }
            bsp_tree.extend_from_slice(&0u32.to_le_bytes()); // poly_start
            bsp_tree.extend_from_slice(&1u32.to_le_bytes()); // poly_count
            push_chunk(mb, 0xC040, &bsp_tree);

            let mut outdoors = Vec::new();
            outdoors.extend_from_slice(&1u32.to_le_bytes()); // 1 sector
            outdoors.extend_from_slice(b"OC_HUT\0");
            outdoors.extend_from_slice(&1u32.to_le_bytes()); // 1 node
            outdoors.extend_from_slice(&0u32.to_le_bytes()); // 0 portals
            outdoors.extend_from_slice(&0u32.to_le_bytes()); // node_idx 0
            outdoors.extend_from_slice(&0u32.to_le_bytes()); // global portals = 0
            push_chunk(mb, 0xC050, &outdoors);
            push_chunk(mb, 0xC0FF, b"B");

            let total_size = (mb.len() - body_start) as u32;
            mb[size_pos..size_pos + 4].copy_from_slice(&total_size.to_le_bytes());
        });

        // 2. VobTree with 1 packed zCVobLight + 1 oCItem
        push_binary_obj(w, "VobTree", "", 0, 2, |vt| {
            vt.extend_from_slice(&2i32.to_le_bytes()); // 2 root VOBs
            push_binary_obj(vt, "%", "zCVobLight:zCVob", 46080, 3, |v| {
                v.extend_from_slice(&1i32.to_le_bytes()); // packed = 1
                // 74-byte G1 packed dataRaw: bbox(24) + pos(12) + rot(36) + bit0(1) + bit1(1)
                for f in [-50.0f32, -50.0, -50.0, 50.0, 50.0, 50.0] {
                    v.extend_from_slice(&f.to_le_bytes());
                }
                for f in [100.0f32, 200.0, 300.0] {
                    v.extend_from_slice(&f.to_le_bytes());
                }
                // Identity 3x3 rotation
                for f in [1.0f32, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0] {
                    v.extend_from_slice(&f.to_le_bytes());
                }
                v.push(0b0010_0001); // bit0: show_visual | vob_static
                v.push(0b0000_0010); // bit1: has_vob_name only
                v.extend_from_slice(b"TORCH_01\0");
                // LightPreset fields
                v.extend_from_slice(b"TORCH_PRESET\0");
                v.push(0); // light_type
                v.extend_from_slice(&800.0f32.to_le_bytes()); // range = 800 cm -> 8.0 m
                v.extend_from_slice(&[0x40, 0xA0, 0xFF, 0xFF]); // BGRA -> RGBA [255, 160, 64, 255]
                v.extend_from_slice(&0.0f32.to_le_bytes()); // cone_angle
                v.push(1); // is_static = true
            });
            vt.extend_from_slice(&0i32.to_le_bytes()); // 0 children
            push_binary_obj(vt, "%", "oCItem:zCVob", 46080, 4, |v| {
                v.extend_from_slice(&1i32.to_le_bytes()); // packed = 1
                for f in [-10.0f32, -10.0, -10.0, 10.0, 10.0, 10.0] {
                    v.extend_from_slice(&f.to_le_bytes());
                }
                for f in [150.0f32, 0.0, 80.0] {
                    v.extend_from_slice(&f.to_le_bytes());
                }
                for f in [1.0f32, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0] {
                    v.extend_from_slice(&f.to_le_bytes());
                }
                v.push(0b0000_0001); // bit0: show_visual
                v.push(0b0000_0010); // bit1: has_vob_name
                v.extend_from_slice(b"GOLD_01\0");
                v.extend_from_slice(b"ITMI_GOLD\0");
            });
            vt.extend_from_slice(&0i32.to_le_bytes()); // 0 children
        });

        // 3. WayNet with 2 waypoints + 1 edge using § back-reference
        push_binary_obj(w, "WayNet", "", 0, 4, |wn| {
            push_binary_obj(wn, "%", "zCWayNet", 0, 5, |net| {
                net.extend_from_slice(&1i32.to_le_bytes()); // version
                net.extend_from_slice(&1i32.to_le_bytes()); // 1 free point
                push_binary_obj(net, "waypoint0", "zCWaypoint", 0, 6, |wp| {
                    wp.extend_from_slice(b"WP_START\0");
                    wp.extend_from_slice(&0i32.to_le_bytes());
                    wp.push(0); // under_water
                    for f in [100.0f32, 0.0, 200.0] {
                        wp.extend_from_slice(&f.to_le_bytes());
                    }
                    for f in [0.0f32, 0.0, 1.0] {
                        wp.extend_from_slice(&f.to_le_bytes());
                    }
                });
                net.extend_from_slice(&1i32.to_le_bytes()); // 1 edge
                // wayl0 = § reference to index 6 (WP_START), Latin-1 0xA7 byte
                let ref_start = net.len();
                net.extend_from_slice(&0u32.to_le_bytes());
                net.extend_from_slice(&0u16.to_le_bytes());
                net.extend_from_slice(&6u32.to_le_bytes());
                net.extend_from_slice(b"wayl0\0");
                net.push(0xA7);
                net.push(0);
                let ref_len = (net.len() - ref_start) as u32;
                net[ref_start..ref_start + 4].copy_from_slice(&ref_len.to_le_bytes());
                // wayr0 = new waypoint WP_END
                push_binary_obj(net, "wayr0", "zCWaypoint", 0, 7, |wp| {
                    wp.extend_from_slice(b"WP_END\0");
                    wp.extend_from_slice(&0i32.to_le_bytes());
                    wp.push(1); // under_water
                    for f in [500.0f32, 0.0, 200.0] {
                        wp.extend_from_slice(&f.to_le_bytes());
                    }
                    for f in [1.0f32, 0.0, 0.0] {
                        wp.extend_from_slice(&f.to_le_bytes());
                    }
                });
            });
        });

        // 4. EndMarker
        push_binary_obj(w, "EndMarker", "", 0, 8, |_| {});
    });

    out
}

#[test]
fn zen_decoder_parses_mesh_bsp_sectors_vob_lights_and_waynet_refs() {
    let bytes = build_synthetic_g1_zen();
    let world = decode_zen(&bytes, GameVersion::Gothic1).unwrap();

    assert_eq!(world.version, GameVersion::Gothic1);
    assert_eq!(world.bsp_nodes.len(), 1);
    assert_eq!(world.sectors.len(), 1);
    assert_eq!(world.sectors[0].name.as_str(), "OC_HUT");

    // Only polygon 0 was in BSP leaf -> 1 triangle (3 indices), not 2!
    assert_eq!(world.mesh.submeshes.len(), 1);
    assert_eq!(world.mesh.submeshes[0].indices.len(), 3);

    // VOB light decoded with cm -> m conversion and BGRA -> RGBA normalization.
    assert_eq!(world.root_vobs.len(), 2);
    let torch = &world.root_vobs[0];
    assert_eq!(torch.name.as_str(), "TORCH_01");
    assert_eq!(torch.transform.translation, Vec3::new(1.0, 2.0, -3.0));
    assert!(
        torch
            .flags
            .contains(ObjectFlags::SHOW_VISUAL | ObjectFlags::STATIC_OBJECT)
    );
    let light = torch.light.expect("expected VobLightData");
    assert!((light.range_meters - 8.0).abs() < 1e-5);
    assert_eq!(light.color, [0xFF, 0xA0, 0x40, 0xFF]);

    let item = &world.root_vobs[1];
    assert_eq!(item.class_name.as_str(), "oCItem:zCVob");
    assert_eq!(item.item_instance.as_deref(), Some("ITMI_GOLD"));
    assert!(item.flags.contains(ObjectFlags::SHOW_VISUAL));

    // WayNet resolved `§` reference back to WP_START!
    assert_eq!(world.waypoints.len(), 2);
    assert_eq!(world.waypoints[0].name.as_str(), "WP_START");
    assert_eq!(world.waypoints[0].position, Vec3::new(1.0, 0.0, -2.0));
    assert_eq!(world.waypoints[1].name.as_str(), "WP_END");
    assert!(world.waypoints[1].under_water);
    assert_eq!(world.way_edges.len(), 1);
    assert_eq!(world.way_edges[0].from, 0);
    assert_eq!(world.way_edges[0].to, 1);
}

#[test]
fn non_interactive_ocmob_class_does_not_spawn_interactive_object() {
    assert!(!ferrum_assets::is_interactive_mobsi_class("oCMob"));
    assert!(!ferrum_assets::is_interactive_mobsi_class("oCMobLockable"));
    assert!(ferrum_assets::is_interactive_mobsi_class("oCMobContainer"));
    assert!(ferrum_assets::is_interactive_mobsi_class("oCMobLadder"));
    assert!(ferrum_assets::is_interactive_mobsi_class("oCMobBed"));
}

#[test]
fn zen_decoder_truncation_fuzz_rejects_every_prefix() {
    let valid = build_synthetic_g1_zen();
    assert!(decode_zen(&valid, GameVersion::Gothic1).is_ok());

    for len in ferrum_testkit::truncation_lengths(valid.len()) {
        assert!(
            decode_zen(&valid[..len], GameVersion::Gothic1).is_err(),
            "expected error on truncated ZEN prefix {len}/{}",
            valid.len()
        );
    }
}
