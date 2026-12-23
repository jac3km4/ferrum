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
};

import bevy_pbr::render::mesh_view_bindings as view_bindings;
import bevy_pbr::prepass::utils as prepass_utils;
import bevy_pbr::render::view_transformations as view_transformations;

struct WaterUniforms {
    deep_tint: vec4<f32>,
    shallow_tint: vec4<f32>,
    sun_dir_and_day: vec4<f32>,
    sun_color_and_spec: vec4<f32>,
    sky_top: vec4<f32>,
    sky_horizon: vec4<f32>,
    wave_params: vec4<f32>,
    foam_and_fx: vec4<f32>,
    feature_flags: u32,
    padding: vec3<u32>,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(100)
var<uniform> water_ext: WaterUniforms;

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

fn hash21(p: vec2<f32>) -> f32 {
    var q = fract(p * vec2<f32>(123.34, 456.21));
    q += dot(q, q + 45.32);
    return fract(q.x * q.y);
}

fn value_noise(p: vec2<f32>) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    let a = hash21(i);
    let b = hash21(i + vec2<f32>(1.0, 0.0));
    let c = hash21(i + vec2<f32>(0.0, 1.0));
    let d = hash21(i + vec2<f32>(1.0, 1.0));
    return mix(mix(a, b, u.x), mix(c, d, u.x), u.y);
}

/// Analytic gradient of smooth 2D value noise for non-periodic water ripples.
fn noise_gradient(p: vec2<f32>) -> vec2<f32> {
    let i = floor(p);
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    let du = 6.0 * f * (1.0 - f);
    let a = hash21(i);
    let b = hash21(i + vec2<f32>(1.0, 0.0));
    let c = hash21(i + vec2<f32>(0.0, 1.0));
    let d = hash21(i + vec2<f32>(1.0, 1.0));
    let k = a - b - c + d;
    return vec2<f32>(
        ((b - a) + k * u.y) * du.x,
        ((c - a) + k * u.x) * du.y,
    );
}

fn rotate2(p: vec2<f32>, c: f32, s: f32) -> vec2<f32> {
    return vec2<f32>(c * p.x - s * p.y, s * p.x + c * p.y);
}

fn unrotate2(p: vec2<f32>, c: f32, s: f32) -> vec2<f32> {
    return vec2<f32>(c * p.x + s * p.y, -s * p.x + c * p.y);
}

/// Three-octave domain-warped, flow-drifting noise gradient for world-space `p`.
/// High-frequency octaves fade with view distance so distant lakes stay calm.
fn wave_gradient(p: vec2<f32>, phase: f32, wave_amplitude: f32, view_distance: f32) -> vec2<f32> {
    let strength = clamp(wave_amplitude / 0.04, 0.25, 2.5);
    let warp = vec2<f32>(
        value_noise(p * 0.17 + vec2<f32>(phase * 0.05, 1.7)),
        value_noise(p * 0.17 + vec2<f32>(8.3, -phase * 0.04)),
    ) * 1.6;
    let base = p + warp;
    let flow_a = base + vec2<f32>(phase * 0.06, -phase * 0.04);
    let flow_b = base - vec2<f32>(phase * 0.05, phase * 0.07);
    let mid_atten = 1.0 - 0.55 * smoothstep(18.0, 85.0, view_distance);
    let high_atten = 1.0 - smoothstep(10.0, 55.0, view_distance);

    // Non-commensurate spatial scales and irrational octave rotations avoid visible
    // repeating tiles across large water planes.
    let g1 = noise_gradient(rotate2(flow_a, 0.80, -0.60) * 0.43);
    let g2 = noise_gradient(rotate2(flow_b, 0.28, 0.96) * 1.17 + vec2<f32>(phase * 0.19, phase * 0.11));
    let g3 = noise_gradient(rotate2(flow_a, -0.92, -0.39) * 2.89 + vec2<f32>(-phase * 0.13, phase * 0.21));

    var gradient = unrotate2(g1, 0.80, -0.60) * (0.43 * 0.075);
    gradient += unrotate2(g2, 0.28, 0.96) * (1.17 * 0.032 * mid_atten);
    gradient += unrotate2(g3, -0.92, -0.39) * (2.89 * 0.014 * high_atten);
    return gradient * strength;
}

