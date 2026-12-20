struct SkyUniform {
    forward: vec4<f32>,
    right: vec4<f32>,
    up: vec4<f32>,
    // tan(fov_y / 2), aspect, time_seconds, exposure
    view: vec4<f32>,
}

@group(0) @binding(0) var<uniform> sky: SkyUniform;

struct VertexOut {
    @builtin(position) position: vec4<f32>,
    @location(0) ndc: vec2<f32>,
}

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> VertexOut {
    var corners = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(3.0, -1.0),
        vec2<f32>(-1.0, 3.0),
    );
    let corner = corners[index];
    var out: VertexOut;
    out.position = vec4<f32>(corner, 0.0, 1.0);
    out.ndc = corner;
    return out;
}

fn hash31(p: vec3<f32>) -> f32 {
    var q = fract(p * vec3<f32>(0.1031, 0.1030, 0.0973));
    q += dot(q, q.yzx + vec3<f32>(33.33));
    return fract((q.x + q.y) * q.z);
}

fn star_field(direction: vec3<f32>, seconds: f32) -> f32 {
    let scaled = direction * 142.0;
    let cell = floor(scaled);
    let local = fract(scaled) - vec3<f32>(0.5);
    let rnd = hash31(cell);
    let gate = smoothstep(0.984, 1.0, rnd);
    let offset = vec3<f32>(
        hash31(cell + vec3<f32>(17.0, 3.0, 5.0)) - 0.5,
        hash31(cell + vec3<f32>(2.0, 29.0, 11.0)) - 0.5,
        hash31(cell + vec3<f32>(7.0, 13.0, 41.0)) - 0.5,
    ) * 0.56;
    let radius = 1.0 - smoothstep(0.0, 0.12, length(local - offset));
    let twinkle = 0.72 + 0.28 * sin(seconds * (0.7 + rnd * 2.1) + rnd * 91.0);
    return gate * radius * twinkle;
}

@fragment
fn fs_main(in: VertexOut) -> @location(0) vec4<f32> {
    let view = sky.view;
    let direction = normalize(
        sky.forward.xyz
            + sky.right.xyz * (in.ndc.x * view.x * view.y)
            + sky.up.xyz * (in.ndc.y * view.x),
    );
    let seconds = view.z;
    let phase = seconds / 86400.0 * 6.28318530718;
    let sun = normalize(vec3<f32>(cos(phase) * 0.78, sin(phase) * 0.95, -0.25));

    let daylight = smoothstep(-0.12, 0.12, sun.y);
    let night = 1.0 - smoothstep(-0.18, 0.025, sun.y);
    let horizon_distance = sun.y / 0.20;
    let twilight = exp(-horizon_distance * horizon_distance) * (1.0 - smoothstep(0.12, 0.36, sun.y));

    var zenith = mix(vec3<f32>(0.003, 0.007, 0.025), vec3<f32>(0.035, 0.15, 0.47), daylight);
    var horizon = mix(vec3<f32>(0.012, 0.020, 0.052), vec3<f32>(0.36, 0.56, 0.82), daylight);
    zenith = mix(zenith, vec3<f32>(0.070, 0.070, 0.19), twilight * 0.42);
    horizon = mix(horizon, vec3<f32>(0.96, 0.26, 0.065), twilight * (0.32 + 0.52 * daylight));

    let height = clamp(direction.y, 0.0, 1.0);
    var color = mix(zenith, horizon, pow(1.0 - height, 3.2));

    let mu = max(dot(direction, sun), 0.0);
    let above_horizon = smoothstep(-0.065, 0.015, sun.y);
    let warm = mix(vec3<f32>(1.0, 0.32, 0.075), vec3<f32>(1.0, 0.88, 0.68), smoothstep(0.0, 0.35, sun.y));
    let halo = pow(mu, 8.0) * 0.16 + pow(mu, 64.0) * 0.38 + pow(mu, 512.0) * 1.35;
    color += warm * halo * above_horizon * (0.35 + 0.8 * daylight + 1.05 * twilight);
    let disk = smoothstep(0.99984, 0.99995, mu);
    color += warm * disk * 6.0 * above_horizon;

    let ground_mix = smoothstep(0.0, 0.12, -direction.y);
    color += vec3<f32>(0.72, 0.82, 1.0) * star_field(direction, seconds) * night * night * (1.0 - ground_mix) * 0.9;

    let ground = mix(horizon * 0.30, vec3<f32>(0.018, 0.024, 0.034), smoothstep(0.0, 0.45, -direction.y));
    color = mix(color, ground, ground_mix);
    color = vec3<f32>(1.0) - exp(-color * view.w);
    return vec4<f32>(color, 1.0);
}
