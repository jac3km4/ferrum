#![allow(clippy::unwrap_used, clippy::expect_used)]

use bevy_app::Update;
use bevy_light::DirectionalLight;
use bevy_transform::components::Transform;
use ferrum_core::WorldAabb;
use ferrum_render::{
    AtmosphereState, CameraMode, CameraPreset, CameraPresetTable, FogZoneSample, OrbitCamera,
    RenderEnhancements, SunLight, WeatherKind, apply_atmosphere_to_scene, build_sky_material,
    compute_mode_camera_transform, evaluate_day_night, lightning_flash_at, resolve_fog_zone,
    sky_feature_flags, sky_fx, sun_light_rotation, weather_sample,
};
use glam::{Quat, Vec3};

#[test]
fn day_night_cycle_covers_full_24h_with_distinct_noon_midnight_and_twilight() {
    let midnight = evaluate_day_night(0.0);
    let noon = evaluate_day_night(13.15 * 3600.0);
    let evening = evaluate_day_night(19.0 * 3600.0);
    let wrapped = evaluate_day_night(24.0 * 3600.0 + 10.0);

    assert!(noon.sun_elevation_rad > 0.7);
    assert!(noon.day_factor > 0.95);
    // Calibrated for Bevy's default EV100 ~9.7 exposure so noon sun does not blow out.
    assert!((12_000.0..=20_000.0).contains(&noon.sun_illuminance));
    assert!(noon.ambient_brightness > 800.0 && noon.ambient_brightness < 1_200.0);
    assert!(noon.sun_illuminance / noon.ambient_brightness < 25.0);
    assert!(noon.sun_direction.y > 0.7);

    assert!(midnight.sun_elevation_rad < -0.5);
    assert!(midnight.night_factor > 0.95);
    assert!((100.0..500.0).contains(&midnight.sun_illuminance));
    assert!(midnight.ambient_brightness >= 150.0 && midnight.ambient_brightness < 200.0);
    assert!(midnight.sky_top_color[2] < 0.1);

    // The horizon is warmer at sunset than at solar noon.
    assert!(evening.sky_horizon_color[0] > noon.sky_horizon_color[0] - 0.05);
    assert!((wrapped.day_fraction - 10.0 / 86_400.0).abs() < 1e-5);

    // Full 24h curve is finite and continuous at wrap points.
    for hour in 0..48 {
        let sample = evaluate_day_night(hour as f32 * 1_800.0);
        assert!(sample.sun_direction.is_finite());
        assert!(sample.sun_illuminance.is_finite() && sample.sun_illuminance >= 0.0);
        assert!(sample.day_factor >= 0.0 && sample.day_factor <= 1.0);
    }
}

#[test]
fn weather_modifiers_scale_rain_clouds_fog_and_lightning() {
    let clear = weather_sample(WeatherKind::Clear, 0.0);
    let overcast = weather_sample(WeatherKind::Overcast, 1.0);
    let rain = weather_sample(WeatherKind::Rain, 1.0);
    let snow = weather_sample(WeatherKind::Snow, 1.0);
    let storm = weather_sample(WeatherKind::Storm, 1.0);

    assert_eq!(clear.rain_intensity, 0.0);
    assert_eq!(storm.snow_intensity, 0.0);
    assert!(rain.rain_intensity > 0.9);
    assert!(snow.snow_intensity > 0.9);
    assert!(storm.rain_intensity > 0.9);
    assert!(clear.cloud_coverage < overcast.cloud_coverage);
    assert!(overcast.cloud_coverage < storm.cloud_coverage);
    assert!(clear.fog_multiplier < rain.fog_multiplier);
    assert!(rain.fog_multiplier < storm.fog_multiplier);
    assert!(clear.sun_attenuation > storm.sun_attenuation);
    assert!(storm.lightning_factor > 0.6);
    assert!(rain.wetness > clear.wetness);

    // Lightning only flashes during some storm cells and respects the storm factor.
    let flashes: Vec<f32> = (0..200)
        .map(|i| lightning_flash_at(i as f32 * 0.05, 1.0))
        .collect();
    assert!(flashes.iter().any(|&f| f > 0.1));
    assert!(flashes.iter().all(|&f| (0.0..=1.0).contains(&f)));
    assert_eq!(lightning_flash_at(12.0, 0.0), 0.0);
}

