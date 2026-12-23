//! Modernized Bevy 0.20 PBR material extensions (`ExtendedMaterial<StandardMaterial, _>`).

use bevy_asset::{Asset, AssetId, Assets, Handle};
use bevy_color::Color;
use bevy_ecs::prelude::{Component, Local, Query, Res, ResMut};
use bevy_image::Image;
use bevy_material::AlphaMode;
use bevy_pbr::{ExtendedMaterial, MaterialExtension, StandardMaterial};
use bevy_reflect::Reflect;
use bevy_render::render_resource::{AsBindGroup, ShaderType};
use bevy_shader::ShaderRef;
use bevy_time::Time;
use ferrum_assets::{AlphaFunc, MaterialDesc};
use ferrum_core::MaterialGroup;
use glam::{Vec2, Vec3, Vec4};

use crate::atmosphere::AtmosphereState;
use crate::enhancements::RenderEnhancements;

const SURFACE_SHADER_PATH: &str = "embedded://ferrum_render/shaders/surface.wesl";
const SURFACE_VERT_SHADER_PATH: &str = "embedded://ferrum_render/shaders/surface_vert.wesl";
const SURFACE_PREPASS_VERT_SHADER_PATH: &str =
    "embedded://ferrum_render/shaders/surface_prepass_vert.wesl";

const FOLIAGE_EXCLUDED_TOKENS: [&str; 11] = [
    "GRATE", "CHAIN", "FENCE", "BARS", "WEB", "KETTE", "GITTER", "BANNER", "FLAG", "LATTICE",
    "WIRE",
];
const FOLIAGE_TOKENS: [&str; 15] = [
    "TREE", "BUSH", "LEAF", "LEAVES", "FOLIAGE", "GRASS", "FERN", "PLANT", "VINE", "REED",
    "NATURE", "PALM", "CACTUS", "HEDGE", "SHRUB",
];

/// Shader feature bit flags packed into [`SurfaceUniforms::feature_flags`].
pub mod surface_fx {
    /// World-space foliage wind sway.
    pub const WIND: u32 = 1 << 0;
    /// Backlit translucency for foliage materials.
    pub const FOLIAGE_SSS: u32 = 1 << 1;
    /// Dynamic rain wetness, sheen, and puddle ripples.
    pub const RAIN_WETNESS: u32 = 1 << 2;
    /// Screen-space albedo-derived micro-relief normals.
    pub const MICRO_RELIEF: u32 = 1 << 3;
    /// Animated underwater caustics projected onto submerged surfaces.
    pub const UNDERWATER_CAUSTICS: u32 = 1 << 4;
    /// All surface shader effects enabled.
    pub const ALL: u32 = WIND | FOLIAGE_SSS | RAIN_WETNESS | MICRO_RELIEF | UNDERWATER_CAUSTICS;
}

/// Per-material capability flags packed into [`SurfaceUniforms::material_flags`].
pub mod surface_mat {
    /// Material is an alpha-cutout/transparent foliage surface.
    pub const FOLIAGE: u32 = 1 << 0;
    /// Material responds to dynamic rain wetness.
    pub const WETTABLE: u32 = 1 << 1;
    /// Material can derive micro-relief normals from albedo detail.
    pub const MICRO_RELIEF: u32 = 1 << 2;
}

/// Uniform parameters uploaded at binding slot 100 for [`FerrumSurfaceExt`].
#[derive(ShaderType, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct SurfaceUniforms {
    /// Blend strength for baked vertex lighting / ambient occlusion (`0.0..=1.0`).
    pub baked_light_strength: f32,
    /// Periodic UV scroll offset updated each frame.
    pub uv_offset: Vec2,
    /// Elapsed time in seconds for shader animation.
    pub time_secs: f32,
    pub padding0: f32,
    pub padding1: f32,
    pub padding2: f32,
    /// Wind direction xz (`x`, `y`), gust frequency (`z`), and strength (`w`).
    pub wind_dir_and_strength: Vec4,
    /// Sun direction (xyz) and day factor (w).
    pub sun_dir_and_day: Vec4,
    /// Sun color (rgb) and weather wetness (w).
    pub sun_color_and_wetness: Vec4,
    /// Rain intensity, underwater amount, micro-relief strength, and foliage SSS strength.
    pub water_level_and_fx: Vec4,
    /// Bitmask of active [`surface_fx`] switches.
    pub feature_flags: u32,
    /// Bitmask of per-material [`surface_mat`] capabilities.
    pub material_flags: u32,
    pub padding3: u32,
    pub padding4: u32,
}

