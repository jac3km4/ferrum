#![allow(clippy::unwrap_used, clippy::expect_used)]

use ferrum_assets::{
    AlphaFunc, ArchiveEncoding, MaterialDesc, StaticMeshAsset, SubMeshData, chunk_static_mesh,
    decode_mmb, decode_mrm, decode_msh,
};
use ferrum_core::{GameVersion, MaterialGroup, WorldAabb};
use ferrum_testkit::push_chunk;
use glam::{Vec2, Vec3};

fn build_g1_material_binary(
    name: &str,
    group: u8,
    texture: &str,
    disable_collision: bool,
) -> Vec<u8> {
    let mut out = Vec::new();
    // Outer name C-string
    out.extend_from_slice(name.as_bytes());
    out.push(0);

    // Embedded BINARY zCMaterial object
    let obj_start = out.len();
    out.extend_from_slice(&0u32.to_le_bytes()); // size patched
    out.extend_from_slice(&17408u16.to_le_bytes()); // G1 material version
    out.extend_from_slice(&0u32.to_le_bytes()); // idx
    out.extend_from_slice(b"%\0");
    out.extend_from_slice(b"zCMaterial\0");

    out.extend_from_slice(name.as_bytes());
    out.push(0);
    out.push(group); // matGroup enum (u8)
    out.extend_from_slice(&[0x40, 0x80, 0xC0, 0xFF]); // color BGRA -> RGBA [0xC0, 0x80, 0x40, 0xFF]
    out.extend_from_slice(&60.0f32.to_le_bytes()); // smoothAngle
    out.extend_from_slice(texture.as_bytes());
    out.push(0);
    out.extend_from_slice(b"1 1\0"); // texScale
    out.extend_from_slice(&12.0f32.to_le_bytes()); // texAniFPS
    out.push(0); // texAniMapMode
    out.extend_from_slice(b"0.5 -0.25\0"); // texAniMapDir
    out.push(u8::from(disable_collision)); // noCollDet
    out.push(0); // noLightmap
    out.push(0); // lodDontCollapse
    out.push(0); // detailObject ""
    out.extend_from_slice(&1.0f32.to_le_bytes()); // defaultMapping.x
    out.extend_from_slice(&1.0f32.to_le_bytes()); // defaultMapping.y

    let obj_len = (out.len() - obj_start) as u32;
    out[obj_start..obj_start + 4].copy_from_slice(&obj_len.to_le_bytes());
    out
}

