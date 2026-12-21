struct FarCloudUniform {
    forward: vec4<f32>,
    right: vec4<f32>,
    up: vec4<f32>,
    // tan(fov_y / 2), aspect, unused, unused
    view: vec4<f32>,
    // haze, warmth, detail, exposure
    controls: vec4<f32>,
    // Four reproducible random controls derived from the seed.
    seed: vec4<f32>,
}

@group(0) @binding(0) var<uniform> cloud: FarCloudUniform;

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

fn billow(point: vec2<f32>) -> f32 {
    // Absolute fBm creates connected rounded ridges with far fewer operations than cellular search.
    return 1.0 - abs(fbm(point, 2));
}

// Empty sky and sea are fixed diagnostic backdrop colors taken from unobstructed reference regions.
fn sky_color(direction: vec3<f32>) -> vec3<f32> {
    let azimuth = atan2(direction.x, -direction.z);
    let elevation = asin(clamp(direction.y, -1.0, 1.0));
    let side = smoothstep(-0.08, 0.72, azimuth);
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

// The cloud system is a continuous density field in angular coordinates (degrees).
// No sphere/ellipse list is rendered: seed, noise and coverage determine every volume.
const RAD_TO_DEG: f32 = 57.2957795;

fn seed_vector() -> vec2<f32> {
    return cloud.seed.xy * vec2<f32>(137.1, 173.7) + cloud.seed.zw * vec2<f32>(43.9, 59.3);
}

fn density_control() -> f32 {
    // Hidden in the seed on purpose: pressing N changes both morphology and cloud amount.
    return 0.65 + cloud.seed.z * 0.90;
}

struct FieldSample {
    density: f32,
    height: f32,
}

fn right_bank_sample(point: vec2<f32>) -> FieldSample {
    let detail = clamp(cloud.controls.z, 0.0, 2.0);
    let offset = seed_vector();
    let coarse_warp = vec2<f32>(
        fbm(point * 0.30 + offset + vec2<f32>(1.7, 8.3), 3),
        fbm(point * 0.30 + offset + vec2<f32>(19.1, -4.6), 3),
    );
    let fine_warp = vec2<f32>(
        fbm(point * 0.68 + offset.yx + vec2<f32>(7.3, 2.9), 2),
        fbm(point * 0.68 + offset.yx + vec2<f32>(11.4, 23.1), 2),
    );
    let warped = point + coarse_warp * vec2<f32>(0.56, 0.39) + fine_warp * vec2<f32>(0.075, 0.055) * detail;

    let density_scale = mix(0.82, 1.12, clamp((density_control() - 0.65) / 0.90, 0.0, 1.0));
    let center = vec2<f32>(35.1 + (cloud.seed.x - 0.5) * 4.4, 2.68 + (cloud.seed.y - 0.5) * 0.24);
    let radius = vec2<f32>(9.4 + (cloud.seed.y - 0.5) * 1.05, 2.65 + (cloud.seed.w - 0.5) * 0.30) * density_scale;
    let envelope = 1.0 - length((warped - center) / radius);

    let broad_wave = fbm(warped * 0.31 + offset * 1.31 + vec2<f32>(3.1, 17.7), 4);
    let medium = fbm(warped * 0.62 + offset * 0.79 + vec2<f32>(12.4, 5.8), 3);
    let lobes = billow(warped * 0.44 + offset * 0.61 + vec2<f32>(4.9, 14.2));
    let small = billow(warped * 0.83 + offset.yx * 0.47 + vec2<f32>(21.3, 2.6));
    let raw_texture = broad_wave * 0.82 + medium * 0.40 + (lobes - 0.62) * 0.42 + (small - 0.62) * 0.08 * detail;
    let texture = raw_texture * smoothstep(-0.06, 0.16, envelope);
    let bias = (0.66 + 0.18 * density_control()) * envelope;
    return FieldSample(texture + bias - 0.08, raw_texture + max(envelope, 0.0) * 0.34);
}

fn left_tower_sample(point: vec2<f32>) -> FieldSample {
    let detail = clamp(cloud.controls.z, 0.0, 2.0);
    let offset = seed_vector().yx + vec2<f32>(23.7, 11.9);
    let warp = vec2<f32>(
        fbm(point * 0.72 + offset + vec2<f32>(4.2, 2.7), 3),
        fbm(point * 0.72 + offset + vec2<f32>(15.3, 8.8), 3),
    );
    let warped = point + warp * vec2<f32>(0.26, 0.20);
    let density_scale = mix(0.86, 1.10, clamp((density_control() - 0.65) / 0.90, 0.0, 1.0));
    let center = vec2<f32>(-42.35 + (cloud.seed.y - 0.5) * 2.2, 3.30 + (cloud.seed.w - 0.5) * 0.30);
    let radius = vec2<f32>(0.99 + (cloud.seed.w - 0.5) * 0.20, 2.12 + (cloud.seed.x - 0.5) * 0.26) * density_scale;
    let envelope = 1.0 - length((warped - center) / radius);

    let broad_wave = fbm(warped * 0.70 + offset * 1.19 + vec2<f32>(8.1, 4.4), 3);
    let medium = fbm(warped * 1.18 + offset * 0.83 + vec2<f32>(2.7, 19.1), 3);
    let lobes = billow(warped * 0.76 + offset * 0.67 + vec2<f32>(15.7, 6.3));
    let small = billow(warped * 1.24 + offset.yx * 0.59 + vec2<f32>(3.9, 12.1));
    let raw_texture = broad_wave * 0.78 + medium * 0.38 + (lobes - 0.62) * 0.39 + (small - 0.62) * 0.075 * detail;
    let texture = raw_texture * smoothstep(-0.06, 0.16, envelope);
    let bias = (0.72 + 0.18 * density_control()) * envelope;
    return FieldSample(texture + bias - 0.08, raw_texture + max(envelope, 0.0) * 0.40);
}

fn faded_bank_sample(point: vec2<f32>) -> FieldSample {
    let detail = clamp(cloud.controls.z, 0.0, 2.0);
    let offset = seed_vector() + vec2<f32>(31.4, 67.2);
    let warp = vec2<f32>(
        fbm(point * 0.35 + offset + vec2<f32>(6.2, 4.4), 3),
        fbm(point * 0.35 + offset + vec2<f32>(21.1, -2.8), 3),
    );
    let warped = point + warp * vec2<f32>(0.52, 0.34);
    let density_scale = mix(0.84, 1.10, clamp((density_control() - 0.65) / 0.90, 0.0, 1.0));
    let center = vec2<f32>(-29.1 + (cloud.seed.z - 0.5) * 3.2, 3.05 + (cloud.seed.x - 0.5) * 0.35);
    let radius = vec2<f32>(3.95 + (cloud.seed.w - 0.5) * 0.60, 1.98 + (cloud.seed.y - 0.5) * 0.26) * density_scale;
    let envelope = 1.0 - length((warped - center) / radius);

    let broad_wave = fbm(warped * 0.38 + offset * 1.13 + vec2<f32>(2.4, 8.9), 3);
    let medium = fbm(warped * 0.72 + offset * 0.71 + vec2<f32>(14.3, 1.7), 3);
    let lobes = billow(warped * 0.48 + offset * 0.57 + vec2<f32>(9.2, 16.4));
    let raw_texture = broad_wave * 0.76 + medium * 0.38 + (lobes - 0.62) * (0.27 + 0.035 * detail);
    let texture = raw_texture * smoothstep(-0.06, 0.16, envelope);
    let bias = (0.70 + 0.18 * density_control()) * envelope;
    return FieldSample(texture + bias - 0.08, raw_texture + max(envelope, 0.0) * 0.32);
}

fn volume_normal(which: u32, point: vec2<f32>, height: f32) -> vec3<f32> {
    // The normal comes from a smooth volume height, not from thresholded silhouette noise.
    let epsilon = 0.085;
    if (which == 0u) {
        let dx = (right_bank_sample(point + vec2<f32>(epsilon, 0.0)).height - height) / epsilon;
        let dy = (right_bank_sample(point + vec2<f32>(0.0, epsilon)).height - height) / epsilon;
        return normalize(vec3<f32>(-dx * 1.26, -dy * 1.26, 1.0));
    }
    if (which == 1u) {
        let dx = (left_tower_sample(point + vec2<f32>(epsilon, 0.0)).height - height) / epsilon;
        let dy = (left_tower_sample(point + vec2<f32>(0.0, epsilon)).height - height) / epsilon;
        return normalize(vec3<f32>(-dx * 1.34, -dy * 1.34, 1.0));
    }
    let dx = (faded_bank_sample(point + vec2<f32>(epsilon, 0.0)).height - height) / epsilon;
    let dy = (faded_bank_sample(point + vec2<f32>(0.0, epsilon)).height - height) / epsilon;
    return normalize(vec3<f32>(-dx * 1.02, -dy * 1.02, 1.0));
}

fn wrapped_light(normal: vec3<f32>) -> f32 {
    let sun = normalize(vec3<f32>(-0.42, 0.68, 0.62));
    return clamp((dot(normal, sun) + 0.16) / 1.22, 0.0, 1.0);
}

fn cloud_palette(light: f32, warmth: f32) -> vec3<f32> {
    var color = mix(vec3<f32>(0.040, 0.072, 0.128), vec3<f32>(0.150, 0.195, 0.275), smoothstep(0.05, 0.38, light));
    color = mix(color, vec3<f32>(0.385, 0.390, 0.415), smoothstep(0.34, 0.66, light));
    let warm_weight = clamp(smoothstep(0.76, 0.985, light) * warmth, 0.0, 1.0);
    return mix(color, vec3<f32>(0.660, 0.560, 0.405), warm_weight);
}

fn atmospheric_blend(raw: vec3<f32>, sky: vec3<f32>, light: f32, shadow_mix: f32, lit_mix: f32) -> vec3<f32> {
    let haze = clamp(cloud.controls.x, 0.0, 1.5);
    let amount = clamp(haze * mix(shadow_mix, lit_mix, smoothstep(0.10, 0.86, light)), 0.0, 0.94);
    return mix(raw, sky, amount);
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
    var color = mix(sea, sky, above_horizon);

    let azimuth = atan2(direction.x, -direction.z) * RAD_TO_DEG;
    let elevation = asin(clamp(direction.y, -1.0, 1.0)) * RAD_TO_DEG;
    let point = vec2<f32>(azimuth, elevation);

    // A low-contrast cloud mass already dissolving into atmosphere.
    if (azimuth > -37.0 && azimuth < -21.5 && elevation > 0.35 && elevation < 6.6) {
        let sample = faded_bank_sample(point);
        let density = sample.density;
        let normal = volume_normal(2u, point, sample.height);
        let light = wrapped_light(normal);
        let raw = mix(vec3<f32>(0.085, 0.125, 0.190), vec3<f32>(0.385, 0.405, 0.420), smoothstep(0.10, 0.82, light));
        let cloud_color = atmospheric_blend(raw, sky, light, 0.88, 0.48);
        let lit = smoothstep(0.22, 0.80, light);
        let softness = mix(0.17, 0.085, lit);
        let coverage_edge = smoothstep(-softness, softness, density);
        let vertical = mix(0.26, 1.0, smoothstep(0.55, 2.25, elevation));
        color = mix(color, cloud_color, coverage_edge * vertical * 0.90);
    }

    // Far-left compact cumulus: clear warm crown, base dissolving into sky.
    if (azimuth > -46.5 && azimuth < -39.3 && elevation > 0.45 && elevation < 6.7) {
        let sample = left_tower_sample(point);
        let density = sample.density;
        let normal = volume_normal(1u, point, sample.height);
        let light = wrapped_light(normal);
        var raw = cloud_palette(light, cloud.controls.y);
        raw *= 1.03;
        let cloud_color = atmospheric_blend(raw, sky, light, 0.68, 0.055);
        let lit = smoothstep(0.24, 0.80, light);
        // Lit edges are sharp; the shadow edge is intentionally wider and more transparent.
        let softness = mix(0.095, 0.030, lit);
        let coverage_edge = smoothstep(-softness, softness, density);
        let vertical = mix(0.12, 1.0, smoothstep(0.72, 2.42, elevation));
        let alpha = coverage_edge * vertical * mix(0.76, 1.0, lit);
        color = mix(color, cloud_color, alpha);
    }

    // Main right-hand cloud system generated from density, billows and random coverage.
    if (azimuth > 24.0 && azimuth < 48.0 && elevation > 0.35 && elevation < 6.8) {
        let sample = right_bank_sample(point);
        let density = sample.density;
        let normal = volume_normal(0u, point, sample.height);
        let light = wrapped_light(normal);
        var raw = cloud_palette(light, cloud.controls.y);
        raw *= mix(0.91, 1.08, smoothstep(28.0, 43.0, azimuth));
        let cloud_color = atmospheric_blend(raw, sky, light, 0.76, 0.060);
        let lit = smoothstep(0.24, 0.80, light);
        let softness = mix(0.105, 0.031, lit);
        let coverage_edge = smoothstep(-softness, softness, density);
        let vertical = mix(0.14, 1.0, smoothstep(0.68, 2.22, elevation));
        let alpha = coverage_edge * vertical * mix(0.78, 1.0, lit);
        color = mix(color, cloud_color, alpha);
    }

    color = clamp(color * cloud.controls.w, vec3<f32>(0.0), vec3<f32>(1.0));
    let dither = (hash21(input.position.xy) - 0.5) * 0.0018;
    return vec4<f32>(clamp(color + vec3<f32>(dither), vec3<f32>(0.0), vec3<f32>(1.0)), 1.0);
}