#[test]
fn atmosphere_state_applies_day_night_weather_fog_zone_and_underwater() {
    let mut state = AtmosphereState {
        weather: WeatherKind::Storm,
        weather_intensity: 1.0,
        ..AtmosphereState::default()
    };
    state.recompute(13.15 * 3600.0, 50.0);
    assert!(state.rain_intensity > 0.9);
    assert!(state.storm_factor > 0.6);
    assert!(state.cloud_offset.length() > 0.0);
    assert!(state.sun_illuminance < 20_000.0);
    assert!(state.fog_end < 240.0);

    let zone = FogZoneSample {
        bounds: WorldAabb {
            min: Vec3::new(-10.0, 0.0, -10.0),
            max: Vec3::new(10.0, 6.0, 10.0),
        },
        inner_range: 4.0,
        outer_range: 24.0,
        color: [30, 90, 140, 255],
        fade_out_sky: true,
        override_color: true,
    };
    let inside = resolve_fog_zone(Vec3::new(0.0, 2.0, 0.0), &[zone]).unwrap();
    assert!((inside.blend - 1.0).abs() < 1e-4);
    let outside = resolve_fog_zone(Vec3::new(30.0, 2.0, 0.0), &[zone]).unwrap();
    assert!(outside.blend > 0.0 && outside.blend < 1.0);
    assert!(resolve_fog_zone(Vec3::new(80.0, 2.0, 0.0), &[zone]).is_none());

    state.weather = WeatherKind::Clear;
    state.recompute(13.15 * 3600.0, 50.0);
    let clear_end = state.fog_end;
    state.active_fog_zone = Some(inside);
    state.recompute(13.15 * 3600.0, 50.0);
    assert!((state.fog_end - 24.0).abs() < 1e-4);
    assert!(state.fog_end < clear_end);
    assert!(state.fog_color[2] > 0.45);

    state.active_fog_zone = None;
    state.underwater = true;
    state.recompute(13.15 * 3600.0, 50.0);
    assert!(state.fog_end <= 22.0);
    assert!(state.sky_top_color[1] > state.sky_top_color[0]);
    assert!(state.ambient_brightness < 700.0);
}

#[test]
fn camera_presets_cover_all_13_modes_and_compute_stable_poses() {
    assert_eq!(CameraMode::CANONICAL_MODES.len(), 13);
    let mut names: Vec<&str> = CameraMode::CANONICAL_MODES
        .iter()
        .map(|m| m.preset_name())
        .collect();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), 13);

    let table = CameraPresetTable::with_defaults();
    for mode in CameraMode::CANONICAL_MODES {
        let preset = table.preset_for_mode(mode);
        assert!(preset.max_range >= preset.min_range);
        let mut orbit = OrbitCamera::default();
        orbit.apply_mode_preset(&preset, mode, 0.5);
        let tf = compute_mode_camera_transform(
            Vec3::new(2.0, 1.0, -3.0),
            0.5,
            mode,
            &preset,
            &mut orbit,
            Some(2.0),
            1.0 / 60.0,
        );
        assert!(
            tf.translation.is_finite() && tf.rotation.is_finite(),
            "mode {mode:?} produced non-finite camera transform"
        );
        assert!(orbit.current_distance >= 0.0);
        assert_eq!(CameraMode::from_preset_name(mode.preset_name()), Some(mode));
    }

    // First person collapses the boom to the actor's eye while third person pulls back.
    let fp_preset = table.preset_for_mode(CameraMode::FirstPerson);
    let mut fp_orbit = OrbitCamera::default();
    fp_orbit.apply_mode_preset(&fp_preset, CameraMode::FirstPerson, 0.0);
    let fp = compute_mode_camera_transform(
        Vec3::ZERO,
        0.0,
        CameraMode::FirstPerson,
        &fp_preset,
        &mut fp_orbit,
        None,
        0.016,
    );
    assert!((fp.translation.y - 1.62).abs() < 1e-3);
    assert_eq!(fp_orbit.current_distance, 0.0);

    let tp_preset = table.preset_for_mode(CameraMode::ThirdPerson);
    let mut tp_orbit = OrbitCamera::default();
    tp_orbit.apply_mode_preset(&tp_preset, CameraMode::ThirdPerson, 0.0);
    let tp = compute_mode_camera_transform(
        Vec3::ZERO,
        0.0,
        CameraMode::ThirdPerson,
        &tp_preset,
        &mut tp_orbit,
        None,
        0.016,
    );
    assert!(tp.translation.length() > 1.0);

    let mobsi = table.mobsi_preset("DOOR", "FRONT");
    assert!(mobsi.best_range > 0.0);
}

