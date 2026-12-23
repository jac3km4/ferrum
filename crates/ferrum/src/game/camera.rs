use super::{
    AccumulatedMouseMotion, AccumulatedMouseScroll, ActiveCameraMode, AppliedCameraMode,
    AtmosphereView, BspIndex, CameraMode, CameraPresetTable, CollisionMask, CollisionWorld,
    DebugGizmos, FRAC_PI_2, FreeFlyCamera, Hero, MainSceneCamera, OrbitCamera, RenderEnhancements,
    SkyDome, UiViewModel, WayNet, compute_mode_camera_transform, gameplay_input_blocked,
};
use bevy::prelude::*;

pub(super) fn toggle_camera_mode(
    keys: Res<ButtonInput<KeyCode>>,
    mut active: ResMut<ActiveCameraMode>,
) {
    if keys.just_pressed(KeyCode::F4) {
        if active.0 == CameraMode::FreeFly {
            info!("Camera mode: 3rd-Person Hero (press F4 for Free-Fly)");
            active.0 = CameraMode::ThirdPerson;
        } else {
            info!("Camera mode: Free-Fly (press F4 to return to Hero)");
            active.0 = CameraMode::FreeFly;
        }
    }
}

pub(super) fn handle_render_enhancement_hotkeys(
    keys: Res<ButtonInput<KeyCode>>,
    mut enhancements: ResMut<RenderEnhancements>,
) {
    if keys.just_pressed(KeyCode::F7) {
        let next = enhancements.preset.next();
        enhancements.apply_preset(next);
        info!(
            "Render preset: {} (F7 to cycle, F8 modern/classic toggle)",
            next.name()
        );
    }
    if keys.just_pressed(KeyCode::F8) {
        if enhancements.enabled {
            enhancements.enabled = false;
            info!("Render enhancements: off (Classic look; F8 to restore)");
        } else if enhancements.has_configured_feature() {
            enhancements.enabled = true;
            info!(
                "Render enhancements: on ({} preset)",
                enhancements.preset.name()
            );
        } else {
            *enhancements = RenderEnhancements::modern();
            info!("Render enhancements: on (modern preset)");
        }
    }
}

pub(super) fn cycle_camera_modes(
    keys: Res<ButtonInput<KeyCode>>,
    mut active: ResMut<ActiveCameraMode>,
) {
    if !keys.just_pressed(KeyCode::F6) {
        return;
    }
    let modes = CameraMode::CANONICAL_MODES;
    let current = modes.iter().position(|&m| m == active.0).unwrap_or(0);
    let next = modes[(current + 1) % modes.len()];
    active.0 = next;
    info!("Camera preset: {next:?} ({})", next.preset_name());
}
#[allow(clippy::too_many_arguments)]
pub(super) fn drive_orbit_camera(
    active_mode: Res<ActiveCameraMode>,
    mut applied_mode: ResMut<AppliedCameraMode>,
    presets: Res<CameraPresetTable>,
    time: Res<Time>,
    mouse_buttons: Res<ButtonInput<MouseButton>>,
    mouse_motion: Res<AccumulatedMouseMotion>,
    mouse_scroll: Res<AccumulatedMouseScroll>,
    collision_world: Res<CollisionWorld>,
    ui_vm: Res<UiViewModel>,
    heroes: Query<&Transform, (With<Hero>, Without<OrbitCamera>)>,
    mut cameras: Query<(&mut Transform, &mut OrbitCamera), (With<OrbitCamera>, Without<Hero>)>,
) {
    if active_mode.0 == CameraMode::FreeFly {
        return;
    }
    let Some(hero_tf) = heroes.iter().next() else {
        return;
    };
    let dt = time.delta_secs();
    let mode = active_mode.0;
    let preset = presets.preset_for_mode(mode);
    let (hero_yaw, _, _) = hero_tf.rotation.to_euler(EulerRot::YXZ);

    for (mut cam_tf, mut orbit) in &mut cameras {
        if applied_mode.0 != Some(mode) {
            orbit.apply_mode_preset(&preset, mode, hero_yaw);
            applied_mode.0 = Some(mode);
        }
        let blocked = gameplay_input_blocked(&ui_vm, None, false);
        if !blocked && mouse_buttons.pressed(MouseButton::Right) && mouse_motion.delta != Vec2::ZERO
        {
            orbit.apply_look(mouse_motion.delta.x, mouse_motion.delta.y);
        }
        if !blocked && mouse_scroll.delta.y.abs() > 1e-4 {
            orbit.apply_zoom(mouse_scroll.delta.y);
        }

        let (focus, ray_dir, max_dist) = orbit.obstruction_ray(hero_tf.translation);
        let obstruction = if mode == CameraMode::FirstPerson || !orbit.collision_enabled {
            None
        } else {
            collision_world
                .raycast(focus, ray_dir, max_dist, CollisionMask::SOLID)
                .map(|hit| hit.toi)
        };

        *cam_tf = compute_mode_camera_transform(
            hero_tf.translation,
            hero_yaw,
            mode,
            &preset,
            &mut orbit,
            obstruction,
            dt,
        );
    }
}

