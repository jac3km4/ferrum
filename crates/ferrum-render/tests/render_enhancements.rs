#![allow(clippy::unwrap_used, clippy::expect_used)]

use bevy_app::{App, Update};
use bevy_asset::Assets;
use bevy_camera::Hdr;
use bevy_camera::visibility::Visibility;
use bevy_color::Color;
use bevy_core_pipeline::prepass::{
    DeferredPrepass, DepthPrepass, MotionVectorPrepass, NormalPrepass,
};
use bevy_ecs::prelude::{Entity, With};
use bevy_light::{EnvironmentMapLight, FogVolume, PointLight, VolumetricFog, VolumetricLight};
use bevy_material::OpaqueRendererMethod;
use bevy_pbr::{
    DefaultOpaqueRendererMethod, ScreenSpaceAmbientOcclusion, ScreenSpaceReflections,
    ScreenSpaceTransmission, StandardMaterial,
};
use bevy_post_process::bloom::Bloom;
use bevy_render::camera::{MipBias, TemporalJitter};
use bevy_render::view::{Msaa, Tonemapping};
use bevy_time::Time;
use bevy_transform::components::Transform;
use ferrum_assets::{AlphaFunc, MaterialDesc};
use ferrum_core::MaterialGroup;
use ferrum_render::{
    AtmosphereState, AtmosphereView, CameraFeatures, EnhancementsPreset, FerrumPostProcessSettings,
    FerrumSkyMaterial, FerrumSurfaceMaterial, FlickeringLight, MainSceneCamera, RenderEnhancements,
    SunLight, VolumetricFogVolume, build_sky_material, build_surface_material,
    cull_distant_point_lights, flicker_wave, is_warm_light_color, sync_camera_enhancements,
    sync_volumetric_fog_volume, update_dynamic_light_shadow_budget, update_environment_ibl,
    update_flickering_lights, update_post_process_settings, water_feature_flags, water_fx,
};
use glam::Vec3;

#[test]
fn presets_expose_modern_balanced_and_classic_tiers() {
    let modern = RenderEnhancements::modern();
    let balanced = RenderEnhancements::balanced();
    let classic = RenderEnhancements::classic();

    assert_eq!(modern.preset, EnhancementsPreset::Modern);
    assert!(modern.enabled);
    assert!(modern.hdr_bloom_tonemapping && modern.ssao);
    // SSR is opt-in on Modern so the default path stays on fast forward rendering.
    assert!(!modern.ssr);
    assert!(!modern.volumetric_fog);
    assert_eq!(modern.max_shadow_point_lights, 1);
    assert!(modern.water_normals && modern.water_depth_foam && modern.foliage_wind);
    assert!(modern.rain_wetness && modern.micro_relief_normals && modern.underwater_post_fx);

    assert_eq!(balanced.preset, EnhancementsPreset::Balanced);
    assert!(balanced.enabled);
    assert!(balanced.hdr_bloom_tonemapping);
    assert!(balanced.water_normals && balanced.water_depth_foam && balanced.foliage_wind);
    assert!(balanced.rain_wetness && balanced.micro_relief_normals);
    assert!(!balanced.ssao && !balanced.volumetric_fog && !balanced.ssr);
    assert!(!balanced.dynamic_torch_shadows);

    assert_eq!(classic.preset, EnhancementsPreset::Classic);
    assert!(!classic.enabled);
    assert!(!classic.has_configured_feature());
    assert!(!classic.effective().hdr_bloom_tonemapping);
    assert!(!classic.effective().water_normals);

    assert_eq!(
        EnhancementsPreset::from_name("CLASSIC"),
        Some(EnhancementsPreset::Classic)
    );
    assert_eq!(
        EnhancementsPreset::Modern.next(),
        EnhancementsPreset::Balanced
    );
    assert_eq!(
        EnhancementsPreset::Balanced.next(),
        EnhancementsPreset::Classic
    );
    assert_eq!(
        EnhancementsPreset::Classic.next(),
        EnhancementsPreset::Modern
    );

    let mut live = RenderEnhancements::modern();
    live.apply_preset(EnhancementsPreset::Classic);
    assert_eq!(live, RenderEnhancements::classic());
    assert!(live.set_named_feature("water_normals", true));
    assert!(!live.set_named_feature("not_a_feature", true));
}

