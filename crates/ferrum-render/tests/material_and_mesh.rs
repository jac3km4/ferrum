#![allow(clippy::unwrap_used, clippy::expect_used)]

use bevy_asset::Handle;
use bevy_color::Alpha;
use bevy_image::Image;
use bevy_material::AlphaMode;
use bevy_mesh::Mesh;
use bevy_shader::{Shader, ShaderImport};
use compact_str::CompactString;
use ferrum_assets::{AlphaFunc, BoneData, MaterialDesc, SkeletonAsset, SkinInfluence, SubMeshData};
use ferrum_core::MaterialGroup;
use ferrum_render::{
    RenderEnhancements, build_surface_material, build_water_material, discover_animated_tex_frames,
    is_foliage_material, map_alpha_mode, resolve_compiled_tex_name, skeleton_inverse_bindposes,
    submesh_to_bevy_mesh, submesh_to_skinned_bevy_mesh, surface_feature_flags, surface_fx,
    surface_mat, surface_material_flags, tune_actor_surface_material,
};
use glam::{Vec2, Vec3};

#[test]
fn submesh_converts_into_indexed_bevy_mesh_with_all_attributes() {
    let sub = SubMeshData {
        material: MaterialDesc::default(),
        positions: vec![Vec3::ZERO, Vec3::X, Vec3::Y],
        normals: vec![Vec3::Z, Vec3::Z, Vec3::Z],
        uvs: vec![Vec2::ZERO, Vec2::X, Vec2::Y],
        colors: vec![[1.0; 4]; 3],
        indices: vec![0, 1, 2],
    };

    let mesh = submesh_to_bevy_mesh(&sub);
    assert!(mesh.attribute(Mesh::ATTRIBUTE_POSITION).is_some());
    assert!(mesh.attribute(Mesh::ATTRIBUTE_NORMAL).is_some());
    assert!(mesh.attribute(Mesh::ATTRIBUTE_UV_0).is_some());
    assert!(mesh.attribute(Mesh::ATTRIBUTE_COLOR).is_some());
    assert_eq!(mesh.count_vertices(), 3);
}

#[test]
fn texture_name_resolution_and_animated_frame_discovery_work() {
    assert_eq!(
        resolve_compiled_tex_name("STONE_01.TGA").as_deref(),
        Some("STONE_01-C.TEX")
    );
    assert_eq!(
        resolve_compiled_tex_name("already-c.tex").as_deref(),
        Some("ALREADY-C.TEX")
    );
    assert_eq!(resolve_compiled_tex_name(""), None);

    let frames = discover_animated_tex_frames("FIRE_A0.TGA", |name| {
        matches!(name, "FIRE_A0-C.TEX" | "FIRE_A1-C.TEX" | "FIRE_A2-C.TEX")
    });
    assert_eq!(
        frames,
        vec![
            "FIRE_A0-C.TEX".to_string(),
            "FIRE_A1-C.TEX".to_string(),
            "FIRE_A2-C.TEX".to_string(),
        ]
    );
}

#[test]
fn material_builder_maps_alpha_funcs_and_water_pass() {
    assert_eq!(map_alpha_mode(AlphaFunc::Solid), AlphaMode::Opaque);
    assert_eq!(map_alpha_mode(AlphaFunc::AlphaTest), AlphaMode::Mask(0.5));
    assert_eq!(map_alpha_mode(AlphaFunc::Transparent), AlphaMode::Blend);
    assert_eq!(map_alpha_mode(AlphaFunc::Additive), AlphaMode::Add);
    assert_eq!(map_alpha_mode(AlphaFunc::Multiply), AlphaMode::Multiply);

    let desc = MaterialDesc {
        name: CompactString::new("LEAF_FOLIAGE"),
        group: MaterialGroup::Wood,
        color: [255, 255, 255, 255],
        alpha_func: AlphaFunc::AlphaTest,
        ..MaterialDesc::default()
    };
    let surf = build_surface_material(&desc, None);
    assert_eq!(surf.base.alpha_mode, AlphaMode::Mask(0.5));
    assert!(surf.base.double_sided);
    assert_eq!(
        surf.extension.uniforms.material_flags & surface_mat::FOLIAGE,
        surface_mat::FOLIAGE
    );

    let water = build_water_material(&desc, None);
    assert_eq!(water.base.alpha_mode, AlphaMode::Blend);
    assert!(water.base.perceptual_roughness < 0.2);
    assert!(water.base.specular_transmission > 0.0);

    // Textured solid/alpha-test materials ignore `color[3]` so G1 `color[3] == 0` stays visible.
    let g1_zero_alpha = MaterialDesc {
        name: CompactString::new("OW_DIRTDECAL"),
        alpha_func: AlphaFunc::Solid,
        color: [255, 255, 255, 0],
        ..MaterialDesc::default()
    };
    let image = Handle::<Image>::default();
    let solid = build_surface_material(&g1_zero_alpha, Some(image.clone()));
    assert_eq!(solid.base.base_color.alpha(), 1.0);
    let mut blended_desc = g1_zero_alpha;
    blended_desc.alpha_func = AlphaFunc::Transparent;
    blended_desc.color[3] = 128;
    let blended = build_surface_material(&blended_desc, Some(image));
    assert!(blended.base.base_color.alpha() < 1.0);
}

