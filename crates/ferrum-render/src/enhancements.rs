//! Opt-out visual enhancement presets and reactive camera/lighting synchronization.
//!
//! All modern effects are enabled by default and can be reverted to the stock Gothic
//! presentation in one step via [`EnhancementsPreset::Classic`]. Shader-driven effects are
//! controlled by a `feature_flags` bitmask so runtime A/B toggling never forces a pipeline
//! recompilation.

use bevy_anti_alias::taa::TemporalAntiAliasing;
use bevy_asset::{Assets, RenderAssetUsages};
use bevy_camera::Hdr;
use bevy_camera::visibility::Visibility;
use bevy_color::{Color, ColorToComponents, LinearRgba};
use bevy_core_pipeline::prepass::{
    DeferredPrepass, DepthPrepass, MotionVectorPrepass, NormalPrepass,
};
use bevy_ecs::change_detection::DetectChanges;
use bevy_ecs::prelude::{
    Commands, Component, Entity, Local, Query, Res, ResMut, Resource, With, Without,
};
use bevy_image::Image;
use bevy_light::{
    CascadeShadowConfig, CascadeShadowConfigBuilder, DirectionalLightShadowMap,
    EnvironmentMapLight, FogVolume, PointLightShadowMap, VolumetricFog, VolumetricLight,
};
use bevy_material::OpaqueRendererMethod;
use bevy_pbr::{
    DefaultOpaqueRendererMethod, ScreenSpaceAmbientOcclusion,
    ScreenSpaceAmbientOcclusionQualityLevel, ScreenSpaceReflections, ScreenSpaceTransmission,
    StandardMaterial,
};
use bevy_post_process::bloom::{Bloom, BloomCompositeMode, BloomPrefilter};
use bevy_render::camera::{MipBias, TemporalJitter};
use bevy_render::view::{Msaa, Tonemapping};
use bevy_transform::components::Transform;
use glam::Vec3;
use serde::{Deserialize, Serialize};
use wgpu_types::{
    Extent3d, TextureDimension, TextureFormat, TextureViewDescriptor, TextureViewDimension,
};

use crate::atmosphere::{AtmosphereState, SunLight};
use crate::material::FerrumSurfaceMaterial;
use crate::post_process::FerrumPostProcessSettings;
use crate::sky::FerrumSkyMaterial;

/// Marker for the primary gameplay camera that receives render-enhancement components.
#[derive(Component, Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct MainSceneCamera;

/// Marker recording that the camera has received its initial enhancement sync.
#[derive(Component, Debug, Default, Clone, Copy)]
pub struct EnhancementsSynced;

/// Marker for the camera-following global [`FogVolume`] supporting volumetric light shafts.
#[derive(Component, Debug, Default, Clone, Copy)]
pub struct VolumetricFogVolume;

/// Preset tiers for the opt-out visual modernization stack.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum EnhancementsPreset {
    /// All shader and post-processing upgrades enabled (default).
    #[default]
    Modern,
    /// Low-cost shader upgrades and HDR bloom, skipping SSAO/SSR/volumetric fog.
    Balanced,
    /// Faithful Classic Gothic presentation with every upgrade disabled.
    Classic,
}

impl EnhancementsPreset {
    /// Parses a preset name (case-insensitive).
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "modern" => Some(Self::Modern),
            "balanced" => Some(Self::Balanced),
            "classic" => Some(Self::Classic),
            _ => None,
        }
    }

    /// Returns the CLI/console name of this preset.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Modern => "modern",
            Self::Balanced => "balanced",
            Self::Classic => "classic",
        }
    }

    /// Cycles `Modern` -> `Balanced` -> `Classic` -> `Modern`.
    #[must_use]
    pub const fn next(self) -> Self {
        match self {
            Self::Modern => Self::Balanced,
            Self::Balanced => Self::Classic,
            Self::Classic => Self::Modern,
        }
    }
}