#[test]
fn zero_target_offset_camera_dat_preset_keeps_camera_above_actor() {
    // Gothic's compiled CAMERA.DAT leaves TARGETOFFSET* at zero; the camera focus must
    // still sit at the actor's body height instead of falling below the feet.
    let preset = CameraPreset {
        best_range: 2.5,
        min_range: 2.0,
        max_range: 6.0,
        best_elevation: 25.0,
        target_offset: Vec3::ZERO,
        ..CameraPreset::default()
    };
    let mut orbit = OrbitCamera::default();
    orbit.apply_mode_preset(&preset, CameraMode::ThirdPerson, 0.0);
    assert!(
        orbit.target_offset.y > 1.0,
        "focus offset was {}",
        orbit.target_offset.y
    );
    let tf = compute_mode_camera_transform(
        Vec3::ZERO,
        0.0,
        CameraMode::ThirdPerson,
        &preset,
        &mut orbit,
        None,
        1.0 / 60.0,
    );
    assert!(
        tf.translation.y > 1.0,
        "third-person camera fell below actor feet: y={}",
        tf.translation.y
    );
    assert!(tf.rotation.is_finite());
}

/// Relative rotation angle using `atan2`, accurate for tiny per-tick deltas.
fn rotation_angle(a: Quat, b: Quat) -> f32 {
    let rel = a.inverse() * b;
    2.0 * rel.xyz().length().atan2(rel.w.abs())
}

/// Angle between unit directions using `atan2` (avoids `acos` precision loss near 0).
fn direction_angle(a: Vec3, b: Vec3) -> f32 {
    a.cross(b).length().atan2(a.dot(b))
}

#[test]
fn sun_light_rotation_is_roll_free_and_continuous_across_24h() {
    for step in 0..288 {
        let sample = evaluate_day_night(step as f32 * 300.0);
        let rot = sun_light_rotation(sample.sun_direction);
        assert!(rot.is_finite(), "sun rotation not finite at step {step}");
        assert!(
            (rot * Vec3::NEG_Z).dot(-sample.sun_direction) > 0.9999,
            "light forward axis diverged from -sun_direction at step {step}"
        );
        // Roll-free: the cascade basis's local X axis stays horizontal all day.
        assert!(
            (rot * Vec3::X).y.abs() < 1e-5,
            "light rotation introduced roll at step {step}: y={}",
            (rot * Vec3::X).y
        );
    }

    // One real second at 14.4x clock advances the sun by 14.4 in-game seconds.
    // Near 08:00 the old `from_rotation_arc` construction amplified angular velocity ~3.8x.
    let dt = 14.4;
    let base = 8.0 * 3600.0;
    let prev = evaluate_day_night(base);
    let next = evaluate_day_night(base + dt);
    let prev_rot = sun_light_rotation(prev.sun_direction);
    let next_rot = sun_light_rotation(next.sun_direction);
    let dir_angle = direction_angle(prev.sun_direction, next.sun_direction);
    let quat_angle = rotation_angle(prev_rot, next_rot);
    assert!(dir_angle > 0.0);
    assert!(
        quat_angle <= dir_angle * 1.2,
        "quaternion angle {quat_angle} exceeds direction angle {dir_angle} at 08:00"
    );

    // Across the whole day the frame tracks yaw/pitch directly, never amplifying above 2x.
    for hour in 0..24 {
        let t0 = hour as f32 * 3600.0;
        let t1 = t0 + dt;
        let dir_angle = direction_angle(
            evaluate_day_night(t0).sun_direction,
            evaluate_day_night(t1).sun_direction,
        );
        let quat_angle = rotation_angle(
            sun_light_rotation(evaluate_day_night(t0).sun_direction),
            sun_light_rotation(evaluate_day_night(t1).sun_direction),
        );
        assert!(
            quat_angle <= dir_angle * 2.0,
            "quaternion angle {quat_angle} amplified past 2x at hour {hour} (dir {dir_angle})"
        );
    }

    // Degenerate inputs remain finite and well-defined.
    assert_eq!(sun_light_rotation(Vec3::ZERO), Quat::IDENTITY);
    let zenith = sun_light_rotation(Vec3::Y);
    assert!(zenith.is_finite());
    assert!((zenith * Vec3::NEG_Z).dot(Vec3::NEG_Y) > 0.9999);
}