impl Default for SurfaceUniforms {
    fn default() -> Self {
        Self {
            baked_light_strength: 0.65,
            uv_offset: Vec2::ZERO,
            time_secs: 0.0,
            padding0: 0.0,
            padding1: 0.0,
            padding2: 0.0,
            wind_dir_and_strength: Vec4::new(0.82, 0.57, 0.9, 0.35),
            sun_dir_and_day: Vec4::new(0.3, 0.8, 0.3, 1.0),
            sun_color_and_wetness: Vec4::new(1.0, 0.95, 0.84, 0.0),
            water_level_and_fx: Vec4::new(0.0, 0.0, 0.22, 0.85),
            feature_flags: surface_fx::ALL,
            material_flags: 0,
            padding3: 0,
            padding4: 0,
        }
    }
}

/// PBR extension blending legacy baked vertex AO, animated UVs, and modern surface/foliage effects.
#[derive(Asset, AsBindGroup, Reflect, Debug, Clone, Default)]
pub struct FerrumSurfaceExt {
    #[uniform(100)]
    pub uniforms: SurfaceUniforms,
}

impl MaterialExtension for FerrumSurfaceExt {
    fn vertex_shader() -> ShaderRef {
        SURFACE_VERT_SHADER_PATH.into()
    }

    fn fragment_shader() -> ShaderRef {
        SURFACE_SHADER_PATH.into()
    }

    fn deferred_fragment_shader() -> ShaderRef {
        SURFACE_SHADER_PATH.into()
    }

    fn prepass_vertex_shader() -> ShaderRef {
        SURFACE_PREPASS_VERT_SHADER_PATH.into()
    }

    fn deferred_vertex_shader() -> ShaderRef {
        SURFACE_PREPASS_VERT_SHADER_PATH.into()
    }
}

/// Heuristic foliage classifier based on alpha-cutout mode and texture/material name tokens.
#[must_use]
pub fn is_foliage_material(desc: &MaterialDesc) -> bool {
    if !matches!(
        desc.alpha_func,
        AlphaFunc::AlphaTest | AlphaFunc::Transparent
    ) {
        return false;
    }
    let haystack = format!("{} {}", desc.name, desc.texture).to_ascii_uppercase();
    if haystack
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|segment| !segment.is_empty())
        .any(|segment| {
            FOLIAGE_EXCLUDED_TOKENS
                .iter()
                .any(|token| segment.contains(token))
        })
    {
        return false;
    }

    haystack
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|segment| !segment.is_empty())
        .any(|segment| {
            FOLIAGE_TOKENS
                .iter()
                .any(|token| segment.starts_with(token))
        })
}

/// Computes the per-material capability mask for a decoded [`MaterialDesc`].
#[must_use]
pub fn surface_material_flags(desc: &MaterialDesc) -> u32 {
    let mut flags = 0u32;
    if is_foliage_material(desc) {
        flags |= surface_mat::FOLIAGE;
        return flags;
    }
    if matches!(desc.alpha_func, AlphaFunc::Solid | AlphaFunc::AlphaTest) {
        if matches!(
            desc.group,
            MaterialGroup::Metal
                | MaterialGroup::Stone
                | MaterialGroup::Undefined
                | MaterialGroup::Wood
                | MaterialGroup::Earth
                | MaterialGroup::Snow
        ) {
            flags |= surface_mat::WETTABLE;
        }
        // `Undefined` covers textured `.MDM`/`.MMB` actors. Deriving micro-relief from
        // low-resolution painted faces and skin turns DXT shading into wrinkle ridges, so
        // limit relief to explicitly inorganic architectural/prop materials.
        if matches!(
            desc.group,
            MaterialGroup::Metal
                | MaterialGroup::Stone
                | MaterialGroup::Wood
                | MaterialGroup::Earth
        ) {
            flags |= surface_mat::MICRO_RELIEF;
        }
    }
    flags
}

/// Applies organic shading overrides to an actor body/head/skin material.
///
/// Actor meshes use `MaterialGroup::Undefined`; clearing `MICRO_RELIEF` and softening
/// skin specular response keeps faces smooth under both sunlight and torch point lights.
pub fn tune_actor_surface_material(material: &mut FerrumSurfaceMaterial, texture_name: &str) {
    material.extension.uniforms.material_flags &= !surface_mat::MICRO_RELIEF;
    if texture_name.to_ascii_uppercase().contains("HUM_") {
        material.base.perceptual_roughness = 0.68;
        material.base.reflectance = 0.35;
        material.base.metallic = 0.0;
    }
}