/// Granular render-enhancement switches, active preset, and tuning budgets.
#[allow(clippy::struct_excessive_bools)]
#[derive(Resource, Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RenderEnhancements {
    /// Master switch. When false every enhancement is forced off without losing the
    /// per-feature preferences, so toggling back restores the previous look.
    pub enabled: bool,
    /// Last applied preset tier (used by the `F7` cycle and CLI defaults).
    pub preset: EnhancementsPreset,

    // Water
    /// Analytical multi-octave wave normals and rain ripples.
    pub water_normals: bool,
    /// Depth-prepass Beer-Lambert absorption and animated shoreline foam.
    pub water_depth_foam: bool,
    /// Screen-space refraction and shallow-water caustics.
    pub water_refraction_caustics: bool,
    /// Analytical zenith/horizon/sun sky reflections on water.
    pub water_sky_reflection: bool,
    /// Subtle vertex wave displacement on the water surface.
    pub water_vertex_waves: bool,

    // Foliage & surfaces
    /// World-space foliage wind sway (main + prepass/shadows kept in lockstep).
    pub foliage_wind: bool,
    /// Backlit translucency for foliage materials.
    pub foliage_sss: bool,
    /// Dynamic rain wetness darkening, sheen, and puddle ripples.
    pub rain_wetness: bool,
    /// Screen-space albedo-derived micro-relief normals for unmapped textures.
    pub micro_relief_normals: bool,

    // Lighting, sky & post-processing
    /// HDR rendering, `AgX` tonemapping, and subtle bloom.
    pub hdr_bloom_tonemapping: bool,
    /// Screen-space ambient occlusion (requires TAA + MSAA off).
    pub ssao: bool,
    /// Volumetric sun shafts / fog.
    pub volumetric_fog: bool,
    /// Screen-space reflections (requires deferred prepass).
    pub ssr: bool,
    /// Organic torch/campfire flicker.
    pub torch_flicker: bool,
    /// Dynamic shadow maps for the nearest warm point lights.
    pub dynamic_torch_shadows: bool,
    /// Procedural night starfield and moon disc.
    pub night_sky_stars_moon: bool,
    /// Optional Bevy PBR atmospheric IBL hookup.
    pub pbr_atmosphere_ibl: bool,
    /// Underwater screen distortion and subtle vignette post-processing.
    pub underwater_post_fx: bool,

    // Tuning budgets
    /// Maximum number of nearest point lights that receive dynamic shadow maps.
    pub max_shadow_point_lights: usize,
    /// Baseline bloom scattering intensity.
    pub bloom_intensity: f32,
    /// Volumetric fog raymarch step count.
    pub volumetric_fog_steps: u32,
}

impl Default for RenderEnhancements {
    fn default() -> Self {
        Self::modern()
    }
}

impl RenderEnhancements {
    /// Modern preset: every visual enhancement enabled.
    #[must_use]
    pub fn modern() -> Self {
        Self {
            enabled: true,
            preset: EnhancementsPreset::Modern,
            water_normals: true,
            water_depth_foam: true,
            water_refraction_caustics: true,
            water_sky_reflection: true,
            water_vertex_waves: true,
            foliage_wind: true,
            foliage_sss: true,
            rain_wetness: true,
            micro_relief_normals: true,
            hdr_bloom_tonemapping: true,
            ssao: true,
            // Volumetric fog is opt-in on Modern: Gothic 1 relies on distance fog and the
            // raymarched pass is expensive on integrated GPUs.
            volumetric_fog: false,
            // Screen-space reflections force full deferred rendering, which is much heavier
            // than forward rendering in dense scenes like Old Camp. Keep SSR opt-in via
            // `gfx ssr on`; switching resets material render methods cleanly.
            ssr: false,
            torch_flicker: true,
            dynamic_torch_shadows: true,
            night_sky_stars_moon: true,
            pbr_atmosphere_ibl: true,
            underwater_post_fx: true,
            max_shadow_point_lights: 1,
            bloom_intensity: 0.07,
            volumetric_fog_steps: 16,
        }
    }

