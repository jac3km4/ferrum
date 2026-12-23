//! 24-hour day/night atmosphere, weather, sky, fog-zone blending, precipitation fields,
//! underwater presentation, and camera mode definitions.

use bevy_asset::RenderAssetUsages;
use bevy_camera::ClearColor;
use bevy_camera::visibility::Visibility;
use bevy_ecs::prelude::{Component, Local, Query, Res, ResMut, Resource, With, Without};
use bevy_light::{DirectionalLight, GlobalAmbientLight, VolumetricFog};
use bevy_mesh::{Mesh, PrimitiveTopology};
use bevy_pbr::{DistanceFog, FogFalloff};
use bevy_transform::components::Transform;
use ferrum_core::{WorldAabb, WorldClock};
use ferrum_world::FogZone;
use glam::{Quat, Vec2, Vec3};
use serde::{Deserialize, Serialize};

/// Active weather state driven by world clock and script overrides.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum WeatherKind {
    #[default]
    Clear,
    Overcast,
    Rain,
    Snow,
    Storm,
}

/// Derived weather modifiers consumed by rendering and precipitation systems.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WeatherSample {
    pub cloud_coverage: f32,
    pub rain_intensity: f32,
    pub snow_intensity: f32,
    pub sun_attenuation: f32,
    pub fog_multiplier: f32,
    pub lightning_factor: f32,
    pub wetness: f32,
}

/// Computes weather modifiers from active [`WeatherKind`] and intensity (`0..=1`).
pub fn weather_sample(kind: WeatherKind, intensity: f32) -> WeatherSample {
    let t = intensity.clamp(0.0, 1.0);
    match kind {
        WeatherKind::Clear => WeatherSample {
            cloud_coverage: 0.16 + 0.12 * t,
            rain_intensity: 0.0,
            snow_intensity: 0.0,
            sun_attenuation: 1.0,
            fog_multiplier: 1.0,
            lightning_factor: 0.0,
            wetness: 0.0,
        },
        WeatherKind::Overcast => WeatherSample {
            cloud_coverage: 0.62 + 0.18 * t,
            rain_intensity: 0.0,
            snow_intensity: 0.0,
            sun_attenuation: 0.55 - 0.12 * t,
            fog_multiplier: 1.12 + 0.2 * t,
            lightning_factor: 0.0,
            wetness: 0.15 * t,
        },
        WeatherKind::Rain => WeatherSample {
            cloud_coverage: 0.78 + 0.18 * t,
            rain_intensity: 0.35 + 0.65 * t,
            snow_intensity: 0.0,
            sun_attenuation: 0.34 - 0.1 * t,
            fog_multiplier: 1.35 + 0.45 * t,
            lightning_factor: 0.15 * t,
            wetness: 0.55 + 0.45 * t,
        },
        WeatherKind::Snow => WeatherSample {
            cloud_coverage: 0.72 + 0.2 * t,
            rain_intensity: 0.0,
            snow_intensity: 0.3 + 0.7 * t,
            sun_attenuation: 0.48 - 0.12 * t,
            fog_multiplier: 1.45 + 0.5 * t,
            lightning_factor: 0.0,
            wetness: 0.1 * t,
        },
        WeatherKind::Storm => WeatherSample {
            cloud_coverage: 0.92 + 0.08 * t,
            rain_intensity: 0.75 + 0.25 * t,
            snow_intensity: 0.0,
            sun_attenuation: 0.16 - 0.05 * t,
            fog_multiplier: 1.65 + 0.55 * t,
            lightning_factor: 0.65 + 0.35 * t,
            wetness: 1.0,
        },
    }
}

/// Computes a roll-free orientation whose forward axis (`-Z`) points along `-sun_direction`.
///
/// Aligning via `looking_to` with a world-up reference keeps the light's local X axis
/// horizontal, avoiding the antiparallel `+Z` singularity and induced roll twist of
/// `Quat::from_rotation_arc`, which would otherwise rotate Bevy's shadow cascade texel grid
/// around the light axis every frame.
#[must_use]
pub fn sun_light_rotation(sun_direction: Vec3) -> Quat {
    let light_dir = (-sun_direction).normalize_or_zero();
    if light_dir.length_squared() <= 0.5 {
        return Quat::IDENTITY;
    }
    let up = if light_dir.y.abs() > 0.999 {
        Vec3::X
    } else {
        Vec3::Y
    };
    Transform::IDENTITY.looking_to(light_dir, up).rotation
}

