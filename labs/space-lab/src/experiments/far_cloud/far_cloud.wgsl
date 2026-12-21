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
    // Sun azimuth and elevation in radians, unused, unused.
    light: vec4<f32>,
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

fn fbm2(p: vec2<f32>, octaves: u32) -> f32 {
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

// The horizontal lattice wraps after an integer number of cells. Doubling the
// frequency doubles that integer period, so every fBm octave shares one seam.
fn periodic_noise(p: vec2<f32>, period: f32, offset: vec2<f32>) -> f32 {
    let cell = floor(p);
    let fraction = fract(p);
    let blend = fraction * fraction * fraction * (fraction * (fraction * 6.0 - 15.0) + 10.0);
    let x0 = cell.x - period * floor(cell.x / period);
    let x1 = (cell.x + 1.0) - period * floor((cell.x + 1.0) / period);
    let a = hash21(vec2<f32>(x0, cell.y) + offset);
    let b = hash21(vec2<f32>(x1, cell.y) + offset);
    let c = hash21(vec2<f32>(x0, cell.y + 1.0) + offset);
    let d = hash21(vec2<f32>(x1, cell.y + 1.0) + offset);
    return mix(mix(a, b, blend.x), mix(c, d, blend.x), blend.y) * 2.0 - 1.0;
}

fn periodic_fbm(
    p: vec2<f32>,
    period: f32,
    octaves: u32,
    offset: vec2<f32>,
) -> f32 {
    var point = p;
    var cells = period;
    var amplitude = 0.5;
    var sum = 0.0;
    var total = 0.0;
    for (var octave = 0u; octave < octaves; octave += 1u) {
        let octave_offset = offset + vec2<f32>(f32(octave) * 13.9, f32(octave) * 7.3);
        sum += periodic_noise(point, cells, octave_offset) * amplitude;
        total += amplitude;
        point = vec2<f32>(point.x * 2.0, point.y * 2.03 + 11.7);
        cells *= 2.0;
        amplitude *= 0.5;
    }
    return sum / total;
}

// Empty sky and sea are fixed diagnostic backdrop colors taken from unobstructed reference regions.
fn sky_color(direction: vec3<f32>) -> vec3<f32> {
    let elevation = asin(clamp(direction.y, -1.0, 1.0));
    // Keep the diagnostic backdrop continuous across the ring's ±180° seam.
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
    let large = fbm2(plane * vec2<f32>(1.85, 0.52) + seed_offset, 4);
    let fine = fbm2(vec2<f32>(plane.x * 4.7, plane.y * 1.45) + seed_offset.yx, 3);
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

// The cloud is drawn into a rectangular angular band: its horizontal axis is
// the full azimuth ring and its vertical axis is a low-elevation window.
const RAD_TO_DEG: f32 = 57.2957795;
const DEG_TO_RAD: f32 = 0.01745329252;
const BAND_BOTTOM_DEG: f32 = 0.25;
const BAND_TOP_DEG: f32 = 7.50;
const BAND_HEIGHT_DEG: f32 = 7.25;
const RING_PERIOD: f32 = 48.0;
const BAND_CELLS_Y: f32 = 1.0;
const NORMAL_GAIN: f32 = 4.0;

struct FieldSample {
    potential: f32,
    height: f32,
}

fn seed_vector() -> vec2<f32> {
    return cloud.seed.xy * vec2<f32>(137.1, 173.7)
        + cloud.seed.zw * vec2<f32>(43.9, 59.3);
}

fn field_at(azimuth_deg: f32, elevation_deg: f32) -> FieldSample {
    let detail = clamp(cloud.controls.z, 0.0, 2.0);
    let v = clamp((elevation_deg - BAND_BOTTOM_DEG) / BAND_HEIGHT_DEG, 0.0, 1.0);
    let p = vec2<f32>(azimuth_deg / 360.0 * RING_PERIOD, v * BAND_CELLS_Y);
    let offset = seed_vector();
    let coarse = vec2<f32>(
        periodic_fbm(p * 0.5, RING_PERIOD * 0.5, 3, offset + vec2<f32>(11.3, 7.7)),
        periodic_fbm(p * 0.5, RING_PERIOD * 0.5, 3, offset + vec2<f32>(41.9, 23.1)),
    );
    let warped = p + vec2<f32>(coarse.x * 1.35, coarse.y * 0.42);

    let broad = periodic_fbm(warped, RING_PERIOD, 2, offset + vec2<f32>(5.2, 29.7));
    let medium = periodic_fbm(
        warped * 2.0,
        RING_PERIOD * 2.0,
        3,
        offset + vec2<f32>(57.1, 3.3),
    );
    let lobes = 1.0 - abs(periodic_fbm(
        warped,
        RING_PERIOD,
        3,
        offset + vec2<f32>(71.3, 17.9),
    ));
    let small = 1.0 - abs(periodic_fbm(
        warped * 2.0,
        RING_PERIOD * 2.0,
        2,
        offset + vec2<f32>(3.7, 61.1),
    ));
    let raw = broad * 0.64 + medium * 0.36 + (lobes - 0.62) * 0.44
        + (small - 0.62) * 0.095 * detail;
    // Lower slices carry more cloud mass; the upper part of the rectangle only
    // receives occasional peaks and is faded out before the band boundary.
    let vertical_bias = 0.16 - 0.34 * v - 0.05 * v * v;
    let envelope = broad + vertical_bias;
    let texture = raw * smoothstep(-0.06, 0.18, envelope);
    let potential = texture + 0.98 * max(envelope, 0.0) - 0.08;
    let height = raw + max(envelope, 0.0) * 0.34;
    return FieldSample(potential, height);
}

fn volume_normal(azimuth_deg: f32, elevation_deg: f32, height: f32) -> vec3<f32> {
    // A finite difference of the band height gives the local relief. The
    // basis below maps that relief onto the same distant sphere as the ray.
    let epsilon = 0.10;
    let dx = (field_at(azimuth_deg + epsilon, elevation_deg).height - height) / epsilon;
    let dy = (field_at(azimuth_deg, elevation_deg + epsilon).height - height) / epsilon;
    let azimuth = azimuth_deg * DEG_TO_RAD;
    let elevation = elevation_deg * DEG_TO_RAD;
    let east = vec3<f32>(cos(azimuth), 0.0, sin(azimuth));
    let north = vec3<f32>(
        -sin(azimuth) * sin(elevation),
        cos(elevation),
        cos(azimuth) * sin(elevation),
    );
    let direction = vec3<f32>(
        sin(azimuth) * cos(elevation),
        sin(elevation),
        -cos(azimuth) * cos(elevation),
    );
    return normalize(-direction - (east * dx + north * dy) * NORMAL_GAIN);
}

fn wrapped_light(normal: vec3<f32>) -> f32 {
    let azimuth = cloud.light.x;
    let elevation = cloud.light.y;
    let sun = vec3<f32>(
        sin(azimuth) * cos(elevation),
        sin(elevation),
        -cos(azimuth) * cos(elevation),
    );
    return clamp((dot(normal, sun) + 0.16) / 1.22, 0.0, 1.0);
}

fn cloud_palette(light: f32, warmth: f32) -> vec3<f32> {
    var color = mix(
        vec3<f32>(0.040, 0.072, 0.128),
        vec3<f32>(0.150, 0.195, 0.275),
        smoothstep(0.05, 0.38, light),
    );
    color = mix(
        color,
        vec3<f32>(0.385, 0.390, 0.415),
        smoothstep(0.34, 0.66, light),
    );
    let warm_weight = clamp(smoothstep(0.76, 0.985, light) * warmth, 0.0, 1.0);
    return mix(color, vec3<f32>(0.660, 0.560, 0.405), warm_weight);
}

fn atmospheric_blend(
    raw: vec3<f32>,
    sky: vec3<f32>,
    light: f32,
    shadow_mix: f32,
    lit_mix: f32,
) -> vec3<f32> {
    let haze = clamp(cloud.controls.x, 0.0, 1.5);
    let amount = clamp(
        haze * mix(shadow_mix, lit_mix, smoothstep(0.10, 0.86, light)),
        0.0,
        0.94,
    );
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

    let azimuth_deg = atan2(direction.x, -direction.z) * RAD_TO_DEG;
    let elevation_deg = asin(clamp(direction.y, -1.0, 1.0)) * RAD_TO_DEG;
    // Everything outside the rectangle is sky: the band bounds the cloud height.
    if (elevation_deg > BAND_BOTTOM_DEG && elevation_deg < BAND_TOP_DEG) {
        let sample = field_at(azimuth_deg, elevation_deg);
        let normal = volume_normal(azimuth_deg, elevation_deg, sample.height);
        let light = wrapped_light(normal);
        let raw = cloud_palette(light, cloud.controls.y);
        let cloud_color = atmospheric_blend(raw, sky, light, 0.42, 0.050);
        let lit = smoothstep(0.24, 0.80, light);
        let softness = mix(0.105, 0.031, lit);
        let coverage_edge = smoothstep(-softness, softness, sample.potential);
        let v = (elevation_deg - BAND_BOTTOM_DEG) / BAND_HEIGHT_DEG;
        let band_window = smoothstep(0.0, 0.10, v) * (1.0 - smoothstep(0.66, 1.0, v));
        let alpha = coverage_edge * band_window * mix(0.76, 1.0, lit);
        color = mix(color, cloud_color, alpha);
    }

    color = clamp(color * cloud.controls.w, vec3<f32>(0.0), vec3<f32>(1.0));
    let dither = (hash21(input.position.xy) - 0.5) * 0.0018;
    return vec4<f32>(clamp(color + vec3<f32>(dither), vec3<f32>(0.0), vec3<f32>(1.0)), 1.0);
}