#[test]
fn master_switch_gates_effective_features_but_keeps_preferences() {
    let mut enhancements = RenderEnhancements::modern();
    enhancements.rain_wetness = true;
    enhancements.ssao = true;
    enhancements.enabled = false;

    let active = enhancements.effective();
    assert!(!active.has_active_feature());
    assert!(!active.rain_wetness && !active.ssao && !active.foliage_wind);
    // Underlying preferences survive the master switch.
    assert!(enhancements.rain_wetness && enhancements.ssao);
    assert!(enhancements.has_configured_feature());

    enhancements.enabled = true;
    assert!(enhancements.has_active_feature());
    assert!(enhancements.effective().rain_wetness);
}

#[test]
fn warm_light_classification_targets_fire_colors() {
    assert!(is_warm_light_color([255, 150, 60, 255]));
    assert!(is_warm_light_color([230, 100, 40, 255]));
    assert!(is_warm_light_color([255, 220, 120, 255]));
    assert!(!is_warm_light_color([120, 180, 255, 255]));
    assert!(!is_warm_light_color([90, 255, 140, 255]));
    assert!(!is_warm_light_color([120, 120, 120, 255]));
}

#[test]
fn flicker_wave_is_deterministic_and_bounded() {
    for step in 0..200 {
        let t = step as f32 * 0.05;
        let a = flicker_wave(t, 0.7);
        let b = flicker_wave(t, 0.7);
        assert!((a - b).abs() < 1e-6);
        assert!((-1.0..=1.0).contains(&a));
        assert!(a.is_finite());
    }
}

#[test]
fn flickering_lights_modulate_and_reset_exactly() {
    let mut test = ferrum_testkit::TestApp::headless();
    let app = &mut test.app;
    app.insert_resource(RenderEnhancements::modern())
        .insert_resource(Time::<()>::default())
        .add_systems(Update, update_flickering_lights);

    let base_color = Color::srgb(1.0, 0.55, 0.25);
    let light = PointLight {
        color: base_color,
        intensity: 800.0,
        range: 12.0,
        shadow_maps_enabled: false,
        ..PointLight::default()
    };
    let base_transform = Transform::from_xyz(3.0, 1.0, -2.0);
    let flicker = FlickeringLight::from_light(&light, base_transform.translation);
    let entity = app.world_mut().spawn((light, base_transform, flicker)).id();

    app.update();

    let (intensity, range, color, translation) = {
        let entity = app.world().entity(entity);
        let light = entity.get::<PointLight>().unwrap();
        (
            light.intensity,
            light.range,
            light.color,
            entity.get::<Transform>().unwrap().translation,
        )
    };
    assert_ne!(intensity, 800.0);
    assert!((intensity - 800.0).abs() <= 800.0 * 0.14 + 1e-4);
    assert!(range > 0.0 && range.is_finite());
    assert!(color.to_srgba().red.is_finite());
    assert_ne!(translation, base_transform.translation);

    app.world_mut().resource_mut::<RenderEnhancements>().enabled = false;
    app.update();

    let entity = app.world().entity(entity);
    let light = entity.get::<PointLight>().unwrap();
    assert_eq!(light.intensity, 800.0);
    assert_eq!(light.range, 12.0);
    assert_eq!(light.color, base_color);
    assert_eq!(
        entity.get::<Transform>().unwrap().translation,
        base_transform.translation
    );
}