/// Output of [`evaluate_day_night`] for one in-game time of day.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DayNightSample {
    pub day_fraction: f32,
    pub sun_elevation_rad: f32,
    pub sun_azimuth_rad: f32,
    pub sun_direction: Vec3,
    pub day_factor: f32,
    pub night_factor: f32,
    pub sun_color: [f32; 3],
    pub sun_illuminance: f32,
    pub ambient_color: [f32; 3],
    pub ambient_brightness: f32,
    pub sky_top_color: [f32; 3],
    pub sky_horizon_color: [f32; 3],
    pub fog_color: [f32; 3],
}

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    if (edge1 - edge0).abs() < 1e-6 {
        return if x >= edge1 { 1.0 } else { 0.0 };
    }
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn mix3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

/// Evaluates the full 24-hour sky/lighting cycle for `seconds_of_day` (`0..86400`).
pub fn evaluate_day_night(seconds_of_day: f32) -> DayNightSample {
    let day = WorldClock::SECONDS_PER_DAY;
    let secs = seconds_of_day.rem_euclid(day);
    let day_fraction = secs / day;

    // Solar noon in Gothic's default Colony cycle is around 13:09.
    let noon_fraction = (13.0 + 9.0 / 60.0) / 24.0;
    let solar_phase = (day_fraction - noon_fraction) * std::f32::consts::TAU;
    let sin_elevation = solar_phase.cos();
    let sun_elevation_rad = sin_elevation * 0.95;
    let sun_azimuth_rad = day_fraction * std::f32::consts::TAU + 0.55;

    let day_factor = smoothstep(-0.12, 0.22, sin_elevation);
    let night_factor = 1.0 - day_factor;
    let elev_cos = sun_elevation_rad.cos();
    let sun_direction = Vec3::new(
        -sun_azimuth_rad.sin() * elev_cos,
        sun_elevation_rad.sin(),
        sun_azimuth_rad.cos() * elev_cos,
    )
    .normalize_or_zero();

    let twilight =
        smoothstep(-0.12, 0.12, sin_elevation) * (1.0 - smoothstep(0.18, 0.52, sin_elevation));
    let high_day = smoothstep(0.0, 0.72, sin_elevation);
    let sun_color = mix3([1.0, 0.52, 0.22], [1.0, 0.95, 0.84], high_day);
    let moonlight = [0.48, 0.62, 0.95];
    let sun_color = mix3(moonlight, sun_color, day_factor.max(twilight * 0.85));

    // Calibrated for Bevy's default `Exposure::BLENDER` (EV100 ~9.7). Earth daylight is
    // ~85k lux at EV100 15; compressing noon here to ~17k keeps direct sun from burning
    // out stone and grass while preserving warm torch point-light readability.
    let sun_illuminance =
        day_factor * (6_000.0 + 11_000.0 * high_day) + twilight * 2_800.0 + night_factor * 260.0;

    let ambient_color = mix3([0.16, 0.21, 0.36], [0.62, 0.68, 0.80], day_factor);
    let ambient_brightness = 150.0 + day_factor * 900.0 + twilight * 140.0;

    let sky_top_day = [0.15, 0.36, 0.70];
    let sky_top_night = [0.012, 0.022, 0.060];
    let sky_horizon_day = [0.62, 0.74, 0.86];
    let sky_horizon_night = [0.028, 0.047, 0.105];
    let sky_top_color = mix3(sky_top_night, sky_top_day, day_factor);
    let mut sky_horizon_color = mix3(sky_horizon_night, sky_horizon_day, day_factor);
    sky_horizon_color = mix3(sky_horizon_color, [0.95, 0.48, 0.24], twilight * 0.62);

    let fog_color = mix3([0.035, 0.05, 0.095], [0.56, 0.64, 0.74], day_factor);

    DayNightSample {
        day_fraction,
        sun_elevation_rad,
        sun_azimuth_rad,
        sun_direction,
        day_factor,
        night_factor,
        sun_color,
        sun_illuminance,
        ambient_color,
        ambient_brightness,
        sky_top_color,
        sky_horizon_color,
        fog_color,
    }
}