fn build_synthetic_msh(encoding: ArchiveEncoding) -> Vec<u8> {
    assert_eq!(encoding, ArchiveEncoding::Binary);
    let mut out = Vec::new();

    // 0xB000 MARKER (G1 version 9)
    let mut marker = Vec::new();
    marker.extend_from_slice(&9u16.to_le_bytes());
    marker.extend_from_slice(&[0u8; 16]); // Date
    marker.extend_from_slice(b"TEST_MESH\0");
    push_chunk(&mut out, 0xB000, &marker);

    // 0xB010 BBOX (0..100, 0..200, 0..300 cm -> world (0,0,-3)..(1,2,0) m)
    let mut bbox = Vec::new();
    for f in [0.0f32, 0.0, 0.0, 100.0, 200.0, 300.0] {
        bbox.extend_from_slice(&f.to_le_bytes());
    }
    push_chunk(&mut out, 0xB010, &bbox);

    // 0xB020 MATERIAL
    let mut mats =
        b"ZenGin Archive\nver 1\nzCArchiverGeneric\nBINARY\nsaveGame 0\nEND\nobjects 2\nEND\n\n"
            .to_vec();
    mats.extend_from_slice(&2u32.to_le_bytes()); // 2 materials
    mats.extend_from_slice(&build_g1_material_binary(
        "S:OC_HUT_FLOOR",
        2, // Stone
        "STONE_01.TGA",
        false,
    ));
    mats.extend_from_slice(&build_g1_material_binary(
        "LAKE_WATER",
        5, // Water
        "WATER_01.TGA",
        false,
    ));
    push_chunk(&mut out, 0xB020, &mats);

    // 0xB030 VERTICES (4 vertices forming a quad in XY plane at Z=100cm)
    let mut verts = Vec::new();
    verts.extend_from_slice(&4u32.to_le_bytes());
    for [x, y, z] in [
        [0.0f32, 0.0, 100.0],
        [100.0, 0.0, 100.0],
        [100.0, 100.0, 100.0],
        [0.0, 100.0, 100.0],
    ] {
        verts.extend_from_slice(&x.to_le_bytes());
        verts.extend_from_slice(&y.to_le_bytes());
        verts.extend_from_slice(&z.to_le_bytes());
    }
    push_chunk(&mut out, 0xB030, &verts);

    // 0xB040 FEATURES (4 features)
    let mut feats = Vec::new();
    feats.extend_from_slice(&4u32.to_le_bytes());
    for i in 0..4u32 {
        feats.extend_from_slice(&(i as f32).to_le_bytes()); // u
        feats.extend_from_slice(&0.5f32.to_le_bytes()); // v
        feats.extend_from_slice(&[0x33, 0x66, 0x99, 0xFF]); // BGRA light
        // LH outward normal (0, 0, -1) for XY quad [0, 1, 2, 3] -> (0, 0, +1) RH
        feats.extend_from_slice(&0.0f32.to_le_bytes());
        feats.extend_from_slice(&0.0f32.to_le_bytes());
        feats.extend_from_slice(&(-1.0f32).to_le_bytes());
    }
    push_chunk(&mut out, 0xB040, &feats);

    // 0xB050 POLYGONS: 1 stone quad (2 triangles) + 1 water triangle + 1 portal triangle (skipped)
    let mut polys = Vec::new();
    polys.extend_from_slice(&3u32.to_le_bytes());

    // Poly 0: stone quad (4 vertices)
    polys.extend_from_slice(&0u16.to_le_bytes()); // material 0 (stone)
    polys.extend_from_slice(&(-1i16).to_le_bytes()); // lightmap
    polys.extend_from_slice(&[0u8; 16]); // plane
    polys.push(0); // flags1
    polys.push(0); // flags2
    polys.extend_from_slice(&(-1i16).to_le_bytes()); // sector_index
    polys.push(4); // 4 vertices
    for i in 0..4u16 {
        polys.extend_from_slice(&i.to_le_bytes());
        polys.extend_from_slice(&u32::from(i).to_le_bytes());
    }

    // Poly 1: water triangle (3 vertices)
    polys.extend_from_slice(&1u16.to_le_bytes()); // material 1 (water)
    polys.extend_from_slice(&(-1i16).to_le_bytes());
    polys.extend_from_slice(&[0u8; 16]);
    polys.push(0);
    polys.push(0);
    polys.extend_from_slice(&(-1i16).to_le_bytes());
    polys.push(3);
    for i in 0..3u16 {
        polys.extend_from_slice(&i.to_le_bytes());
        polys.extend_from_slice(&u32::from(i).to_le_bytes());
    }

    // Poly 2: portal triangle (must be skipped!)
    polys.extend_from_slice(&0u16.to_le_bytes());
    polys.extend_from_slice(&(-1i16).to_le_bytes());
    polys.extend_from_slice(&[0u8; 16]);
    polys.push(1); // is_portal = 1
    polys.push(0);
    polys.extend_from_slice(&(-1i16).to_le_bytes());
    polys.push(3);
    for i in 0..3u16 {
        polys.extend_from_slice(&i.to_le_bytes());
        polys.extend_from_slice(&u32::from(i).to_le_bytes());
    }

    push_chunk(&mut out, 0xB050, &polys);
    push_chunk(&mut out, 0xB060, &[]);
    out
}

