struct DistantSkyUniform {
    forward: vec4<f32>,
    right: vec4<f32>,
    up: vec4<f32>,
    // [tan(fov_y / 2), aspect, crossfade, wind_deg]
    view: vec4<f32>,
    // [sun_az_rad, sun_el_rad, warmth, exposure]
    light: vec4<f32>,
    // [haze, layer1_vis (far), layer2_vis (mid), layer3_vis (near)]
    layers: vec4<f32>,
    // Four deterministic seed offsets in [0, 1).
    seed: vec4<f32>,
    // [band_width, band_height, prototype_count, azimuth_views]
    metrics: vec4<f32>,
}

@group(0) @binding(0) var<uniform> sky: DistantSkyUniform;
@group(0) @binding(1) var atlas_geo: texture_2d<f32>;
@group(0) @binding(2) var atlas_occ: texture_2d<f32>;
@group(0) @binding(3) var atlas_sampler: sampler;
@group(0) @binding(4) var band_prev: texture_2d<f32>;
@group(0) @binding(5) var band_curr: texture_2d<f32>;
@group(0) @binding(6) var band_sampler: sampler;

const RAD_TO_DEG: f32 = 57.2957795;
const DEG_TO_RAD: f32 = 0.01745329252;
const BAND_BOTTOM_DEG: f32 = 0.25;
const BAND_TOP_DEG: f32 = 9.25;
const BAND_HEIGHT_DEG: f32 = 9.00;
const TILE_W: f32 = 128.0;
const TILE_H: f32 = 96.0;
const ELEVATION_VIEWS: f32 = 2.0;

struct VertexOut {
    @builtin(position) position: vec4<f32>,
    @location(0) ndc: vec2<f32>,
}