/// Active camera rig preset (all 13 `Camera.dat` behavioral modes plus free-fly/climb helpers).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum CameraMode {
    #[default]
    ThirdPerson,
    FirstPerson,
    FreeFly,
    Dialog,
    Inventory,
    Fight,
    Magic,
    Ranged,
    Climb,
    Swim,
    Dive,
    Fall,
    Death,
    Cutscene,
    Mobsi,
}

impl CameraMode {
    /// The 13 canonical `Camera.dat` behavioral modes (`ThirdPerson` is Gothic's `Normal`
    /// mode and `Fight` is `Melee`).
    pub const CANONICAL_MODES: [Self; 13] = [
        Self::Dialog,
        Self::ThirdPerson,
        Self::Inventory,
        Self::Fight,
        Self::Ranged,
        Self::Magic,
        Self::Mobsi,
        Self::Death,
        Self::Swim,
        Self::Dive,
        Self::Fall,
        Self::Cutscene,
        Self::FirstPerson,
    ];

    /// Returns the `Camera.dat` `CCAMSYS` instance name for this mode.
    #[must_use]
    pub fn preset_name(self) -> &'static str {
        match self {
            Self::Dialog => "CAMMODDIALOG",
            Self::ThirdPerson => "CAMMODNORMAL",
            Self::FirstPerson => "CAMMODFIRSTPERSON",
            Self::FreeFly => "CAMMODFREEFLY",
            Self::Inventory => "CAMMODINVENTORY",
            Self::Fight => "CAMMODMELEE",
            Self::Magic => "CAMMODMAGIC",
            Self::Ranged => "CAMMODRANGED",
            Self::Climb => "CAMMODCLIMB",
            Self::Swim => "CAMMODSWIM",
            Self::Dive => "CAMMODDIVE",
            Self::Fall => "CAMMODFALL",
            Self::Death => "CAMMODDEATH",
            Self::Cutscene => "CAMMODCUTSCENE",
            Self::Mobsi => "CAMMODMOBDEFAULT",
        }
    }

    /// Returns the canonical mode closest to a `Camera.dat` preset name.
    #[must_use]
    pub fn from_preset_name(name: &str) -> Option<Self> {
        let upper = name.to_ascii_uppercase();
        match upper.as_str() {
            "CAMMODDIALOG" => Some(Self::Dialog),
            "CAMMODNORMAL" | "CAMMODRUN" | "CAMMODLOOKBACK" => Some(Self::ThirdPerson),
            "CAMMODFIRSTPERSON" => Some(Self::FirstPerson),
            "CAMMODINVENTORY" => Some(Self::Inventory),
            "CAMMODMELEE" | "CAMMODMELEEMULT" => Some(Self::Fight),
            "CAMMODMAGIC" => Some(Self::Magic),
            "CAMMODRANGED" | "CAMMODRANGEDSHORT" => Some(Self::Ranged),
            "CAMMODCLIMB" => Some(Self::Climb),
            "CAMMODSWIM" => Some(Self::Swim),
            "CAMMODDIVE" => Some(Self::Dive),
            "CAMMODFALL" | "CAMMODJUMP" | "CAMMODJUMPUP" => Some(Self::Fall),
            "CAMMODDEATH" => Some(Self::Death),
            "CAMMODCUTSCENE" => Some(Self::Cutscene),
            other if other.starts_with("CAMMODMOB") => Some(Self::Mobsi),
            _ => None,
        }
    }
}

/// One sampled fog-zone volume used for pure fog blending.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FogZoneSample {
    pub bounds: WorldAabb,
    pub inner_range: f32,
    pub outer_range: f32,
    pub color: [u8; 4],
    pub fade_out_sky: bool,
    pub override_color: bool,
}

/// Resolved fog-zone blend contribution for the current camera/hero position.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FogZoneContribution {
    pub blend: f32,
    pub inner_range: f32,
    pub outer_range: f32,
    pub color: [u8; 4],
    pub fade_out_sky: bool,
    pub override_color: bool,
}