fn build_synthetic_mrm_section() -> Vec<u8> {
    let mut content = Vec::new();
    // 3 positions at offset 0 (36 bytes)
    let pos_off = 0u32;
    for [x, y, z] in [[0.0f32, 0.0, 0.0], [200.0, 0.0, 0.0], [0.0, 200.0, 0.0]] {
        content.extend_from_slice(&x.to_le_bytes());
        content.extend_from_slice(&y.to_le_bytes());
        content.extend_from_slice(&z.to_le_bytes());
    }
    // 1 triangle (6 bytes)
    let tri_off = content.len() as u32;
    for w in [0u16, 1, 2] {
        content.extend_from_slice(&w.to_le_bytes());
    }
    // 3 wedges (3 * 24 = 72 bytes)
    let wedge_off = content.len() as u32;
    for idx in 0..3u16 {
        content.extend_from_slice(&0.0f32.to_le_bytes()); // nx
        content.extend_from_slice(&0.0f32.to_le_bytes()); // ny
        content.extend_from_slice(&(-1.0f32).to_le_bytes()); // nz (LH front normal -> +Z RH)
        content.extend_from_slice(&(f32::from(idx) * 0.5).to_le_bytes()); // u
        content.extend_from_slice(&1.0f32.to_le_bytes()); // v
        content.extend_from_slice(&idx.to_le_bytes()); // pos_index
        content.extend_from_slice(&0u16.to_le_bytes()); // padding
    }

    let mut section = Vec::new();
    section.extend_from_slice(&0x0305u16.to_le_bytes()); // G1 MRM version
    section.extend_from_slice(&(content.len() as u32).to_le_bytes());
    section.extend_from_slice(&content);
    section.push(1); // submesh_count = 1
    section.extend_from_slice(&pos_off.to_le_bytes());
    section.extend_from_slice(&3u32.to_le_bytes());
    section.extend_from_slice(&0u32.to_le_bytes()); // normals_off
    section.extend_from_slice(&0u32.to_le_bytes()); // normals_count

    // SubMesh 0: 10 (offset, count) pairs
    section.extend_from_slice(&tri_off.to_le_bytes());
    section.extend_from_slice(&1u32.to_le_bytes());
    section.extend_from_slice(&wedge_off.to_le_bytes());
    section.extend_from_slice(&3u32.to_le_bytes());
    for _ in 0..8 {
        section.extend_from_slice(&0u32.to_le_bytes());
        section.extend_from_slice(&0u32.to_le_bytes());
    }

    // Embedded material archive (1 material)
    section.extend_from_slice(
        b"ZenGin Archive\nver 1\nzCArchiverGeneric\nBINARY\nsaveGame 0\nEND\nobjects 1\nEND\n\n",
    );
    section.extend_from_slice(&build_g1_material_binary(
        "SWORD_BLADE",
        1, // Metal
        "ITMW_SWORD.TGA",
        false,
    ));

    // BBox (24 bytes)
    for f in [0.0f32, 0.0, 0.0, 200.0, 200.0, 0.0] {
        section.extend_from_slice(&f.to_le_bytes());
    }

    section
}

fn build_synthetic_mrm() -> Vec<u8> {
    let mut out = Vec::new();
    push_chunk(&mut out, 0xB100, &build_synthetic_mrm_section());
    push_chunk(&mut out, 0xB1FF, &[]);
    out
}

