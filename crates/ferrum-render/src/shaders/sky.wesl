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

const FX_NIGHT_STARS_MOON: u32 = 1u;

struct SkyUniforms {
    sun_dir: vec4<f32>,
    sun_color: vec4<f32>,
    sky_top: vec4<f32>,
    sky_horizon: vec4<f32>,
    cloud_params: vec4<f32>,
    camera_pos: vec4<f32>,
    feature_flags: u32,
    padding: vec3<u32>,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(100)
var<uniform> sky_ext: SkyUniforms;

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

fn fbm(p: vec2<f32>) -> f32 {
    var sum = 0.0;
    var amp = 0.5;
    var q = p;
    for (var i = 0; i < 4; i += 1) {
        sum += value_noise(q) * amp;
        q = q * 2.03 + vec2<f32>(17.1, 9.2);
        amp *= 0.5;
    }
    return sum;
}

fn star_cell(p: vec2<f32>, threshold: f32, twinkle_time: f32) -> f32 {
    let scaled = p * 96.0;
    let cell = floor(scaled);
    let local = fract(scaled) - vec2<f32>(0.5);
    let rnd = hash21(cell);
    let present = step(threshold, rnd);
    let core = 1.0 - smoothstep(0.0, 0.14, length(local));
    let twinkle = 0.65 + 0.35 * sin(twinkle_time + rnd * 42.0);
    return present * core * twinkle;
}

@fragment
fn fragment(
    vertex_output: VertexOutput,
    @builtin(front_facing) is_front: bool,
) -> FragmentOutput {
    let dir = normalize(vertex_output.world_position.xyz - sky_ext.camera_pos.xyz);
    let h = clamp(dir.y, -1.0, 1.0);
    let horizon_t = pow(1.0 - clamp(h, 0.0, 1.0), 2.0);
    var color = mix(sky_ext.sky_top.rgb, sky_ext.sky_horizon.rgb, horizon_t);
    color = mix(color, sky_ext.sky_horizon.rgb * 0.42, clamp(-h * 5.0, 0.0, 1.0));

    let sun_dot = max(dot(dir, normalize(sky_ext.sun_dir.xyz)), 0.0);
    let glow = pow(sun_dot, 128.0) * 1.5 + pow(sun_dot, 8.0) * 0.22;
    color += sky_ext.sun_color.rgb * glow * sky_ext.sun_dir.w;

    let coverage = clamp(sky_ext.cloud_params.z, 0.0, 1.0);
    let storm = clamp(sky_ext.sky_top.w, 0.0, 1.0);
    let night_factor = clamp(sky_ext.sun_color.w, 0.0, 1.0);

    if (((sky_ext.feature_flags & FX_NIGHT_STARS_MOON) != 0u) && night_factor > 0.01) {
        let above_horizon = smoothstep(-0.03, 0.12, dir.y);
        let cloud_cover = clamp(coverage, 0.0, 1.0);
        let visibility = night_factor * above_horizon * (1.0 - cloud_cover * 0.92) * (1.0 - storm * 0.8);

        let star_plane = dir.xz / max(abs(dir.y) + 0.35, 0.2);
        let twinkle_time = view_bindings::globals.time * 3.208;
        let stars = star_cell(star_plane, 0.992, twinkle_time)
            + star_cell(
                vec2<f32>(star_plane.x * 0.82 - star_plane.y * 0.57, star_plane.x * 0.57 + star_plane.y * 0.82),
                0.994,
                twinkle_time * 1.31,
            ) * 0.72;
        color += vec3<f32>(0.78, 0.86, 1.0) * (stars * visibility);

        let moon_dir = normalize(-sky_ext.sun_dir.xyz);
        let moon_cos = max(dot(dir, moon_dir), 0.0);
        let moon_vis = smoothstep(-0.02, 0.10, moon_dir.y) * above_horizon * night_factor
            * (1.0 - cloud_cover * 0.9) * (1.0 - storm * 0.7);
        let moon_disc = smoothstep(0.99935, 0.99972, moon_cos);
        let moon_halo = pow(moon_cos, 48.0) * 0.22 + pow(moon_cos, 8.0) * 0.04;
        color += vec3<f32>(0.80, 0.88, 1.0) * ((moon_disc * 0.9 + moon_halo) * moon_vis);
    }

    let denom = max(dir.y + 0.18, 0.08);
    let uv = dir.xz / denom * 0.28 + vec2<f32>(0.0045, 0.0028) * view_bindings::globals.time;
    let clouds = fbm(uv) + 0.45 * fbm(uv * 2.7 + vec2<f32>(3.1, 7.4));
    let cloud_mask = smoothstep(0.95 - coverage * 0.65, 1.35 - coverage * 0.55, clouds);
    let cloud_color = mix(vec3<f32>(0.96, 0.97, 1.0), sky_ext.sky_top.rgb * 0.45, storm);
    color = mix(
        color,
        cloud_color,
        cloud_mask * smoothstep(-0.08, 0.12, dir.y) * clamp(0.45 + coverage * 0.4, 0.0, 0.9),
    );
    color += vec3<f32>(0.72, 0.78, 1.0) * sky_ext.cloud_params.w;

    var in_mod = vertex_output;
    var pbr_input = pbr_input_from_standard_material(in_mod, is_front);
    pbr_input.material.base_color = vec4<f32>(max(color, vec3<f32>(0.0)), 1.0);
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
    return out;
}