/// Packs active [`RenderEnhancements`] switches into surface shader feature bits.
#[must_use]
pub fn surface_feature_flags(enhancements: &RenderEnhancements) -> u32 {
    if !enhancements.enabled {
        return 0;
    }
    let mut flags = 0u32;
    if enhancements.foliage_wind {
        flags |= surface_fx::WIND;
    }
    if enhancements.foliage_sss {
        flags |= surface_fx::FOLIAGE_SSS;
    }
    if enhancements.rain_wetness {
        flags |= surface_fx::RAIN_WETNESS;
    }
    if enhancements.micro_relief_normals {
        flags |= surface_fx::MICRO_RELIEF;
    }
    if enhancements.water_refraction_caustics {
        flags |= surface_fx::UNDERWATER_CAUSTICS;
    }
    flags
}

/// Canonical surface material type used across world terrain, props, and actors.
pub type FerrumSurfaceMaterial = ExtendedMaterial<StandardMaterial, FerrumSurfaceExt>;

/// Synthesizes physically plausible `(perceptual_roughness, metallic, reflectance)` defaults
/// from a surface [`MaterialGroup`].
pub const fn pbr_defaults_for_group(group: MaterialGroup) -> (f32, f32, f32) {
    match group {
        MaterialGroup::Metal => (0.35, 0.85, 0.65),
        MaterialGroup::Stone | MaterialGroup::Undefined => (0.85, 0.0, 0.45),
        MaterialGroup::Wood => (0.78, 0.0, 0.40),
        MaterialGroup::Earth => (0.92, 0.0, 0.35),
        MaterialGroup::Water => (0.08, 0.0, 0.70),
        MaterialGroup::Snow => (0.80, 0.0, 0.55),
    }
}

/// Maps a decoded [`AlphaFunc`] into Bevy's [`AlphaMode`].
pub const fn map_alpha_mode(func: AlphaFunc) -> AlphaMode {
    match func {
        AlphaFunc::Solid => AlphaMode::Opaque,
        AlphaFunc::AlphaTest => AlphaMode::Mask(0.5),
        AlphaFunc::Transparent => AlphaMode::Blend,
        AlphaFunc::Additive => AlphaMode::Add,
        AlphaFunc::Multiply | AlphaFunc::Multiply2 => AlphaMode::Multiply,
    }
}

/// Translates a decoded [`MaterialDesc`] into a Bevy 0.20 [`FerrumSurfaceMaterial`].
pub fn build_surface_material(
    desc: &MaterialDesc,
    texture: Option<Handle<Image>>,
) -> FerrumSurfaceMaterial {
    let (perceptual_roughness, metallic, reflectance) = pbr_defaults_for_group(desc.group);
    let alpha_mode = map_alpha_mode(desc.alpha_func);
    let double_sided = matches!(
        desc.alpha_func,
        AlphaFunc::AlphaTest | AlphaFunc::Transparent | AlphaFunc::Additive
    );
    let base_color = if texture.is_some() {
        // Textured albedo alpha comes from the `.TEX`; the material's
        // `color[3]` only modulates explicitly blended surfaces (and G1 materials commonly
        // leave it at `0`, which would otherwise make them fully invisible).
        match desc.alpha_func {
            AlphaFunc::Transparent | AlphaFunc::Additive => {
                Color::srgba_u8(255, 255, 255, desc.color[3])
            }
            _ => Color::srgba_u8(255, 255, 255, 255),
        }
    } else {
        Color::srgba_u8(desc.color[0], desc.color[1], desc.color[2], desc.color[3])
    };

    let uniforms = SurfaceUniforms {
        material_flags: surface_material_flags(desc),
        ..SurfaceUniforms::default()
    };

    ExtendedMaterial {
        base: StandardMaterial {
            base_color,
            base_color_texture: texture,
            perceptual_roughness,
            metallic,
            reflectance,
            alpha_mode,
            double_sided,
            cull_mode: if double_sided {
                None
            } else {
                Some(wgpu_types::Face::Back)
            },
            unlit: desc.alpha_func == AlphaFunc::Additive,
            ..StandardMaterial::default()
        },
        extension: FerrumSurfaceExt { uniforms },
    }
}

