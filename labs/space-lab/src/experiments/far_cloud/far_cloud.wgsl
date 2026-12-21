struct FarCloudUniform {
    forward: vec4<f32>,
    right: vec4<f32>,
    up: vec4<f32>,
    // tan(fov_y / 2), aspect
    view: vec2<f32>,
    // Sun azimuth and elevation in radians.
    light: vec2<f32>,
    // haze, warmth, detail, exposure
    controls: vec4<f32>,
    // Four reproducible random controls derived from the seed.
    seed: vec4<f32>,
    // First (farthest), second, third (nearest), padding.
    layers: vec4<f32>,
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
const CELL_DEG: f32 = 7.5;

struct Shell {
    distance: f32,
    sunrise_deg: f32,
    seed: vec2<f32>,
}

// Each sector has room for two displaced banks and a shared clear interval.
// A smooth azimuth warp varies the spacing, with derivative bounded above zero.
fn bank_weight(azimuth: f32, is_second: bool) -> f32 {
    let angle = azimuth * DEG_TO_RAD;
    let phase = azimuth + 12.0 * sin(angle + 6.2831853 * cloud.seed.x)
        + 5.0 * sin(3.0 * angle + 6.2831853 * cloud.seed.y);
    let sector = floor(phase / 72.0 + 0.5);
    let key = vec2<f32>(sector - 5.0 * floor(sector / 5.0), cloud.seed.z * 91.0);
    let offset = 22.0 * hash21(key) - 11.0;
    let center = select(offset, -offset, is_second);
    let size = hash21(key + select(vec2<f32>(2.7, 5.1), vec2<f32>(8.1, 3.4), is_second));
    let radius = select(10.0 + 11.0 * size, 15.0 + 8.0 * size, is_second);
    let x = phase - sector * 72.0 - center;
    return 1.0 - smoothstep(radius * 0.56, radius, abs(x));
}

// Positive inside. Blend the shoulders where two cloud domes overlap.
fn join_dome(field: f32, point: vec2<f32>, radii: vec2<f32>) -> f32 {
    let distance = (1.0 - length(point / radii)) * radii.y;
    let overlap = max(0.32 - abs(field - distance), 0.0);
    return max(field, distance) + overlap * overlap / (4.0 * 0.32);
}

// Coordinates and relief depth are in degrees relative to the bottom of the band.
fn relief(point: vec2<f32>, shell: Shell) -> f32 {
    let period = 48.0 * shell.distance;
    let seed = shell.seed;
    let uv = point / CELL_DEG;
    let warp = vec2<f32>(
        periodic_fbm(uv * 3.0, period * 3.0, 3, seed),
        periodic_fbm(uv * 3.0, period * 3.0, 3, seed.yx),
    );
    let p = point + warp * vec2<f32>(0.46, 0.32);
    // A single profile spans several cells. Sample along azimuth only so the
    // bottom and crest of the bank share the same breaks in cloud cover.
    let along = vec2<f32>(p.x / CELL_DEG, 0.0);
    let region = periodic_fbm(along * 0.25, period * 0.25, 3, seed);
    let cover = smoothstep(-0.38, 0.32, region);
    let ridge = periodic_fbm(along, period, 3, seed.yx);
    let bottom = 0.36 + 0.14 * ridge;
    let thickness = cover * (2.75 + 0.94 * ridge) - 0.32;
    // Round the cross section at mid-height so the bank has no horizontal
    // normal discontinuity. Keep the zero crossings at the base and crest.
    let half_height = thickness * 0.5;
    let mid_distance = abs(p.y - bottom - half_height);
    let rounding = clamp(half_height, 0.0, 0.64);
    let blend = max(rounding - mid_distance, 0.0);
    var field = half_height - mid_distance - blend * blend / max(2.0 * rounding, 0.001);

    let cell = floor(along.x);
    for (var i = -1; i <= 1; i++) {
        // Wrap only the identity. Positions stay local across the azimuth seam.
        let index = cell + f32(i);
        let key = seed + vec2<f32>(index - period * floor(index / period), 0.0);
        let growth = mix(hash21(key), 1.0, cover * 0.42);
        let shift = hash21(key + vec2<f32>(7.4, 2.1)) - 0.5;
        let lean = hash21(key + vec2<f32>(3.7, 8.6)) - 0.5;
        let x = p.x - (index + 0.5 + shift * 0.38) * CELL_DEG;
        let base = 0.42 + 0.46 * hash21(key + vec2<f32>(13.1, 5.2));
        let y = p.y - base;
        let width = 1.15 + 3.65 * smoothstep(0.10, 0.68, growth);
        let radius = 0.44 + 2.38 * growth * growth;
        let stacking = smoothstep(0.48, 0.86, growth) * cover
            * smoothstep(0.25, 0.75, hash21(key + vec2<f32>(8.2, 19.6)));
        field = join_dome(field, vec2<f32>(x, y - 0.42), vec2<f32>(width, 0.68 + radius * 0.24));
        field = join_dome(field, vec2<f32>(x - lean * width, y - radius * 0.94),
            vec2<f32>(radius * 1.12, radius));
        for (var j = 0; j < 4; j++) {
            let random = hash21(key + vec2<f32>(21.3, f32(j) * 4.7));
            let side = (f32(j) - 1.5) * 0.47;
            let size = radius * (0.32 + random * 0.40);
            let center = vec2<f32>(width * side, size * (0.65 + 0.65 * random));
            field = join_dome(field, vec2<f32>(x, y) - center, vec2<f32>(1.24, 1.0) * size);
            // Raise a second row from the shoulders, with each cap still
            // embedded in its parent even when the bank tapers away.
            if (stacking > 0.0) {
                let bud = hash21(key + vec2<f32>(37.8, f32(j) * 9.1));
                let cap = size * (0.38 + 0.30 * bud);
                let lift = size * stacking * (0.96 + 0.32 * bud);
                let crest = center + vec2<f32>((bud - 0.5) * size * 0.72, lift);
                let stacked = join_dome(field, vec2<f32>(x, y) - crest, vec2<f32>(1.08, 1.0) * cap);
                field = mix(field, stacked, smoothstep(0.0, 0.25, stacking));
            }
        }
    }
    let erosion = periodic_fbm(uv * 12.0, period * 12.0, 3, seed + vec2<f32>(5.2, 29.7));
    return min(field + erosion * 0.16 * cloud.controls.z, min(p.y, BAND_HEIGHT_DEG - point.y));
}

fn depth(field: f32) -> f32 {
    return sqrt(2.0 * max(field, 0.0));
}

fn cloud_light(point: vec2<f32>, direction: vec3<f32>, field: f32, shell: Shell) -> f32 {
    // Lighting follows the world ray, not the shell's scaled texture angle.
    let azimuth = atan2(direction.x, -direction.z);
    let east = vec3<f32>(cos(azimuth), 0.0, sin(azimuth));
    let north = cross(east, direction);
    let sun = vec3<f32>(
        sin(cloud.light.x) * cos(cloud.light.y),
        sin(cloud.light.y),
        -cos(cloud.light.x) * cos(cloud.light.y),
    );
    let local = vec3<f32>(dot(sun, east), dot(sun, north), -dot(sun, direction));
    let dx = vec2<f32>(0.12, 0.0);
    let dy = dx.yx;
    let slope = vec2<f32>(
        depth(relief(point + dx, shell)) - depth(relief(point - dx, shell)),
        depth(relief(point + dy, shell)) - depth(relief(point - dy, shell)),
    ) / (2.0 * dx.x);
    let normal = normalize(vec3<f32>(-slope, 1.0));
    let diffuse = clamp((dot(normal, local) + 0.28) / 1.28, 0.0, 1.0);

    // Compare two nearby crests with the height of the light ray above the band.
    var shadow = 0.0;
    for (var t = 0.55; t < 2.0; t *= 3.0) {
        let blocker = depth(relief(point + local.xy * t, shell));
        let clearance = blocker - depth(field) - local.z * t;
        shadow = max(shadow, smoothstep(0.08, 0.32, min(blocker, clearance)));
    }
    let rim = (1.0 - smoothstep(0.0, 0.48, field)) * max(-local.z, 0.0);
    return 0.10 + (0.90 * diffuse + 0.54 * rim) * (1.0 - 0.68 * shadow);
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
        mix(smoothstep(0.34, 0.66, light), smoothstep(0.46, 0.55, light), 0.72),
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

// Effective horizon angles are artistic controls for height, independent of
// angular scale. Keep the original daytime palette once the sun is high.
fn sunlight(day: vec3<f32>, sunrise_deg: f32) -> vec3<f32> {
    let elevation = cloud.light.y * RAD_TO_DEG;
    let direct = smoothstep(sunrise_deg - 0.45, sunrise_deg + 0.45, elevation);
    let dawn = (1.0 - smoothstep(0.0, 8.0, elevation)) * cloud.controls.y;
    let tint = mix(vec3<f32>(1.0), vec3<f32>(1.42, 0.72, 0.46), min(dawn, 1.0));
    let ambient = vec3<f32>(0.019, 0.034, 0.067) + day * 0.085;
    return mix(ambient, day * tint, direct);
}

// Layer 1 uses the ray projected onto a high sheet. The denominator limits
// compression near the horizon and the projection stays continuous at zenith.
fn first_layer(direction: vec3<f32>, sky: vec3<f32>, pixel_deg: f32) -> vec4<f32> {
    let scale = 3.8 / (0.32 + direction.y);
    let p = direction.xz * scale + cloud.seed.zw * 57.0;
    let drift = fbm2(p * 0.64, 3);
    let flow = p + vec2<f32>(drift, noise2(p + vec2<f32>(9.7))) * 0.32;
    let bank = fbm2(flow * vec2<f32>(0.64, 1.23), 4);
    let envelope = smoothstep(-0.14, 0.35, bank) * smoothstep(0.0, 0.24, direction.y);
    if (envelope <= 0.0) {
        return vec4<f32>(0.0);
    }

    // Break the ripples into small rounded patches. Fade subpixel detail.
    let uv = flow * vec2<f32>(5.5, 10.0);
    let footprint = pixel_deg * DEG_TO_RAD * scale * 10.0;
    let detail = (1.0 - smoothstep(0.12, 0.60, footprint)) * cloud.controls.z;
    let ripple = noise2(uv) * 0.34 + noise2(uv * 2.1) * 0.12;
    let mass = bank + ripple * detail;
    let opacity = envelope * smoothstep(-0.13, 0.49, mass) * 0.76;
    let toward_sun = vec2<f32>(sin(cloud.light.x), -cos(cloud.light.x));
    let slope = (noise2(uv) - noise2(uv + 0.18 * toward_sun)) * detail;
    let light = smoothstep(-0.38, 0.64, mass + slope * cos(cloud.light.y));
    let day = mix(vec3<f32>(0.29, 0.37, 0.49), vec3<f32>(0.82, 0.82, 0.78), light);
    let color = atmospheric_blend(sunlight(day, -3.4), sky, light, 0.32, 0.13);
    return vec4<f32>(color, opacity);
}

// Project both concentric shells from the same eye. A farther shell covers
// more local cells per degree and projects the same cloud base lower.
fn sample_low_shell(
    angles: vec2<f32>,
    direction: vec3<f32>,
    sky: vec3<f32>,
    pixel_deg: f32,
    shell: Shell,
) -> vec4<f32> {
    let is_second = shell.distance > 1.0;
    let weight = bank_weight(angles.x, is_second);
    let height = angles.y * shell.distance - 1.0;
    if (weight <= 0.0 || height <= 0.0 || height >= BAND_HEIGHT_DEG) {
        return vec4<f32>(0.0);
    }
    // Lower the crowns toward a bank's ends before fading out the last wisps.
    let point = vec2<f32>(angles.x * shell.distance, height / mix(0.36, 1.0, weight));
    if (point.y >= BAND_HEIGHT_DEG) {
        return vec4<f32>(0.0);
    }
    let field = relief(point, shell);
    if (field <= -0.08) {
        return vec4<f32>(0.0);
    }
    let light = cloud_light(point, direction, field, shell);
    let raw = sunlight(cloud_palette(light, cloud.controls.y), shell.sunrise_deg);
    let fringe = 1.0 - smoothstep(0.0, 0.38, field);
    let color = atmospheric_blend(raw, sky, light,
        select(0.42, 0.69, is_second) + 0.38 * fringe, select(0.05, 0.48, is_second));
    let v = point.y / BAND_HEIGHT_DEG;
    let window = smoothstep(0.0, 0.10, v) * (1.0 - smoothstep(0.82, 1.0, v));
    let edge = smoothstep(-0.08, max(0.08, pixel_deg * shell.distance), field);
    let top = 1.0 - smoothstep(6.85, BAND_TOP_DEG, angles.y);
    return vec4<f32>(color, edge * window * weight * top);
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
    // Use ray width instead of differencing wrapped azimuth at the seam.
    let pixel_deg = max(length(dpdx(direction)), length(dpdy(direction))) * RAD_TO_DEG;
    if (cloud.layers.x > 0.0 && direction.y > 0.0) {
        let first = first_layer(direction, sky, pixel_deg);
        color = mix(color, first.rgb, first.a);
    }
    // Only the two lower shells are confined to the horizon band.
    if (elevation_deg > BAND_BOTTOM_DEG && elevation_deg < BAND_TOP_DEG) {
        let angles = vec2<f32>(azimuth_deg, elevation_deg);
        let seed = cloud.seed.xy * vec2<f32>(137.1, 173.7)
            + cloud.seed.zw * vec2<f32>(43.9, 59.3);
        var third = vec4<f32>(0.0);
        if (cloud.layers.z > 0.0) {
            let near_shell = Shell(1.0, -0.6, seed);
            third = sample_low_shell(angles, direction, sky, pixel_deg, near_shell);
        }
        if (cloud.layers.y > 0.0 && third.a < 1.0) {
            let distant = Shell(2.0, -1.7, seed.yx + vec2<f32>(31.7, 11.3));
            let second = sample_low_shell(angles, direction, sky, pixel_deg, distant);
            color = mix(color, second.rgb, second.a);
        }
        color = mix(color, third.rgb, third.a);
    }

    color = clamp(color * cloud.controls.w, vec3<f32>(0.0), vec3<f32>(1.0));
    let dither = (hash21(input.position.xy) - 0.5) * 0.0018;
    return vec4<f32>(clamp(color + vec3<f32>(dither), vec3<f32>(0.0), vec3<f32>(1.0)), 1.0);
}