#[test]
fn msh_decoder_converts_space_preserves_winding_and_splits_collision() {
    let bytes = build_synthetic_msh(ArchiveEncoding::Binary);
    let mesh = decode_msh(&bytes, GameVersion::Gothic1).unwrap();

    // Bounds reflected along Z and scaled cm -> m.
    assert_eq!(mesh.bounds.min, Vec3::new(0.0, 0.0, -3.0));
    assert_eq!(mesh.bounds.max, Vec3::new(1.0, 2.0, 0.0));

    // Two render submeshes (portal polygon skipped!).
    assert_eq!(mesh.submeshes.len(), 2);
    let stone = &mesh.submeshes[0];
    assert_eq!(stone.material.group, MaterialGroup::Stone);
    assert_eq!(stone.material.sector_name.as_deref(), Some("OC"));
    assert_eq!(stone.material.color, [0xC0, 0x80, 0x40, 0xFF]);
    assert_eq!(stone.material.alpha_func, AlphaFunc::Solid);
    assert_eq!(stone.indices, vec![0, 1, 2, 0, 2, 3]); // 2 triangles from quad fan
    assert_eq!(stone.positions[0], Vec3::new(0.0, 0.0, -1.0));
    assert_eq!(stone.normals[0], Vec3::new(0.0, 0.0, 1.0));

    // Geometric CCW normal must agree with decoded vertex normal.
    let p0 = stone.positions[stone.indices[0] as usize];
    let p1 = stone.positions[stone.indices[1] as usize];
    let p2 = stone.positions[stone.indices[2] as usize];
    let geo_normal = (p1 - p0).cross(p2 - p0).normalize();
    assert!(geo_normal.dot(stone.normals[0]) > 0.999);

    // Collision split cleanly into landscape (2 tris) and water (1 tri).
    assert_eq!(mesh.collision.landscape_indices.len(), 2);
    assert_eq!(mesh.collision.landscape_meta.len(), 2);
    assert_eq!(
        mesh.collision.landscape_meta[0].material,
        MaterialGroup::Stone
    );
    assert_eq!(mesh.collision.water_indices.len(), 1);
}

#[test]
fn mrm_decoder_converts_wedges_and_preserves_triangle_winding() {
    let bytes = build_synthetic_mrm();
    let mesh = decode_mrm(&bytes).unwrap();

    assert_eq!(mesh.submeshes.len(), 1);
    let sub = &mesh.submeshes[0];
    assert_eq!(sub.material.group, MaterialGroup::Metal);
    assert_eq!(sub.positions.len(), 3);
    assert_eq!(sub.positions[1], Vec3::new(2.0, 0.0, 0.0));
    // Source winding preserved: [0, 1, 2] maps directly to RH CCW under Z-reflection.
    assert_eq!(sub.indices, vec![0, 1, 2]);
    let geo_normal = (sub.positions[1] - sub.positions[0])
        .cross(sub.positions[2] - sub.positions[0])
        .normalize();
    assert!(geo_normal.dot(sub.normals[0]) > 0.999);
    assert_eq!(mesh.collision.landscape_indices.len(), 1);
    let tri = mesh.collision.landscape_indices[0];
    assert_eq!(
        mesh.collision.landscape_vertices[tri[0] as usize],
        Vec3::new(0.0, 0.0, 0.0)
    );
    assert_eq!(
        mesh.collision.landscape_vertices[tri[1] as usize],
        Vec3::new(2.0, 0.0, 0.0)
    );
    assert_eq!(
        mesh.collision.landscape_vertices[tri[2] as usize],
        Vec3::new(0.0, 2.0, 0.0)
    );
}

#[test]
fn msh_and_mrm_truncation_fuzz_rejects_every_prefix() {
    let msh = build_synthetic_msh(ArchiveEncoding::Binary);
    assert!(decode_msh(&msh, GameVersion::Gothic1).is_ok());
    for len in ferrum_testkit::truncation_lengths(msh.len()) {
        assert!(
            decode_msh(&msh[..len], GameVersion::Gothic1).is_err(),
            "expected error on truncated MSH prefix {len}/{}",
            msh.len()
        );
    }

    let mrm = build_synthetic_mrm();
    assert!(decode_mrm(&mrm).is_ok());
    for len in ferrum_testkit::truncation_lengths(mrm.len()) {
        assert!(
            decode_mrm(&mrm[..len]).is_err(),
            "expected error on truncated MRM prefix {len}/{}",
            mrm.len()
        );
    }
}