/// Concentric raindrop ripple normals distributed over world-space cells.
fn rain_ripple_gradient(p: vec2<f32>, time_secs: f32, rain: f32) -> vec2<f32> {
    if rain <= 0.01 {
        return vec2<f32>(0.0);
    }
    let scaled = p * 1.15;
    let cell = floor(scaled);
    let local = fract(scaled) - vec2<f32>(0.5);
    let hash = hash21(cell);
    let cycle = fract(time_secs * (0.35 + 0.45 * hash) + hash * 17.0);
    let radius = cycle * 0.55;
    let dist = length(local);
    let ring = sin((dist - radius) * 48.0) * exp(-abs(dist - radius) * 16.0) * (1.0 - cycle);
    let dir = local / max(dist, 0.001);
    return dir * ring * rain * 0.12;
}

fn sky_reflection(
    dir: vec3<f32>,
    sky_top: vec3<f32>,
    sky_horizon: vec3<f32>,
    sun_dir: vec3<f32>,
    sun_color: vec3<f32>,
    day_factor: f32,
    storm: f32,
) -> vec3<f32> {
    let d = safe_normalize(dir, vec3<f32>(0.0, 1.0, 0.0));
    let up = clamp(d.y, 0.0, 1.0);
    let horizon_t = pow(1.0 - up, 2.0);
    var color = mix(sky_top, sky_horizon, horizon_t);
    color = mix(color, sky_horizon * 0.45, clamp(-d.y * 4.0, 0.0, 1.0));
    let sun_dot = max(dot(d, safe_normalize(sun_dir, vec3<f32>(0.0, 1.0, 0.0))), 0.0);
    let glow = pow(sun_dot, 160.0) * 2.2 + pow(sun_dot, 12.0) * 0.30;
    color += sun_color * glow * day_factor;
    color = mix(color, color * vec3<f32>(0.55, 0.58, 0.62), storm * 0.55);
    return color;
}

fn caustic_pattern(p: vec2<f32>, time_secs: f32) -> f32 {
    let warp = vec2<f32>(
        value_noise(p * 0.31 + vec2<f32>(time_secs * 0.08, 2.3)),
        value_noise(p * 0.31 + vec2<f32>(-4.1, time_secs * 0.07)),
    );
    let q = (p + (warp - vec2<f32>(0.5)) * 1.4) * 0.85;
    let a = sin(q.x * 1.7 + time_secs * 1.1 + sin(q.y * 1.3 + time_secs * 0.7) * 1.4);
    let b = sin(q.y * 2.1 - time_secs * 0.9 + sin(q.x * 1.4 - time_secs * 0.6) * 1.3);
    let ridges = 1.0 - clamp(abs(a * b), 0.0, 1.0);
    return pow(ridges, 5.0);
}

