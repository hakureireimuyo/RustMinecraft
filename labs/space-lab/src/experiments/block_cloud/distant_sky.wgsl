struct DistantSkyUniform {
    forward: vec4<f32>,
    right: vec4<f32>,
    up: vec4<f32>,
    // [tan(fov_y / 2), aspect, player_y_meters, wind_deg]
    view: vec4<f32>,
    // [sun_az_rad, sun_el_rad, warmth, exposure]
    light: vec4<f32>,
    // [haze, layer1_vis (far), layer2_vis (mid), layer3_vis (near)]
    layers: vec4<f32>,
    // Four deterministic seed offsets in [0, 1).
    seed: vec4<f32>,
    // [band_width, band_height, prototype_count, azimuth_views]
    metrics: vec4<f32>,
    // [band_bottom_deg, band_top_deg, cloud_center_y_meters, tile_world_width_meters]
    projection: vec4<f32>,
}

@group(0) @binding(0) var<uniform> sky: DistantSkyUniform;
@group(0) @binding(1) var atlas_geo: texture_2d<f32>;
@group(0) @binding(2) var atlas_occ: texture_2d<f32>;
@group(0) @binding(3) var atlas_chord: texture_2d<f32>;
@group(0) @binding(4) var atlas_sampler: sampler;
@group(0) @binding(5) var band_display: texture_2d<f32>;
@group(0) @binding(6) var band_sampler: sampler;

const RAD_TO_DEG: f32 = 57.2957795;
const DEG_TO_RAD: f32 = 0.01745329252;
const TILE_W: f32 = 128.0;
const TILE_H: f32 = 64.0;
const ELEVATION_VIEWS: f32 = 7.0;

// Pre-baked sky elevation angles (degrees) corresponding to rows 0..6 of each prototype:
// negative = observer above cloud looking down onto sunlit cloud tops;
// positive = observer below cloud looking up at flat shaded cloud bottoms.
const PITCH_ROW_DEGS = array<f32, 7>(-14.0, -8.5, -3.5, 0.0, 3.5, 7.5, 13.0);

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

fn wrap_deg_360(angle: f32) -> f32 {
    return angle - 360.0 * floor(angle / 360.0);
}

fn nearest_pitch_row(sky_el_deg: f32) -> f32 {
    var best_idx = 0u;
    var best_diff = 1e9;
    for (var i = 0u; i < 7u; i++) {
        let d = abs(sky_el_deg - PITCH_ROW_DEGS[i]);
        if (d < best_diff) {
            best_diff = d;
            best_idx = i;
        }
    }
    return f32(best_idx);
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
    let plane = direction.xz / max(down, 0.028);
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
        vec3<f32>(0.052, 0.092, 0.158),
        vec3<f32>(0.185, 0.238, 0.328),
        smoothstep(0.04, 0.38, light),
    );
    color = mix(
        color,
        vec3<f32>(0.440, 0.452, 0.480),
        smoothstep(0.34, 0.68, light),
    );
    let warm_weight = clamp(smoothstep(0.70, 0.98, light) * warmth, 0.0, 1.0);
    return mix(color, vec3<f32>(0.720, 0.620, 0.460), warm_weight);
}

fn atmospheric_blend(
    raw: vec3<f32>,
    haze_sky: vec3<f32>,
    light: f32,
    shadow_mix: f32,
    lit_mix: f32,
) -> vec3<f32> {
    let haze = clamp(sky.layers.x, 0.0, 1.5);
    let amount = clamp(
        haze * mix(shadow_mix, lit_mix, smoothstep(0.10, 0.86, light)),
        0.0,
        0.92,
    );
    return mix(raw, haze_sky, amount);
}

struct Bank {
    weight: f32,
    shear: f32,
}