#[test]
fn chunk_static_mesh_preserves_triangles_and_attributes_per_chunk() {
    let mesh = StaticMeshAsset {
        bounds: WorldAabb::default(),
        submeshes: vec![SubMeshData {
            material: MaterialDesc {
                group: MaterialGroup::Stone,
                ..MaterialDesc::default()
            },
            positions: vec![
                Vec3::new(0.0, 0.0, 0.0),
                Vec3::new(1.0, 0.0, 0.0),
                Vec3::new(0.0, 1.0, 0.0),
                Vec3::new(100.0, 0.0, 0.0),
                Vec3::new(101.0, 0.0, 0.0),
                Vec3::new(100.0, 1.0, 0.0),
            ],
            normals: vec![Vec3::Z; 6],
            uvs: vec![Vec2::ZERO; 6],
            colors: vec![[1.0; 4]; 6],
            indices: vec![0, 1, 2, 3, 4, 5],
        }],
        collision: ferrum_assets::CollisionMeshData::default(),
    };
    let chunks = chunk_static_mesh(&mesh, 64.0);
    assert_eq!(
        chunks.len(),
        2,
        "distant triangles must land in separate chunks"
    );
    let triangle_count: usize = chunks.iter().map(|c| c.submesh.indices.len() / 3).sum();
    assert_eq!(triangle_count, 2);
    for chunk in &chunks {
        let sub = &chunk.submesh;
        assert_eq!(sub.indices.len(), 3);
        assert_eq!(sub.positions.len(), 3);
        assert_eq!(sub.normals.len(), 3);
        assert_eq!(sub.uvs.len(), 3);
        assert_eq!(sub.colors.len(), 3);
        assert_eq!(sub.material.group, MaterialGroup::Stone);
        assert!(
            sub.indices
                .iter()
                .all(|&i| (i as usize) < sub.positions.len())
        );
        let world_x = chunk.center.x + sub.positions[0].x;
        assert!((world_x - 0.0).abs() < 1e-4 || (world_x - 100.0).abs() < 1e-4);
    }
}

#[test]
fn mmb_decoder_parses_synthetic_proto_and_morph_with_truncation_fuzz() {
    let mut header = Vec::new();
    header.extend_from_slice(&1u32.to_le_bytes());
    header.extend_from_slice(b"TEST_MMB\0");
    let mut base = Vec::new();
    push_chunk(&mut base, 0xE020, &header);
    push_chunk(&mut base, 0xB100, &build_synthetic_mrm_section());

    let decoded = decode_mmb(&base).unwrap();
    assert_eq!(decoded.name.as_str(), "TEST_MMB");
    assert_eq!(decoded.base_mesh.submeshes.len(), 1);
    assert_eq!(decoded.morph_positions.len(), 3);
    assert_eq!(decoded.submesh_pos_indices.len(), 1);
    for len in ferrum_testkit::truncation_lengths(base.len()) {
        assert!(
            decode_mmb(&base[..len]).is_err(),
            "expected error on truncated MMB prefix {len}/{}",
            base.len()
        );
    }

    let mut morph = Vec::new();
    for [x, y, z] in [[0.0f32, 100.0, 50.0], [0.0, 0.0, 0.0], [0.0, 0.0, 0.0]] {
        morph.extend_from_slice(&x.to_le_bytes());
        morph.extend_from_slice(&y.to_le_bytes());
        morph.extend_from_slice(&z.to_le_bytes());
    }
    let mut with_morph = base.clone();
    push_chunk(&mut with_morph, 0xB1FF, &morph);
    let decoded = decode_mmb(&with_morph).unwrap();
    assert_eq!(decoded.morph_positions[0], Vec3::new(0.0, 1.0, -0.5));
    for len in ferrum_testkit::truncation_lengths(with_morph.len()) {
        let accepted_boundary = len == base.len();
        let result = decode_mmb(&with_morph[..len]);
        assert_eq!(
            result.is_ok(),
            accepted_boundary,
            "unexpected truncation result at {len}/{}",
            with_morph.len()
        );
    }
}
