struct CloudLayerUniform {
    forward: vec4<f32>,
    right: vec4<f32>,
    up: vec4<f32>,
    // tan(fov_y / 2), aspect, unused, unused
    view: vec4<f32>,
    // coverage, haze, warmth, exposure
    controls: vec4<f32>,
    // detail, step count, unused, unused
    raymarch: vec4<f32>,
    // Four reproducible random controls derived from the seed.
    seed: vec4<f32>,
}

@group(0) @binding(0) var<uniform> cloud: CloudLayerUniform;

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

fn hash21(p: vec2<f32>) -> f32 {
    var q = fract(p * vec2<f32>(0.1031, 0.1030));
    q += dot(q, q.yx + vec2<f32>(33.33, 33.33));
    return fract((q.x + q.y) * q.x);
}

fn hash31(p: vec3<f32>) -> f32 {
    var q = fract(p * 0.1031);
    q += dot(q, q.yzx + vec3<f32>(33.33, 33.33, 33.33));
    return fract((q.x + q.y) * q.z);
}

fn noise2(p: vec2<f32>) -> f32 {
    let cell = floor(p);
    let fraction = fract(p);
    let blend = fraction * fraction * fraction * (fraction * (fraction * 6.0 - 15.0) + 10.0);
    let a = hash21(cell);
    let b = hash21(cell + vec2<f32>(1.0, 0.0));
    let c = hash21(cell + vec2<f32>(0.0, 1.0));
    let d = hash21(cell + vec2<f32>(1.0, 1.0));
    return mix(mix(a, b, blend.x), mix(c, d, blend.x), blend.y) * 2.0 - 1.0;
}

fn fbm(p: vec2<f32>, octaves: u32) -> f32 {
    var point = p;
    var amplitude = 0.5;
    var sum = 0.0;
    var total = 0.0;
    for (var octave = 0u; octave < octaves; octave += 1u) {
        sum += noise2(point) * amplitude;
        total += amplitude;
        point = point * 2.03 + vec2<f32>(17.13, -9.71);
        amplitude *= 0.5;
    }
    return sum / total;
}

fn noise3(p: vec3<f32>) -> f32 {
    let cell = floor(p);
    let fraction = fract(p);
    let blend = fraction * fraction * fraction
        * (fraction * (fraction * 6.0 - 15.0) + 10.0);
    let n000 = hash31(cell);
    let n100 = hash31(cell + vec3<f32>(1.0, 0.0, 0.0));
    let n010 = hash31(cell + vec3<f32>(0.0, 1.0, 0.0));
    let n110 = hash31(cell + vec3<f32>(1.0, 1.0, 0.0));
    let n001 = hash31(cell + vec3<f32>(0.0, 0.0, 1.0));
    let n101 = hash31(cell + vec3<f32>(1.0, 0.0, 1.0));
    let n011 = hash31(cell + vec3<f32>(0.0, 1.0, 1.0));
    let n111 = hash31(cell + vec3<f32>(1.0, 1.0, 1.0));
    let near = mix(mix(n000, n100, blend.x), mix(n010, n110, blend.x), blend.y);
    let far = mix(mix(n001, n101, blend.x), mix(n011, n111, blend.x), blend.y);
    return mix(near, far, blend.z);
}

// Empty sky and sea are the same diagnostic backdrop as the far-cloud baseline.
fn sky_color(direction: vec3<f32>) -> vec3<f32> {
    let elevation = asin(clamp(direction.y, -1.0, 1.0));
    // A continuous sky gradient over the whole sphere: no azimuth branch behind the camera.
    let side = smoothstep(-0.65, 0.65, direction.x);
    let zenith = mix(vec3<f32>(0.00015, 0.031, 0.105), vec3<f32>(0.0003, 0.074, 0.23), side);
    let middle = mix(vec3<f32>(0.0008, 0.081, 0.20), vec3<f32>(0.006, 0.185, 0.40), side);
    let low = mix(vec3<f32>(0.038, 0.139, 0.216), vec3<f32>(0.086, 0.226, 0.352), side);
    let horizon = mix(vec3<f32>(0.043, 0.101, 0.151), vec3<f32>(0.066, 0.139, 0.216), side);
    let high = smoothstep(0.35, 0.86, elevation);
    var color = mix(middle, zenith, high);
    let low_weight = 1.0 - smoothstep(0.075, 0.35, elevation);
    color = mix(color, low, low_weight);
    let horizon_weight = 1.0 - smoothstep(0.0, 0.115, elevation);
    color = mix(color, horizon, horizon_weight);
    return color;
}

