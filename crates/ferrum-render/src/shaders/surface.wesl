import bevy_pbr::render::mesh_view_bindings as view_bindings;
import bevy_pbr::render::{
    pbr_fragment::pbr_input_from_standard_material,
    pbr_functions::alpha_discard,
};

@if(PREPASS_PIPELINE)
import bevy_pbr::{
    prepass::io::{VertexOutput, FragmentOutput},
    deferred::functions::deferred_output,
};
@else
import bevy_pbr::render::{
    forward_io::{VertexOutput, FragmentOutput},
    pbr_functions::{apply_pbr_lighting, main_pass_post_lighting_processing},
    pbr_types::STANDARD_MATERIAL_FLAGS_UNLIT_BIT,
};

const FX_FOLIAGE_SSS: u32 = 2u;
const FX_RAIN_WETNESS: u32 = 4u;
const FX_MICRO_RELIEF: u32 = 8u;
const FX_UNDERWATER_CAUSTICS: u32 = 16u;
const MAT_FOLIAGE: u32 = 1u;
const MAT_WETTABLE: u32 = 2u;
const MAT_MICRO_RELIEF: u32 = 4u;

fn safe_normalize(v: vec3<f32>, fallback: vec3<f32>) -> vec3<f32> {
    let len_sq = dot(v, v);
    if (len_sq > 1e-10) {
        return v * inverseSqrt(len_sq);
    }
    return fallback;
}

fn clamp_hdr(v: vec3<f32>) -> vec3<f32> {
    return clamp(select(v, vec3<f32>(0.0), v != v), vec3<f32>(0.0), vec3<f32>(64.0));
}

