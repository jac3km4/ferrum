//! Procedural sky dome material extension with day/night gradient, sun glow, and cloud scroll.

use bevy_asset::{Asset, AssetId, Assets};
use bevy_color::Color;
use bevy_ecs::prelude::{Local, Res, ResMut};
use bevy_material::{AlphaMode, OpaqueRendererMethod};
use bevy_pbr::{ExtendedMaterial, MaterialExtension, StandardMaterial};
use bevy_reflect::Reflect;
use bevy_render::render_resource::{AsBindGroup, ShaderType};
use bevy_shader::ShaderRef;
use glam::{UVec3, Vec4};

use crate::atmosphere::AtmosphereState;
use crate::enhancements::RenderEnhancements;

const SKY_SHADER_PATH: &str = "embedded://ferrum_render/shaders/sky.wesl";

/// Shader feature bit flags packed into [`SkyUniforms::feature_flags`].
pub mod sky_fx {
    /// Procedural night starfield and moon disc/halo.
    pub const NIGHT_STARS_MOON: u32 = 1 << 0;
}

/// Uniform parameters uploaded at binding slot 100 for [`FerrumSkyExt`].
#[derive(ShaderType, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct SkyUniforms {
    pub sun_dir: Vec4,
    pub sun_color: Vec4,
    pub sky_top: Vec4,
    pub sky_horizon: Vec4,
    pub cloud_params: Vec4,
    pub camera_pos: Vec4,
    /// Bitmask of active [`sky_fx`] switches.
    pub feature_flags: u32,
    pub padding: UVec3,
}

impl Default for SkyUniforms {
    fn default() -> Self {
        Self {
            sun_dir: Vec4::new(0.3, 0.8, 0.3, 1.0),
            sun_color: Vec4::new(1.0, 0.95, 0.82, 1.0),
            sky_top: Vec4::new(0.18, 0.38, 0.68, 0.0),
            sky_horizon: Vec4::new(0.62, 0.72, 0.84, 0.0),
            cloud_params: Vec4::new(0.0, 0.0, 0.35, 0.0),
            camera_pos: Vec4::new(0.0, 0.0, 0.0, 0.0),
            feature_flags: sky_fx::NIGHT_STARS_MOON,
            padding: UVec3::ZERO,
        }
    }
}

/// Packs active [`RenderEnhancements`] switches into sky shader feature bits.
#[must_use]
pub fn sky_feature_flags(enhancements: &RenderEnhancements) -> u32 {
    if enhancements.enabled && enhancements.night_sky_stars_moon {
        sky_fx::NIGHT_STARS_MOON
    } else {
        0
    }
}

/// Procedural sky dome material extension.
#[derive(Asset, AsBindGroup, Reflect, Debug, Clone, Default)]
pub struct FerrumSkyExt {
    #[uniform(100)]
    pub uniforms: SkyUniforms,
}

impl MaterialExtension for FerrumSkyExt {
    fn fragment_shader() -> ShaderRef {
        SKY_SHADER_PATH.into()
    }

    fn deferred_fragment_shader() -> ShaderRef {
        SKY_SHADER_PATH.into()
    }
}

/// Canonical sky material type.
pub type FerrumSkyMaterial = ExtendedMaterial<StandardMaterial, FerrumSkyExt>;

/// Builds an unlit, double-sided sky dome material that follows the camera.
pub fn build_sky_material() -> FerrumSkyMaterial {
    ExtendedMaterial {
        base: StandardMaterial {
            base_color: Color::WHITE,
            unlit: true,
            fog_enabled: false,
            cull_mode: None,
            alpha_mode: AlphaMode::Opaque,
            opaque_render_method: OpaqueRendererMethod::Forward,
            ..StandardMaterial::default()
        },
        extension: FerrumSkyExt {
            uniforms: SkyUniforms::default(),
        },
    }
}

/// Pushes the latest [`AtmosphereState`] values into every active sky material.
pub fn update_sky_materials(
    state: Res<AtmosphereState>,
    enhancements: Option<Res<RenderEnhancements>>,
    mut materials: ResMut<Assets<FerrumSkyMaterial>>,
    mut changed: Local<Vec<AssetId<FerrumSkyMaterial>>>,
) {
    let active = enhancements
        .as_deref()
        .map_or_else(RenderEnhancements::modern, RenderEnhancements::effective);
    let flags = sky_feature_flags(&active);
    let desired = SkyUniforms {
        sun_dir: Vec4::new(
            state.sun_direction.x,
            state.sun_direction.y,
            state.sun_direction.z,
            state.day_factor,
        ),
        sun_color: Vec4::new(
            state.sun_color[0],
            state.sun_color[1],
            state.sun_color[2],
            state.night_factor,
        ),
        sky_top: Vec4::new(
            state.sky_top_color[0],
            state.sky_top_color[1],
            state.sky_top_color[2],
            state.storm_factor,
        ),
        sky_horizon: Vec4::new(
            state.sky_horizon_color[0],
            state.sky_horizon_color[1],
            state.sky_horizon_color[2],
            state.weather_intensity,
        ),
        // Cloud scroll and star twinkle use Bevy's globals time in the shader, so the
        // material no longer changes every frame solely due to world time.
        cloud_params: Vec4::new(0.0, 0.0, state.cloud_coverage, state.lightning_flash),
        camera_pos: Vec4::new(
            (state.camera_position.x * 4.0).round() * 0.25,
            (state.camera_position.y * 4.0).round() * 0.25,
            (state.camera_position.z * 4.0).round() * 0.25,
            1.0,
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
