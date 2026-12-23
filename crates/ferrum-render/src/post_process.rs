//! Underwater distortion and subtle vignette post-processing pass.

use bevy_app::{App, Plugin};
use bevy_asset::{AssetServer, Handle};
use bevy_core_pipeline::FullscreenShader;
use bevy_core_pipeline::schedule::{Core3d, Core3dSystems};
use bevy_core_pipeline::tonemapping::tonemapping;
use bevy_ecs::prelude::*;
use bevy_ecs::query::QueryItem;
use bevy_ecs::schedule::IntoScheduleConfigs;
use bevy_render::extract_component::{
    ComponentUniforms, DynamicUniformIndex, ExtractComponent, ExtractComponentPlugin,
    UniformComponentPlugin,
};
use bevy_render::render_resource::{
    BindGroup, BindGroupEntries, BindGroupLayoutDescriptor, BindGroupLayoutEntries, BufferId,
    CachedRenderPipelineId, ColorTargetState, ColorWrites, FilterMode, FragmentState, Operations,
    PipelineCache, RenderPassColorAttachment, RenderPassDescriptor, RenderPipelineDescriptor,
    Sampler, SamplerBindingType, SamplerDescriptor, ShaderStages, ShaderType, TextureFormat,
    TextureSampleType, TextureView, TextureViewId,
    binding_types::{sampler, texture_2d, uniform_buffer},
};
use bevy_render::renderer::{RenderContext, RenderDevice, ViewQuery};
use bevy_render::sync_component::SyncComponent;
use bevy_render::view::ViewTarget;
use bevy_render::{Render, RenderApp, RenderStartup, RenderSystems};
use bevy_shader::Shader;
use bevy_time::Time;

use crate::atmosphere::AtmosphereState;
use crate::enhancements::{MainSceneCamera, RenderEnhancements};

const POST_PROCESS_SHADER_PATH: &str = "embedded://ferrum_render/shaders/post_process.wesl";

/// Per-camera post-processing uniform controlling underwater distortion and vignette.
#[derive(Component, Clone, Copy, Debug, Default, PartialEq, ShaderType)]
pub struct FerrumPostProcessSettings {
    /// `1.0` while the camera is submerged, `0.0` otherwise.
    pub underwater: f32,
    /// Screen-space wave distortion amplitude.
    pub distortion_strength: f32,
    /// Subtle frame vignette strength.
    pub vignette_strength: f32,
    /// Elapsed time in seconds for animated distortion.
    pub time_secs: f32,
    /// Radial chromatic aberration amount.
    pub chromatic_aberration: f32,
    pub padding0: f32,
    pub padding1: f32,
    pub padding2: f32,
}

impl SyncComponent<RenderApp> for FerrumPostProcessSettings {
    type Target = Self;
}

impl ExtractComponent<RenderApp> for FerrumPostProcessSettings {
    type QueryData = &'static Self;
    type QueryFilter = ();
    type Out = Self;

    fn extract_component(item: QueryItem<'_, '_, Self::QueryData>) -> Option<Self::Out> {
        Some(*item)
    }
}

/// Registers the post-process extraction, uniform upload, and Core3d render pass.
#[derive(Debug, Default, Clone, Copy)]
pub struct FerrumPostProcessPlugin;

impl Plugin for FerrumPostProcessPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins((
            ExtractComponentPlugin::<FerrumPostProcessSettings>::default(),
            UniformComponentPlugin::<FerrumPostProcessSettings>::default(),
        ));

        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            return;
        };

        render_app
            .add_systems(RenderStartup, init_post_process_pipeline)
            .add_systems(
                Render,
                prepare_bind_groups.in_set(RenderSystems::PrepareBindGroups),
            )
            .add_systems(
                Core3d,
                post_process_system
                    .in_set(Core3dSystems::PostProcess)
                    .before(tonemapping),
            );
    }
}

