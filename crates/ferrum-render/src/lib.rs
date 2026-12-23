//! Modernized Bevy 0.20 PBR rendering pipeline, water pass, atmosphere, and FX.

pub mod atmosphere;
pub mod camera;
pub mod enhancements;
pub mod fx;
pub mod lighting;
pub mod material;
pub mod mesh_conv;
pub mod post_process;
pub mod sky;
pub mod water;

use bevy_app::{App, Plugin, Update};
use bevy_asset::embedded_asset;
use bevy_ecs::schedule::IntoScheduleConfigs;
use bevy_pbr::MaterialPlugin;
use ferrum_core::VisualSet;

pub use atmosphere::{
    AtmosphereState, AtmosphereView, CameraMode, DayNightSample, FogZoneContribution,
    FogZoneSample, SunLight, WeatherKind, WeatherRainField, WeatherSample,
    apply_atmosphere_to_scene, build_precipitation_mesh, evaluate_day_night, lightning_flash_at,
    resolve_fog_zone, sun_light_rotation, update_atmosphere_state, weather_sample,
};
pub use camera::{
    CameraPreset, CameraPresetTable, OrbitCamera, compute_mode_camera_transform,
    compute_orbit_camera_transform,
};
pub use enhancements::{
    CameraFeatures, EnhancementsPreset, EnhancementsSynced, MainSceneCamera, RenderEnhancements,
    VolumetricFogVolume, sync_camera_enhancements, sync_volumetric_fog_volume,
    update_environment_ibl,
};
pub use fx::{
    FxAnchor, PfxEmitter, VfxCompleted, VfxDefinition, VfxInstance, VfxStage, VfxTransition,
    advance_pfx_emitters, advance_vfx_instances, fallback_vfx_definition,
};
pub use lighting::{
    DistanceShadowCull, FlickeringLight, cull_distant_point_lights, flicker_wave,
    is_warm_light_color, phase_seed_for, update_distance_shadow_cull,
    update_dynamic_light_shadow_budget, update_flickering_lights,
};
pub use material::{
    AnimatedSurfaceTexture, FerrumSurfaceExt, FerrumSurfaceMaterial, SurfaceUniforms,
    UvScrollMaterial, build_surface_material, is_foliage_material, map_alpha_mode,
    pbr_defaults_for_group, surface_feature_flags, surface_fx, surface_mat, surface_material_flags,
    tune_actor_surface_material, update_animated_surface_textures, update_surface_enhancements,
    update_uv_scroll_materials,
};
pub use mesh_conv::{
    discover_animated_tex_frames, resolve_compiled_tex_name, skeleton_inverse_bindposes,
    submesh_to_bevy_mesh, submesh_to_skinned_bevy_mesh,
};
pub use post_process::{
    FerrumPostProcessPlugin, FerrumPostProcessSettings, update_post_process_settings,
};
pub use sky::{
    FerrumSkyExt, FerrumSkyMaterial, SkyUniforms, build_sky_material, sky_feature_flags, sky_fx,
    update_sky_materials,
};
pub use water::{
    FerrumWaterExt, FerrumWaterMaterial, WaterUniforms, build_water_material, update_water_time,
    water_feature_flags, water_fx,
};

/// Registers Ferrum's custom PBR material extensions, embedded WGSL shaders,
/// atmosphere/weather state, and presentation systems.
#[derive(Debug, Default, Clone, Copy)]
pub struct RenderPlugin;

impl Plugin for RenderPlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "shaders/surface.wesl");
        embedded_asset!(app, "shaders/surface_vert.wesl");
        embedded_asset!(app, "shaders/surface_prepass_vert.wesl");
        embedded_asset!(app, "shaders/water.wesl");
        embedded_asset!(app, "shaders/water_vert.wesl");
        embedded_asset!(app, "shaders/sky.wesl");
        embedded_asset!(app, "shaders/post_process.wesl");

        app.init_resource::<AtmosphereState>()
            .init_resource::<AtmosphereView>()
            .init_resource::<CameraPresetTable>()
            .init_resource::<RenderEnhancements>()
            .add_plugins((
                MaterialPlugin::<FerrumSurfaceMaterial>::default(),
                MaterialPlugin::<FerrumWaterMaterial>::default(),
                MaterialPlugin::<FerrumSkyMaterial>::default(),
                FerrumPostProcessPlugin,
            ))
            .add_systems(
                Update,
                update_atmosphere_state.in_set(VisualSet::Atmosphere),
            )
            .add_systems(
                Update,
                (
                    sync_camera_enhancements
                        .before(apply_atmosphere_to_scene)
                        .before(update_post_process_settings)
                        .before(update_environment_ibl),
                    update_dynamic_light_shadow_budget.before(update_flickering_lights),
                    update_distance_shadow_cull,
                    apply_atmosphere_to_scene,
                    update_environment_ibl,
                    sync_volumetric_fog_volume,
                    update_flickering_lights,
                    cull_distant_point_lights,
                    update_sky_materials,
                    update_water_time,
                    update_surface_enhancements,
                    update_post_process_settings,
                    update_uv_scroll_materials,
                    update_animated_surface_textures,
                    advance_pfx_emitters,
                    advance_vfx_instances,
                )
                    .in_set(VisualSet::Atmosphere)
                    .after(update_atmosphere_state),
            );
    }
}
