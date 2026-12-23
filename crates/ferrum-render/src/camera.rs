//! Pure 3rd-person orbit camera math with instant wall-obstruction pull-in and smooth recovery.

use std::collections::HashMap;

use bevy_ecs::prelude::{Component, Resource};
use bevy_transform::components::Transform;
use compact_str::CompactString;
use glam::{Quat, Vec3};

use crate::atmosphere::CameraMode;

/// 3rd-person orbit camera state attached to the active `Camera3d` entity.
#[derive(Component, Clone, Copy, Debug)]
pub struct OrbitCamera {
    /// Horizontal orbit angle around `+Y` in radians.
    pub yaw: f32,
    /// Vertical elevation angle in radians (positive = looking down from above).
    pub pitch: f32,
    /// User-selected target boom distance in meters.
    pub desired_distance: f32,
    /// Current effective boom distance after obstruction pull-in and smoothing.
    pub current_distance: f32,
    pub min_distance: f32,
    pub max_distance: f32,
    /// World-space offset from the actor's feet to the camera focus point.
    pub target_offset: Vec3,
    /// Safety pullback margin in front of obstructing geometry (meters).
    pub collision_padding: f32,
    /// Whether wall-obstruction raycasts pull the boom inward.
    pub collision_enabled: bool,
    /// Rate (m/s) at which the boom extends back out after an obstruction clears.
    pub recover_speed: f32,
    pub sensitivity: f32,
    pub zoom_speed: f32,
}

impl Default for OrbitCamera {
    fn default() -> Self {
        Self {
            yaw: 0.0,
            pitch: 0.25,
            desired_distance: 4.5,
            current_distance: 4.5,
            min_distance: 1.4,
            max_distance: 8.5,
            target_offset: Vec3::new(0.0, 1.55, 0.0),
            collision_padding: 0.25,
            collision_enabled: true,
            recover_speed: 6.0,
            sensitivity: 0.003,
            zoom_speed: 0.6,
        }
    }
}

impl OrbitCamera {
    /// Applies mouse-delta rotation and clamps pitch safely away from gimbal poles.
    pub fn apply_look(&mut self, delta_x: f32, delta_y: f32) {
        self.yaw -= delta_x * self.sensitivity;
        self.pitch = (self.pitch + delta_y * self.sensitivity).clamp(-1.15, 1.25);
    }

    /// Applies scroll-wheel zoom delta and clamps `desired_distance`.
    pub fn apply_zoom(&mut self, scroll_y: f32) {
        self.desired_distance = (self.desired_distance - scroll_y * self.zoom_speed)
            .clamp(self.min_distance, self.max_distance);
    }

    /// Horizontal forward unit vector on XZ corresponding to the camera's viewing direction.
    #[inline]
    pub fn forward_xz(self) -> Vec3 {
        let (sin_y, cos_y) = self.yaw.sin_cos();
        Vec3::new(-sin_y, 0.0, -cos_y)
    }

    /// Horizontal right unit vector on XZ corresponding to the camera's viewing direction.
    #[inline]
    pub fn right_xz(self) -> Vec3 {
        let (sin_y, cos_y) = self.yaw.sin_cos();
        Vec3::new(cos_y, 0.0, -sin_y)
    }

    /// Returns `(focus_origin, ray_dir, max_distance)` for obstruction raycasting from the
    /// focus point outward toward the desired camera position.
    pub fn obstruction_ray(self, target_pos: Vec3) -> (Vec3, Vec3, f32) {
        let focus = target_pos + self.target_offset;
        let rot = Quat::from_euler(glam::EulerRot::YXZ, self.yaw, -self.pitch, 0.0);
        // Local +Z points behind the camera (away from look direction -Z).
        let dir = (rot * Vec3::Z).normalize_or_zero();
        (focus, dir, self.desired_distance)
    }

    /// Configures orbit bounds, offset, and orientation from a `Camera.dat` preset.
    pub fn apply_mode_preset(&mut self, preset: &CameraPreset, mode: CameraMode, actor_yaw: f32) {
        let first_person = mode == CameraMode::FirstPerson;
        let min = if first_person {
            0.0
        } else {
            preset.min_range.max(0.35)
        };
        let max = if first_person {
            0.25
        } else {
            preset.max_range.max(min + 0.25)
        };
        self.min_distance = min;
        self.max_distance = max;
        let wanted = if first_person {
            min
        } else {
            preset.best_range.clamp(min, max)
        };
        self.desired_distance = wanted;
        self.current_distance = wanted;
        self.target_offset = resolve_target_offset(preset, mode);
        self.pitch =
            (preset.best_elevation.to_radians() + mode_pitch_offset(mode)).clamp(-1.15, 1.25);
        self.yaw = actor_yaw + preset.best_azimuth.to_radians();
        if mode == CameraMode::Death {
            self.pitch = (self.pitch + 0.35).clamp(-1.15, 1.25);
        }
    }
}