@vertex
fn vs_fullscreen(@builtin(vertex_index) index: u32) -> VertexOut {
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

fn wrap_deg_180(angle: f32) -> f32 {
    return angle - 360.0 * floor((angle + 180.0) / 360.0);
}

fn sky_color(direction: vec3<f32>) -> vec3<f32> {
    let elevation = asin(clamp(direction.y, -1.0, 1.0));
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
    let seed_offset = sky.seed.xy * vec2<f32>(31.0, 43.0);
    let large = fbm2(plane * vec2<f32>(1.85, 0.52) + seed_offset, 4u);
    let fine = fbm2(vec2<f32>(plane.x * 4.7, plane.y * 1.45) + seed_offset.yx, 3u);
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

fn cloud_palette(light: f32, warmth: f32) -> vec3<f32> {
    var color = mix(
        vec3<f32>(0.042, 0.075, 0.132),
        vec3<f32>(0.158, 0.205, 0.288),
        smoothstep(0.05, 0.38, light),
    );
    color = mix(
        color,
        vec3<f32>(0.405, 0.412, 0.438),
        mix(smoothstep(0.33, 0.66, light), smoothstep(0.45, 0.56, light), 0.70),
    );
    let warm_weight = clamp(smoothstep(0.74, 0.985, light) * warmth, 0.0, 1.0);
    return mix(color, vec3<f32>(0.680, 0.578, 0.420), warm_weight);
}

fn atmospheric_blend(
    raw: vec3<f32>,
    bg_sky: vec3<f32>,
    light: f32,
    shadow_mix: f32,
    lit_mix: f32,
) -> vec3<f32> {
    let haze = clamp(sky.layers.x, 0.0, 1.5);
    let amount = clamp(
        haze * mix(shadow_mix, lit_mix, smoothstep(0.10, 0.86, light)),
        0.0,
        0.94,
    );
    return mix(raw, bg_sky, amount);
}

struct Bank {
    weight: f32,
    shear: f32,
}

// Five regional cloud banks around the 360-degree horizon with shared clear-sky gaps.
fn bank_at(azimuth_deg: f32) -> Bank {
    let angle = azimuth_deg * DEG_TO_RAD;
    let phase = azimuth_deg + 11.5 * sin(angle + 6.2831853 * sky.seed.x)
        + 4.8 * sin(3.0 * angle + 6.2831853 * sky.seed.y);
    let sector = floor(phase / 72.0 + 0.5);
    let key = vec2<f32>(sector - 5.0 * floor(sector / 5.0), sky.seed.z * 91.0);
    let center = 11.0 * hash21(key) - 5.5;
    let radius = 21.5 + 9.5 * hash21(key + vec2<f32>(2.7, 5.1));
    let x = phase - sector * 72.0 - center;
    let tilt = hash21(key + vec2<f32>(8.1, 3.4)) - 0.5;
    let shear = select(-1.0, 1.0, tilt > 0.0) * (1.8 + 2.8 * abs(tilt));
    return Bank(1.0 - smoothstep(radius * 0.58, radius, abs(x)), shear);
}

fn shade_atlas_tile(
    proto_idx: f32,
    az_idx: f32,
    el_idx: f32,
    local_uv: vec2<f32>,
    mirror: f32,
    local_sun: vec3<f32>,
    bg_sky: vec3<f32>,
    distance_factor: f32,
) -> vec4<f32> {
    if (local_uv.x <= 0.0 || local_uv.x >= 1.0 || local_uv.y <= 0.0 || local_uv.y >= 1.0) {
        return vec4<f32>(0.0);
    }
    let u_flipped = select(local_uv.x, 1.0 - local_uv.x, mirror < 0.0);
    let pad_x = 0.5 / TILE_W;
    let pad_y = 0.5 / TILE_H;
    let clamped_local = vec2<f32>(
        clamp(u_flipped, pad_x, 1.0 - pad_x),
        clamp(local_uv.y, pad_y, 1.0 - pad_y),
    );

    let cols = sky.metrics.w;
    let rows = sky.metrics.z * ELEVATION_VIEWS;
    let row = proto_idx * ELEVATION_VIEWS + el_idx;
    let atlas_uv = (vec2<f32>(az_idx, row) + clamped_local) / vec2<f32>(cols, rows);

    let geo_raw = textureSampleLevel(atlas_geo, atlas_sampler, atlas_uv, 0.0);
    if (geo_raw.a <= 0.08) {
        return vec4<f32>(0.0);
    }
    let occ_raw = textureSampleLevel(atlas_occ, atlas_sampler, atlas_uv, 0.0);

    // Un-premultiply geometry attributes so silhouette edges have zero background bleed.
    let inv_a = 1.0 / max(geo_raw.a, 1e-3);
    let geo = clamp(geo_raw.rgb * inv_a, vec3<f32>(0.0), vec3<f32>(1.0));
    let occ = clamp(occ_raw * inv_a, vec4<f32>(0.0), vec4<f32>(1.0));

    // Crisp voxel silhouette coverage (~1 texel anti-aliased transition).
    let coverage = smoothstep(0.30, 0.72, geo_raw.a);
    if (coverage <= 0.001) {
        return vec4<f32>(0.0);
    }

    // Mirroring flips horizontal tangent normal and swaps right/left directional occlusion.
    let n_r = (geo.r * 2.0 - 1.0) * mirror;
    let n_u = geo.g * 2.0 - 1.0;
    let n_f = sqrt(max(1.0 - n_r * n_r - n_u * n_u, 0.0));
    let normal = normalize(vec3<f32>(n_r, n_u, n_f));

    let ao = geo.b;
    let occ_r = select(occ.r, occ.g, mirror < 0.0);
    let occ_l = select(occ.g, occ.r, mirror < 0.0);
    let occ_away = occ.b;
    let height_norm = occ.a;

    let horiz = vec2<f32>(local_sun.x, local_sun.z);
    let horiz_len = length(horiz);
    let dir_xz = select(vec2<f32>(0.0), horiz / max(horiz_len, 1e-4), horiz_len > 1e-4);
    let w_r = max(dir_xz.x, 0.0);
    let w_l = max(-dir_xz.x, 0.0);
    let w_back = max(-dir_xz.y, 0.0);
    let w_front = max(dir_xz.y, 0.0);
    let raw_shadow = w_r * w_r * occ_r
        + w_l * w_l * occ_l
        + w_back * w_back * occ_away
        + w_front * w_front * (1.0 - ao) * 0.28;
    let self_shadow = raw_shadow * mix(1.0, 0.35, smoothstep(0.65, 0.96, local_sun.y));

    let ndotl = dot(normal, local_sun);
    let smooth_dir = clamp((ndotl + 0.20) / 1.20, 0.0, 1.0);
    let stepped_dir = floor(smooth_dir * 4.0 + 0.35) / 4.0;
    let face_dir = clamp(mix(smooth_dir, stepped_dir, 0.48), 0.0, 1.0);

    let sky_hemi = (0.12 + 0.14 * clamp(normal.y * 0.5 + 0.5, 0.0, 1.0) + 0.10 * height_norm)
        * mix(0.46, 1.0, ao);
    let visibility = (1.0 - 0.68 * self_shadow) * mix(0.55, 1.0, ao);
    let edge_fringe = 1.0 - smoothstep(0.38, 0.96, geo_raw.a);
    let forward_sun = max(-local_sun.z, 0.0);
    let rim = (0.46 * edge_fringe + 0.64 * smoothstep(0.52, 0.98, height_norm) * (1.0 - 0.75 * occ_away))
        * forward_sun;
    let light = clamp(sky_hemi + (0.86 * face_dir + 0.54 * rim) * visibility, 0.0, 1.0);

    let raw_color = cloud_palette(light, sky.light.z);
    let color = atmospheric_blend(
        raw_color,
        bg_sky,
        light,
        mix(0.38, 0.72, distance_factor) + 0.26 * edge_fringe,
        mix(0.06, 0.52, distance_factor),
    );
    return vec4<f32>(color, coverage);
}

fn sample_distant_layer(
    layer: i32,
    shifted_az: f32,
    elevation_deg: f32,
    bank: Bank,
    local_sun: vec3<f32>,
    bg_sky: vec3<f32>,
) -> vec4<f32> {
    // layer 3 = nearest (z = -1), layer 2 = middle (z = 0), layer 1 = farthest (z = +1)
    let z = 2.0 - f32(layer);
    var ring_slots = 84.0;
    var base_min = 0.78;
    var base_span = 1.15;
    var width_min = 4.5;
    var width_span = 2.2;
    var spawn_chance = 0.76;
    var distance_factor = 0.48;
    if (layer == 3) {
        ring_slots = 52.0;
        base_min = 1.18;
        base_span = 1.45;
        width_min = 6.8;
        width_span = 3.0;
        spawn_chance = 0.58;
        distance_factor = 0.06;
    } else if (layer == 1) {
        ring_slots = 136.0;
        base_min = 0.34;
        base_span = 0.85;
        width_min = 2.7;
        width_span = 1.5;
        spawn_chance = 0.86;
        distance_factor = 0.88;
    }

    let cell_deg = 360.0 / ring_slots;
    let sheared_az = wrap_deg_180(shifted_az + z * bank.shear);
    let az_pos = (sheared_az + 180.0) / cell_deg;
    let base_cell = floor(az_pos);
    let seed_salt = sky.seed.xy * vec2<f32>(127.1, 193.7)
        + vec2<f32>(f32(layer) * 41.3, sky.seed.w * 83.9);

    var radiance = vec3<f32>(0.0);
    var transmission = 1.0;

    // Front-to-back within the 5-slot neighborhood using deterministic slot order.
    for (var offset = -2; offset <= 2; offset++) {
        let raw_idx = base_cell + f32(offset);
        let wrapped_idx = raw_idx - ring_slots * floor(raw_idx / ring_slots);
        let key = seed_salt + vec2<f32>(wrapped_idx, f32(layer) * 19.1);

        let presence_roll = hash21(key);
        let local_threshold = spawn_chance * mix(0.38, 1.0, smoothstep(0.02, 0.32, bank.weight));
        if (presence_roll > local_threshold) {
            continue;
        }

        let jitter = (hash21(key + vec2<f32>(4.3, 9.1)) - 0.5) * 0.62;
        let slot_az = (raw_idx + 0.5 + jitter) * cell_deg - 180.0;
        let delta_az = wrap_deg_180(sheared_az - slot_az);

        let scale_w = hash21(key + vec2<f32>(11.7, 3.2));
        let scale_h = hash21(key + vec2<f32>(17.9, 6.8));
        let taper = mix(0.50, 1.08, bank.weight);
        let angular_w = (width_min + width_span * scale_w) * mix(0.84, 1.05, bank.weight);
        if (abs(delta_az) >= angular_w * 0.5) {
            continue;
        }

        // Select prototype class according to bank core vs flank:
        // slots 0,3 = cumulus; 1,4 = stratocumulus; 2,5 = overhanging tower (when auto).
        let class_roll = hash21(key + vec2<f32>(23.4, 15.6));
        let variant = select(0.0, 3.0, hash21(key + vec2<f32>(31.2, 8.4)) > 0.5);
        var class_id = 0.0;
        if (bank.weight < 0.52) {
            class_id = select(0.0, 1.0, class_roll < 0.62);
        } else if (class_roll > 0.66) {
            class_id = 2.0;
        } else if (class_roll < 0.26) {
            class_id = 1.0;
        }
        let proto_idx = clamp(class_id + variant, 0.0, sky.metrics.z - 1.0);

        // Tall towers get taller vertical aspect, flat stratocumulus stay wider.
        var aspect = 0.61;
        if (class_id > 1.5) {
            aspect = 0.72;
        } else if (class_id > 0.5) {
            aspect = 0.48;
        }
        let angular_h = angular_w * aspect * (0.86 + 0.28 * scale_h) * taper;
        let base_el = base_min + base_span * hash21(key + vec2<f32>(7.5, 21.3)) * taper
            - 0.08 * angular_h;
        let t_y = (elevation_deg - base_el) / max(angular_h, 0.05);
        if (t_y <= 0.0 || t_y >= 1.0) {
            continue;
        }
        let t_x = 0.5 + delta_az / angular_w;

        let az_views = sky.metrics.w;
        let az_idx = floor(hash21(key + vec2<f32>(43.1, 12.7)) * az_views);
        let center_el = base_el + angular_h * 0.45;
        let el_idx = select(0.0, 1.0, center_el >= 3.4);
        let mirror = select(1.0, -1.0, hash21(key + vec2<f32>(57.3, 29.9)) > 0.5);

        let local_uv = vec2<f32>(t_x, 1.0 - t_y);
        let sample = shade_atlas_tile(
            proto_idx,
            az_idx,
            el_idx,
            local_uv,
            mirror,
            local_sun,
            bg_sky,
            distance_factor,
        );
        if (sample.a > 0.0) {
            radiance += transmission * sample.a * sample.rgb;
            transmission *= 1.0 - sample.a;
            if (transmission <= 0.003) {
                transmission = 0.0;
                break;
            }
        }
    }

    let total_alpha = 1.0 - transmission;
    if (total_alpha <= 0.0) {
        return vec4<f32>(0.0);
    }
    return vec4<f32>(radiance, total_alpha);
}

// Time-sliced Equirectangular Horizon Band bake shader: outputs premultiplied [radiance, opacity].
@fragment
fn fs_band_bake(input: VertexOut) -> @location(0) vec4<f32> {
    let u = input.position.x / max(sky.metrics.x, 1.0);
    let v = input.position.y / max(sky.metrics.y, 1.0);
    let azimuth_deg = u * 360.0 - 180.0;
    let elevation_deg = BAND_TOP_DEG - v * BAND_HEIGHT_DEG;

    let shifted_az = wrap_deg_180(azimuth_deg - sky.view.w);
    let bank = bank_at(shifted_az);
    if (bank.weight <= 0.001) {
        return vec4<f32>(0.0);
    }

    let az_rad = azimuth_deg * DEG_TO_RAD;
    let el_rad = elevation_deg * DEG_TO_RAD;
    let direction = vec3<f32>(
        sin(az_rad) * cos(el_rad),
        sin(el_rad),
        -cos(az_rad) * cos(el_rad),
    );
    let bg_sky = sky_color(direction);
    let east = vec3<f32>(cos(az_rad), 0.0, sin(az_rad));
    let north_up = cross(east, direction);
    let sun = vec3<f32>(
        sin(sky.light.x) * cos(sky.light.y),
        sin(sky.light.y),
        -cos(sky.light.x) * cos(sky.light.y),
    );
    let local_sun = vec3<f32>(dot(sun, east), dot(sun, north_up), -dot(sun, direction));

    let vis = array<f32, 3>(sky.layers.y, sky.layers.z, sky.layers.w);
    var radiance = vec3<f32>(0.0);
    var transmission = 1.0;

    // Front-to-back across the 3 nested depth shells (3 = nearest, 2 = middle, 1 = farthest).
    for (var layer = 3; layer >= 1; layer--) {
        if (vis[layer - 1] <= 0.0) {
            continue;
        }
        let shell = sample_distant_layer(
            layer,
            shifted_az,
            elevation_deg,
            bank,
            local_sun,
            bg_sky,
        );
        if (shell.a > 0.0) {
            // shell.rgb is already premultiplied by shell.a within its layer.
            radiance += transmission * shell.rgb;
            transmission *= 1.0 - shell.a;
            if (transmission <= 0.002) {
                transmission = 0.0;
                break;
            }
        }
    }

    let raw_opacity = 1.0 - transmission;
    if (raw_opacity <= 0.0) {
        return vec4<f32>(0.0);
    }
    let bottom_fade = smoothstep(BAND_BOTTOM_DEG, BAND_BOTTOM_DEG + 0.30, elevation_deg);
    let top_fade = 1.0 - smoothstep(BAND_TOP_DEG - 0.65, BAND_TOP_DEG, elevation_deg);
    let envelope = smoothstep(0.0, 0.24, bank.weight) * bottom_fade * top_fade;
    return vec4<f32>(radiance * envelope, raw_opacity * envelope);
}

// Runtime O(1) sky dome lookup over the pre-baked equirectangular horizon band.
@fragment
fn fs_sky(input: VertexOut) -> @location(0) vec4<f32> {
    let direction = normalize(
        sky.forward.xyz
            + sky.right.xyz * (input.ndc.x * sky.view.x * sky.view.y)
            + sky.up.xyz * (input.ndc.y * sky.view.x),
    );
    let bg_sky = sky_color(direction);
    let sea = sea_color(direction, bg_sky);
    let above_horizon = smoothstep(-0.0009, 0.0009, direction.y);
    var color = mix(sea, bg_sky, above_horizon);

    let azimuth_deg = atan2(direction.x, -direction.z) * RAD_TO_DEG;
    let elevation_deg = asin(clamp(direction.y, -1.0, 1.0)) * RAD_TO_DEG;
    if (elevation_deg > BAND_BOTTOM_DEG && elevation_deg < BAND_TOP_DEG) {
        let u = (azimuth_deg + 180.0) / 360.0;
        let v = (BAND_TOP_DEG - elevation_deg) / BAND_HEIGHT_DEG;
        let uv = vec2<f32>(u, v);
        let prev = textureSampleLevel(band_prev, band_sampler, uv, 0.0);
        let curr = textureSampleLevel(band_curr, band_sampler, uv, 0.0);
        let band = mix(prev, curr, clamp(sky.view.z, 0.0, 1.0));
        color = band.rgb + (1.0 - band.a) * bg_sky;
    }

    color = clamp(color * sky.light.w, vec3<f32>(0.0), vec3<f32>(1.0));
    let dither = (hash21(input.position.xy) - 0.5) * 0.0018;
    return vec4<f32>(clamp(color + vec3<f32>(dither), vec3<f32>(0.0), vec3<f32>(1.0)), 1.0);
}

// High-magnification diagnostic contact sheet (`--mode atlas`): shows all 6 prototypes across
// 8 azimuth views (odd columns mirrored when testing reflection invariance) relit by current sun.
@fragment
fn fs_atlas_inspect(input: VertexOut) -> @location(0) vec4<f32> {
    let screen_uv = vec2<f32>(input.ndc.x * 0.5 + 0.5, 0.5 - input.ndc.y * 0.5);
    let cols = 8.0;
    let rows = sky.metrics.z;
    let cell = floor(screen_uv * vec2<f32>(cols, rows));
    let local = fract(screen_uv * vec2<f32>(cols, rows));

    let checker = (i32(floor(input.position.x / 12.0)) + i32(floor(input.position.y / 12.0))) & 1;
    var backdrop = select(
        vec3<f32>(0.055, 0.088, 0.138),
        vec3<f32>(0.068, 0.105, 0.162),
        checker == 0,
    );
    let border = min(min(local.x, 1.0 - local.x), min(local.y, 1.0 - local.y));
    if (border < 0.014) {
        return vec4<f32>(vec3<f32>(0.14, 0.21, 0.31), 1.0);
    }

    let proto_idx = clamp(cell.y, 0.0, rows - 1.0);
    let az_idx = clamp(cell.x * 2.0, 0.0, sky.metrics.w - 1.0);
    let el_idx = select(0.0, 1.0, (i32(cell.x) & 1) == 1);
    let sun = vec3<f32>(
        sin(sky.light.x) * cos(sky.light.y),
        sin(sky.light.y),
        -cos(sky.light.x) * cos(sky.light.y),
    );
    // Display each tile as if placed straight ahead (-Z) so sun azimuth directly sweeps left/right.
    let local_sun = vec3<f32>(sun.x, sun.y, sun.z);
    let sample = shade_atlas_tile(
        proto_idx,
        az_idx,
        el_idx,
        (local - vec2<f32>(0.04)) / 0.92,
        1.0,
        local_sun,
        backdrop,
        0.08,
    );
    var color = sample.rgb * sample.a + backdrop * (1.0 - sample.a);
    color = clamp(color * sky.light.w, vec3<f32>(0.0), vec3<f32>(1.0));
    return vec4<f32>(color, 1.0);
}