fn distance_to_aabb(point: Vec3, bounds: WorldAabb) -> f32 {
    let closest = point.clamp(bounds.min, bounds.max);
    point.distance(closest)
}

/// Resolves the strongest fog zone affecting `position`, blending smoothly from
/// `inner_range` to `outer_range` outside the zone's bounding box.
pub fn resolve_fog_zone(position: Vec3, zones: &[FogZoneSample]) -> Option<FogZoneContribution> {
    let mut best: Option<FogZoneContribution> = None;
    for zone in zones {
        let dist = distance_to_aabb(position, zone.bounds);
        let outer = zone.outer_range.max(zone.inner_range + 0.01).max(0.1);
        let inner = zone.inner_range.clamp(0.0, outer);
        let blend = 1.0 - smoothstep(inner, outer, dist);
        if blend <= 0.001 {
            continue;
        }
        let contribution = FogZoneContribution {
            blend,
            inner_range: inner,
            outer_range: outer,
            color: zone.color,
            fade_out_sky: zone.fade_out_sky,
            override_color: zone.override_color,
        };
        if best.is_none_or(|current| contribution.blend > current.blend) {
            best = Some(contribution);
        }
    }
    best
}

/// Deterministic lightning flash envelope for storm weather at `elapsed_secs`.
pub fn lightning_flash_at(elapsed_secs: f32, lightning_factor: f32) -> f32 {
    if lightning_factor <= 0.001 {
        return 0.0;
    }
    let rate = 0.75;
    let cell_time = elapsed_secs * rate;
    let cell = cell_time.floor();
    let phase = cell_time - cell;
    let seed = ((cell * 12.9898).sin() * 43_758.547).fract().abs();
    if seed < 0.72 {
        return 0.0;
    }
    let double_pulse = if phase < 0.055 {
        (1.0 - phase / 0.055).powi(3)
    } else if (0.095..0.14).contains(&phase) {
        0.65 * (1.0 - (phase - 0.095) / 0.045).powi(2)
    } else {
        0.0
    };
    (double_pulse * lightning_factor).clamp(0.0, 1.0)
}

/// World atmosphere, day/night, fog, weather, and sky rendering parameters.
#[derive(Resource, Clone, Debug)]
pub struct AtmosphereState {
    pub weather: WeatherKind,
    pub weather_intensity: f32,
    pub fog_start: f32,
    pub fog_end: f32,
    pub sun_elevation_rad: f32,
    pub sun_azimuth_rad: f32,
    /// Base fog start before weather/zone modifiers.
    pub base_fog_start: f32,
    /// Base fog end before weather/zone modifiers.
    pub base_fog_end: f32,
    pub day_fraction: f32,
    pub day_factor: f32,
    pub night_factor: f32,
    pub is_day: bool,
    pub sun_direction: Vec3,
    pub sun_color: [f32; 3],
    pub sun_illuminance: f32,
    pub ambient_color: [f32; 3],
    pub ambient_brightness: f32,
    pub sky_top_color: [f32; 3],
    pub sky_horizon_color: [f32; 3],
    pub fog_color: [f32; 3],
    pub cloud_offset: Vec2,
    pub cloud_coverage: f32,
    pub rain_intensity: f32,
    pub snow_intensity: f32,
    pub storm_factor: f32,
    pub wetness: f32,
    pub lightning_flash: f32,
    pub underwater: bool,
    pub camera_position: Vec3,
    pub active_fog_zone: Option<FogZoneContribution>,
}