/// Mirrors the active gameplay camera pose into the spatial audio listener state.
pub(super) fn sync_audio_listener_state(
    cameras: Query<&Transform, (With<MainSceneCamera>, Without<SkyDome>)>,
    mut listener: ResMut<ferrum_audio::AudioListenerState>,
) {
    let Some(camera) = cameras.iter().next() else {
        return;
    };
    listener.position = camera.translation;
    listener.forward = camera.forward().as_vec3();
    listener.right = camera.right().as_vec3();
}

pub(super) fn follow_sky_dome(
    cameras: Query<&Transform, (With<Camera3d>, Without<SkyDome>)>,
    mut domes: Query<&mut Transform, With<SkyDome>>,
) {
    let Some(camera) = cameras.iter().next() else {
        return;
    };
    for mut dome in &mut domes {
        dome.translation = camera.translation;
    }
}

/// Mirrors hero/camera focus and underwater state into the render atmosphere view.
pub(super) fn sync_atmosphere_view(
    mut view: ResMut<AtmosphereView>,
    collision_world: Res<CollisionWorld>,
    heroes: Query<&Transform, With<Hero>>,
    cameras: Query<&Transform, (With<Camera3d>, Without<SkyDome>)>,
) {
    let hero_pos = heroes
        .iter()
        .next()
        .map_or(view.focus_position, |tf| tf.translation);
    let camera_pos = cameras
        .iter()
        .next()
        .map_or(view.camera_position, |tf| tf.translation);
    let surface = collision_world.water_ray(camera_pos, 4.0);
    let underwater = surface.is_some_and(|water_y| water_y > camera_pos.y + 0.05);
    if view.focus_position != hero_pos {
        view.focus_position = hero_pos;
    }
    if view.camera_position != camera_pos {
        view.camera_position = camera_pos;
    }
    if view.underwater != underwater {
        view.underwater = underwater;
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn drive_free_fly_camera(
    active_mode: Res<ActiveCameraMode>,
    time: Res<Time>,
    keys: Res<ButtonInput<KeyCode>>,
    mouse_buttons: Res<ButtonInput<MouseButton>>,
    mouse_motion: Res<AccumulatedMouseMotion>,
    ui_vm: Res<UiViewModel>,
    mut query: Query<(&mut Transform, &FreeFlyCamera)>,
) {
    if active_mode.0 != CameraMode::FreeFly {
        return;
    }
    let dt = time.delta_secs();
    for (mut transform, cam) in &mut query {
        let blocked = gameplay_input_blocked(&ui_vm, None, false);
        if !blocked && mouse_buttons.pressed(MouseButton::Right) && mouse_motion.delta != Vec2::ZERO
        {
            let (mut yaw, mut pitch, _) = transform.rotation.to_euler(EulerRot::YXZ);
            yaw -= mouse_motion.delta.x * cam.sensitivity;
            pitch = (pitch - mouse_motion.delta.y * cam.sensitivity)
                .clamp(-(FRAC_PI_2 - 0.02), FRAC_PI_2 - 0.02);
            transform.rotation = Quat::from_euler(EulerRot::YXZ, yaw, pitch, 0.0);
        }

        let mut dir = Vec3::ZERO;
        if !blocked && keys.pressed(KeyCode::KeyW) {
            dir += transform.forward().as_vec3();
        }
        if !blocked && keys.pressed(KeyCode::KeyS) {
            dir -= transform.forward().as_vec3();
        }
        if !blocked && keys.pressed(KeyCode::KeyD) {
            dir += transform.right().as_vec3();
        }
        if !blocked && keys.pressed(KeyCode::KeyA) {
            dir -= transform.right().as_vec3();
        }
        if !blocked && keys.pressed(KeyCode::Space) {
            dir += Vec3::Y;
        }
        if !blocked && keys.pressed(KeyCode::ControlLeft) {
            dir -= Vec3::Y;
        }

        if dir.length_squared() > 1e-6 {
            let speed = if keys.pressed(KeyCode::ShiftLeft) {
                cam.move_speed * cam.fast_multiplier
            } else {
                cam.move_speed
            };
            transform.translation += dir.normalize() * speed * dt;
        }
    }
}
pub(super) fn toggle_debug_gizmos(keys: Res<ButtonInput<KeyCode>>, mut flags: ResMut<DebugGizmos>) {
    if keys.just_pressed(KeyCode::F1) {
        flags.show_waynet = !flags.show_waynet;
    }
    if keys.just_pressed(KeyCode::F10) {
        flags.show_bsp = !flags.show_bsp;
    }
    if keys.just_pressed(KeyCode::F3) {
        flags.show_lights = !flags.show_lights;
    }
}

pub(super) fn draw_debug_gizmos(
    flags: Res<DebugGizmos>,
    waynet: Res<WayNet>,
    bsp: Res<BspIndex>,
    camera: Query<&Transform, With<FreeFlyCamera>>,
    lights: Query<(&Transform, &PointLight)>,
    mut gizmos: Gizmos,
) {
    let cam_pos = camera.iter().next().map_or(Vec3::ZERO, |t| t.translation);
    let draw_radius_sq = 120.0 * 120.0;

    if flags.show_waynet {
        let color = Color::srgb(0.2, 0.9, 0.4);
        for node in waynet.nodes() {
            if node.position.distance_squared(cam_pos) > draw_radius_sq {
                continue;
            }
            for &nb in waynet.neighbors(node.id) {
                if nb.0 > node.id.0
                    && let Some(other) = waynet.node(nb)
                {
                    gizmos.line(
                        node.position + Vec3::Y * 0.4,
                        other.position + Vec3::Y * 0.4,
                        color,
                    );
                }
            }
        }
    }

    if flags.show_bsp {
        let color = Color::srgb(0.3, 0.6, 1.0);
        for node in &bsp.nodes {
            if node.front < 0
                && node.back < 0
                && node.bounds.center().distance_squared(cam_pos) <= draw_radius_sq
            {
                let tf = Transform::from_translation(node.bounds.center())
                    .with_scale(node.bounds.size().max(Vec3::splat(0.05)));
                gizmos.cube(tf, color);
            }
        }
    }

    if flags.show_lights {
        let color = Color::srgb(1.0, 0.85, 0.2);
        for (tf, light) in &lights {
            if tf.translation.distance_squared(cam_pos) <= draw_radius_sq {
                gizmos.sphere(
                    Isometry3d::from_translation(tf.translation),
                    light.range * 0.1,
                    color,
                );
            }
        }
    }
}