fn spawn_point_light(
    app: &mut App,
    position: Vec3,
    flickering: bool,
    shadow_maps_enabled: bool,
) -> Entity {
    let light = PointLight {
        color: Color::srgb(1.0, 0.55, 0.25),
        intensity: 500.0,
        range: 10.0,
        shadow_maps_enabled,
        ..PointLight::default()
    };
    let flicker = flickering.then(|| FlickeringLight::from_light(&light, position));
    let mut entity = app
        .world_mut()
        .spawn((light, Transform::from_translation(position)));
    if let Some(flicker) = flicker {
        entity.insert(flicker);
    }
    entity.id()
}

fn point_shadows(app: &App, entity: Entity) -> bool {
    app.world()
        .entity(entity)
        .get::<PointLight>()
        .unwrap()
        .shadow_maps_enabled
}

#[test]
fn dynamic_shadow_budget_selects_nearest_warm_lights_only() {
    let mut test = ferrum_testkit::TestApp::headless();
    let app = &mut test.app;
    let mut enhancements = RenderEnhancements::modern();
    enhancements.dynamic_torch_shadows = true;
    enhancements.max_shadow_point_lights = 2;
    app.insert_resource(enhancements)
        .insert_resource(AtmosphereView {
            camera_position: Vec3::ZERO,
            ..AtmosphereView::default()
        })
        .add_systems(Update, update_dynamic_light_shadow_budget);

    let near = spawn_point_light(app, Vec3::new(1.0, 0.0, 0.0), true, false);
    let mid = spawn_point_light(app, Vec3::new(0.0, 0.0, 2.0), true, false);
    let far = spawn_point_light(app, Vec3::new(40.0, 0.0, 0.0), true, false);
    let cool = spawn_point_light(app, Vec3::new(0.5, 0.0, 0.0), false, false);

    app.update();
    assert!(point_shadows(app, near));
    assert!(point_shadows(app, mid));
    assert!(!point_shadows(app, far));
    assert!(!point_shadows(app, cool));

    app.world_mut()
        .resource_mut::<RenderEnhancements>()
        .dynamic_torch_shadows = false;
    app.update();
    assert!(!point_shadows(app, near));
    assert!(!point_shadows(app, mid));
    assert!(!point_shadows(app, far));
}