impl Default for AtmosphereState {
    fn default() -> Self {
        let mut state = Self {
            weather: WeatherKind::Clear,
            weather_intensity: 0.0,
            fog_start: 40.0,
            fog_end: 240.0,
            sun_elevation_rad: 0.65,
            sun_azimuth_rad: 0.8,
            base_fog_start: 40.0,
            base_fog_end: 240.0,
            day_fraction: 8.0 / 24.0,
            day_factor: 1.0,
            night_factor: 0.0,
            is_day: true,
            sun_direction: Vec3::new(0.3, 0.8, 0.3).normalize(),
            sun_color: [1.0, 0.95, 0.84],
            sun_illuminance: 14_000.0,
            ambient_color: [0.62, 0.68, 0.80],
            ambient_brightness: 450.0,
            sky_top_color: [0.15, 0.36, 0.70],
            sky_horizon_color: [0.62, 0.74, 0.86],
            fog_color: [0.56, 0.64, 0.74],
            cloud_offset: Vec2::ZERO,
            cloud_coverage: 0.2,
            rain_intensity: 0.0,
            snow_intensity: 0.0,
            storm_factor: 0.0,
            wetness: 0.0,
            lightning_flash: 0.0,
            underwater: false,
            camera_position: Vec3::ZERO,
            active_fog_zone: None,
        };
        state.recompute(8.0 * 3600.0, 0.0);
        state
    }
}

impl AtmosphereState {
    /// Recomputes all derived lighting/sky/fog fields from the world clock and weather.
    pub fn recompute(&mut self, seconds_of_day: f32, elapsed_secs: f32) {
        let day = evaluate_day_night(seconds_of_day);
        let weather = weather_sample(self.weather, self.weather_intensity);
        let lightning_flash = lightning_flash_at(elapsed_secs, weather.lightning_factor);
        self.lightning_flash = lightning_flash;
        self.day_fraction = day.day_fraction;
        self.day_factor = day.day_factor;
        self.night_factor = day.night_factor;
        self.is_day = (4.0..=21.0).contains(&(day.day_fraction * 24.0));
        self.sun_elevation_rad = day.sun_elevation_rad;
        self.sun_azimuth_rad = day.sun_azimuth_rad;
        self.sun_direction = day.sun_direction;
        self.sun_color = day.sun_color;
        self.sun_illuminance =
            day.sun_illuminance * weather.sun_attenuation + lightning_flash * 2_500.0;
        self.ambient_color = day.ambient_color;
        self.ambient_brightness = day.ambient_brightness * (0.55 + 0.45 * weather.sun_attenuation);
        self.cloud_coverage = weather.cloud_coverage;
        self.cloud_offset = Vec2::new(elapsed_secs * 0.0045, elapsed_secs * 0.0028);
        self.rain_intensity = weather.rain_intensity;
        self.snow_intensity = weather.snow_intensity;
        self.storm_factor = if matches!(self.weather, WeatherKind::Storm) {
            0.65 + 0.35 * self.weather_intensity.clamp(0.0, 1.0)
        } else {
            self.weather_intensity.clamp(0.0, 1.0) * 0.45
        };
        self.wetness = weather.wetness;

        let mut sky_top = day.sky_top_color;
        let mut sky_horizon = day.sky_horizon_color;
        let mut fog_color = day.fog_color;
        sky_top = mix3(sky_top, [0.24, 0.27, 0.31], self.storm_factor * 0.55);
        sky_horizon = mix3(sky_horizon, [0.34, 0.37, 0.41], self.storm_factor * 0.55);
        fog_color = mix3(fog_color, [0.25, 0.28, 0.31], self.storm_factor * 0.45);

        let fog_multiplier = weather.fog_multiplier.max(0.25);
        self.fog_start = (self.base_fog_start / fog_multiplier).max(1.0);
        self.fog_end = (self.base_fog_end / fog_multiplier).max(self.fog_start + 8.0);

        if let Some(zone) = self.active_fog_zone {
            let zone_color = [
                f32::from(zone.color[0]) / 255.0,
                f32::from(zone.color[1]) / 255.0,
                f32::from(zone.color[2]) / 255.0,
            ];
            let blend = zone.blend.clamp(0.0, 1.0);
            let zone_end = zone.outer_range.max(zone.inner_range + 4.0);
            self.fog_start = self.fog_start + (zone.inner_range - self.fog_start) * blend;
            self.fog_end = self.fog_end + (zone_end - self.fog_end) * blend;
            if zone.override_color {
                fog_color = mix3(fog_color, zone_color, blend);
            }
            if zone.fade_out_sky {
                sky_horizon = mix3(sky_horizon, zone_color, blend);
                sky_top = mix3(
                    sky_top,
                    [
                        zone_color[0] * 0.7,
                        zone_color[1] * 0.7,
                        zone_color[2] * 0.7,
                    ],
                    blend,
                );
            }
        }

        if self.underwater {
            sky_top = [0.01, 0.10, 0.14];
            sky_horizon = [0.02, 0.20, 0.24];
            fog_color = [0.02, 0.17, 0.22];
            self.fog_start = 0.5;
            self.fog_end = 22.0;
            self.ambient_color = [0.08, 0.22, 0.28];
            self.ambient_brightness *= 0.55;
        }

        self.sky_top_color = sky_top;
        self.sky_horizon_color = sky_horizon;
        self.fog_color = fog_color;
    }
}