    /// Balanced preset: low-cost shader upgrades and HDR bloom, skipping SSAO/SSR/volumetric fog.
    #[must_use]
    pub fn balanced() -> Self {
        Self {
            enabled: true,
            preset: EnhancementsPreset::Balanced,
            water_normals: true,
            water_depth_foam: true,
            water_refraction_caustics: true,
            water_sky_reflection: true,
            water_vertex_waves: true,
            foliage_wind: true,
            foliage_sss: true,
            rain_wetness: true,
            micro_relief_normals: true,
            hdr_bloom_tonemapping: true,
            ssao: false,
            volumetric_fog: false,
            ssr: false,
            torch_flicker: true,
            dynamic_torch_shadows: false,
            night_sky_stars_moon: true,
            pbr_atmosphere_ibl: false,
            underwater_post_fx: true,
            max_shadow_point_lights: 0,
            bloom_intensity: 0.06,
            volumetric_fog_steps: 16,
        }
    }

    /// Classic preset: every enhancement disabled for a faithful baseline look.
    #[must_use]
    pub fn classic() -> Self {
        Self {
            enabled: false,
            preset: EnhancementsPreset::Classic,
            water_normals: false,
            water_depth_foam: false,
            water_refraction_caustics: false,
            water_sky_reflection: false,
            water_vertex_waves: false,
            foliage_wind: false,
            foliage_sss: false,
            rain_wetness: false,
            micro_relief_normals: false,
            hdr_bloom_tonemapping: false,
            ssao: false,
            volumetric_fog: false,
            ssr: false,
            torch_flicker: false,
            dynamic_torch_shadows: false,
            night_sky_stars_moon: false,
            pbr_atmosphere_ibl: false,
            underwater_post_fx: false,
            max_shadow_point_lights: 0,
            bloom_intensity: 0.0,
            volumetric_fog_steps: 16,
        }
    }

    /// Builds the enhancement settings for a preset tier.
    #[must_use]
    pub fn from_preset(preset: EnhancementsPreset) -> Self {
        match preset {
            EnhancementsPreset::Modern => Self::modern(),
            EnhancementsPreset::Balanced => Self::balanced(),
            EnhancementsPreset::Classic => Self::classic(),
        }
    }

    /// Replaces all switches with the selected preset tier.
    pub fn apply_preset(&mut self, preset: EnhancementsPreset) {
        *self = Self::from_preset(preset);
    }

    /// Returns a copy where every feature is gated by the master switch.
    #[must_use]
    pub fn effective(&self) -> Self {
        if self.enabled {
            return self.clone();
        }
        Self {
            enabled: false,
            preset: self.preset,
            water_normals: false,
            water_depth_foam: false,
            water_refraction_caustics: false,
            water_sky_reflection: false,
            water_vertex_waves: false,
            foliage_wind: false,
            foliage_sss: false,
            rain_wetness: false,
            micro_relief_normals: false,
            hdr_bloom_tonemapping: false,
            ssao: false,
            volumetric_fog: false,
            ssr: false,
            torch_flicker: false,
            dynamic_torch_shadows: false,
            night_sky_stars_moon: false,
            pbr_atmosphere_ibl: false,
            underwater_post_fx: false,
            max_shadow_point_lights: self.max_shadow_point_lights,
            bloom_intensity: self.bloom_intensity,
            volumetric_fog_steps: self.volumetric_fog_steps,
        }
    }

    /// Returns true when at least one enhanced feature is effectively active.
    #[must_use]
    pub fn has_active_feature(&self) -> bool {
        self.enabled && self.has_configured_feature()
    }