#[test]
fn camera_and_sun_components_follow_enhancement_presets() {
    let mut test = ferrum_testkit::TestApp::headless();
    let app = &mut test.app;
    app.insert_resource(RenderEnhancements::modern())
        .insert_resource(DefaultOpaqueRendererMethod::forward())
        .add_systems(Update, sync_camera_enhancements);

    let camera = app
        .world_mut()
        .spawn((MainSceneCamera, Tonemapping::Linear, Msaa::Sample4))
        .id();
    let sun = app.world_mut().spawn(SunLight).id();

    app.update();
    {
        let entity = app.world().entity(camera);
        assert!(entity.contains::<Hdr>());
        assert_eq!(entity.get::<Tonemapping>(), Some(&Tonemapping::AgX));
        assert!(entity.contains::<Bloom>());
        assert!(entity.contains::<ScreenSpaceAmbientOcclusion>());
        assert!(!entity.contains::<ScreenSpaceReflections>());
        assert_eq!(entity.get::<Msaa>(), Some(&Msaa::Off));
        assert!(entity.contains::<bevy_anti_alias::taa::TemporalAntiAliasing>());
        assert!(entity.contains::<TemporalJitter>());
        assert!(entity.contains::<MipBias>());
        assert!(entity.contains::<DepthPrepass>());
        assert!(entity.contains::<NormalPrepass>());
        assert!(entity.contains::<MotionVectorPrepass>());
        assert!(!entity.contains::<DeferredPrepass>());
        assert!(entity.contains::<ScreenSpaceTransmission>());
        // Modern leaves volumetric fog opt-in; distance fog carries the atmosphere.
        assert!(!entity.contains::<VolumetricFog>());
        assert!(entity.contains::<FerrumPostProcessSettings>());
        assert!(!app.world().entity(sun).contains::<VolumetricLight>());
    }

    let modern_features = CameraFeatures::for_enhancements(&RenderEnhancements::modern());
    assert!(modern_features.taa && modern_features.depth_prepass && !modern_features.ssr);
    assert!(!modern_features.volumetric_fog && !modern_features.volumetric_light);
    assert_eq!(
        CameraFeatures::for_enhancements(&RenderEnhancements::classic()),
        CameraFeatures {
            hdr: false,
            tonemap_agx: false,
            bloom: false,
            ssao: false,
            ssr: false,
            msaa_off: false,
            taa: false,
            depth_prepass: false,
            normal_prepass: false,
            deferred_prepass: false,
            motion_vectors: false,
            transmission: false,
            volumetric_fog: false,
            environment_ibl: false,
            post_process: false,
            volumetric_light: false,
        }
    );

    app.world_mut()
        .resource_mut::<RenderEnhancements>()
        .apply_preset(EnhancementsPreset::Balanced);
    app.update();
    {
        let entity = app.world().entity(camera);
        assert!(entity.contains::<Hdr>());
        assert_eq!(entity.get::<Tonemapping>(), Some(&Tonemapping::AgX));
        assert!(entity.contains::<Bloom>());
        assert!(!entity.contains::<ScreenSpaceAmbientOcclusion>());
        assert!(!entity.contains::<ScreenSpaceReflections>());
        assert_eq!(entity.get::<Msaa>(), Some(&Msaa::Sample4));
        assert!(!entity.contains::<bevy_anti_alias::taa::TemporalAntiAliasing>());
        assert!(!entity.contains::<TemporalJitter>());
        assert!(!entity.contains::<MipBias>());
        assert!(!entity.contains::<MotionVectorPrepass>());
        assert!(!entity.contains::<NormalPrepass>());
        // Balanced keeps water depth foam, which needs the depth prepass.
        assert!(entity.contains::<DepthPrepass>());
        assert!(!entity.contains::<DeferredPrepass>());
        assert!(!entity.contains::<ScreenSpaceTransmission>());
        assert!(!entity.contains::<VolumetricFog>());
        assert!(entity.contains::<FerrumPostProcessSettings>());
        assert!(!app.world().entity(sun).contains::<VolumetricLight>());
    }

    app.world_mut()
        .resource_mut::<RenderEnhancements>()
        .apply_preset(EnhancementsPreset::Classic);
    app.update();
    {
        let entity = app.world().entity(camera);
        assert!(!entity.contains::<Hdr>());
        assert_eq!(entity.get::<Tonemapping>(), Some(&Tonemapping::Linear));
        assert!(!entity.contains::<Bloom>());
        assert!(!entity.contains::<ScreenSpaceAmbientOcclusion>());
        assert!(!entity.contains::<ScreenSpaceReflections>());
        assert_eq!(entity.get::<Msaa>(), Some(&Msaa::Sample4));
        assert!(!entity.contains::<bevy_anti_alias::taa::TemporalAntiAliasing>());
        assert!(!entity.contains::<TemporalJitter>());
        assert!(!entity.contains::<MipBias>());
        assert!(!entity.contains::<MotionVectorPrepass>());
        assert!(!entity.contains::<NormalPrepass>());
        assert!(!entity.contains::<DepthPrepass>());
        assert!(!entity.contains::<DeferredPrepass>());
        assert!(!entity.contains::<ScreenSpaceTransmission>());
        assert!(!entity.contains::<VolumetricFog>());
        assert!(!entity.contains::<FerrumPostProcessSettings>());
        assert!(!app.world().entity(sun).contains::<VolumetricLight>());
    }
}

#[test]
fn water_feature_flags_follow_enhancements_and_master_switch() {
    let modern = RenderEnhancements::modern();
    assert_eq!(water_feature_flags(&modern), water_fx::ALL);

    let mut partial = RenderEnhancements::modern();
    partial.water_depth_foam = false;
    partial.water_vertex_waves = false;
    let flags = water_feature_flags(&partial);
    assert_eq!(flags & water_fx::NORMALS, water_fx::NORMALS);
    assert_eq!(flags & water_fx::DEPTH_FOAM, 0);
    assert_eq!(
        flags & water_fx::REFRACTION_CAUSTICS,
        water_fx::REFRACTION_CAUSTICS
    );
    assert_eq!(flags & water_fx::SKY_REFLECTION, water_fx::SKY_REFLECTION);
    assert_eq!(flags & water_fx::VERTEX_WAVES, 0);

    partial.enabled = false;
    assert_eq!(water_feature_flags(&partial), 0);
    assert_eq!(water_feature_flags(&RenderEnhancements::classic()), 0);
}

