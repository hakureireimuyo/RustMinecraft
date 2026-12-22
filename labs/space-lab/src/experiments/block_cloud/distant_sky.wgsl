struct DistantSkyUniform {
    forward: vec4<f32>,
    right: vec4<f32>,
    up: vec4<f32>,
    // [tan(fov_y / 2), aspect, player_y_meters, wind_deg]
    view: vec4<f32>,
    // [sun_az_rad, sun_el_rad, warmth, exposure]
    light: vec4<f32>,
    // [haze, layer1_vis, layer2_vis, layer3_vis]
    layers: vec4<f32>,
    // Four deterministic seed offsets in [0, 1).
    seed: vec4<f32>,
    // [band_width, band_height, prototype_count, azimuth_views]
    metrics: vec4<f32>,
    // [band_bottom_deg, band_top_deg, cloud_base_y_meters, _]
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

struct FullscreenOut {
    @builtin(position) position: vec4<f32>,
    @location(0) ndc: vec2<f32>,
}

@vertex
fn vs_fullscreen(@builtin(vertex_index) index: u32) -> FullscreenOut {
    var corners = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(3.0, -1.0),
        vec2<f32>(-1.0, 3.0),
    );
    let corner = corners[index];
    var out: FullscreenOut;
    out.position = vec4<f32>(corner, 0.0, 1.0);
    out.ndc = corner;
    return out;
}

struct QuadInstanceIn {
    // [u_center, v_center, u_half, v_half] in [0..1] equirectangular UV
    @location(0) uv_rect: vec4<f32>,
    // [proto_idx, az_idx, el_idx, distance_km]
    @location(1) atlas_and_dist: vec4<f32>,
    // [azimuth_rad, elevation_rad, scale_tint, _]
    @location(2) angles: vec4<f32>,
}

struct SplatVertexOut {
    @builtin(position) position: vec4<f32>,
    @location(0) local_uv: vec2<f32>,
    @location(1) atlas_and_dist: vec4<f32>,
}

@vertex
fn vs_band_splat(
    @builtin(vertex_index) vertex_index: u32,
    inst: QuadInstanceIn,
) -> SplatVertexOut {
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>( 1.0, -1.0),
        vec2<f32>( 1.0,  1.0),
        vec2<f32>(-1.0, -1.0),
        vec2<f32>( 1.0,  1.0),
        vec2<f32>(-1.0,  1.0),
    );
    let corner = corners[vertex_index];
    let u = inst.uv_rect.x + corner.x * inst.uv_rect.z;
    let v = inst.uv_rect.y + corner.y * inst.uv_rect.w;

    var out: SplatVertexOut;
    out.position = vec4<f32>(u * 2.0 - 1.0, 1.0 - v * 2.0, 0.0, 1.0);
    out.local_uv = corner * 0.5 + vec2<f32>(0.5);
    out.atlas_and_dist = inst.atlas_and_dist;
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
        vec3<f32>(0.055, 0.096, 0.165),
        vec3<f32>(0.195, 0.250, 0.342),
        smoothstep(0.04, 0.38, light),
    );
    color = mix(
        color,
        vec3<f32>(0.455, 0.468, 0.498),
        smoothstep(0.34, 0.68, light),
    );
    let warm_weight = clamp(smoothstep(0.68, 0.98, light) * warmth, 0.0, 1.0);
    return mix(color, vec3<f32>(0.735, 0.635, 0.475), warm_weight);
}

fn shade_atlas_tile(
    proto_idx: f32,
    az_idx: f32,
    el_idx: f32,
    local_uv: vec2<f32>,
    local_sun: vec3<f32>,
    haze_sky: vec3<f32>,
    fog_factor: f32,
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

    // Boxy volumetric transmittance: solid rectangular core, softly translucent thin rims.
    let silhouette = smoothstep(0.18, 0.68, geo_raw.a);
    let beer_opacity = 1.0 - exp(-0.155 * max(chord, 2.0));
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

    let ndotl = dot(normal, local_sun);
    let face_dir = clamp((ndotl + 0.26) / 1.26, 0.0, 1.0);
    let top_boost = max(normal.y, 0.0) * 0.16;
    let bottom_shade = max(-normal.y, 0.0) * mix(0.08, 0.25, clamp(chord / 36.0, 0.0, 1.0));

    let thin_scatter = exp(-0.080 * chord);
    let multi_scatter = (0.20 + 0.18 * height_norm + 0.12 * thin_scatter) * mix(0.64, 1.0, sky_open);
    let direct_vis = 1.0 - 0.56 * self_shadow;

    let forward_sun = max(-local_sun.z, 0.0);
    let silver_lining = (0.50 * thin_scatter + 0.50 * smoothstep(0.55, 0.98, height_norm) * (1.0 - 0.65 * occ_away))
        * (0.22 + 0.78 * forward_sun);

    let light = clamp(
        multi_scatter + top_boost - bottom_shade + (0.76 * face_dir + 0.34 * silver_lining) * direct_vis,
        0.0,
        1.0,
    );

    let raw_color = cloud_palette(light, sky.light.z);
    // Continuous physical distance aerial perspective from 4.5 km out to 92 km:
    // shaded bases assimilate into atmospheric blue slightly faster than bright sunlit crowns.
    let haze = clamp(sky.layers.x, 0.0, 1.5);
    let shadow_fog = clamp(0.20 + 0.78 * fog_factor + 0.16 * thin_scatter, 0.0, 0.96);
    let lit_fog = clamp(0.03 + 0.80 * fog_factor, 0.0, 0.93);
    let air_amount = clamp(
        haze * mix(shadow_fog, lit_fog, smoothstep(0.12, 0.86, light)),
        0.0,
        0.95,
    );
    let color = mix(raw_color, haze_sky, air_amount);
    return vec4<f32>(color, alpha);
}