/// Pushes underwater/vignette parameters from the atmosphere into the camera settings.
pub fn update_post_process_settings(
    time: Res<Time>,
    atmosphere: Option<Res<AtmosphereState>>,
    enhancements: Option<Res<RenderEnhancements>>,
    mut cameras: Query<&mut FerrumPostProcessSettings, With<MainSceneCamera>>,
) {
    let active = enhancements
        .as_deref()
        .map_or_else(RenderEnhancements::modern, RenderEnhancements::effective);
    let state = atmosphere.as_deref();
    let underwater = if active.underwater_post_fx && state.is_some_and(|state| state.underwater) {
        1.0
    } else {
        0.0
    };
    let storm = state.map_or(0.0, |state| state.storm_factor);
    let wetness = state.map_or(0.0, |state| state.wetness);
    let submerged = underwater > 0.5;
    let desired = if active.underwater_post_fx {
        FerrumPostProcessSettings {
            underwater,
            distortion_strength: if submerged {
                0.009 + storm * 0.003
            } else {
                0.0
            },
            vignette_strength: if submerged {
                0.30
            } else {
                0.04 + wetness * 0.03
            },
            time_secs: if submerged { time.elapsed_secs() } else { 0.0 },
            chromatic_aberration: if submerged { 0.0018 } else { 0.0005 },
            ..FerrumPostProcessSettings::default()
        }
    } else {
        FerrumPostProcessSettings::default()
    };

    for mut settings in &mut cameras {
        if *settings != desired {
            *settings = desired;
        }
    }
}

#[derive(Resource)]
struct PostProcessPipeline {
    layout: BindGroupLayoutDescriptor,
    sampler: Sampler,
    pipeline_id: CachedRenderPipelineId,
    format: TextureFormat,
}

#[derive(Component)]
struct PostProcessBindGroups {
    a: (TextureViewId, BufferId, BindGroup),
    b: (TextureViewId, BufferId, BindGroup),
}

fn queue_post_process_pipeline(
    asset_server: &AssetServer,
    fullscreen_shader: &FullscreenShader,
    layout: &BindGroupLayoutDescriptor,
    format: TextureFormat,
    pipeline_cache: &PipelineCache,
) -> CachedRenderPipelineId {
    let shader: Handle<Shader> = asset_server.load(POST_PROCESS_SHADER_PATH);
    let vertex_state = fullscreen_shader.to_vertex_state();
    pipeline_cache.queue_render_pipeline(RenderPipelineDescriptor {
        label: Some("ferrum_post_process_pipeline".into()),
        layout: vec![layout.clone()],
        vertex: vertex_state,
        fragment: Some(FragmentState {
            shader,
            targets: vec![Some(ColorTargetState {
                format,
                blend: None,
                write_mask: ColorWrites::ALL,
            })],
            ..Default::default()
        }),
        ..Default::default()
    })
}

fn init_post_process_pipeline(
    mut commands: Commands,
    render_device: Res<RenderDevice>,
    asset_server: Res<AssetServer>,
    fullscreen_shader: Res<FullscreenShader>,
    pipeline_cache: Res<PipelineCache>,
) {
    let layout = BindGroupLayoutDescriptor::new(
        "ferrum_post_process_bind_group_layout",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::FRAGMENT,
            (
                texture_2d(TextureSampleType::Float { filterable: true }),
                sampler(SamplerBindingType::Filtering),
                uniform_buffer::<FerrumPostProcessSettings>(true),
            ),
        ),
    );
    let sampler = render_device.create_sampler(&SamplerDescriptor {
        mag_filter: FilterMode::Linear,
        min_filter: FilterMode::Linear,
        ..Default::default()
    });
    let format = TextureFormat::Rgba16Float;
    let pipeline_id = queue_post_process_pipeline(
        &asset_server,
        &fullscreen_shader,
        &layout,
        format,
        &pipeline_cache,
    );
    commands.insert_resource(PostProcessPipeline {
        layout,
        sampler,
        pipeline_id,
        format,
    });
}

