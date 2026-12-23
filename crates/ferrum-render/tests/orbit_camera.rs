#![allow(clippy::unwrap_used, clippy::expect_used)]

use ferrum_render::{OrbitCamera, compute_orbit_camera_transform};
use glam::Vec3;

#[test]
fn orbit_camera_pulls_in_immediately_on_obstruction_and_eases_out() {
    let mut cam = OrbitCamera {
        yaw: 0.0,
        pitch: 0.0,
        desired_distance: 5.0,
        current_distance: 5.0,
        collision_padding: 0.25,
        recover_speed: 4.0,
        ..OrbitCamera::default()
    };

    let target = Vec3::ZERO;
    let (focus, dir, max_d) = cam.obstruction_ray(target);
    assert!((focus - cam.target_offset).length() < 1e-5);
    assert!((dir - Vec3::Z).length() < 1e-5);
    assert!((max_d - 5.0).abs() < 1e-5);

    // Wall hit at 2.0m -> snaps immediately to 1.75m
    let tf = compute_orbit_camera_transform(target, &mut cam, Some(2.0), 1.0 / 60.0);
    assert!((cam.current_distance - 1.75).abs() < 1e-4);
    assert!((tf.translation - (focus + Vec3::Z * 1.75)).length() < 1e-4);

    // Obstruction clears -> eases smoothly outward at 4.0 m/s
    let _ = compute_orbit_camera_transform(target, &mut cam, None, 0.25);
    assert!((cam.current_distance - 2.75).abs() < 1e-4);

    // Full recovery clamps at desired_distance
    let _ = compute_orbit_camera_transform(target, &mut cam, None, 2.0);
    assert!((cam.current_distance - 5.0).abs() < 1e-4);
}