#[test]
fn environment_ibl_intensity_tracks_atmosphere_ambient() {
    let mut test = ferrum_testkit::TestApp::headless();
    let app = &mut test.app;
    let state = AtmosphereState {
        ambient_brightness: 500.0,
        ..AtmosphereState::default()
    };
    app.insert_resource(state)
        .add_systems(Update, update_environment_ibl);

    let camera = app
        .world_mut()
        .spawn((
            MainSceneCamera,
            EnvironmentMapLight {
                intensity: 0.0,
                ..EnvironmentMapLight::default()
            },
        ))
        .id();

    app.update();
    let intensity = app
        .world()
        .entity(camera)
        .get::<EnvironmentMapLight>()
        .unwrap()
        .intensity;
    assert!((intensity - 425.0).abs() < 0.01);
}

#[test]
fn volumetric_fog_volume_follows_camera_and_toggles_visibility() {
    let mut test = ferrum_testkit::TestApp::headless();
    let app = &mut test.app;
    let mut enhancements = RenderEnhancements::modern();
    enhancements.volumetric_fog = true;
    app.insert_resource(enhancements)
        .insert_resource(AtmosphereState::default())
        .add_systems(Update, sync_volumetric_fog_volume);

    let camera_position = Vec3::new(4.0, 2.0, -3.0);
    app.world_mut().spawn((
        MainSceneCamera,
        Transform::from_translation(camera_position),
    ));

    app.update();
    let (visibility, translation, density) = {
        let world = app.world_mut();
        let mut query = world
            .query_filtered::<(&Visibility, &Transform, &FogVolume), With<VolumetricFogVolume>>();
        let (visibility, transform, fog) = query.iter(world).next().unwrap();
        (*visibility, transform.translation, fog.density_factor)
    };
    assert_eq!(visibility, Visibility::Visible);
    assert_eq!(translation, camera_position);
    assert!(density > 0.0);

    app.world_mut()
        .resource_mut::<RenderEnhancements>()
        .volumetric_fog = false;
    app.update();
    let visibility = {
        let world = app.world_mut();
        let mut query = world.query_filtered::<&Visibility, With<VolumetricFogVolume>>();
        *query.iter(world).next().unwrap()
    };
    assert_eq!(visibility, Visibility::Hidden);
}

#[test]
fn volumetric_fog_ambient_intensity_is_always_zero() {
    let mut test = ferrum_testkit::TestApp::headless();
    let app = &mut test.app;
    let mut enhancements = RenderEnhancements::modern();
    enhancements.volumetric_fog = true;
    app.insert_resource(enhancements)
        .insert_resource(DefaultOpaqueRendererMethod::forward())
        .add_systems(Update, sync_camera_enhancements);

    let camera = app
        .world_mut()
        .spawn((MainSceneCamera, Tonemapping::Linear, Msaa::Sample4))
        .id();
    app.update();

    let fog = app
        .world()
        .entity(camera)
        .get::<VolumetricFog>()
        .expect("volumetric fog should be enabled for opt-in test");
    assert_eq!(fog.ambient_intensity, 0.0);
}