/// Drives periodic UV scrolling on a [`FerrumSurfaceMaterial`] handle.
#[derive(Component, Clone, Debug)]
pub struct UvScrollMaterial {
    pub handle: Handle<FerrumSurfaceMaterial>,
    pub velocity: Vec2,
}

/// Cycles `_A0`/`_A1` texture frames on a [`FerrumSurfaceMaterial`] handle at `fps`.
#[derive(Component, Clone, Debug)]
pub struct AnimatedSurfaceTexture {
    pub handle: Handle<FerrumSurfaceMaterial>,
    pub frames: Vec<Handle<Image>>,
    pub fps: f32,
    /// Last frame written into the material; avoids mutating the asset every tick.
    pub current_frame: Option<usize>,
}

/// Frame-varying inputs shared by all surface materials.
#[derive(Clone, Debug)]
struct SurfaceFrameInputs {
    wind_dir: Vec2,
    gust_frequency: f32,
    wind_strength: f32,
    sun_dir: Vec3,
    sun_color: [f32; 3],
    day_factor: f32,
    rain: f32,
    wetness: f32,
    underwater: bool,
    micro_relief_strength: f32,
    sss_strength: f32,
    baked_light_strength: f32,
    flags: u32,
    active: RenderEnhancements,
}

/// Computes the canonical uniforms for a material, zeroing fields unused by that
/// material so static materials do not change every frame with the world clock.
fn desired_surface_uniforms(
    current: &SurfaceUniforms,
    inputs: &SurfaceFrameInputs,
) -> SurfaceUniforms {
    let material_flags = current.material_flags;
    let wind_active = inputs.active.foliage_wind && material_flags & surface_mat::FOLIAGE != 0;
    let sss_active = inputs.active.foliage_sss && material_flags & surface_mat::FOLIAGE != 0;
    let wet_active = inputs.active.rain_wetness
        && material_flags & surface_mat::WETTABLE != 0
        && inputs.wetness > 0.001;
    let micro_active =
        inputs.active.micro_relief_normals && material_flags & surface_mat::MICRO_RELIEF != 0;
    let caustics_active = inputs.active.water_refraction_caustics && inputs.underwater;
    let defaults = SurfaceUniforms::default();

    SurfaceUniforms {
        baked_light_strength: inputs.baked_light_strength,
        uv_offset: current.uv_offset,
        // Shaders derive animation time from Bevy's globals uniform so static materials
        // no longer need per-frame uniform uploads just to advance time.
        time_secs: 0.0,
        padding0: 0.0,
        padding1: current.padding1,
        padding2: current.padding2,
        wind_dir_and_strength: if wind_active {
            Vec4::new(
                inputs.wind_dir.x,
                inputs.wind_dir.y,
                inputs.gust_frequency,
                inputs.wind_strength,
            )
        } else {
            defaults.wind_dir_and_strength
        },
        sun_dir_and_day: if sss_active || caustics_active {
            Vec4::new(
                inputs.sun_dir.x,
                inputs.sun_dir.y,
                inputs.sun_dir.z,
                inputs.day_factor,
            )
        } else {
            defaults.sun_dir_and_day
        },
        sun_color_and_wetness: if wet_active || sss_active || caustics_active {
            Vec4::new(
                inputs.sun_color[0],
                inputs.sun_color[1],
                inputs.sun_color[2],
                inputs.wetness,
            )
        } else {
            defaults.sun_color_and_wetness
        },
        water_level_and_fx: Vec4::new(
            if wet_active { inputs.rain } else { 0.0 },
            if caustics_active { 1.0 } else { 0.0 },
            if micro_active {
                inputs.micro_relief_strength
            } else {
                0.0
            },
            if sss_active { inputs.sss_strength } else { 0.0 },
        ),
        feature_flags: inputs.flags,
        material_flags,
        padding3: current.padding3,
        padding4: current.padding4,
    }
}