/// Per-frame view/camera state supplied by the game binary.
#[derive(Resource, Clone, Debug)]
pub struct AtmosphereView {
    pub camera_position: Vec3,
    pub focus_position: Vec3,
    pub underwater: bool,
}

impl Default for AtmosphereView {
    fn default() -> Self {
        Self {
            camera_position: Vec3::ZERO,
            focus_position: Vec3::ZERO,
            underwater: false,
        }
    }
}

/// Marker component for the dynamic sun light driven by [`AtmosphereState`].
#[derive(Component, Clone, Copy, Debug, Default)]
pub struct SunLight;

/// Component tagging a precipitation geometry field updated with rain/snow intensity.
#[derive(Component, Clone, Copy, Debug)]
pub struct WeatherRainField {
    pub height: f32,
    pub speed: f32,
}

impl Default for WeatherRainField {
    fn default() -> Self {
        Self {
            height: 36.0,
            speed: 18.0,
        }
    }
}

/// Builds a reusable precipitation field mesh made of thin falling streaks.
pub fn build_precipitation_mesh() -> Mesh {
    const STREAKS: usize = 360;
    let mut positions: Vec<[f32; 3]> = Vec::new();
    let mut indices: Vec<u32> = Vec::new();
    let mut state = 0x1234_5678u32;
    let mut next = || {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (state >> 8) as f32 / 16_777_216.0
    };
    for _ in 0..STREAKS {
        let x = (next() - 0.5) * 42.0;
        let z = (next() - 0.5) * 42.0;
        let y = (next() - 0.5) * 36.0;
        let len = 0.55 + next() * 0.85;
        let w = 0.016;
        let base = positions.len() as u32;
        positions.extend_from_slice(&[
            [x - w, y, z],
            [x + w, y, z],
            [x - w * 0.4, y + len, z + 0.12],
            [x + w * 0.4, y + len, z + 0.12],
        ]);
        indices.extend_from_slice(&[base, base + 1, base + 2, base + 2, base + 1, base + 3]);
    }
    Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::default(),
    )
    .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
    .with_inserted_indices(bevy_mesh::Indices::U32(indices))
}

/// Updates [`AtmosphereState`] from the simulation clock and nearby `FogZone` volumes.
pub fn update_atmosphere_state(
    clock: Res<WorldClock>,
    time: Res<bevy_time::Time>,
    view: Res<AtmosphereView>,
    zones: Query<&FogZone>,
    mut state: ResMut<AtmosphereState>,
    mut zone_samples: Local<Vec<FogZoneSample>>,
) {
    zone_samples.clear();
    zone_samples.extend(zones.iter().map(|z| FogZoneSample {
        bounds: z.bounds,
        inner_range: z.inner_range,
        outer_range: z.outer_range,
        color: z.color,
        fade_out_sky: z.fade_out_sky,
        override_color: z.override_color,
    }));
    state.active_fog_zone = resolve_fog_zone(view.focus_position, zone_samples.as_slice());
    state.camera_position = view.camera_position;
    state.underwater = view.underwater;
    state.recompute(clock.seconds_of_day, time.elapsed_secs());
}