/// Evaluates the 3rd-person orbit camera [`Transform`] around `target_pos`.
///
/// When `obstruction_toi` is `Some(dist)`, pulls the camera inward immediately (with
/// `collision_padding`) to prevent wall clipping; when unobstructed, eases smoothly
/// back out toward `desired_distance`.
pub fn compute_orbit_camera_transform(
    target_pos: Vec3,
    cam: &mut OrbitCamera,
    obstruction_toi: Option<f32>,
    dt: f32,
) -> Transform {
    let (focus, dir, desired) = cam.obstruction_ray(target_pos);
    let target_dist = obstruction_toi.map_or(desired, |hit_dist| {
        (hit_dist - cam.collision_padding).clamp(0.35, desired)
    });

    if target_dist < cam.current_distance {
        // Snap inward immediately so camera never penetrates walls.
        cam.current_distance = target_dist;
    } else if dt > 0.0 {
        let step = cam.recover_speed * dt;
        cam.current_distance = (cam.current_distance + step).min(target_dist);
    }

    let eye = focus + dir * cam.current_distance;
    Transform::from_translation(eye).looking_at(focus, Vec3::Y)
}

/// Camera descriptor parsed from a `Camera.dat` `CCAMSYS` instance.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CameraPreset {
    pub best_range: f32,
    pub min_range: f32,
    pub max_range: f32,
    pub best_elevation: f32,
    pub best_azimuth: f32,
    pub target_offset: Vec3,
    pub velo_trans: f32,
    pub collision: bool,
}

impl Default for CameraPreset {
    fn default() -> Self {
        Self {
            best_range: 4.5,
            min_range: 1.4,
            max_range: 8.5,
            best_elevation: 15.0,
            best_azimuth: 0.0,
            target_offset: Vec3::new(0.0, 1.55, 0.0),
            velo_trans: 6.0,
            collision: true,
        }
    }
}

/// Preset library loaded from `CAMERA.DAT` with sensible built-in fallbacks.
#[derive(Resource, Clone, Debug)]
pub struct CameraPresetTable {
    presets: HashMap<CompactString, CameraPreset>,
}

impl Default for CameraPresetTable {
    fn default() -> Self {
        Self::with_defaults()
    }
}

impl CameraPresetTable {
    /// Builds a table containing fallback presets for all 13 canonical camera modes.
    pub fn with_defaults() -> Self {
        let mut table = Self {
            presets: HashMap::new(),
        };
        for mode in CameraMode::CANONICAL_MODES {
            let preset = default_preset_for_mode(mode);
            table
                .presets
                .insert(CompactString::new(mode.preset_name()), preset);
        }
        table.presets.insert(
            CompactString::new("CAMMODMOBDEFAULT"),
            default_preset_for_mode(CameraMode::Mobsi),
        );
        table.presets.insert(
            CompactString::new("CAMMODCLIMB"),
            default_preset_for_mode(CameraMode::Climb),
        );
        table.presets.insert(
            CompactString::new("CAMMODFREEFLY"),
            default_preset_for_mode(CameraMode::FreeFly),
        );
        table
    }

    /// Inserts or replaces a named preset (case-insensitive lookups).
    pub fn insert(&mut self, name: impl Into<CompactString>, preset: CameraPreset) {
        self.presets
            .insert(name.into().to_ascii_uppercase(), preset);
    }

    /// Looks up a preset by `Camera.dat` instance name.
    #[must_use]
    pub fn get(&self, name: &str) -> Option<&CameraPreset> {
        self.presets.get(name.to_ascii_uppercase().as_str())
    }

    /// Returns the preset for a mode, falling back to the built-in default.
    #[must_use]
    pub fn preset_for_mode(&self, mode: CameraMode) -> CameraPreset {
        self.get(mode.preset_name())
            .copied()
            .unwrap_or_else(|| default_preset_for_mode(mode))
    }

    /// Resolves a Mobsi-specific camera preset (`CAMMODMOB<tag>_<pos>` hierarchy).
    #[must_use]
    pub fn mobsi_preset(&self, tag: &str, pos: &str) -> CameraPreset {
        let upper_tag = tag.to_ascii_uppercase();
        let upper_pos = pos.to_ascii_uppercase();
        if !upper_pos.is_empty()
            && let Some(preset) = self.get(&format!("CAMMODMOB{upper_tag}_{upper_pos}"))
        {
            return *preset;
        }
        if let Some(preset) = self.get(&format!("CAMMODMOB{upper_tag}")) {
            return *preset;
        }
        self.get("CAMMODMOBDEFAULT")
            .copied()
            .unwrap_or_else(|| self.preset_for_mode(CameraMode::Mobsi))
    }

    /// Number of registered camera presets.
    #[must_use]
    pub fn len(&self) -> usize {
        self.presets.len()
    }

    /// Returns true if no presets are registered.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.presets.is_empty()
    }
}