    /// Returns true when at least one feature switch is enabled, ignoring the master switch.
    #[must_use]
    pub fn has_configured_feature(&self) -> bool {
        self.hdr_bloom_tonemapping
            || self.ssao
            || self.volumetric_fog
            || self.ssr
            || self.torch_flicker
            || self.dynamic_torch_shadows
            || self.underwater_post_fx
            || self.night_sky_stars_moon
            || self.pbr_atmosphere_ibl
            || self.water_normals
            || self.water_depth_foam
            || self.water_refraction_caustics
            || self.water_sky_reflection
            || self.water_vertex_waves
            || self.foliage_wind
            || self.foliage_sss
            || self.rain_wetness
            || self.micro_relief_normals
    }

    /// Toggles a named console feature switch. Returns `true` when the feature name is known.
    pub fn set_named_feature(&mut self, feature: &str, enabled: bool) -> bool {
        match feature.trim().to_ascii_lowercase().as_str() {
            "water" => {
                self.water_normals = enabled;
                self.water_depth_foam = enabled;
                self.water_refraction_caustics = enabled;
                self.water_sky_reflection = enabled;
                self.water_vertex_waves = enabled;
            }
            "water_normals" | "waves" => self.water_normals = enabled,
            "water_depth_foam" | "foam" => self.water_depth_foam = enabled,
            "water_refraction_caustics" | "refraction" | "caustics" => {
                self.water_refraction_caustics = enabled;
            }
            "water_sky_reflection" => self.water_sky_reflection = enabled,
            "water_vertex_waves" | "vertex_waves" => self.water_vertex_waves = enabled,
            "foliage" => {
                self.foliage_wind = enabled;
                self.foliage_sss = enabled;
            }
            "foliage_wind" | "wind" => self.foliage_wind = enabled,
            "foliage_sss" | "sss" => self.foliage_sss = enabled,
            "rain_wetness" | "wetness" => self.rain_wetness = enabled,
            "micro_relief_normals" | "micro" => self.micro_relief_normals = enabled,
            "hdr_bloom_tonemapping" | "bloom" | "hdr" => self.hdr_bloom_tonemapping = enabled,
            "ssao" => self.ssao = enabled,
            "volumetric_fog" | "volfog" => self.volumetric_fog = enabled,
            "ssr" => self.ssr = enabled,
            "torch_flicker" | "flicker" => self.torch_flicker = enabled,
            "dynamic_torch_shadows" | "torch_shadows" => self.dynamic_torch_shadows = enabled,
            "night_sky_stars_moon" | "sky" | "stars" => self.night_sky_stars_moon = enabled,
            "pbr_atmosphere_ibl" | "ibl" => self.pbr_atmosphere_ibl = enabled,
            "underwater_post_fx" | "post" | "vignette" => self.underwater_post_fx = enabled,
            _ => return false,
        }
        true
    }
}

/// Camera components derived deterministically from the active enhancements.
///
/// Exposing this as a pure function makes preset switching testable and ensures every
/// optional component (including prepasses required by another feature) is removed
/// when its owner is disabled.
#[allow(clippy::struct_excessive_bools)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CameraFeatures {
    pub hdr: bool,
    pub tonemap_agx: bool,
    pub bloom: bool,
    pub ssao: bool,
    pub ssr: bool,
    pub msaa_off: bool,
    pub taa: bool,
    pub depth_prepass: bool,
    pub normal_prepass: bool,
    pub deferred_prepass: bool,
    pub motion_vectors: bool,
    pub transmission: bool,
    pub volumetric_fog: bool,
    pub environment_ibl: bool,
    pub post_process: bool,
    pub volumetric_light: bool,
}