#[test]
fn post_process_settings_track_underwater_atmosphere() {
    let mut test = ferrum_testkit::TestApp::headless();
    let app = &mut test.app;
    let atmosphere = AtmosphereState {
        underwater: true,
        storm_factor: 0.8,
        ..AtmosphereState::default()
    };
    app.insert_resource(RenderEnhancements::modern())
        .insert_resource(atmosphere)
        .insert_resource(Time::<()>::default())
        .add_systems(Update, update_post_process_settings);

    let camera = app
        .world_mut()
        .spawn((MainSceneCamera, FerrumPostProcessSettings::default()))
        .id();

    app.update();
    let underwater_settings = *app
        .world()
        .entity(camera)
        .get::<FerrumPostProcessSettings>()
        .unwrap();
    assert_eq!(underwater_settings.underwater, 1.0);
    assert!(underwater_settings.distortion_strength > 0.0);
    assert!(underwater_settings.vignette_strength >= 0.3);
    assert!(underwater_settings.chromatic_aberration > 0.001);

    app.world_mut().resource_mut::<AtmosphereState>().underwater = false;
    app.world_mut()
        .resource_mut::<AtmosphereState>()
        .storm_factor = 0.0;
    app.world_mut()
        .resource_mut::<RenderEnhancements>()
        .underwater_post_fx = false;
    app.update();
    let surface_settings = *app
        .world()
        .entity(camera)
        .get::<FerrumPostProcessSettings>()
        .unwrap();
    assert_eq!(surface_settings.underwater, 0.0);
    assert_eq!(surface_settings.distortion_strength, 0.0);
    assert_eq!(surface_settings.vignette_strength, 0.0);
    assert_eq!(surface_settings.chromatic_aberration, 0.0);
}

#[test]
fn preset_switch_reprepares_materials_when_opaque_render_method_flips() {
    let mut test = ferrum_testkit::TestApp::headless();
    let app = &mut test.app;
    app.insert_resource(RenderEnhancements::modern())
        .insert_resource(DefaultOpaqueRendererMethod::forward())
        .init_resource::<Assets<FerrumSurfaceMaterial>>()
        .init_resource::<Assets<FerrumSkyMaterial>>()
        .init_resource::<Assets<StandardMaterial>>()
        .add_systems(Update, sync_camera_enhancements);

    let desc = MaterialDesc {
        name: "STONE".into(),
        group: MaterialGroup::Stone,
        alpha_func: AlphaFunc::Solid,
        ..MaterialDesc::default()
    };
    let surface = app
        .world_mut()
        .resource_mut::<Assets<FerrumSurfaceMaterial>>()
        .add(build_surface_material(&desc, None));
    let sky = app
        .world_mut()
        .resource_mut::<Assets<FerrumSkyMaterial>>()
        .add(build_sky_material());
    let standard = app
        .world_mut()
        .resource_mut::<Assets<StandardMaterial>>()
        .add(StandardMaterial::default());

    app.world_mut()
        .spawn((MainSceneCamera, Tonemapping::Linear, Msaa::Sample4));
    app.update();

    let surface_method = |app: &App| {
        app.world()
            .resource::<Assets<FerrumSurfaceMaterial>>()
            .get(&surface)
            .unwrap()
            .base
            .opaque_render_method
    };
    let sky_method = |app: &App| {
        app.world()
            .resource::<Assets<FerrumSkyMaterial>>()
            .get(&sky)
            .unwrap()
            .base
            .opaque_render_method
    };
    let standard_method = |app: &App| {
        app.world()
            .resource::<Assets<StandardMaterial>>()
            .get(&standard)
            .unwrap()
            .opaque_render_method
    };
    assert_eq!(surface_method(app), OpaqueRendererMethod::Forward);
    assert_eq!(standard_method(app), OpaqueRendererMethod::Forward);
    // The unlit sky dome is always rendered in the forward pass.
    assert_eq!(sky_method(app), OpaqueRendererMethod::Forward);

    app.world_mut()
        .resource_mut::<RenderEnhancements>()
        .set_named_feature("ssr", true);
    app.update();
    assert_eq!(surface_method(app), OpaqueRendererMethod::Deferred);
    assert_eq!(standard_method(app), OpaqueRendererMethod::Deferred);
    assert_eq!(sky_method(app), OpaqueRendererMethod::Forward);

    app.world_mut()
        .resource_mut::<RenderEnhancements>()
        .apply_preset(EnhancementsPreset::Balanced);
    app.update();
    assert_eq!(surface_method(app), OpaqueRendererMethod::Forward);
    assert_eq!(standard_method(app), OpaqueRendererMethod::Forward);
    assert_eq!(sky_method(app), OpaqueRendererMethod::Forward);
}

