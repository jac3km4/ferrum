//! Organic torch/campfire flicker and a nearest-N dynamic point-light shadow budget.

use bevy_camera::visibility::Visibility;
use bevy_color::{Color, Srgba};
use bevy_ecs::prelude::{Commands, Component, Entity, Local, Query, Res};
use bevy_light::PointLight;
use bevy_time::Time;
use bevy_transform::components::Transform;
use glam::Vec3;

use crate::atmosphere::AtmosphereView;
use crate::enhancements::RenderEnhancements;

/// Marks a warm point light whose intensity, tint, and position gently flicker like fire.
#[derive(Component, Clone, Debug)]
pub struct FlickeringLight {
    /// Unmodulated light intensity restored when flicker is disabled.
    pub base_intensity: f32,
    /// Unmodulated attenuation range in meters.
    pub base_range: f32,
    /// Unmodulated color restored when flicker is disabled.
    pub base_color: Color,
    /// Unmodulated world translation restored when flicker is disabled.
    pub base_translation: Vec3,
    /// Deterministic phase offset so nearby torches flicker independently.
    pub phase_seed: f32,
    /// Fractional intensity/sway amplitude (0.14 is a subtle, non-strobing default).
    pub amplitude: f32,
}

impl FlickeringLight {
    /// Captures the current point-light state and derives a stable phase seed from position.
    #[must_use]
    pub fn from_light(light: &PointLight, translation: Vec3) -> Self {
        Self {
            base_intensity: light.intensity,
            base_range: light.range,
            base_color: light.color,
            base_translation: translation,
            phase_seed: phase_seed_for(translation),
            amplitude: 0.14,
        }
    }
}

/// Returns `true` for warm fire-like colors (torches, campfires, hearths).
#[must_use]
pub fn is_warm_light_color(color: [u8; 4]) -> bool {
    let r = u16::from(color[0]);
    let g = u16::from(color[1]);
    let b = u16::from(color[2]);
    r >= 150 && r > b * 14 / 10 && r >= g
}

/// Computes a deterministic phase seed in `0..TAU` from a world-space position.
#[must_use]
pub fn phase_seed_for(position: Vec3) -> f32 {
    let raw = (position.x * 12.9898 + position.y * 78.233 + position.z * 37.719).sin() * 43_758.545;
    raw.rem_euclid(std::f32::consts::TAU)
}

/// Evaluates a three-sine organic flicker wave in roughly `-1.0..=1.0`.
#[must_use]
pub fn flicker_wave(elapsed_secs: f32, phase_seed: f32) -> f32 {
    let wave = (elapsed_secs * 7.3 + phase_seed).sin() * 0.5
        + (elapsed_secs * 13.7 + phase_seed * 2.1).sin() * 0.35
        + (elapsed_secs * 23.1 + phase_seed * 3.7).sin() * 0.15;
    wave.clamp(-1.0, 1.0)
}

/// A [`FlickeringLight`] more than this distance from the camera is left at rest.
const FLICKER_CULL_DISTANCE: f32 = 45.0;
/// Extra cull radius beyond a point light's attenuation range.
const LIGHT_CULL_MARGIN: f32 = 20.0;
/// Maximum simultaneously visible clustered point lights.
const MAX_VISIBLE_POINT_LIGHTS: usize = 24;

/// Marks a medium static prop whose shadow casting is disabled beyond `max_distance` meters.
#[derive(Component, Clone, Copy, Debug)]
pub struct DistanceShadowCull {
    pub max_distance: f32,
}

/// Modulates every [`FlickeringLight`] when `enhancements.torch_flicker` is active and snaps
/// lights back to their unmodulated state when disabled. Distant lights are skipped and
/// shadow-casting lights keep a constant range so their cubemap cache stays valid.
pub fn update_flickering_lights(
    time: Res<Time>,
    enhancements: Res<RenderEnhancements>,
    view: Option<Res<AtmosphereView>>,
    mut lights: Query<(&FlickeringLight, &mut PointLight, &mut Transform)>,
    mut was_active: Local<bool>,
) {
    let active = enhancements.effective().torch_flicker;
    if !active && !*was_active {
        return;
    }
    let elapsed = time.elapsed_secs();
    let camera_position = view.map_or(Vec3::ZERO, |view| view.camera_position);
    let near_distance_sq = FLICKER_CULL_DISTANCE * FLICKER_CULL_DISTANCE;

    for (flicker, mut light, mut transform) in &mut lights {
        let near = flicker.base_translation.distance_squared(camera_position) <= near_distance_sq;
        if !active || !near {
            if light.intensity.to_bits() != flicker.base_intensity.to_bits() {
                light.intensity = flicker.base_intensity;
            }
            if light.range.to_bits() != flicker.base_range.to_bits() {
                light.range = flicker.base_range;
            }
            if light.color != flicker.base_color {
                light.color = flicker.base_color;
            }
            if transform.translation != flicker.base_translation {
                transform.translation = flicker.base_translation;
            }
            continue;
        }

        let amplitude = flicker.amplitude.max(0.0);
        let wave = flicker_wave(elapsed, flicker.phase_seed);
        light.intensity = flicker.base_intensity * (1.0 + wave * amplitude);

        let base = flicker.base_color.to_srgba();
        let warm_dip = (-wave).max(0.0);
        light.color = Color::Srgba(Srgba {
            red: base.red,
            green: base.green * (1.0 - 0.04 * warm_dip),
            blue: base.blue * (1.0 - 0.12 * warm_dip),
            alpha: base.alpha,
        });

        if light.shadow_maps_enabled {
            // Moving or changing range of a shadow caster every frame invalidates its
            // shadow cubemap cache; animate only intensity/color.
            light.range = flicker.base_range;
            transform.translation = flicker.base_translation;
        } else {
            light.range = flicker.base_range * (1.0 + wave * amplitude * 0.25);
            let jitter = Vec3::new(
                (elapsed * 17.1 + flicker.phase_seed).sin(),
                (elapsed * 13.7 + flicker.phase_seed * 1.7).sin() * 0.5,
                (elapsed * 19.3 + flicker.phase_seed * 2.3).sin(),
            ) * 0.015;
            transform.translation = flicker.base_translation + jitter;
        }
    }

    *was_active = active;
}