impl CameraFeatures {
    /// Computes the exact set of camera/sun components for a [`RenderEnhancements`] state.
    #[must_use]
    pub fn for_enhancements(enhancements: &RenderEnhancements) -> Self {
        let active = enhancements.effective();
        let taa = active.ssao || active.ssr;
        let depth_prepass = active.water_depth_foam || active.ssao || active.ssr;
        let normal_prepass = active.ssao || active.ssr;
        Self {
            hdr: active.hdr_bloom_tonemapping
                || active.volumetric_fog
                || active.underwater_post_fx
                || active.ssr,
            tonemap_agx: active.hdr_bloom_tonemapping,
            bloom: active.hdr_bloom_tonemapping,
            ssao: active.ssao,
            ssr: active.ssr,
            msaa_off: active.ssao || active.ssr,
            taa,
            depth_prepass,
            normal_prepass,
            deferred_prepass: active.ssr,
            motion_vectors: taa,
            transmission: active.water_refraction_caustics
                && matches!(active.preset, EnhancementsPreset::Modern),
            volumetric_fog: active.volumetric_fog,
            environment_ibl: active.pbr_atmosphere_ibl,
            post_process: active.underwater_post_fx,
            volumetric_light: active.volumetric_fog,
        }
    }
}

/// Synchronizes camera and sun-light components with the active [`RenderEnhancements`] state.
///
/// Runs whenever the resource changes or a newly spawned [`MainSceneCamera`] has not yet been
/// synchronized, so per-frame gameplay updates stay free of component churn.
#[allow(clippy::too_many_arguments)]
pub fn sync_camera_enhancements(
    mut commands: Commands,
    enhancements: Res<RenderEnhancements>,
    cameras: Query<(Entity, Option<&EnvironmentMapLight>), With<MainSceneCamera>>,
    unsynced: Query<Entity, (With<MainSceneCamera>, Without<EnhancementsSynced>)>,
    sun_lights: Query<Entity, With<SunLight>>,
    mut opaque_method: Option<ResMut<DefaultOpaqueRendererMethod>>,
    mut surface_materials: Option<ResMut<Assets<FerrumSurfaceMaterial>>>,
    mut sky_materials: Option<ResMut<Assets<FerrumSkyMaterial>>>,
    mut standard_materials: Option<ResMut<Assets<StandardMaterial>>>,
    mut previous_render_method: Local<Option<OpaqueRendererMethod>>,
    mut images: Option<ResMut<Assets<Image>>>,
    atmosphere: Option<Res<AtmosphereState>>,
) {
    if cameras.is_empty() || (!enhancements.is_changed() && unsynced.is_empty()) {
        return;
    }

    let features = CameraFeatures::for_enhancements(&enhancements);
    let atmosphere = atmosphere.as_deref();

    for (camera, has_environment) in &cameras {
        let mut entity = commands.entity(camera);

        if features.hdr {
            entity.insert(Hdr);
        } else {
            entity.remove::<Hdr>();
        }

        entity.insert(if features.tonemap_agx {
            Tonemapping::AgX
        } else {
            Tonemapping::Linear
        });

        if features.bloom {
            entity.insert(Bloom {
                intensity: enhancements.bloom_intensity.clamp(0.0, 1.0),
                prefilter: BloomPrefilter {
                    threshold: 1.6,
                    threshold_softness: 0.45,
                },
                composite_mode: BloomCompositeMode::Additive,
                ..Bloom::NATURAL
            });
        } else {
            entity.remove::<Bloom>();
        }

        if features.ssao {
            entity.insert(ScreenSpaceAmbientOcclusion {
                quality_level: ScreenSpaceAmbientOcclusionQualityLevel::Medium,
                constant_object_thickness: 0.35,
                ..ScreenSpaceAmbientOcclusion::default()
            });
        } else {
            entity.remove::<ScreenSpaceAmbientOcclusion>();
        }

        if features.ssr {
            entity.insert(ScreenSpaceReflections {
                edge_fadeout: 0.05..0.18,
                ..ScreenSpaceReflections::default()
            });
        } else {
            entity.remove::<ScreenSpaceReflections>();
        }

        entity.insert(if features.msaa_off {
            Msaa::Off
        } else {
            Msaa::Sample4
        });

        if features.taa {
            entity.insert(TemporalAntiAliasing::default());
        } else {
            entity.remove::<TemporalAntiAliasing>();
            // Required components inserted by `TemporalAntiAliasing` are not removed
            // automatically when the owner component is removed.
            entity.remove::<TemporalJitter>();
            entity.remove::<MipBias>();
            entity.remove::<MotionVectorPrepass>();
        }

        if features.motion_vectors {
            entity.insert(MotionVectorPrepass);
        }
        if features.depth_prepass {
            entity.insert(DepthPrepass);
        } else {
            entity.remove::<DepthPrepass>();
        }
        if features.normal_prepass {
            entity.insert(NormalPrepass);
        } else {
            entity.remove::<NormalPrepass>();
        }

        if features.deferred_prepass {
            entity.insert(DeferredPrepass);
        } else {
            entity.remove::<DeferredPrepass>();
        }

        if features.transmission {
            entity.insert(ScreenSpaceTransmission::default());
        } else {
            entity.remove::<ScreenSpaceTransmission>();
        }

        if features.volumetric_fog {
            entity.insert(VolumetricFog {
                step_count: enhancements.volumetric_fog_steps.max(8),
                // Bevy 0.20.1's volumetric shader adds an un-exposed ambient term that is
                // strongest at ray length zero; keep it off so the camera is not veiled grey.
                ambient_intensity: 0.0,
                ..VolumetricFog::default()
            });
        } else {
            entity.remove::<VolumetricFog>();
        }

        if features.environment_ibl {
            // Only allocate a new cubemap when enabling IBL or adding it to a new camera;
            // unrelated enhancement toggles must not leak GPU textures.
            if has_environment.is_none()
                && let Some(assets) = images.as_deref_mut()
            {
                let (top, horizon, ground) = atmosphere.map_or(
                    ([0.15, 0.36, 0.70], [0.62, 0.74, 0.86], [0.18, 0.16, 0.14]),
                    |state| {
                        (
                            state.sky_top_color,
                            state.sky_horizon_color,
                            [0.24, 0.22, 0.19],
                        )
                    },
                );
                let intensity = atmosphere.map_or(180.0, |state| state.ambient_brightness * 0.85);
                let env = hemispherical_environment_map(assets, top, horizon, ground, intensity);
                entity.insert(env);
            }
        } else {
            entity.remove::<EnvironmentMapLight>();
        }

        if features.post_process {
            entity.insert(FerrumPostProcessSettings::default());
        } else {
            entity.remove::<FerrumPostProcessSettings>();
        }

        if unsynced.contains(camera) {
            entity.insert(EnhancementsSynced);
        }
    }

    let (num_cascades, cascade_distance, directional_shadow_size, point_shadow_size) =
        match enhancements.preset {
            EnhancementsPreset::Modern => (3usize, 90.0f32, 2048usize, 512usize),
            EnhancementsPreset::Balanced | EnhancementsPreset::Classic => (2, 65.0, 1024, 256),
        };
    let cascade_config: CascadeShadowConfig = CascadeShadowConfigBuilder {
        num_cascades,
        minimum_distance: 0.1,
        maximum_distance: cascade_distance,
        first_cascade_far_bound: if num_cascades == 3 { 20.0 } else { 15.0 },
        overlap_proportion: 0.15,
    }
    .into();
    for sun in &sun_lights {
        commands.entity(sun).insert(cascade_config.clone());
    }
    commands.insert_resource(DirectionalLightShadowMap {
        size: directional_shadow_size,
    });
    commands.insert_resource(PointLightShadowMap {
        size: point_shadow_size,
    });
    let desired_render_method = if features.ssr {
        OpaqueRendererMethod::Deferred
    } else {
        OpaqueRendererMethod::Forward
    };
    if let Some(method) = opaque_method.as_deref_mut() {
        match desired_render_method {
            OpaqueRendererMethod::Deferred => method.set_to_deferred(),
            OpaqueRendererMethod::Forward | OpaqueRendererMethod::Auto => method.set_to_forward(),
        }
    }
    // `PreparedMaterial` resolves `OpaqueRendererMethod::Auto` at prepare time. Toggling
    // `DefaultOpaqueRendererMethod` without touching existing material assets leaves stale
    // deferred materials queued after the `DeferredPrepass` component is removed, which makes
    // `bevy_pbr` panic in the prepass queue. Synchronize every material's explicit method
    // whenever the global default flips so Bevy re-prepares them in the same frame.
    if *previous_render_method != Some(desired_render_method) {
        if let Some(assets) = surface_materials.as_deref_mut() {
            for (_, material) in assets.iter_mut() {
                material.base.opaque_render_method = desired_render_method;
            }
        }
        if let Some(assets) = sky_materials.as_deref_mut() {
            for (_, material) in assets.iter_mut() {
                material.base.opaque_render_method = OpaqueRendererMethod::Forward;
            }
        }
        if let Some(assets) = standard_materials.as_deref_mut() {
            for (_, material) in assets.iter_mut() {
                material.opaque_render_method = desired_render_method;
            }
        }
        *previous_render_method = Some(desired_render_method);
    }

    for sun in &sun_lights {
        if features.volumetric_light {
            commands.entity(sun).insert(VolumetricLight);
        } else {
            commands.entity(sun).remove::<VolumetricLight>();
        }
    }
}