#[test]
fn apply_atmosphere_to_scene_updates_sun_smoothly_without_deadband() {
    let mut test = ferrum_testkit::TestApp::headless();
    let app = &mut test.app;
    let mut atmosphere = AtmosphereState::default();
    atmosphere.recompute(8.0 * 3600.0, 0.0);
    let initial_rotation = sun_light_rotation(atmosphere.sun_direction);
    app.insert_resource(atmosphere)
        .add_systems(Update, apply_atmosphere_to_scene);

    let sun = app
        .world_mut()
        .spawn((
            SunLight,
            DirectionalLight::default(),
            Transform::from_rotation(initial_rotation),
        ))
        .id();
    app.update();

    // A single 60 Hz tick at 14.4x advances the sun by 0.24 in-game seconds (~0.0013 deg),
    // far below the old 0.25 deg deadband; the light must still track it exactly.
    let next_seconds = 8.0 * 3600.0 + 14.4 / 60.0;
    app.world_mut()
        .resource_mut::<AtmosphereState>()
        .recompute(next_seconds, 1.0 / 60.0);
    app.update();

    let expected_rotation =
        sun_light_rotation(app.world().resource::<AtmosphereState>().sun_direction);
    let light = app.world().entity(sun);
    let rotation = light.get::<Transform>().unwrap().rotation;
    assert!(
        rotation.dot(expected_rotation).abs() > 0.999_999,
        "sun rotation stalled behind a deadband: got {rotation:?}, expected {expected_rotation:?}"
    );
    assert!(
        rotation != initial_rotation,
        "sun rotation did not advance across the tick"
    );

    // Illuminance changes smaller than 16 lux must apply without snapping.
    {
        let mut state = app.world_mut().resource_mut::<AtmosphereState>();
        state.sun_illuminance = 5_000.5;
    }
    app.update();
    let illuminance = app
        .world()
        .entity(sun)
        .get::<DirectionalLight>()
        .unwrap()
        .illuminance;
    assert!(
        (illuminance - 5_000.5).abs() < 1e-3,
        "illuminance was quantized: got {illuminance}"
    );
}

#[test]
fn sky_material_and_shader_build_and_parse() {
    let mat = build_sky_material();
    assert!(mat.base.unlit);
    assert!(!mat.base.fog_enabled);
    assert_eq!(
        mat.extension.uniforms.feature_flags & sky_fx::NIGHT_STARS_MOON,
        sky_fx::NIGHT_STARS_MOON
    );
    let shader = bevy_shader::Shader::from_wesl(
        include_str!("../src/shaders/sky.wesl"),
        "embedded://ferrum_render/shaders/sky.wesl",
    );
    assert!(
        shader
            .imports
            .iter()
            .any(|import| format!("{import:?}").contains("VertexOutput"))
    );

    assert_eq!(
        sky_feature_flags(&RenderEnhancements::modern()),
        sky_fx::NIGHT_STARS_MOON
    );
    assert_eq!(
        sky_feature_flags(&RenderEnhancements::balanced()),
        sky_fx::NIGHT_STARS_MOON
    );
    assert_eq!(sky_feature_flags(&RenderEnhancements::classic()), 0);
    let mut no_stars = RenderEnhancements::modern();
    no_stars.night_sky_stars_moon = false;
    assert_eq!(sky_feature_flags(&no_stars), 0);
    no_stars.enabled = false;
    assert_eq!(sky_feature_flags(&no_stars), 0);
}