#[test]
fn flickering_shadow_light_preserves_range_and_never_moves() {
    let mut test = ferrum_testkit::TestApp::headless();
    let app = &mut test.app;
    app.insert_resource(RenderEnhancements::modern())
        .insert_resource(Time::<()>::default())
        .add_systems(Update, update_flickering_lights);

    let light = PointLight {
        color: Color::srgb(1.0, 0.55, 0.25),
        intensity: 800.0,
        range: 12.0,
        shadow_maps_enabled: true,
        ..PointLight::default()
    };
    let base_transform = Transform::from_xyz(3.0, 1.0, -2.0);
    let flicker = FlickeringLight::from_light(&light, base_transform.translation);
    let entity = app.world_mut().spawn((light, base_transform, flicker)).id();

    app.update();
    let entity_ref = app.world().entity(entity);
    let light = entity_ref.get::<PointLight>().unwrap();
    assert_eq!(light.range, 12.0, "shadow caster range must stay constant");
    assert_eq!(
        entity_ref.get::<Transform>().unwrap().translation,
        base_transform.translation,
        "shadow caster must not translate while flickering"
    );
}

#[test]
fn distant_point_lights_are_culled_and_restored_near_camera() {
    let mut test = ferrum_testkit::TestApp::headless();
    let app = &mut test.app;
    app.insert_resource(AtmosphereView::default())
        .add_systems(Update, cull_distant_point_lights);

    let near = app
        .world_mut()
        .spawn((
            PointLight {
                range: 10.0,
                intensity: 500.0,
                ..PointLight::default()
            },
            Transform::from_xyz(2.0, 0.0, 0.0),
        ))
        .id();
    let far = app
        .world_mut()
        .spawn((
            PointLight {
                range: 10.0,
                intensity: 500.0,
                ..PointLight::default()
            },
            Transform::from_xyz(120.0, 0.0, 0.0),
        ))
        .id();

    app.update();
    assert_ne!(
        app.world().entity(near).get::<Visibility>(),
        Some(&Visibility::Hidden)
    );
    assert_eq!(
        app.world().entity(far).get::<Visibility>(),
        Some(&Visibility::Hidden)
    );

    app.world_mut()
        .resource_mut::<AtmosphereView>()
        .camera_position = Vec3::new(120.0, 0.0, 0.0);
    app.update();
    assert_eq!(
        app.world().entity(near).get::<Visibility>(),
        Some(&Visibility::Hidden)
    );
    assert_ne!(
        app.world().entity(far).get::<Visibility>(),
        Some(&Visibility::Hidden)
    );
}

#[test]
fn flickering_light_far_from_camera_stays_at_rest() {
    let mut test = ferrum_testkit::TestApp::headless();
    let app = &mut test.app;
    app.insert_resource(RenderEnhancements::modern())
        .insert_resource(AtmosphereView::default())
        .insert_resource(Time::<()>::default())
        .add_systems(Update, update_flickering_lights);

    let light = PointLight {
        color: Color::srgb(1.0, 0.55, 0.25),
        intensity: 800.0,
        range: 12.0,
        shadow_maps_enabled: false,
        ..PointLight::default()
    };
    let position = Vec3::new(200.0, 0.0, 0.0);
    let flicker = FlickeringLight::from_light(&light, position);
    let entity = app
        .world_mut()
        .spawn((light, Transform::from_translation(position), flicker))
        .id();

    app.update();
    let entity_ref = app.world().entity(entity);
    assert_eq!(entity_ref.get::<PointLight>().unwrap().intensity, 800.0);
    assert_eq!(entity_ref.get::<PointLight>().unwrap().range, 12.0);
    assert_eq!(entity_ref.get::<Transform>().unwrap().translation, position);
}