const CUBEMAP_GROUND: [f32; 3] = [0.24, 0.22, 0.19];

fn f32_to_f16_bits(value: f32) -> u16 {
    let bits = value.to_bits();
    let sign = u16::try_from((bits >> 16) & 0x8000).unwrap_or(0);
    let exponent = ((bits >> 23) & 0xFF).cast_signed() - 127 + 15;
    let mantissa = bits & 0x007F_FFFF;
    if ((bits >> 23) & 0xFF) == 0xFF {
        return sign | if mantissa == 0 { 0x7C00 } else { 0x7E00 };
    }
    if exponent <= 0 {
        if exponent < -10 {
            return sign;
        }
        let shifted = (mantissa | 0x0080_0000) >> (14 - exponent);
        return sign | u16::try_from(shifted).unwrap_or(0);
    }
    if exponent >= 31 {
        return sign | 0x7C00;
    }
    sign | (u16::try_from(exponent).unwrap_or(0) << 10) | u16::try_from(mantissa >> 13).unwrap_or(0)
}

fn write_hemispherical_cubemap(data: &mut Vec<u8>, top: [f32; 3], mid: [f32; 3], bottom: [f32; 3]) {
    data.clear();
    let colors = [mid, mid, top, bottom, mid, mid];
    for color in colors {
        let linear: LinearRgba = Color::srgb(color[0], color[1], color[2]).into();
        for channel in linear.to_f32_array() {
            data.extend_from_slice(&f32_to_f16_bits(channel).to_le_bytes());
        }
    }
}