/// Applies derived atmosphere state to lights, clear color, camera fog, and rain fields.
#[allow(clippy::too_many_arguments)]
pub fn apply_atmosphere_to_scene(
    state: Res<AtmosphereState>,
    time: Res<bevy_time::Time>,
    mut clear_color: Option<ResMut<ClearColor>>,
    mut ambient: Option<ResMut<GlobalAmbientLight>>,
    mut sun_lights: Query<
        (&mut DirectionalLight, &mut Transform),
        (With<SunLight>, Without<WeatherRainField>),
    >,
    mut camera_fogs: Query<&mut DistanceFog>,
    mut volumetric_fogs: Query<&mut VolumetricFog>,
    mut rain_fields: Query<
        (&mut Transform, &mut Visibility, &WeatherRainField),
        (With<WeatherRainField>, Without<SunLight>),
    >,
) {
    let fog_srgb = [state.fog_color[0], state.fog_color[1], state.fog_color[2]];
    let clear = bevy_color::Color::srgb(fog_srgb[0], fog_srgb[1], fog_srgb[2]);
    if let Some(clear_color) = clear_color.as_deref_mut()
        && clear_color.0 != clear
    {
        clear_color.0 = clear;
    }
    if let Some(ambient) = ambient.as_deref_mut() {
        let ambient_color = bevy_color::Color::srgb(
            state.ambient_color[0],
            state.ambient_color[1],
            state.ambient_color[2],
        );
        if ambient.color != ambient_color {
            ambient.color = ambient_color;
        }
        if (ambient.brightness - state.ambient_brightness).abs() > f32::EPSILON {
            ambient.brightness = state.ambient_brightness;
        }
    }

    let rotation = sun_light_rotation(state.sun_direction);
    let sun_color =
        bevy_color::Color::srgb(state.sun_color[0], state.sun_color[1], state.sun_color[2]);
    let illuminance = state.sun_illuminance.max(0.05);
    for (mut light, mut transform) in &mut sun_lights {
        if light.color != sun_color {
            light.color = sun_color;
        }
        if (light.illuminance - illuminance).abs() > f32::EPSILON {
            light.illuminance = illuminance;
        }
        if transform.rotation != rotation {
            transform.rotation = rotation;
        }
    }

    let desired_fog_color = if state.underwater {
        bevy_color::Color::srgba(0.02, 0.18, 0.22, 0.92)
    } else {
        clear
    };
    let desired_start = state.fog_start.max(0.1);
    let desired_end = state.fog_end.max(state.fog_start + 1.0);
    for mut fog in &mut camera_fogs {
        let falloff_matches = if state.underwater {
            matches!(fog.falloff, FogFalloff::Exponential { density } if (density - 0.085).abs() < f32::EPSILON)
        } else {
            matches!(fog.falloff, FogFalloff::Linear { start, end } if (start - desired_start).abs() <= f32::EPSILON && (end - desired_end).abs() <= f32::EPSILON)
        };
        if fog.color != desired_fog_color || !falloff_matches {
            fog.color = desired_fog_color;
            fog.falloff = if state.underwater {
                FogFalloff::Exponential { density: 0.085 }
            } else {
                FogFalloff::Linear {
                    start: desired_start,
                    end: desired_end,
                }
            };
        }
    }

    // Bevy 0.20.1's volumetric fog shader adds an ambient term that is strongest at
    // zero ray length (near the camera) and ignores density/exposure. Never write a
    // non-zero ambient intensity; directional/point in-scattering still applies.
    for mut fog in &mut volumetric_fogs {
        if fog.ambient_intensity != 0.0 {
            fog.ambient_intensity = 0.0;
        }
    }

    let precipitation = (state.rain_intensity + state.snow_intensity).clamp(0.0, 1.0);
    let snowing = state.snow_intensity > state.rain_intensity;
    let elapsed = time.elapsed_secs();
    for (mut transform, mut visibility, field) in &mut rain_fields {
        if precipitation <= 0.02 {
            if *visibility != Visibility::Hidden {
                *visibility = Visibility::Hidden;
            }
            continue;
        }
        if *visibility != Visibility::Visible {
            *visibility = Visibility::Visible;
        }
        let speed = if snowing {
            field.speed * 0.22
        } else {
            field.speed
        };
        let y_offset = -((elapsed * speed) % field.height.max(1.0));
        let desired_translation =
            state.camera_position + Vec3::new(0.0, y_offset + field.height * 0.35, 0.0);
        let desired_scale = Vec3::splat(1.0 + precipitation * 0.35);
        if transform.translation != desired_translation {
            transform.translation = desired_translation;
        }
        if transform.scale != desired_scale {
            transform.scale = desired_scale;
        }
    }
}