fn bank_at(azimuth_deg: f32) -> Bank {
    let angle = azimuth_deg * DEG_TO_RAD;
    let phase = azimuth_deg + 11.5 * sin(angle + 6.2831853 * sky.seed.x)
        + 4.8 * sin(3.0 * angle + 6.2831853 * sky.seed.y);
    let sector = floor(phase / 72.0 + 0.5);
    let key = vec2<f32>(sector - 5.0 * floor(sector / 5.0), sky.seed.z * 91.0);
    let center = 11.0 * hash21(key) - 5.5;
    let radius = 22.5 + 9.5 * hash21(key + vec2<f32>(2.7, 5.1));
    let x = phase - sector * 72.0 - center;
    let tilt = hash21(key + vec2<f32>(8.1, 3.4)) - 0.5;
    let shear = select(-1.0, 1.0, tilt > 0.0) * (1.8 + 2.6 * abs(tilt));
    return Bank(1.0 - smoothstep(radius * 0.58, radius, abs(x)), shear);
}

// Shades a pre-baked XZ-turntable x pitch-row tile using exact chord thickness transmittance
// and multiple-scattering boxy illumination (no 2D mirror flip; pure 3D XZ rotation).
fn shade_atlas_tile(
    proto_idx: f32,
    az_idx: f32,
    el_idx: f32,
    local_uv: vec2<f32>,
    local_sun: vec3<f32>,
    haze_sky: vec3<f32>,
    distance_factor: f32,
) -> vec4<f32> {
    if (local_uv.x <= 0.0 || local_uv.x >= 1.0 || local_uv.y <= 0.0 || local_uv.y >= 1.0) {
        return vec4<f32>(0.0);
    }
    let pad_x = 0.5 / TILE_W;
    let pad_y = 0.5 / TILE_H;
    let clamped_local = vec2<f32>(
        clamp(local_uv.x, pad_x, 1.0 - pad_x),
        clamp(local_uv.y, pad_y, 1.0 - pad_y),
    );

    let cols = sky.metrics.w;
    let rows = sky.metrics.z * ELEVATION_VIEWS;
    let row = proto_idx * ELEVATION_VIEWS + el_idx;
    let atlas_uv = (vec2<f32>(az_idx, row) + clamped_local) / vec2<f32>(cols, rows);

    let geo_raw = textureSampleLevel(atlas_geo, atlas_sampler, atlas_uv, 0.0);
    if (geo_raw.a <= 0.05) {
        return vec4<f32>(0.0);
    }
    let occ_raw = textureSampleLevel(atlas_occ, atlas_sampler, atlas_uv, 0.0);
    let chord_raw = max(textureSampleLevel(atlas_chord, atlas_sampler, atlas_uv, 0.0).r, 0.0);

    let inv_a = 1.0 / max(geo_raw.a, 1e-3);
    let geo = clamp(geo_raw.rgb * inv_a, vec3<f32>(0.0), vec3<f32>(1.0));
    let occ = clamp(occ_raw * inv_a, vec4<f32>(0.0), vec4<f32>(1.0));
    let chord = chord_raw * inv_a;

    // Boxy volumetric transmittance from exact 3D chord length through the rectangular slabs:
    // thin peripheral skirts & companion cloudlets are softly translucent; thick cores are solid.
    let silhouette = smoothstep(0.18, 0.68, geo_raw.a);
    let beer_opacity = 1.0 - exp(-0.145 * max(chord, 1.8));
    let alpha = silhouette * clamp(beer_opacity * 1.04, 0.0, 1.0);
    if (alpha <= 0.002) {
        return vec4<f32>(0.0);
    }

    let n_r = geo.r * 2.0 - 1.0;
    let n_u = geo.g * 2.0 - 1.0;
    let n_f = sqrt(max(1.0 - n_r * n_r - n_u * n_u, 0.0));
    let normal = normalize(vec3<f32>(n_r, n_u, n_f));

    let sky_open = geo.b;
    let occ_r = occ.r;
    let occ_l = occ.g;
    let occ_away = occ.b;
    let height_norm = occ.a;

    let horiz = vec2<f32>(local_sun.x, local_sun.z);
    let horiz_len = length(horiz);
    let dir_xz = select(vec2<f32>(0.0), horiz / max(horiz_len, 1e-4), horiz_len > 1e-4);
    let w_r = max(dir_xz.x, 0.0);
    let w_l = max(-dir_xz.x, 0.0);
    let w_back = max(-dir_xz.y, 0.0);
    let raw_shadow = w_r * w_r * occ_r + w_l * w_l * occ_l + w_back * w_back * occ_away;
    let self_shadow = raw_shadow * mix(1.0, 0.32, smoothstep(0.65, 0.96, local_sun.y));

    // Soft multiple-scattering boxy shading: distinct top/side/bottom planes without black cracks.
    let ndotl = dot(normal, local_sun);
    let face_dir = clamp((ndotl + 0.26) / 1.26, 0.0, 1.0);
    let top_boost = max(normal.y, 0.0) * 0.16;
    let bottom_shade = max(-normal.y, 0.0) * mix(0.06, 0.22, clamp(chord / 34.0, 0.0, 1.0));

    let thin_scatter = exp(-0.085 * chord);
    let multi_scatter = (0.20 + 0.18 * height_norm + 0.12 * thin_scatter) * mix(0.62, 1.0, sky_open);
    let direct_vis = 1.0 - 0.56 * self_shadow;

    let forward_sun = max(-local_sun.z, 0.0);
    let silver_lining = (0.52 * thin_scatter + 0.48 * smoothstep(0.55, 0.98, height_norm) * (1.0 - 0.65 * occ_away))
        * (0.25 + 0.75 * forward_sun);

    let light = clamp(
        multi_scatter + top_boost - bottom_shade + (0.76 * face_dir + 0.34 * silver_lining) * direct_vis,
        0.0,
        1.0,
    );

    let raw_color = cloud_palette(light, sky.light.z);
    let color = atmospheric_blend(
        raw_color,
        haze_sky,
        light,
        mix(0.32, 0.70, distance_factor) + 0.20 * thin_scatter,
        mix(0.05, 0.50, distance_factor),
    );
    return vec4<f32>(color, alpha);
}