fn hemispherical_cubemap_image(top: [f32; 3], mid: [f32; 3], bottom: [f32; 3]) -> Image {
    let mut data = Vec::with_capacity(6 * 4 * 2);
    write_hemispherical_cubemap(&mut data, top, mid, bottom);
    Image {
        texture_view_descriptor: Some(TextureViewDescriptor {
            dimension: Some(TextureViewDimension::Cube),
            ..Default::default()
        }),
        ..Image::new(
            Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 6,
            },
            TextureDimension::D2,
            data,
            TextureFormat::Rgba16Float,
            RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD,
        )
    }
}

fn hemispherical_environment_map(
    assets: &mut Assets<Image>,
    top: [f32; 3],
    mid: [f32; 3],
    bottom: [f32; 3],
    intensity: f32,
) -> EnvironmentMapLight {
    let handle = assets.add(hemispherical_cubemap_image(top, mid, bottom));
    EnvironmentMapLight {
        diffuse_map: handle.clone(),
        specular_map: handle,
        intensity,
        ..Default::default()
    }
}

/// Keeps the generated hemispherical environment map color/intensity in sync with the
/// atmosphere, mutating the persistent cubemap in place so its asset ID never churns.
pub fn update_environment_ibl(
    atmosphere: Option<Res<AtmosphereState>>,
    mut cameras: Query<&mut EnvironmentMapLight, With<MainSceneCamera>>,
    mut images: Option<ResMut<Assets<Image>>>,
    mut last_sky: Local<Option<([f32; 3], [f32; 3])>>,
) {
    let state = atmosphere.as_deref();
    let intensity = state.map_or(180.0, |state| state.ambient_brightness * 0.85);
    let sky = state.map_or(([0.15, 0.36, 0.70], [0.62, 0.74, 0.86]), |state| {
        (state.sky_top_color, state.sky_horizon_color)
    });
    let drift = last_sky.is_none_or(|(top, horizon)| {
        top.iter()
            .chain(horizon.iter())
            .zip(sky.0.iter().chain(sky.1.iter()))
            .any(|(a, b)| (a - b).abs() > 0.015)
    });
    if drift {
        *last_sky = Some(sky);
        if let Some(assets) = images.as_deref_mut() {
            for mut environment in &mut cameras {
                let mut updated = false;
                for handle in [&environment.diffuse_map, &environment.specular_map] {
                    if let Some(mut image) = assets.get_mut(handle)
                        && let Some(data) = image.data.as_mut()
                    {
                        write_hemispherical_cubemap(data, sky.0, sky.1, CUBEMAP_GROUND);
                        updated = true;
                    }
                }
                if !updated {
                    let handle =
                        assets.add(hemispherical_cubemap_image(sky.0, sky.1, CUBEMAP_GROUND));
                    environment.diffuse_map = handle.clone();
                    environment.specular_map = handle;
                }
            }
        }
    }
    for mut environment in &mut cameras {
        if (environment.intensity - intensity).abs() > 0.01 {
            environment.intensity = intensity;
        }
    }
}