/// Updates shared atmosphere/time inputs and surface shader feature bits on all materials.
///
/// Only materials whose effective uniforms actually changed are mutated, preventing
/// `AssetEvent::Modified` churn and per-frame bind-group rebuilds for static geometry.
pub fn update_surface_enhancements(
    atmosphere: Option<Res<AtmosphereState>>,
    enhancements: Option<Res<RenderEnhancements>>,
    mut materials: ResMut<Assets<FerrumSurfaceMaterial>>,
    mut updates: Local<Vec<(AssetId<FerrumSurfaceMaterial>, SurfaceUniforms)>>,
) {
    let active = enhancements
        .as_deref()
        .map_or_else(RenderEnhancements::modern, RenderEnhancements::effective);
    let state = atmosphere.as_deref();

    let storm_factor = state.map_or(0.0, |state| state.storm_factor);
    let rain = state
        .map_or(0.0, |state| state.rain_intensity)
        .clamp(0.0, 1.0);
    let wetness = state.map_or(0.0, |state| state.wetness).clamp(0.0, 1.0);
    let underwater = state.is_some_and(|state| state.underwater);
    let day_factor = state.map_or(1.0, |state| state.day_factor);
    let sun_dir = state.map_or(Vec3::new(0.3, 0.8, 0.3).normalize(), |state| {
        state.sun_direction
    });
    let sun_color = state.map_or([1.0, 0.95, 0.84], |state| state.sun_color);
    let wind_dir = Vec2::new(0.82, 0.57).normalize();
    let gust_frequency = 0.9 + storm_factor * 0.6;
    let wind_strength = 0.35 + storm_factor * 0.85 + rain * 0.35;

    let snap = |value: f32, step: f32| (value / step).round() * step;
    let inputs = SurfaceFrameInputs {
        wind_dir,
        gust_frequency: snap(gust_frequency, 0.05),
        wind_strength: snap(wind_strength, 0.02),
        sun_dir: Vec3::new(
            snap(sun_dir.x, 0.02),
            snap(sun_dir.y, 0.02),
            snap(sun_dir.z, 0.02),
        ),
        sun_color: [
            snap(sun_color[0], 0.02),
            snap(sun_color[1], 0.02),
            snap(sun_color[2], 0.02),
        ],
        day_factor: snap(day_factor, 0.02),
        rain: snap(rain, 0.02),
        wetness: snap(wetness, 0.02),
        underwater,
        micro_relief_strength: if active.micro_relief_normals {
            0.22
        } else {
            0.0
        },
        sss_strength: if active.foliage_sss { 0.85 } else { 0.0 },
        // Gothic's baked vertex shadows should not triple-darken corners that already get
        // dynamic sun shadows and SSAO; release more of the baked term in Classic mode.
        baked_light_strength: if !active.enabled {
            0.72
        } else if active.ssao && active.dynamic_torch_shadows {
            0.48
        } else {
            0.60
        },
        flags: surface_feature_flags(&active),
        active,
    };

    updates.clear();
    for (id, material) in materials.iter() {
        let desired = desired_surface_uniforms(&material.extension.uniforms, &inputs);
        if desired != material.extension.uniforms {
            updates.push((id, desired));
        }
    }
    for (id, desired) in updates.drain(..) {
        if let Some(mut material) = materials.get_mut(id) {
            material.extension.uniforms = desired;
        }
    }
}

/// Updates UV scroll offsets on all active [`UvScrollMaterial`] entities.
pub fn update_uv_scroll_materials(
    time: Res<Time>,
    mut materials: ResMut<Assets<FerrumSurfaceMaterial>>,
    query: Query<&UvScrollMaterial>,
) {
    let elapsed = time.elapsed_secs();
    for scroll in &query {
        let offset = (scroll.velocity * elapsed).fract();
        if materials
            .get(&scroll.handle)
            .is_some_and(|mat| mat.extension.uniforms.uv_offset != offset)
            && let Some(mut mat) = materials.get_mut(&scroll.handle)
        {
            mat.extension.uniforms.uv_offset = offset;
        }
    }
}

/// Advances `_A0`/`_A1` animated texture frames in sync with elapsed time.
pub fn update_animated_surface_textures(
    time: Res<Time>,
    mut materials: ResMut<Assets<FerrumSurfaceMaterial>>,
    mut query: Query<&mut AnimatedSurfaceTexture>,
) {
    let elapsed = time.elapsed_secs();
    for mut anim in &mut query {
        if anim.frames.is_empty() || anim.fps <= 0.0 {
            continue;
        }
        let frame_idx = ((elapsed * anim.fps) as usize) % anim.frames.len();
        if anim.current_frame == Some(frame_idx) {
            continue;
        }
        if let Some(mut mat) = materials.get_mut(&anim.handle) {
            mat.base.base_color_texture = Some(anim.frames[frame_idx].clone());
            anim.current_frame = Some(frame_idx);
        }
    }
}