#[test]
fn embedded_wesl_shaders_parse_and_resolve_pbr_imports() {
    let surface = Shader::from_wesl(
        include_str!("../src/shaders/surface.wesl"),
        "embedded://ferrum_render/shaders/surface.wesl",
    );
    assert!(
        surface.imports.contains(&ShaderImport::Custom(
            "bevy_pbr::render::pbr_fragment::pbr_input_from_standard_material".to_string()
        )),
        "surface.wesl failed WESL parse or missing pbr_fragment import: {:?}",
        surface.imports
    );
    assert!(
        surface.imports.contains(&ShaderImport::Custom(
            "bevy_pbr::render::forward_io::VertexOutput".to_string()
        )),
        "surface.wesl missing forward_io import: {:?}",
        surface.imports
    );

    let water = Shader::from_wesl(
        include_str!("../src/shaders/water.wesl"),
        "embedded://ferrum_render/shaders/water.wesl",
    );
    assert!(
        water.imports.contains(&ShaderImport::Custom(
            "bevy_pbr::render::pbr_fragment::pbr_input_from_standard_material".to_string()
        )),
        "water.wesl failed WESL parse or missing pbr_fragment import: {:?}",
        water.imports
    );

    let water_vert = Shader::from_wesl(
        include_str!("../src/shaders/water_vert.wesl"),
        "embedded://ferrum_render/shaders/water_vert.wesl",
    );
    assert!(
        water_vert.imports.contains(&ShaderImport::Custom(
            "bevy_pbr::render::forward_io::VertexOutput".to_string()
        )),
        "water_vert.wesl failed WESL parse or missing forward_io import: {:?}",
        water_vert.imports
    );

    let surface_vert = Shader::from_wesl(
        include_str!("../src/shaders/surface_vert.wesl"),
        "embedded://ferrum_render/shaders/surface_vert.wesl",
    );
    assert!(
        surface_vert.imports.contains(&ShaderImport::Custom(
            "bevy_pbr::render::forward_io::VertexOutput".to_string()
        )),
        "surface_vert.wesl failed WESL parse or missing forward_io import: {:?}",
        surface_vert.imports
    );

    let surface_prepass_vert = Shader::from_wesl(
        include_str!("../src/shaders/surface_prepass_vert.wesl"),
        "embedded://ferrum_render/shaders/surface_prepass_vert.wesl",
    );
    assert!(
        surface_prepass_vert.imports.contains(&ShaderImport::Custom(
            "bevy_pbr::prepass::io::VertexOutput".to_string()
        )),
        "surface_prepass_vert.wesl failed WESL parse or missing prepass import: {:?}",
        surface_prepass_vert.imports
    );

    let post_process = Shader::from_wesl(
        include_str!("../src/shaders/post_process.wesl"),
        "embedded://ferrum_render/shaders/post_process.wesl",
    );
    assert_eq!(
        post_process.path,
        "embedded://ferrum_render/shaders/post_process.wesl"
    );
}