/// Spawns and positions a large camera-following [`FogVolume`] while volumetric fog is enabled.
pub fn sync_volumetric_fog_volume(
    mut commands: Commands,
    enhancements: Res<RenderEnhancements>,
    atmosphere: Option<Res<AtmosphereState>>,
    cameras: Query<&Transform, (With<MainSceneCamera>, Without<VolumetricFogVolume>)>,
    mut volumes: Query<
        (&mut Transform, &mut Visibility, &mut FogVolume),
        (With<VolumetricFogVolume>, Without<MainSceneCamera>),
    >,
) {
    let active = enhancements.effective();
    if !active.volumetric_fog {
        for (_, mut visibility, _) in &mut volumes {
            if *visibility != Visibility::Hidden {
                *visibility = Visibility::Hidden;
            }
        }
        return;
    }
    let Ok(camera) = cameras.single() else {
        return;
    };

    let state = atmosphere.as_deref();
    let fog_color = state.map_or([0.56, 0.64, 0.74], |state| state.fog_color);
    let density = state.map_or(0.010, |state| {
        0.008 + state.wetness * 0.012 + state.storm_factor * 0.012
    });
    let fog_color = Color::srgb(fog_color[0], fog_color[1], fog_color[2]);

    if volumes.is_empty() {
        commands.spawn((
            VolumetricFogVolume,
            FogVolume {
                density_factor: density,
                absorption: 0.08,
                scattering: 0.14,
                scattering_asymmetry: 0.68,
                fog_color,
                ..FogVolume::default()
            },
            Transform::from_translation(camera.translation)
                .with_scale(Vec3::new(150.0, 70.0, 150.0)),
            Visibility::Visible,
        ));
    } else {
        for (mut transform, mut visibility, mut fog) in &mut volumes {
            transform.translation = camera.translation;
            if *visibility != Visibility::Visible {
                *visibility = Visibility::Visible;
            }
            fog.fog_color = fog_color;
            fog.density_factor = density;
        }
    }
}