fn default_preset_for_mode(mode: CameraMode) -> CameraPreset {
    let base = CameraPreset::default();
    match mode {
        CameraMode::FirstPerson => CameraPreset {
            best_range: 0.0,
            min_range: 0.0,
            max_range: 0.25,
            target_offset: Vec3::new(0.0, 1.62, 0.0),
            collision: false,
            ..base
        },
        CameraMode::Dialog => CameraPreset {
            best_range: 2.8,
            min_range: 1.2,
            max_range: 4.5,
            best_elevation: 8.0,
            target_offset: Vec3::new(0.0, 1.5, 0.0),
            ..base
        },
        CameraMode::Inventory => CameraPreset {
            best_range: 5.5,
            best_elevation: 12.0,
            target_offset: Vec3::new(0.0, 1.75, 0.0),
            ..base
        },
        CameraMode::Fight | CameraMode::Ranged | CameraMode::Magic => CameraPreset {
            best_range: 3.9,
            min_range: 1.5,
            max_range: 6.5,
            best_elevation: 18.0,
            target_offset: Vec3::new(0.0, 1.55, 0.0),
            ..base
        },
        CameraMode::Mobsi => CameraPreset {
            best_range: 2.8,
            min_range: 1.0,
            max_range: 4.0,
            best_elevation: 5.0,
            ..base
        },
        CameraMode::Death => CameraPreset {
            best_range: 6.2,
            best_elevation: 32.0,
            target_offset: Vec3::new(0.0, 0.9, 0.0),
            ..base
        },
        CameraMode::Swim => CameraPreset {
            best_range: 4.0,
            best_elevation: 10.0,
            target_offset: Vec3::new(0.0, 1.35, 0.0),
            ..base
        },
        CameraMode::Dive => CameraPreset {
            best_range: 4.2,
            best_elevation: 6.0,
            target_offset: Vec3::new(0.0, 1.1, 0.0),
            ..base
        },
        CameraMode::Fall => CameraPreset {
            best_range: 5.0,
            best_elevation: 22.0,
            ..base
        },
        CameraMode::Climb => CameraPreset {
            best_range: 3.6,
            best_elevation: 16.0,
            ..base
        },
        CameraMode::Cutscene => CameraPreset {
            best_range: 5.0,
            best_elevation: 12.0,
            collision: false,
            ..base
        },
        CameraMode::ThirdPerson | CameraMode::FreeFly => base,
    }
}

fn mode_pitch_offset(mode: CameraMode) -> f32 {
    match mode {
        CameraMode::Dialog => 0.05,
        CameraMode::Fight | CameraMode::Ranged | CameraMode::Magic => 0.08,
        CameraMode::Death => 0.28,
        CameraMode::Dive => -0.15,
        _ => 0.0,
    }
}

fn mode_target_offset(mode: CameraMode, base: Vec3) -> Vec3 {
    match mode {
        CameraMode::Death => base + Vec3::new(0.0, -0.35, 0.0),
        CameraMode::Dive => base + Vec3::new(0.0, -0.25, 0.0),
        CameraMode::Swim => base + Vec3::new(0.0, -0.1, 0.0),
        CameraMode::Fall => base + Vec3::new(0.0, 0.1, 0.0),
        CameraMode::Inventory => base + Vec3::new(0.0, 0.25, 0.0),
        _ => base,
    }
}

fn resolved_preset_offset(preset: &CameraPreset, mode: CameraMode) -> Vec3 {
    if preset.target_offset.length_squared() > 1e-8 {
        preset.target_offset
    } else {
        default_preset_for_mode(mode).target_offset
    }
}

fn resolve_target_offset(preset: &CameraPreset, mode: CameraMode) -> Vec3 {
    let base = resolved_preset_offset(preset, mode);
    if mode == CameraMode::FirstPerson {
        Vec3::new(0.0, base.y.max(1.55), 0.0)
    } else {
        mode_target_offset(mode, base)
    }
}

/// Computes the camera transform for any of the 13 `Camera.dat` modes plus free-fly helpers.
pub fn compute_mode_camera_transform(
    target_pos: Vec3,
    _actor_yaw: f32,
    mode: CameraMode,
    preset: &CameraPreset,
    orbit: &mut OrbitCamera,
    obstruction_toi: Option<f32>,
    dt: f32,
) -> Transform {
    let target_offset = resolve_target_offset(preset, mode);
    if mode == CameraMode::FirstPerson {
        let eye = target_pos + target_offset;
        orbit.current_distance = 0.0;
        return Transform::from_translation(eye).with_rotation(Quat::from_euler(
            glam::EulerRot::YXZ,
            orbit.yaw,
            -orbit.pitch,
            0.0,
        ));
    }

    let mut local = *orbit;
    local.target_offset = if mode == CameraMode::FreeFly {
        Vec3::ZERO
    } else {
        target_offset
    };
    let min = preset.min_range.max(0.35);
    let max = preset.max_range.max(min + 0.25);
    local.min_distance = min;
    local.max_distance = max;
    local.desired_distance = local.desired_distance.clamp(min, max);
    local.recover_speed = (preset.velo_trans * 0.1).clamp(1.5, 20.0);
    let obstruction = if preset.collision {
        obstruction_toi
    } else {
        None
    };
    let tf = compute_orbit_camera_transform(target_pos, &mut local, obstruction, dt);
    orbit.current_distance = local.current_distance;
    orbit.target_offset = local.target_offset;
    tf
}