// Painter's Algorithm back-to-front quad splat into the equirectangular band:
// outputs premultiplied `[color * alpha, alpha]` for hardware alpha blending.
@fragment
fn fs_band_splat(in: SplatVertexOut) -> @location(0) vec4<f32> {
    let band_bottom = sky.projection.x;
    let band_top = sky.projection.y;
    let band_span = max(band_top - band_bottom, 0.5);

    let u = fract(in.position.x / max(sky.metrics.x, 1.0));
    let v = in.position.y / max(sky.metrics.y, 1.0);
    let azimuth_rad = (u * 360.0 - 180.0) * DEG_TO_RAD;
    let elevation_deg = band_top - v * band_span;
    let elevation_rad = elevation_deg * DEG_TO_RAD;

    let direction = vec3<f32>(
        sin(azimuth_rad) * cos(elevation_rad),
        sin(elevation_rad),
        -cos(azimuth_rad) * cos(elevation_rad),
    );
    let air_dir = normalize(vec3<f32>(direction.x, max(direction.y, 0.015), direction.z));
    let haze_sky = sky_color(air_dir);

    let east = vec3<f32>(cos(azimuth_rad), 0.0, sin(azimuth_rad));
    let north_up = cross(east, direction);
    let sun = vec3<f32>(
        sin(sky.light.x) * cos(sky.light.y),
        sin(sky.light.y),
        -cos(sky.light.x) * cos(sky.light.y),
    );
    let local_sun = vec3<f32>(dot(sun, east), dot(sun, north_up), -dot(sun, direction));

    let dist_km = in.atlas_and_dist.w;
    // Exponential atmospheric optical depth over 4.5..92 km.
    let fog_factor = 1.0 - exp(-max(dist_km - 2.0, 0.0) / 30.0);

    let sample = shade_atlas_tile(
        in.atlas_and_dist.x,
        in.atlas_and_dist.y,
        in.atlas_and_dist.z,
        in.local_uv,
        local_sun,
        haze_sky,
        fog_factor,
    );
    if (sample.a <= 0.001) {
        discard;
    }

    let far_fade = 1.0 - smoothstep(70.0, 92.0, dist_km) * 0.65;
    let bottom_fade = smoothstep(band_bottom, band_bottom + 0.30, elevation_deg);
    let top_fade = 1.0 - smoothstep(band_top - 0.45, band_top, elevation_deg);
    let final_alpha = sample.a * far_fade * bottom_fade * top_fade;
    return vec4<f32>(sample.rgb * final_alpha, final_alpha);
}

// Runtime O(1) sky dome lookup: samples ONLY the single active `band_display` buffer (zero crossfade blur).
@fragment
fn fs_sky(input: FullscreenOut) -> @location(0) vec4<f32> {
    let direction = normalize(
        sky.forward.xyz
            + sky.right.xyz * (input.ndc.x * sky.view.x * sky.view.y)
            + sky.up.xyz * (input.ndc.y * sky.view.x),
    );
    let bg_sky = sky_color(direction);
    let sea = sea_color(direction, bg_sky);
    let above_horizon = smoothstep(-0.0009, 0.0009, direction.y);
    let backdrop = mix(sea, bg_sky, above_horizon);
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

@fragment
fn fs_atlas_inspect(input: FullscreenOut) -> @location(0) vec4<f32> {
    let screen_uv = vec2<f32>(input.ndc.x * 0.5 + 0.5, 0.5 - input.ndc.y * 0.5);
    let cols = ELEVATION_VIEWS;
    let rows = sky.metrics.z;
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
    let quarter = max(floor(sky.metrics.w * 0.25), 1.0);
    let half_quarter = floor(quarter * 0.5);
    let az_idx = floor((proto_idx * quarter + half_quarter) % sky.metrics.w);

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
        0.06,
    );
    var color = sample.rgb * sample.a + backdrop * (1.0 - sample.a);
    color = clamp(color * sky.light.w, vec3<f32>(0.0), vec3<f32>(1.0));
    return vec4<f32>(color, 1.0);
}
