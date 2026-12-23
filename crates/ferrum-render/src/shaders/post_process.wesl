struct FullscreenVertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

struct FerrumPostProcessSettings {
    underwater: f32,
    distortion_strength: f32,
    vignette_strength: f32,
    time_secs: f32,
    chromatic_aberration: f32,
    padding0: f32,
    padding1: f32,
    padding2: f32,
};

@group(0) @binding(0) var screen_texture: texture_2d<f32>;
@group(0) @binding(1) var screen_sampler: sampler;
@group(0) @binding(2) var<uniform> settings: FerrumPostProcessSettings;

@fragment
fn fragment(in: FullscreenVertexOutput) -> @location(0) vec4<f32> {
    let time_secs = settings.time_secs;
    let underwater = clamp(settings.underwater, 0.0, 1.0);
    let wave = vec2<f32>(
        sin(in.uv.y * 27.0 + time_secs * 3.1)
            + 0.5 * sin(in.uv.y * 43.0 - time_secs * 2.3),
        cos(in.uv.x * 23.0 - time_secs * 2.7)
            + 0.5 * sin(in.uv.x * 39.0 + time_secs * 1.9),
    );
    let distortion = wave * (settings.distortion_strength * underwater);
    let sample_uv = clamp(in.uv + distortion, vec2<f32>(0.001), vec2<f32>(0.999));

    let centered = in.uv - vec2<f32>(0.5);
    var color: vec3<f32>;
    if (settings.chromatic_aberration > 0.00001) {
        let offset = centered * settings.chromatic_aberration * (0.4 + underwater * 0.6);
        color = vec3<f32>(
            textureSample(
                screen_texture,
                screen_sampler,
                clamp(sample_uv + offset, vec2<f32>(0.001), vec2<f32>(0.999)),
            ).r,
            textureSample(screen_texture, screen_sampler, sample_uv).g,
            textureSample(
                screen_texture,
                screen_sampler,
                clamp(sample_uv - offset, vec2<f32>(0.001), vec2<f32>(0.999)),
            ).b,
        );
    } else {
        color = textureSample(screen_texture, screen_sampler, sample_uv).rgb;
    }

    let dist = length(centered * vec2<f32>(1.0, 0.85));
    let vignette = 1.0 - settings.vignette_strength * smoothstep(0.20, 0.75, dist);
    color *= vignette;
    let water_tint = mix(vec3<f32>(1.0), vec3<f32>(0.72, 0.92, 0.96), underwater * 0.22);
    color *= mix(vec3<f32>(1.0), water_tint, smoothstep(0.12, 0.72, dist));
    return vec4<f32>(max(color, vec3<f32>(0.0)), 1.0);
}