fn sample_distant_layer(
    layer: i32,
    shifted_az: f32,
    elevation_deg: f32,
    bank: Bank,
    local_sun: vec3<f32>,
    haze_sky: vec3<f32>,
) -> vec4<f32> {
    // Fixed assumed horizontal ring distance D_L (meters) and matching world-density slot count:
    // Layer 3 (near) = 7.2 km, Layer 2 (mid) = 13.5 km, Layer 1 (far) = 25.0 km.
    let z = 2.0 - f32(layer);
    var ring_distance_m = 13500.0;
    var ring_slots = 80.0;
    var spawn_chance = 0.78;
    var distance_factor = 0.48;
    if (layer == 3) {
        ring_distance_m = 7200.0;
        ring_slots = 44.0;
        spawn_chance = 0.64;
        distance_factor = 0.06;
    } else if (layer == 1) {
        ring_distance_m = 25000.0;
        ring_slots = 148.0;
        spawn_chance = 0.88;
        distance_factor = 0.88;
    }

    // Constant orthographic angular size for this distance ring (no per-cloud perspective rescaling!).
    let base_angular_w = (sky.projection.w / ring_distance_m) * RAD_TO_DEG;

    let cell_deg = 360.0 / ring_slots;
    let sheared_az = wrap_deg_180(shifted_az + z * bank.shear);
    let az_pos = (sheared_az + 180.0) / cell_deg;
    let base_cell = floor(az_pos);
    let seed_salt = sky.seed.xy * vec2<f32>(127.1, 193.7)
        + vec2<f32>(f32(layer) * 41.3, sky.seed.w * 83.9);

    var radiance = vec3<f32>(0.0);
    var transmission = 1.0;

    for (var offset = -2; offset <= 2; offset++) {
        let raw_idx = base_cell + f32(offset);
        let wrapped_idx = raw_idx - ring_slots * floor(raw_idx / ring_slots);
        let key = seed_salt + vec2<f32>(wrapped_idx, f32(layer) * 19.1);

        let presence_roll = hash21(key);
        let local_threshold = spawn_chance * mix(0.36, 1.0, smoothstep(0.02, 0.34, bank.weight));
        if (presence_roll > local_threshold) {
            continue;
        }

        let jitter = (hash21(key + vec2<f32>(4.3, 9.1)) - 0.5) * 0.58;
        let slot_az = (raw_idx + 0.5 + jitter) * cell_deg - 180.0;
        let delta_az = wrap_deg_180(sheared_az - slot_az);

        // Static per-slot size variation (independent of player height or perspective).
        let size_var = 0.88 + 0.26 * hash21(key + vec2<f32>(11.7, 3.2));
        let angular_w = base_angular_w * size_var;
        let angular_h = angular_w * 0.5; // Exact 2:1 tile aspect ratio (`128 x 64`).
        if (abs(delta_az) >= angular_w * 0.5) {
            continue;
        }

        // Single trigonometric transform from `(Y_cloud - Y_player)` and fixed ring distance `D_L`!
        let alt_jitter_m = (hash21(key + vec2<f32>(7.5, 21.3)) - 0.45) * 150.0;
        let cloud_y_m = sky.projection.z + alt_jitter_m;
        let delta_y_m = cloud_y_m - sky.view.z;
        let center_el_deg = atan2(delta_y_m, ring_distance_m) * RAD_TO_DEG;

        let t_y = 0.5 + (elevation_deg - center_el_deg) / max(angular_h, 0.04);
        if (t_y <= 0.0 || t_y >= 1.0) {
            continue;
        }
        let t_x = 0.5 + delta_az / angular_w;

        // Prototype selection: flanks prefer wide stratocumulus slabs, cores mix cumulus & anvil towers.
        let class_roll = hash21(key + vec2<f32>(23.4, 15.6));
        let variant = select(0.0, 3.0, hash21(key + vec2<f32>(31.2, 8.4)) > 0.5);
        var class_id = 0.0;
        if (bank.weight < 0.50) {
            class_id = select(0.0, 1.0, class_roll < 0.68);
        } else if (class_roll > 0.68) {
            class_id = 2.0;
        } else if (class_roll < 0.30) {
            class_id = 1.0;
        }
        let proto_idx = clamp(class_id + variant, 0.0, sky.metrics.z - 1.0);

        // Pure XZ-plane turntable rotation around world +Y + height-driven pitch row selection!
        let cloud_yaw_deg = hash21(key + vec2<f32>(43.1, 12.7)) * 360.0;
        let turntable_deg = wrap_deg_360(-slot_az - cloud_yaw_deg);
        let az_views = sky.metrics.w;
        let az_idx = floor(turntable_deg / 360.0 * az_views + 0.5) % az_views;
        let el_idx = nearest_pitch_row(center_el_deg);

        let local_uv = vec2<f32>(t_x, 1.0 - t_y);
        let sample = shade_atlas_tile(
            proto_idx,
            az_idx,
            el_idx,
            local_uv,
            local_sun,
            haze_sky,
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

@fragment
fn fs_band_bake(input: VertexOut) -> @location(0) vec4<f32> {
    let band_bottom = sky.projection.x;
    let band_top = sky.projection.y;
    let band_span = max(band_top - band_bottom, 0.5);

    let u = input.position.x / max(sky.metrics.x, 1.0);
    let v = input.position.y / max(sky.metrics.y, 1.0);
    let azimuth_deg = u * 360.0 - 180.0;
    let elevation_deg = band_top - v * band_span;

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
    // Keep atmospheric scatter reference anchored to horizon air even when overlooking from above.
    let air_dir = normalize(vec3<f32>(direction.x, max(direction.y, 0.015), direction.z));
    let haze_sky = sky_color(air_dir);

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
            haze_sky,
        );
        if (shell.a > 0.0) {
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
    let bottom_fade = smoothstep(band_bottom, band_bottom + 0.35, elevation_deg);
    let top_fade = 1.0 - smoothstep(band_top - 0.55, band_top, elevation_deg);
    let envelope = smoothstep(0.0, 0.22, bank.weight) * bottom_fade * top_fade;
    return vec4<f32>(radiance * envelope, raw_opacity * envelope);
}

// Runtime O(1) sky dome lookup: samples ONLY the single active `band_display` buffer (zero crossfade blur!).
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
    var backdrop = mix(sea, bg_sky, above_horizon);
    var color = backdrop;

    let band_bottom = sky.projection.x;
    let band_top = sky.projection.y;
    let band_span = max(band_top - band_bottom, 0.5);

    let azimuth_deg = atan2(direction.x, -direction.z) * RAD_TO_DEG;
    let elevation_deg = asin(clamp(direction.y, -1.0, 1.0)) * RAD_TO_DEG;
    if (elevation_deg > band_bottom && elevation_deg < band_top) {
        let u = (azimuth_deg + 180.0) / 360.0;
        let v = (band_top - elevation_deg) / band_span;
        let band = textureSampleLevel(band_display, band_sampler, vec2<f32>(u, v), 0.0);
        color = band.rgb + (1.0 - band.a) * backdrop;
    }

    color = clamp(color * sky.light.w, vec3<f32>(0.0), vec3<f32>(1.0));
    let dither = (hash21(input.position.xy) - 0.5) * 0.0018;
    return vec4<f32>(clamp(color + vec3<f32>(dither), vec3<f32>(0.0), vec3<f32>(1.0)), 1.0);
}

// High-magnification diagnostic sheet (`--mode atlas`):
// 6 rows (the 6 prototypes) x 7 columns (from -14 deg above-cloud top-view to +13 deg below-cloud bottom-view),
// rotated slowly or stepped across XZ azimuths so you can directly inspect every height angle!
@fragment
fn fs_atlas_inspect(input: VertexOut) -> @location(0) vec4<f32> {
    let screen_uv = vec2<f32>(input.ndc.x * 0.5 + 0.5, 0.5 - input.ndc.y * 0.5);
    let cols = ELEVATION_VIEWS; // 7 pitch columns: left = looking down (-14°), right = looking up (+13°)
    let rows = sky.metrics.z;   // 6 prototype rows
    let cell = floor(screen_uv * vec2<f32>(cols, rows));
    let local = fract(screen_uv * vec2<f32>(cols, rows));

    let checker = (i32(floor(input.position.x / 12.0)) + i32(floor(input.position.y / 12.0))) & 1;
    let backdrop = select(
        vec3<f32>(0.075, 0.125, 0.195),
        vec3<f32>(0.092, 0.148, 0.228),
        checker == 0,
    );
    let border = min(min(local.x, 1.0 - local.x), min(local.y, 1.0 - local.y));
    if (border < 0.015) {
        return vec4<f32>(vec3<f32>(0.16, 0.24, 0.35), 1.0);
    }

    let proto_idx = clamp(cell.y, 0.0, rows - 1.0);
    let el_idx = clamp(cell.x, 0.0, cols - 1.0);
    // Step XZ turntable azimuth across rows/columns so multiple XZ orientations are visible too.
    let az_idx = floor((proto_idx * 3.0 + el_idx * 2.0) % sky.metrics.w);

    let sun = vec3<f32>(
        sin(sky.light.x) * cos(sky.light.y),
        sin(sky.light.y),
        -cos(sky.light.x) * cos(sky.light.y),
    );
    let local_sun = vec3<f32>(sun.x, sun.y, sun.z);
    let sample = shade_atlas_tile(
        proto_idx,
        az_idx,
        el_idx,
        (local - vec2<f32>(0.04)) / 0.92,
        local_sun,
        backdrop,
        0.05,
    );
    var color = sample.rgb * sample.a + backdrop * (1.0 - sample.a);
    color = clamp(color * sky.light.w, vec3<f32>(0.0), vec3<f32>(1.0));
    return vec4<f32>(color, 1.0);
}