#[test]
fn foliage_classifier_and_surface_flags_cover_materials() {
    let leaf = MaterialDesc {
        name: CompactString::new("NW_TREE_LEAVES"),
        texture: CompactString::new("NW_TREE_LEAF_01.TGA"),
        group: MaterialGroup::Wood,
        alpha_func: AlphaFunc::AlphaTest,
        ..MaterialDesc::default()
    };
    assert!(is_foliage_material(&leaf));
    assert_eq!(surface_material_flags(&leaf), surface_mat::FOLIAGE);

    let grate = MaterialDesc {
        name: CompactString::new("NW_GRATE_01"),
        texture: CompactString::new("GRATE_WOOD.TGA"),
        group: MaterialGroup::Metal,
        alpha_func: AlphaFunc::AlphaTest,
        ..MaterialDesc::default()
    };
    assert!(!is_foliage_material(&grate));
    assert_eq!(
        surface_material_flags(&grate) & (surface_mat::WETTABLE | surface_mat::MICRO_RELIEF),
        surface_mat::WETTABLE | surface_mat::MICRO_RELIEF
    );

    // Actors use `Undefined`; their painted skin textures must not be turned into relief ridges.
    let actor_skin = MaterialDesc {
        name: CompactString::new("HUM_BODY_NAKED0"),
        texture: CompactString::new("HUM_BODY_NAKED_V0_C0.TGA"),
        group: MaterialGroup::Undefined,
        alpha_func: AlphaFunc::Solid,
        ..MaterialDesc::default()
    };
    assert_eq!(
        surface_material_flags(&actor_skin) & surface_mat::MICRO_RELIEF,
        0
    );
    let mut actor_material = build_surface_material(&actor_skin, None);
    actor_material.extension.uniforms.material_flags |= surface_mat::MICRO_RELIEF;
    tune_actor_surface_material(&mut actor_material, "HUM_BODY_NAKED_V0_C0.TGA");
    assert_eq!(
        actor_material.extension.uniforms.material_flags & surface_mat::MICRO_RELIEF,
        0
    );
    assert!(actor_material.base.perceptual_roughness > 0.6);
    assert!(actor_material.base.reflectance < 0.45);

    // Tree token matching is segment-based so "STREET" is not treated as foliage.
    let street = MaterialDesc {
        name: CompactString::new("STREET_SIGN"),
        texture: CompactString::new("STREET_SIGN.TGA"),
        group: MaterialGroup::Metal,
        alpha_func: AlphaFunc::AlphaTest,
        ..MaterialDesc::default()
    };
    assert!(!is_foliage_material(&street));

    let modern = RenderEnhancements::modern();
    assert_eq!(surface_feature_flags(&modern), surface_fx::ALL);
    let mut partial = RenderEnhancements::modern();
    partial.foliage_wind = false;
    partial.rain_wetness = false;
    let flags = surface_feature_flags(&partial);
    assert_eq!(flags & surface_fx::WIND, 0);
    assert_eq!(flags & surface_fx::RAIN_WETNESS, 0);
    assert_eq!(flags & surface_fx::FOLIAGE_SSS, surface_fx::FOLIAGE_SSS);
    assert_eq!(flags & surface_fx::MICRO_RELIEF, surface_fx::MICRO_RELIEF);
    partial.enabled = false;
    assert_eq!(surface_feature_flags(&partial), 0);
    assert_eq!(surface_feature_flags(&RenderEnhancements::classic()), 0);
}

#[test]
fn skinned_submesh_populates_joint_attributes_and_inverse_bindposes() {
    let sub = SubMeshData {
        material: MaterialDesc::default(),
        positions: vec![
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
        ],
        normals: vec![Vec3::Z; 3],
        uvs: vec![Vec2::ZERO, Vec2::X, Vec2::Y],
        colors: vec![[1.0, 1.0, 1.0, 1.0]; 3],
        indices: vec![0, 1, 2],
    };
    let influences = vec![
        SkinInfluence {
            joint_indices: [0, 1, 0, 0],
            joint_weights: [0.7, 0.3, 0.0, 0.0],
        };
        3
    ];
    let mesh = submesh_to_skinned_bevy_mesh(&sub, &influences);
    assert!(mesh.attribute(Mesh::ATTRIBUTE_JOINT_INDEX).is_some());
    assert!(mesh.attribute(Mesh::ATTRIBUTE_JOINT_WEIGHT).is_some());

    let skel = SkeletonAsset {
        bones: vec![
            BoneData {
                name: "BIP01".into(),
                parent: None,
                local_bind: glam::Mat4::IDENTITY,
                inverse_bind: glam::Mat4::IDENTITY,
            },
            BoneData {
                name: "BIP01 HEAD".into(),
                parent: None,
                local_bind: glam::Mat4::from_translation(Vec3::Y),
                inverse_bind: glam::Mat4::from_translation(Vec3::NEG_Y),
            },
        ],
        ..Default::default()
    };
    let inv = skeleton_inverse_bindposes(&skel);
    assert_eq!(inv.len(), 2);
}