@fragment
fn fragment(
    vertex_output: VertexOutput,
    @builtin(front_facing) is_front: bool,
) -> FragmentOutput {
    var in_mod = vertex_output;
    let time_secs = view_bindings::globals.time;
    let wave_speed = water_ext.wave_params.y;
    let wave_amplitude = water_ext.wave_params.x;
    let ripple_phase = time_secs * wave_speed;

@if(VERTEX_UVS_A) {
    let drift_a = vec2<f32>(ripple_phase * 0.018, ripple_phase * 0.011);
    let drift_b = vec2<f32>(-ripple_phase * 0.013, ripple_phase * 0.016);
    let wobble = vec2<f32>(
        sin(vertex_output.world_position.x * 0.23 + ripple_phase * 0.7),
        cos(vertex_output.world_position.z * 0.19 - ripple_phase * 0.6),
    ) * (wave_amplitude * 0.35);
    in_mod.uv = mix(
        vertex_output.uv + drift_a,
        vertex_output.uv * vec2<f32>(1.13, 0.87) + drift_b,
        0.5,
    ) + wobble;
}

    var pbr_input = pbr_input_from_standard_material(in_mod, is_front);
    let flags = water_ext.feature_flags;
    let has_normals = (flags & 1u) != 0u;
    let has_depth_foam = (flags & 2u) != 0u;
    let has_refraction = (flags & 4u) != 0u;
    let has_sky_reflection = (flags & 8u) != 0u;

    let world_pos = vertex_output.world_position.xz;
    let rain_amount = clamp(water_ext.foam_and_fx.x, 0.0, 1.0);
    let underwater_mix = clamp(water_ext.foam_and_fx.y, 0.0, 1.0);
    let absorption = max(water_ext.shallow_tint.a, 0.05);

    var water_depth = 2.0;
@if(!PREPASS_PIPELINE && DEPTH_PREPASS) {
    let scene_depth = prepass_utils::prepass_depth(vertex_output.position, 0u);
    if (scene_depth > 1e-6) {
        let scene_view_z = view_transformations::depth_ndc_to_view_z(scene_depth);
        let frag_view_z = view_transformations::depth_ndc_to_view_z(vertex_output.position.z);
        water_depth = max(frag_view_z - scene_view_z, 0.0);
    } else {
        water_depth = 2.0;
    }
}

    var normal = safe_normalize(pbr_input.N, vec3<f32>(0.0, 1.0, 0.0));
    let view_distance = length(view_bindings::view.world_position.xyz - vertex_output.world_position.xyz);
    if (has_normals) {
        let gradient = wave_gradient(world_pos, ripple_phase, wave_amplitude, view_distance)
            + rain_ripple_gradient(world_pos, time_secs, rain_amount);
        var wave_normal = safe_normalize(
            vec3<f32>(-gradient.x, 1.0, -gradient.y),
            vec3<f32>(0.0, 1.0, 0.0),
        );
        if (normal.y < 0.0) {
            wave_normal = -wave_normal;
        }
        normal = safe_normalize(mix(normal, wave_normal, 0.78), normal);
        pbr_input.N = normal;
    }

    let ndotv = clamp(
        dot(normal, safe_normalize(pbr_input.V, vec3<f32>(0.0, 0.0, 1.0))),
        0.0,
        1.0,
    );
    let fresnel = 0.02 + 0.98 * pow(1.0 - ndotv, 5.0);
    let transmittance = exp(-water_depth * absorption);
    let deepness = clamp(1.0 - transmittance, 0.0, 1.0);

    var color_rgb = pbr_input.material.base_color.rgb;
    var alpha = clamp(water_ext.deep_tint.a, 0.0, 1.0);

    if (has_depth_foam) {
        let body = mix(water_ext.shallow_tint.rgb, water_ext.deep_tint.rgb, deepness);
        let texture_tint = mix(vec3<f32>(1.0), pbr_input.material.base_color.rgb, 0.35);
        color_rgb = body * texture_tint;
        alpha = clamp(mix(0.12, max(water_ext.deep_tint.a, 0.55), deepness), 0.0, 1.0);
    } else if (has_normals) {
        let body = mix(water_ext.shallow_tint.rgb, water_ext.deep_tint.rgb, 0.45);
        color_rgb = mix(pbr_input.material.base_color.rgb, body, 0.55);
        alpha = clamp(water_ext.deep_tint.a, 0.0, 1.0);
    } else {
        color_rgb = mix(
            pbr_input.material.base_color.rgb,
            water_ext.deep_tint.rgb,
            0.35 + 0.35 * fresnel,
        );
        alpha = clamp(water_ext.deep_tint.a, 0.0, 1.0);
    }

    if (underwater_mix > 0.0) {
        color_rgb = mix(color_rgb, water_ext.deep_tint.rgb * 0.58, underwater_mix * 0.9);
        alpha = clamp(max(alpha, water_ext.deep_tint.a + underwater_mix * 0.12), 0.0, 1.0);
    }

    if (has_depth_foam) {
        let foam_depth = max(water_ext.foam_and_fx.w, 0.05);
        let edge = 1.0 - smoothstep(0.0, foam_depth, water_depth);
        let foam_noise = value_noise(world_pos * 1.6 + vec2<f32>(time_secs * 0.32, -time_secs * 0.19)) * 0.65
            + value_noise(world_pos * 4.3 - vec2<f32>(time_secs * 0.48, time_secs * 0.27)) * 0.35;
        let breaking = smoothstep(0.60, 0.86, foam_noise) * rain_amount * 0.35;
        let shore_strength = 0.35 + 0.65 * max(rain_amount, 0.4);
        let foam = clamp((edge * (0.45 + 0.55 * foam_noise) + breaking) * shore_strength, 0.0, 1.0);
        let foam_alpha = clamp(foam * 0.85, 0.0, 1.0);
        color_rgb = mix(color_rgb, vec3<f32>(0.80, 0.87, 0.89), foam_alpha * 0.8);
        alpha = max(alpha, foam_alpha * 0.92);
    } else {
        let foam_field = value_noise(
            world_pos * 2.1 + vec2<f32>(time_secs * 0.4, -time_secs * 0.25),
        );
        let legacy_foam = clamp(rain_amount * (0.25 + 0.5 * foam_field), 0.0, 1.0);
        color_rgb += vec3<f32>(0.82, 0.90, 0.94) * (legacy_foam * 0.35);
    }

    var emissive = pbr_input.material.emissive.rgb;
    if (has_refraction) {
        let caustic = caustic_pattern(world_pos, time_secs)
            * transmittance
            * smoothstep(0.03, 0.30, water_depth)
            * (0.30 + 0.70 * clamp(water_ext.sun_dir_and_day.w, 0.0, 1.0));
        emissive += vec3<f32>(0.16, 0.24, 0.21) * (caustic * 0.22);

@if(!PREPASS_PIPELINE && VIEW_TRANSMISSION_TEXTURE) {
        if (water_depth > 0.02) {
            let viewport = max(view_bindings::view.viewport.zw, vec2<f32>(1.0));
            let screen_uv = (vertex_output.position.xy - view_bindings::view.viewport.xy) / viewport;
            let offset = normal.xz
                * vec2<f32>(water_ext.foam_and_fx.z, water_ext.foam_and_fx.z * 0.75)
                * (0.45 + clamp(water_depth, 0.0, 2.5) * 0.35);
            let refract_uv = clamp(screen_uv + offset, vec2<f32>(0.001), vec2<f32>(0.999));
            let refract_sample = textureSampleLevel(
                view_bindings::view_transmission_texture,
                view_bindings::view_transmission_sampler,
                refract_uv,
                0.0,
            ).rgb;
            // Refraction is visible where the bed is shallow and still transmits light.
            let refract_weight = clamp(
                transmittance * smoothstep(0.01, 0.25, water_depth) * 0.55,
                0.0,
                0.55,
            );
            let shallow_tint = mix(
                vec3<f32>(1.0),
                water_ext.shallow_tint.rgb * 1.8,
                clamp(deepness, 0.0, 1.0) * 0.35,
            );
            let refracted_body = color_rgb * 0.55 + refract_sample * shallow_tint * 0.65;
            color_rgb = mix(color_rgb, refracted_body, refract_weight);
            alpha = mix(alpha, alpha * 0.88, refract_weight);
        }
}

    }

    if (has_sky_reflection) {
        let view_dir = safe_normalize(pbr_input.V, vec3<f32>(0.0, 0.0, 1.0));
        let reflected = reflect(-view_dir, normal);
        let sky = sky_reflection(
            reflected,
            water_ext.sky_top.rgb,
            water_ext.sky_horizon.rgb,
            water_ext.sun_dir_and_day.xyz,
            water_ext.sun_color_and_spec.rgb,
            water_ext.sun_dir_and_day.w,
            water_ext.sky_top.w,
        );
        let weight = clamp(fresnel * water_ext.sun_color_and_spec.w, 0.0, 1.0);
        color_rgb = mix(color_rgb, sky, weight);
        alpha = mix(alpha, 1.0, weight * 0.85);
    }

    pbr_input.material.emissive = vec4<f32>(clamp_hdr(emissive), 1.0);
    pbr_input.material.base_color = vec4<f32>(
        clamp(color_rgb, vec3<f32>(0.0), vec3<f32>(1.0)),
        clamp(alpha, 0.0, 1.0),
    );
    // Prevent StandardMaterial's transmission path from double-counting our custom refraction.
    pbr_input.material.specular_transmission = 0.0;
    pbr_input.material.diffuse_transmission = 0.0;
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
    out.color = apply_pbr_lighting(pbr_input);
@if(!PREPASS_PIPELINE)
    out.color = main_pass_post_lighting_processing(pbr_input, out.color);
@if(!PREPASS_PIPELINE)
    out.color = vec4<f32>(clamp_hdr(out.color.rgb), out.color.a);
    return out;
}