/// Hides point lights far beyond their attenuation radius so GPU light clustering only
/// processes nearby camp/corridor torches instead of all ~1,077 world lights.
#[allow(clippy::implicit_hasher)]
pub fn cull_distant_point_lights(
    view: Option<Res<AtmosphereView>>,
    mut lights: Query<(Entity, &PointLight, &Transform, &mut Visibility)>,
    mut hidden_by_cull: Local<std::collections::HashSet<Entity>>,
    mut last_camera_position: Local<Option<Vec3>>,
    mut candidates: Local<Vec<(Entity, f32)>>,
) {
    let camera_position = view.map_or(Vec3::ZERO, |view| view.camera_position);
    if let Some(last) = *last_camera_position
        && last.distance_squared(camera_position) < 0.25
    {
        return;
    }
    *last_camera_position = Some(camera_position);
    candidates.clear();
    for (entity, light, transform, _) in &lights {
        let max_distance = light.range.max(0.0) + LIGHT_CULL_MARGIN;
        let dist_sq = transform.translation.distance_squared(camera_position);
        if dist_sq <= max_distance * max_distance {
            candidates.push((entity, dist_sq));
        }
    }
    candidates.sort_by(|a, b| a.1.total_cmp(&b.1));
    let visible: std::collections::HashSet<Entity> = candidates
        .iter()
        .take(MAX_VISIBLE_POINT_LIGHTS)
        .map(|&(entity, _)| entity)
        .collect();
    for (entity, _, _, mut visibility) in &mut lights {
        let show = visible.contains(&entity);
        if !show {
            if *visibility != Visibility::Hidden {
                *visibility = Visibility::Hidden;
            }
            hidden_by_cull.insert(entity);
        } else if hidden_by_cull.remove(&entity) && *visibility == Visibility::Hidden {
            *visibility = Visibility::Visible;
        }
    }
    hidden_by_cull.retain(|&entity| lights.contains(entity));
}

/// Toggles shadow casting for medium static props based on camera distance.
pub fn update_distance_shadow_cull(
    view: Option<Res<AtmosphereView>>,
    mut commands: Commands,
    query: Query<(
        Entity,
        &Transform,
        &DistanceShadowCull,
        Option<&bevy_light::NotShadowCaster>,
    )>,
    mut last_camera_position: Local<Option<Vec3>>,
) {
    let Some(view) = view else {
        return;
    };
    let camera_position = view.camera_position;
    if let Some(last) = *last_camera_position
        && last.distance_squared(camera_position) < 1.0
    {
        return;
    }
    *last_camera_position = Some(camera_position);
    for (entity, transform, cull, not_caster) in &query {
        let cast = transform.translation.distance_squared(camera_position)
            <= cull.max_distance * cull.max_distance;
        if cast && not_caster.is_some() {
            commands
                .entity(entity)
                .remove::<bevy_light::NotShadowCaster>();
        } else if !cast && not_caster.is_none() {
            commands.entity(entity).insert(bevy_light::NotShadowCaster);
        }
    }
}

/// Grants dynamic shadow maps to the nearest warm point lights within 28 m and disables them
/// everywhere else according to the configured shadow budget.
pub fn update_dynamic_light_shadow_budget(
    view: Option<Res<AtmosphereView>>,
    enhancements: Res<RenderEnhancements>,
    mut lights: Query<(
        Entity,
        &Transform,
        &mut PointLight,
        Option<&FlickeringLight>,
    )>,
    mut selected: Local<Vec<Entity>>,
    mut candidates: Local<Vec<(Entity, f32)>>,
) {
    let active = enhancements.effective();
    let camera_position = view.map_or(Vec3::ZERO, |view| view.camera_position);

    selected.clear();
    if active.dynamic_torch_shadows && enhancements.max_shadow_point_lights > 0 {
        candidates.clear();
        candidates.extend(
            lights
                .iter()
                .filter_map(|(entity, transform, light, flicker)| {
                    flicker?;
                    let distance = transform.translation.distance(camera_position);
                    if distance > 28.0 + if light.shadow_maps_enabled { 2.0 } else { 0.0 } {
                        return None;
                    }
                    // Small bias for the current caster keeps shadow handoffs from thrashing.
                    let score =
                        (distance - if light.shadow_maps_enabled { 2.0 } else { 0.0 }).max(0.0);
                    Some((entity, score))
                }),
        );
        candidates.sort_by(|a, b| a.1.total_cmp(&b.1));
        selected.extend(
            candidates
                .iter()
                .take(enhancements.max_shadow_point_lights)
                .map(|&(entity, _)| entity),
        );
    }

    for (entity, _, mut light, _) in &mut lights {
        let should_cast = selected.contains(&entity);
        if light.shadow_maps_enabled != should_cast {
            light.shadow_maps_enabled = should_cast;
        }
    }
}