struct SurfaceUniforms {
    baked_light_strength: f32,
    uv_offset: vec2<f32>,
    time_secs: f32,
    padding0: f32,
    padding1: f32,
    padding2: f32,
    wind_dir_and_strength: vec4<f32>,
    sun_dir_and_day: vec4<f32>,
    sun_color_and_wetness: vec4<f32>,
    water_level_and_fx: vec4<f32>,
    feature_flags: u32,
    material_flags: u32,
    padding3: u32,
    padding4: u32,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(100)
var<uniform> surface_ext: SurfaceUniforms;

fn hash21(p: vec2<f32>) -> f32 {
    var q = fract(p * vec2<f32>(123.34, 456.21));
    q += dot(q, q + 45.32);
    return fract(q.x * q.y);
}

fn puddle_ripple_gradient(p: vec2<f32>, time_secs: f32, intensity: f32, up: f32) -> vec2<f32> {
    let scaled = p * 1.4;
    let cell = floor(scaled);
    let local = fract(scaled) - vec2<f32>(0.5);
    let hash = hash21(cell);
    let cycle = fract(time_secs * (0.55 + hash * 0.35) + hash * 13.7);
    let radius = cycle * 0.48;
    let dist = length(local);
    let ring = sin((dist - radius) * 42.0) * exp(-abs(dist - radius) * 17.0) * (1.0 - cycle);
    let dir = local / max(dist, 0.001);
    return dir * (ring * intensity * up * 0.35);
}

fn caustic_pattern(p: vec2<f32>, time_secs: f32) -> f32 {
    let q = p * 0.9;
    let a = sin(q.x * 1.7 + time_secs * 1.15 + sin(q.y * 1.3 + time_secs * 0.75) * 1.4);
    let b = sin(q.y * 2.1 - time_secs * 0.95 + sin(q.x * 1.5 - time_secs * 0.65) * 1.3);
    let ridges = 1.0 - clamp(abs(a * b), 0.0, 1.0);
    return pow(ridges, 5.0);
}

@fragment
fn fragment(
    vertex_output: VertexOutput,
    @builtin(front_facing) is_front: bool,
) -> FragmentOutput {
    var in_mod = vertex_output;
@if(VERTEX_UVS_A)
    in_mod.uv = vertex_output.uv + surface_ext.uv_offset;
@if(VERTEX_COLORS) {
    let blended_rgb = mix(
        vec3<f32>(1.0),
        vertex_output.color.rgb,
        clamp(surface_ext.baked_light_strength, 0.0, 1.0),
    );
    in_mod.color = vec4<f32>(blended_rgb, vertex_output.color.a);
}

    var pbr_input = pbr_input_from_standard_material(in_mod, is_front);
    let flags = surface_ext.feature_flags;
    let material_flags = surface_ext.material_flags;
    let base_color_before_fx = pbr_input.material.base_color.rgb;
    let base_luma = dot(
        clamp(base_color_before_fx, vec3<f32>(0.0), vec3<f32>(1.0)),
        vec3<f32>(0.299, 0.587, 0.114),
    );
    let geometry_normal = safe_normalize(pbr_input.world_normal, vec3<f32>(0.0, 1.0, 0.0));
    var normal = safe_normalize(pbr_input.N, geometry_normal);

    if (((flags & FX_MICRO_RELIEF) != 0u) && ((material_flags & MAT_MICRO_RELIEF) != 0u)) {
        let world_pos = pbr_input.world_position.xyz;
        let pos_dx = dpdx(world_pos);
        let pos_dy = dpdy(world_pos);
        let luma_dx = dpdx(base_luma);
        let luma_dy = dpdy(base_luma);
        let r1 = cross(pos_dy, normal);
        let r2 = cross(normal, pos_dx);
        let det = dot(pos_dx, r1);
        if (abs(det) > 1e-8) {
            let grad = sign(det) * (luma_dx * r1 + luma_dy * r2);
            // Clamp blocky DXT/luma derivatives and fade relief at grazing angles.
            let grad_len = length(grad);
            let clamped_grad = select(
                grad,
                grad * (abs(det) / max(grad_len, 1e-8)),
                grad_len > abs(det),
            );
            let view_facing = smoothstep(
                0.15,
                0.55,
                abs(dot(normal, safe_normalize(pbr_input.V, vec3<f32>(0.0, 0.0, 1.0)))),
            );
            let relief_strength = surface_ext.water_level_and_fx.z * 0.15 * view_facing;
            normal = safe_normalize(abs(det) * normal - relief_strength * clamped_grad, geometry_normal);
        }
    }

    if (((flags & FX_RAIN_WETNESS) != 0u) && ((material_flags & MAT_WETTABLE) != 0u)) {
        let wetness = clamp(surface_ext.sun_color_and_wetness.w, 0.0, 1.0);
        let rain = clamp(surface_ext.water_level_and_fx.x, 0.0, 1.0);
        let up = smoothstep(0.35, 0.88, clamp(geometry_normal.y, 0.0, 1.0));
        let wet_mask = wetness * (0.35 + 0.65 * up);
        if (wet_mask > 0.001) {
            let darkened = pbr_input.material.base_color.rgb * mix(1.0, 0.72, wet_mask);
            pbr_input.material.base_color =
                vec4<f32>(darkened, pbr_input.material.base_color.a);
            let roughness = pbr_input.material.perceptual_roughness;
            pbr_input.material.perceptual_roughness =
                mix(roughness, max(roughness * 0.28, 0.08), wet_mask);
            pbr_input.material.reflectance = mix(
                pbr_input.material.reflectance,
                min(
                    vec3<f32>(1.0),
                    pbr_input.material.reflectance * 1.15 + vec3<f32>(0.02),
                ),
                wet_mask,
            );
            if (rain > 0.05 && up > 0.7) {
                let ripple = puddle_ripple_gradient(
                    pbr_input.world_position.xz,
                    view_bindings::globals.time,
                    rain * wet_mask,
                    up,
                );
                normal = safe_normalize(normal + vec3<f32>(-ripple.x, 0.0, -ripple.y), normal);
            }
        }
    }

    if ((flags & FX_UNDERWATER_CAUSTICS) != 0u) {
        let underwater = clamp(surface_ext.water_level_and_fx.y, 0.0, 1.0);
        if (underwater > 0.05) {
            let up = clamp(geometry_normal.y, 0.0, 1.0);
            let pattern = caustic_pattern(pbr_input.world_position.xz, view_bindings::globals.time);
            let day = max(surface_ext.sun_dir_and_day.w, 0.18);
            let caustic = pattern * up * underwater * day * 0.38;
            let sun_tint = mix(
                vec3<f32>(0.65, 0.95, 0.88),
                surface_ext.sun_color_and_wetness.rgb,
                0.35,
            );
            pbr_input.material.emissive = vec4<f32>(
                clamp_hdr(
                    pbr_input.material.emissive.rgb
                        + pbr_input.material.base_color.rgb * sun_tint * caustic
                        + vec3<f32>(0.03, 0.07, 0.065) * caustic
                ),
                1.0,
            );
        }
    }

    if (((flags & FX_FOLIAGE_SSS) != 0u) && ((material_flags & MAT_FOLIAGE) != 0u)) {
        let light_dir = safe_normalize(surface_ext.sun_dir_and_day.xyz, vec3<f32>(0.0, 1.0, 0.0));
        let view_dir = safe_normalize(pbr_input.V, vec3<f32>(0.0, 0.0, 1.0));
        let day = clamp(surface_ext.sun_dir_and_day.w, 0.0, 1.0);
        let sss_strength = surface_ext.water_level_and_fx.w;
        let backlit = pow(clamp(dot(-view_dir, light_dir), 0.0, 1.0), 4.0);
        let back_wrap = clamp(-dot(normal, light_dir), 0.0, 1.0);
        let translucency = (backlit * 0.65 + back_wrap * 0.22) * sss_strength * day;
        let leaf_tint = mix(vec3<f32>(1.0), vec3<f32>(0.85, 1.0, 0.55), 0.35);
        pbr_input.material.emissive = vec4<f32>(
            clamp_hdr(
                pbr_input.material.emissive.rgb
                    + pbr_input.material.base_color.rgb
                        * surface_ext.sun_color_and_wetness.rgb
                        * leaf_tint
                        * translucency
            ),
            1.0,
        );
    }

    pbr_input.N = normal;
    pbr_input.material.base_color = alpha_discard(
        pbr_input.material.flags,
        pbr_input.material.alpha_cutoff,
        pbr_input.material.base_color,
    );

@if(PREPASS_PIPELINE)
    let out = deferred_output(in_mod, pbr_input);
@if(!PREPASS_PIPELINE)
    var out: FragmentOutput;
@if(!PREPASS_PIPELINE)
    if (pbr_input.material.flags & STANDARD_MATERIAL_FLAGS_UNLIT_BIT) == 0u {
        out.color = apply_pbr_lighting(pbr_input);
    } else {
        out.color = pbr_input.material.base_color;
    }
@if(!PREPASS_PIPELINE)
    out.color = main_pass_post_lighting_processing(pbr_input, out.color);
@if(!PREPASS_PIPELINE)
    out.color = vec4<f32>(clamp_hdr(out.color.rgb), out.color.a);
    return out;
}