fn sea_color(direction: vec3<f32>, background: vec3<f32>) -> vec3<f32> {
    let down = max(-direction.y, 0.0);
    let azimuth = atan2(direction.x, -direction.z);
    let plane = direction.xz / max(down, 0.012);
    let seed_offset = cloud.seed.xy * vec2<f32>(31.0, 43.0);
    let large = fbm(plane * vec2<f32>(1.85, 0.52) + seed_offset, 4);
    let fine = fbm(vec2<f32>(plane.x * 4.7, plane.y * 1.45) + seed_offset.yx, 3);
    let waves = large * 0.68 + fine * 0.32;
    let center = exp(-pow((azimuth + 0.015) / 0.43, 2.0));
    let horizon_fade = 1.0 - smoothstep(0.025, 0.18, down);
    let depth = smoothstep(0.0, 0.18, down);
    let deep = mix(vec3<f32>(0.0008, 0.022, 0.058), vec3<f32>(0.0002, 0.008, 0.024), depth);
    let reflected_sky = vec3<f32>(0.105, 0.112, 0.118);
    let ripple = 0.72 + 0.28 * smoothstep(-0.42, 0.48, waves);
    let reflection = center * mix(0.38, 0.82, horizon_fade) * ripple;
    let distant_haze = exp(-down * 22.0) * 0.18;
    return deep + reflected_sky * reflection + background * distant_haze;
}

// Distances are horizontal kilometres; all rays share one world-space slab.
const LAYER_BASE: f32 = 1.10;
const LAYER_TOP: f32 = 2.20;
const OBSERVER_HEIGHT: f32 = 0.12;
const MAX_DISTANCE: f32 = 96.0;
const EXTINCTION: f32 = 3.0;

fn seed_vector3() -> vec3<f32> {
    return vec3<f32>(
        cloud.seed.x * 59.1 + cloud.seed.z * 17.3,
        cloud.seed.y * 31.7 + cloud.seed.w * 9.1,
        cloud.seed.w * 71.9 + cloud.seed.x * 13.1,
    );
}

fn layer_height(point: vec3<f32>) -> f32 {
    return clamp((point.y - LAYER_BASE) / (LAYER_TOP - LAYER_BASE), 0.0, 1.0);
}

fn density_coordinates(point: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(point.x, point.y * 1.6, point.z) * 0.34 + seed_vector3();
}

fn coverage_threshold() -> f32 {
    return mix(0.69, 0.31, clamp(cloud.controls.x, 0.0, 1.0));
}

fn height_profile(point: vec3<f32>) -> f32 {
    let h = layer_height(point);
    // Erode both boundaries so the slab has rounded bases and crowns instead of two flat sheets.
    return smoothstep(0.0, 0.15, h) * (1.0 - smoothstep(0.52, 1.0, h));
}

// A sample only sees octaves whose wavelength fits inside its footprint. Without this
// prefilter, shallow rays through the distant layer alias their finest density octaves.
fn cloud_signal(p: vec3<f32>, footprint: f32) -> f32 {
    let detail = clamp(cloud.raymarch.x, 0.0, 2.0);
    let w0 = 0.5;
    let w1 = 0.25 * (1.0 - smoothstep(0.30, 0.85, footprint));
    let w2 = 0.125 * (1.0 - smoothstep(0.14, 0.42, footprint));
    let wf = 0.0625 * detail * (1.0 - smoothstep(0.06, 0.22, footprint));
    let octave1 = p * 2.03 + vec3<f32>(17.13, -9.71, 5.37);
    let octave2 = octave1 * 2.03 + vec3<f32>(17.13, -9.71, 5.37);
    let octave3 = octave2 * 2.03 + vec3<f32>(17.13, -9.71, 5.37);
    let weighted = noise3(p) * w0 + noise3(octave1) * w1 + noise3(octave2) * w2
        + noise3(octave3) * wf;
    return weighted / (w0 + w1 + w2 + wf);
}