#[allow(clippy::too_many_arguments)]
fn prepare_bind_groups(
    mut commands: Commands,
    mut views: Query<(
        Entity,
        &ViewTarget,
        &FerrumPostProcessSettings,
        Option<&mut PostProcessBindGroups>,
    )>,
    post_process_pipeline: Option<ResMut<PostProcessPipeline>>,
    asset_server: Res<AssetServer>,
    fullscreen_shader: Res<FullscreenShader>,
    pipeline_cache: Res<PipelineCache>,
    settings_uniforms: Res<ComponentUniforms<FerrumPostProcessSettings>>,
    render_device: Res<RenderDevice>,
) {
    let Some(mut post_process_pipeline) = post_process_pipeline else {
        return;
    };
    let Some(settings_binding) = settings_uniforms.uniforms().binding() else {
        return;
    };
    let Some(settings_buffer_id) = settings_uniforms
        .uniforms()
        .buffer()
        .map(bevy_render::render_resource::Buffer::id)
    else {
        return;
    };

    let layout = post_process_pipeline.layout.clone();
    let sampler = post_process_pipeline.sampler.clone();
    let create_bind_group = |texture: &TextureView| {
        (
            texture.id(),
            settings_buffer_id,
            render_device.create_bind_group(
                "ferrum_post_process_bind_group",
                &pipeline_cache.get_bind_group_layout(&layout),
                &BindGroupEntries::sequential((texture, &sampler, settings_binding.clone())),
            ),
        )
    };

    for (entity, view_target, _, maybe_bind_groups) in &mut views {
        let target_format = view_target.main_texture_format();
        if post_process_pipeline.format != target_format {
            post_process_pipeline.format = target_format;
            post_process_pipeline.pipeline_id = queue_post_process_pipeline(
                &asset_server,
                &fullscreen_shader,
                &post_process_pipeline.layout,
                target_format,
                &pipeline_cache,
            );
        }
        let main_view = view_target.main_texture_view();
        let other_view = view_target.main_texture_other_view();
        if let Some(mut bind_groups) = maybe_bind_groups {
            if bind_groups.a.0 != main_view.id() || bind_groups.a.1 != settings_buffer_id {
                bind_groups.a = create_bind_group(main_view);
            }
            if bind_groups.b.0 != other_view.id() || bind_groups.b.1 != settings_buffer_id {
                bind_groups.b = create_bind_group(other_view);
            }
        } else {
            commands.entity(entity).insert(PostProcessBindGroups {
                a: create_bind_group(main_view),
                b: create_bind_group(other_view),
            });
        }
    }
}

fn post_process_system(
    view: ViewQuery<(
        &ViewTarget,
        &DynamicUniformIndex<FerrumPostProcessSettings>,
        &FerrumPostProcessSettings,
        &PostProcessBindGroups,
    )>,
    post_process_pipeline: Option<Res<PostProcessPipeline>>,
    pipeline_cache: Res<PipelineCache>,
    mut ctx: RenderContext,
) {
    let Some(post_process_pipeline) = post_process_pipeline else {
        return;
    };
    let (view_target, settings_index, settings, bind_groups) = view.into_inner();
    if settings.distortion_strength <= 0.0
        && settings.vignette_strength <= 0.0
        && settings.chromatic_aberration <= 0.0
    {
        return;
    }
    let Some(pipeline) = pipeline_cache.get_render_pipeline(post_process_pipeline.pipeline_id)
    else {
        return;
    };

    let post_process = view_target.post_process_write();
    let (_, _, bind_group) = if bind_groups.a.0 == post_process.source.id() {
        &bind_groups.a
    } else {
        &bind_groups.b
    };

    let mut render_pass = ctx
        .command_encoder()
        .begin_render_pass(&RenderPassDescriptor {
            label: Some("ferrum_post_process_pass"),
            color_attachments: &[Some(RenderPassColorAttachment {
                view: post_process.destination,
                depth_slice: None,
                resolve_target: None,
                ops: Operations::default(),
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
    render_pass.set_pipeline(pipeline);
    render_pass.set_bind_group(0, bind_group, &[settings_index.index()]);
    render_pass.draw(0..3, 0..1);
}
