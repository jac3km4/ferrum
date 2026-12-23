//! Stylized PBR water material extension (`FerrumWaterExt`).

use bevy_asset::{Asset, AssetId, Assets, Handle};
use bevy_color::Color;
use bevy_ecs::prelude::{Local, Res, ResMut};
use bevy_image::Image;
use bevy_material::AlphaMode;
use bevy_pbr::{ExtendedMaterial, MaterialExtension, StandardMaterial};
use bevy_reflect::Reflect;
use bevy_render::render_resource::{AsBindGroup, ShaderType};
use bevy_shader::ShaderRef;
use ferrum_assets::MaterialDesc;
use glam::{UVec3, Vec3, Vec4};

use crate::atmosphere::AtmosphereState;
use crate::enhancements::RenderEnhancements;

const WATER_SHADER_PATH: &str = "embedded://ferrum_render/shaders/water.wesl";
const WATER_VERT_SHADER_PATH: &str = "embedded://ferrum_render/shaders/water_vert.wesl";

/// Shader feature bit flags packed into [`WaterUniforms::feature_flags`].
pub mod water_fx {
    /// Analytical multi-octave wave normals and rain ripples.
    pub const NORMALS: u32 = 1 << 0;
    /// Depth-prepass absorption and animated shoreline foam.
    pub const DEPTH_FOAM: u32 = 1 << 1;
    /// Screen-space refraction and underwater caustics.
    pub const REFRACTION_CAUSTICS: u32 = 1 << 2;
    /// Analytical sky reflections.
    pub const SKY_REFLECTION: u32 = 1 << 3;
    /// Vertex wave displacement.
    pub const VERTEX_WAVES: u32 = 1 << 4;
    /// All water shader effects enabled.
    pub const ALL: u32 = NORMALS | DEPTH_FOAM | REFRACTION_CAUSTICS | SKY_REFLECTION | VERTEX_WAVES;
}

/// Uniform parameters uploaded at binding slot 100 for [`FerrumWaterExt`].
#[derive(ShaderType, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct WaterUniforms {
    /// Deep-water absorption/scattering tint (rgb) and base opacity (a).
    pub deep_tint: Vec4,
    /// Shallow water body tint (rgb) and Beer-Lambert absorption density (a).
    pub shallow_tint: Vec4,
    /// Sun direction (xyz) and day factor (w).
    pub sun_dir_and_day: Vec4,
    /// Sun color (rgb) and specular/reflection strength (w).
    pub sun_color_and_spec: Vec4,
    /// Sky zenith color (rgb) and storm factor (w).
    pub sky_top: Vec4,
    /// Sky horizon color (rgb) and wetness (w).
    pub sky_horizon: Vec4,
    /// Wave amplitude, speed, Fresnel power, and elapsed time.
    pub wave_params: Vec4,
    /// Rain foam strength, underwater amount, refraction strength, shoreline depth.
    pub foam_and_fx: Vec4,
    /// Bitmask of active [`water_fx`] flags.
    pub feature_flags: u32,
    /// Explicit padding to keep the uniform struct 16-byte aligned.
    pub padding: UVec3,
}

impl Default for WaterUniforms {
    fn default() -> Self {
        Self {
            deep_tint: Vec4::new(0.02, 0.075, 0.10, 0.80),
            shallow_tint: Vec4::new(0.10, 0.26, 0.24, 0.95),
            sun_dir_and_day: Vec4::new(0.3, 0.8, 0.3, 1.0),
            sun_color_and_spec: Vec4::new(1.0, 0.95, 0.84, 0.90),
            sky_top: Vec4::new(0.15, 0.36, 0.70, 0.0),
            sky_horizon: Vec4::new(0.62, 0.74, 0.86, 0.0),
            wave_params: Vec4::new(0.04, 1.2, 4.0, 0.0),
            foam_and_fx: Vec4::new(0.0, 0.0, 0.035, 0.38),
            feature_flags: water_fx::ALL,
            padding: UVec3::ZERO,
        }
    }
}

/// Dedicated water-pass PBR material extension.
#[derive(Asset, AsBindGroup, Reflect, Debug, Clone, Default)]
pub struct FerrumWaterExt {
    #[uniform(100)]
    pub uniforms: WaterUniforms,
}

impl MaterialExtension for FerrumWaterExt {
    fn vertex_shader() -> ShaderRef {
        WATER_VERT_SHADER_PATH.into()
    }

    fn fragment_shader() -> ShaderRef {
        WATER_SHADER_PATH.into()
    }

    fn deferred_fragment_shader() -> ShaderRef {
        WATER_SHADER_PATH.into()
    }
}

/// Canonical water material type.
pub type FerrumWaterMaterial = ExtendedMaterial<StandardMaterial, FerrumWaterExt>;

/// Packs the active [`RenderEnhancements`] switches into water shader feature bits.
#[must_use]
pub fn water_feature_flags(enhancements: &RenderEnhancements) -> u32 {
    if !enhancements.enabled {
        return 0;
    }
    let mut flags = 0u32;
    if enhancements.water_normals {
        flags |= water_fx::NORMALS;
    }
    if enhancements.water_depth_foam {
        flags |= water_fx::DEPTH_FOAM;
    }
    if enhancements.water_refraction_caustics {
        flags |= water_fx::REFRACTION_CAUSTICS;
    }
    if enhancements.water_sky_reflection {
        flags |= water_fx::SKY_REFLECTION;
    }
    if enhancements.water_vertex_waves {
        flags |= water_fx::VERTEX_WAVES;
    }
    flags
}