fn cloud_density(point: vec3<f32>, footprint: f32) -> f32 {
    if (point.y <= LAYER_BASE || point.y >= LAYER_TOP) {
        return 0.0;
    }
    let signal = cloud_signal(density_coordinates(point), footprint);
    let threshold = coverage_threshold();
    let body = smoothstep(threshold, threshold + 0.14, signal);
    return body * height_profile(point);
}

fn sun_visibility(point: vec3<f32>) -> f32 {
    let sun = normalize(vec3<f32>(-0.42, 0.68, 0.62));
    let travel = 0.38;
    var optical_depth = 0.0;
    for (var sample = 0u; sample < 4u; sample += 1u) {
        let sample_point = point + sun * (travel * (f32(sample) + 0.55));
        optical_depth += cloud_density(sample_point, travel) * travel;
    }
    return exp(-optical_depth * EXTINCTION * 0.8);
}

fn cloud_palette(light: f32, warmth: f32) -> vec3<f32> {
    var color = mix(
        vec3<f32>(0.035, 0.060, 0.115),
        vec3<f32>(0.150, 0.190, 0.270),
        smoothstep(0.04, 0.38, light),
    );
    color = mix(
        color,
        vec3<f32>(0.420, 0.435, 0.465),
        smoothstep(0.32, 0.68, light),
    );
    let warm_weight = clamp(smoothstep(0.72, 0.985, light) * warmth, 0.0, 1.0);
    return mix(color, vec3<f32>(0.740, 0.620, 0.450), warm_weight);
}

@fragment
fn fs_main(input: VertexOut) -> @location(0) vec4<f32> {
    let direction = normalize(
        cloud.forward.xyz
            + cloud.right.xyz * (input.ndc.x * cloud.view.x * cloud.view.y)
            + cloud.up.xyz * (input.ndc.y * cloud.view.x),
    );
    let sky = sky_color(direction);
    let sea = sea_color(direction, sky);
    let above_horizon = smoothstep(-0.0009, 0.0009, direction.y);
    let background = mix(sea, sky, above_horizon);

    var scattered = vec3<f32>(0.0);
    var transmittance = 1.0;
    let origin = vec3<f32>(0.0, OBSERVER_HEIGHT, 0.0);
    if (direction.y > 0.00001) {
        let entry = (LAYER_BASE - OBSERVER_HEIGHT) / direction.y;
        let exit = (LAYER_TOP - OBSERVER_HEIGHT) / direction.y;
        let start = max(entry, 0.0);
        let end = min(exit, MAX_DISTANCE);
        if (start < end) {
            let steps = max(u32(cloud.raymarch.y), 1u);
            let step_length = (end - start) / f32(steps);
            // Single-frame captures have no temporal accumulation to hide per-pixel jitter.
            // A fixed midpoint rule keeps slice positions coherent across neighbouring rays.
            let jitter = 0.5;
            let haze = clamp(cloud.controls.y, 0.0, 1.5);
            for (var step = 0u; step < steps; step += 1u) {
                let distance = start + (f32(step) + jitter) * step_length;
                let point = origin + direction * distance;
                let density = cloud_density(point, step_length);
                if (density > 0.002) {
                    let alpha = 1.0 - exp(-EXTINCTION * density * step_length);
                    let sunlight = sun_visibility(point);
                    let light = clamp(0.08 + sunlight * 0.92, 0.0, 1.0);
                    let raw = cloud_palette(light, cloud.controls.z);
                    let air = clamp(haze * (1.0 - exp(-distance * 0.036)), 0.0, 0.94);
                    let sample_color = mix(raw, sky, air);
                    scattered += transmittance * alpha * sample_color;
                    transmittance *= 1.0 - alpha;
                    if (transmittance < 0.015) {
                        break;
                    }
                }
            }
        }
    }

    var color = scattered + background * transmittance;
    color = clamp(color * cloud.controls.w, vec3<f32>(0.0), vec3<f32>(1.0));
    let dither = (hash21(input.position.xy) - 0.5) * 0.0018;
    return vec4<f32>(clamp(color + vec3<f32>(dither), vec3<f32>(0.0), vec3<f32>(1.0)), 1.0);
}