/// Translates a water [`MaterialDesc`] into a Bevy 0.20 [`FerrumWaterMaterial`].
pub fn build_water_material(
    desc: &MaterialDesc,
    texture: Option<Handle<Image>>,
) -> FerrumWaterMaterial {
    ExtendedMaterial {
        base: StandardMaterial {
            base_color: Color::srgba_u8(desc.color[0], desc.color[1], desc.color[2], 210),
            base_color_texture: texture,
            perceptual_roughness: 0.08,
            metallic: 0.0,
            reflectance: 0.75,
            // A non-zero sentinel routes water through the Transmissive3d phase when
            // `ScreenSpaceTransmission` is active so `view_transmission_texture` is available for
            // screen-space refraction. The shader zeroes it before PBR lighting to avoid double
            // counting.
            specular_transmission: 0.001,
            alpha_mode: AlphaMode::Blend,
            double_sided: true,
            cull_mode: None,
            ..StandardMaterial::default()
        },
        extension: FerrumWaterExt {
            uniforms: WaterUniforms::default(),
        },
    }
}

/// Advances water uniforms (time, weather tint, sun/sky reflection inputs, and shader flags)
/// across all active water materials.
pub fn update_water_time(
    atmosphere: Option<Res<AtmosphereState>>,
    enhancements: Option<Res<RenderEnhancements>>,
    mut materials: ResMut<Assets<FerrumWaterMaterial>>,
    mut changed: Local<Vec<AssetId<FerrumWaterMaterial>>>,
) {
    let active = enhancements
        .as_deref()
        .map_or_else(RenderEnhancements::modern, RenderEnhancements::effective);
    let state = atmosphere.as_deref();

    let (rain, waves, underwater): (f32, f32, f32) = state.map_or((0.0, 1.0, 0.0), |state| {
        (
            state.rain_intensity.max(state.snow_intensity),
            1.0 + state.wetness * 0.45 + state.storm_factor * 0.35,
            if state.underwater { 0.85 } else { 0.0 },
        )
    });
    let day_factor = state.map_or(1.0, |state| state.day_factor);
    let wetness = state.map_or(0.0, |state| state.wetness);
    let storm_factor = state.map_or(0.0, |state| state.storm_factor);
    let sun_dir = state.map_or(Vec3::new(0.3, 0.8, 0.3).normalize(), |state| {
        state.sun_direction
    });
    let sun_color = state.map_or([1.0, 0.95, 0.84], |state| state.sun_color);
    let sky_top = state.map_or([0.15, 0.36, 0.70], |state| state.sky_top_color);
    let sky_horizon = state.map_or([0.62, 0.74, 0.86], |state| state.sky_horizon_color);
    let rain_clamped = rain.clamp(0.0, 1.0);
    let flags = water_feature_flags(&active);
    let spec_strength = (0.90 - storm_factor * 0.35).max(0.25);
    let snap = |value: f32, step: f32| (value / step).round() * step;
    let desired = WaterUniforms {
        deep_tint: Vec4::new(0.02, 0.075, 0.10, 0.80),
        shallow_tint: Vec4::new(0.10, 0.26, 0.24, 0.90 + snap(rain_clamped, 0.02) * 0.35),
        sun_dir_and_day: Vec4::new(
            snap(sun_dir.x, 0.02),
            snap(sun_dir.y, 0.02),
            snap(sun_dir.z, 0.02),
            snap(day_factor, 0.02),
        ),
        sun_color_and_spec: Vec4::new(
            snap(sun_color[0], 0.02),
            snap(sun_color[1], 0.02),
            snap(sun_color[2], 0.02),
            snap(spec_strength, 0.02),
        ),
        sky_top: Vec4::new(
            snap(sky_top[0], 0.02),
            snap(sky_top[1], 0.02),
            snap(sky_top[2], 0.02),
            snap(storm_factor, 0.02),
        ),
        sky_horizon: Vec4::new(
            snap(sky_horizon[0], 0.02),
            snap(sky_horizon[1], 0.02),
            snap(sky_horizon[2], 0.02),
            snap(wetness, 0.02),
        ),
        wave_params: Vec4::new(
            0.04 * snap(waves, 0.02),
            1.2 + snap(rain, 0.02) * 0.8,
            4.0,
            0.0,
        ),
        foam_and_fx: Vec4::new(
            snap(rain_clamped, 0.02),
            snap(underwater.clamp(0.0, 1.0), 0.02),
            0.035,
            0.34 + snap(rain, 0.02) * 0.25,
        ),
        feature_flags: flags,
        padding: UVec3::ZERO,
    };

    changed.clear();
    for (id, material) in materials.iter() {
        if material.extension.uniforms != desired {
            changed.push(id);
        }
    }
    for id in changed.drain(..) {
        if let Some(mut material) = materials.get_mut(id) {
            material.extension.uniforms = desired;
        }
    }
}
