struct Globals {
    view_proj: mat4x4<f32>,
    camera_pos_far: vec4<f32>,
    camera_anchor: vec4<i32>,
    snapshot_face_camera: vec4<f32>,
    weather: vec4<f32>,
    cloud_layers: array<vec4<f32>, 3>,
    sky_light: vec4<f32>,
    sun_light: vec4<f32>,
    horizon_color: vec4<f32>,
    zenith_color: vec4<f32>,
    light_view_proj: array<mat4x4<f32>, 3>,
    sun: vec4<f32>,
    inv_view_proj: mat4x4<f32>,
    sky_params: vec4<f32>,
    sky_phase: vec4<f32>,
    fog: vec4<f32>,
    shadow_splits: vec4<f32>,
    material_flags: vec4<u32>,
    terrain_seed: vec4<u32>,
    shadow_depth: vec4<f32>,
    shadow_texel: vec4<f32>,
};

@group(0) @binding(0) var<uniform> globals: Globals;
@group(3) @binding(0) var shadow_map: texture_depth_2d_array;
@group(3) @binding(1) var shadow_sampler: sampler_comparison;

// 颜色与强度由 CPU 的太阳高度角调色板给出（见 src/render/sky.rs）。
const GROUND_BOUNCE: vec3<f32> = vec3<f32>(0.25, 0.20, 0.155);
const MOON_LIGHT: vec3<f32> = vec3<f32>(0.20, 0.30, 0.58);

fn ambient_light(n: vec3<f32>, visibility: f32) -> vec3<f32> {
    // 天空补光独立于直射光是否到达：受光面不会因为照到太阳就被扣掉环境光，
    // 否则阴影面反而比受光面拿到更多补光，直接把投影对比度抹平。
    let facing = max(dot(n.xz, globals.sun.xz), 0.0);
    let horizon = mix(globals.horizon_color.rgb, globals.zenith_color.rgb,
        globals.sky_phase.y * (1.0 - facing) * 0.8);
    let fill = mix(horizon, globals.zenith_color.rgb, 0.22);
    let fill_strength = 0.38 * globals.sky_light.w + globals.sky_phase.x;
    let sky = globals.sky_light.rgb + fill * fill_strength;
    let sky_weight = 0.5 + 0.5 * n.y + 0.24 * (1.0 - abs(n.y));
    let ground = mix(globals.sky_light.rgb * 0.32, GROUND_BOUNCE * globals.sky_light.w,
        globals.sky_params.w);
    // 阴影里只剩天光和地面反弹；压低这一部分，才能让投影轮廓在强烈直射光下读得出来。
    // visibility 同时包含地形级联阴影和云影，因此两者会一起变深。
    return mix(ground, sky, sky_weight) * mix(0.48, 1.0, visibility);
}

fn sun_color() -> vec3<f32> {
    return globals.sun_light.rgb;
}

fn direct_light(n: vec3<f32>) -> vec3<f32> {
    let ndl = dot(n, globals.sun.xyz);
    return sun_color() * (globals.sun_light.w * max(ndl, 0.0))
        + MOON_LIGHT * (0.14 * (1.0 - globals.sky_params.w) * max(-ndl, 0.0));
}

// 经典模式只随昼夜改变亮度，保留材质原色。
fn classic_brightness() -> f32 {
    return mix(0.36, 1.0, globals.sky_params.w);
}

fn haze_color(color: vec3<f32>) -> vec3<f32> {
    let gray = dot(globals.horizon_color.rgb, vec3<f32>(0.21, 0.72, 0.07));
    let storm = globals.sky_phase.w;
    let mist = mix(globals.horizon_color.rgb, vec3<f32>(gray), 0.78) * (1.0 - 0.47 * storm);
    return mix(color, mist, globals.fog.w);
}

fn sun_visibility(world: vec3<f32>, normal: vec3<f32>, dist: f32) -> f32 {
    let cloud = cloud_shadow(world);
    return cloud * terrain_visibility(world, normal, dist);
}

fn terrain_visibility(world: vec3<f32>, normal: vec3<f32>, dist: f32) -> f32 {
    if globals.sun.w == 0.0 || dot(normal, globals.sun.xyz) <= 0.0 {
        return 1.0;
    }
    let s0 = globals.shadow_splits.x;
    let s1 = globals.shadow_splits.y;
    let band = max(globals.shadow_splits.w, 0.001);
    if dist <= s0 - band {
        return cascade_visibility(world, normal, 0);
    }
    if dist <= s0 + band {
        let t = smoothstep(s0 - band, s0 + band, dist);
        return mix(cascade_visibility(world, normal, 0), cascade_visibility(world, normal, 1), t);
    }
    if dist <= s1 - band {
        return cascade_visibility(world, normal, 1);
    }
    if dist <= s1 + band {
        let t = smoothstep(s1 - band, s1 + band, dist);
        return mix(cascade_visibility(world, normal, 1), cascade_visibility(world, normal, 2), t);
    }
    // 最远一级在地形边缘淡出，避免「突然没有影子」的硬边。
    let far = cascade_visibility(world, normal, 2);
    return mix(far, 1.0, smoothstep(globals.shadow_splits.z * 0.82, globals.shadow_splits.z, dist));
}

fn cascade_visibility(world: vec3<f32>, normal: vec3<f32>, layer: i32) -> f32 {
    let p = (globals.light_view_proj[layer] * vec4<f32>(world + normal * 0.12, 1.0)).xyz;
    let edge = max(abs(p.x), abs(p.y));
    if edge >= 1.0 || p.z <= 0.0 || p.z >= 1.0 {
        return 1.0;
    }
    let uv = p.xy * vec2<f32>(0.5, -0.5) + vec2<f32>(0.5);
    let texel = 1.0 / vec2<f32>(textureDimensions(shadow_map));
    // 硬件双线性比较已提供抗锯齿；四点偏移取半纹素，保留干净的软边，
    // 不再扩大成一大片半影。远处级联的柔和程度由世界纹素宽度自然决定。
    let radius = texel * 0.5;
    let ndotl = max(dot(normal, globals.sun.xyz), 0.0);
    // 低角度日出时深度图要容纳数公里的投影光线，固定归一化偏移会膨胀成几个方块，
    // 让墙脚和树根附近的影子与物体分离。这里按该级的世界纹素宽度计算偏移，
    // 再除以实际深度跨度换成比较值；扩大深度范围不会再改变阴影的接合位置。
    let world_bias = globals.shadow_texel[layer]
        * (0.45 + 0.55 * (1.0 - ndotl));
    let depth = p.z - world_bias / max(globals.shadow_depth[layer], 1.0);
    let visible =
        textureSampleCompareLevel(shadow_map, shadow_sampler, uv + vec2<f32>(-radius.x, -radius.y), layer, depth)
        + textureSampleCompareLevel(shadow_map, shadow_sampler, uv + vec2<f32>( radius.x, -radius.y), layer, depth)
        + textureSampleCompareLevel(shadow_map, shadow_sampler, uv + vec2<f32>(-radius.x,  radius.y), layer, depth)
        + textureSampleCompareLevel(shadow_map, shadow_sampler, uv + vec2<f32>( radius.x,  radius.y), layer, depth);
    let filtered = visible * 0.25;
    return mix(filtered, 1.0, smoothstep(0.82, 1.0, edge));
}

// 天空背景和远景共用同一方向的散射色。晨昏时暖色只沿太阳方位铺在地平线，
// 背阳一侧保留深蓝；太阳落到地平线下以后仍按方位角计算霞光，而不是等日面可见才开始染色。
fn air_color(ray: vec3<f32>) -> vec3<f32> {
    let twilight = clamp(globals.sky_phase.y, 0.0, 1.0);
    let solar_flat = globals.sun.xz / max(length(globals.sun.xz), 0.0001);
    let ray_flat = ray.xz / max(length(ray.xz), 0.0001);
    let toward = max(dot(ray_flat, solar_flat), 0.0);
    let above_horizon = max(ray.y, 0.0);

    // separation 在白天为 0，整圈地平线共用白天配色；晨昏和夜间才把背阳侧压成冷蓝。
    let separation = smoothstep(0.015, 0.24, twilight);
    let warm_side = pow(toward, 2.6);
    let cool_horizon = globals.zenith_color.rgb * 1.55 + globals.sky_light.rgb * 0.22;
    let horizon = mix(globals.horizon_color.rgb, cool_horizon,
        separation * (1.0 - warm_side));
    let sky = mix(horizon, globals.zenith_color.rgb, smoothstep(-0.035, 0.56, ray.y));

    // 两层色散：宽的红橙霞光托住整个太阳方位，窄的金色光带贴着地平线。
    let low_band = exp(-above_horizon * 6.2);
    let red_glow = pow(toward, 3.0) * low_band;
    let gold_glow = pow(toward, 14.0) * exp(-above_horizon * 10.0);
    let dawn = twilight * (1.0 - smoothstep(0.10, 0.48, globals.sun.y));
    let glow = vec3<f32>(0.22, 0.045, 0.012) * red_glow
        + vec3<f32>(0.28, 0.135, 0.025) * gold_glow;
    return sky + glow * dawn;
}

fn atmosphere(color: vec3<f32>, world: vec3<f32>, dist: f32) -> vec3<f32> {
    let delta = world - globals.camera_pos_far.xyz;
    let ray = delta / max(dist, 0.0001);
    // 每格一米。沿视线积分指数密度，从较低端起算，避免高空俯视时指数溢出。
    let lower = f32(globals.camera_anchor.y) + min(world.y, globals.camera_pos_far.y);
    let density = exp((100.0 - max(lower, -500.0)) / 900.0);
    let span = abs(delta.y) / 900.0;
    var mean = 1.0 - 0.5 * span;
    if span > 0.001 {
        mean = (1.0 - exp(-span)) / span;
    }
    let optical_depth = globals.fog.z * dist * mix(density * mean, 1.0, globals.fog.w);
    let edge = smoothstep(globals.fog.x, globals.fog.y, dist);
    let transmission = exp(-optical_depth) * (1.0 - edge);
    if globals.fog.w >= 1.0 {
        return mix(haze_color(globals.horizon_color.rgb), color, transmission);
    }
    let air = haze_color(air_color(ray));
    return mix(air, color, transmission);
}

fn hash21(p: vec2<f32>) -> f32 {
    var p3 = fract(vec3<f32>(p.x, p.y, p.x) * vec3<f32>(0.1031, 0.1030, 0.0973));
    p3 += vec3<f32>(dot(p3, p3.yzx + vec3<f32>(33.33)));
    return fract((p3.x + p3.y) * p3.z);
}

fn value_noise(p: vec2<f32>) -> f32 {
    let cell = floor(p);
    var local = fract(p);
    local = local * local * (3.0 - 2.0 * local);
    let a = hash21(cell);
    let b = hash21(cell + vec2<f32>(1.0, 0.0));
    let c = hash21(cell + vec2<f32>(0.0, 1.0));
    let d = hash21(cell + vec2<f32>(1.0, 1.0));
    return mix(mix(a, b, local.x), mix(c, d, local.x), local.y);
}

// 风沿 X 轴每天移动一个周期。先在整数锚点处取模，保持远离原点时的精度。
const CLOUD_PERIOD: f32 = 16384.0;

fn cloud_noise(uv: vec2<f32>, cells: f32) -> f32 {
    let p = uv * cells;
    let low = floor(p);
    let a = low - floor(low / cells) * cells;
    let b = (a + 1.0) % vec2<f32>(cells);
    let f = smoothstep(vec2<f32>(0.0), vec2<f32>(1.0), fract(p));
    return mix(
        mix(hash21(a), hash21(vec2<f32>(b.x, a.y)), f.x),
        mix(hash21(vec2<f32>(a.x, b.y)), hash21(b), f.x), f.y);
}

fn wind_uv(local: vec2<f32>) -> vec2<f32> {
    let anchor = globals.camera_anchor.xz & vec2<i32>(i32(CLOUD_PERIOD) - 1);
    return (vec2<f32>(anchor) + local) / CLOUD_PERIOD - vec2<f32>(globals.sky_phase.z, 0.0);
}

// 限制采样区间，避免俯视时跨过薄雾层，也支持相机位于云中。
fn layer_range(ray_y: f32, dist: f32, low: f32, high: f32) -> vec2<f32> {
    let y = f32(globals.camera_anchor.y) + globals.camera_pos_far.y;
    let dy = select(ray_y, 0.00001, abs(ray_y) < 0.00001);
    let a = (low - y) / dy;
    let b = (high - y) / dy;
    return vec2<f32>(max(0.0, min(a, b)), min(dist, max(a, b)));
}

fn valley_fog(base: vec4<f32>, ray: vec3<f32>, dist: f32) -> vec4<f32> {
    if globals.weather.x <= 0.0 { return base; }
    let valley = f32(globals.camera_anchor.w);
    let span = layer_range(ray.y, min(dist, 1800.0), valley - 12.0, valley + 142.0);
    if span.y <= span.x { return base; }
    let camera = globals.camera_pos_far.xyz;
    let steps = clamp((span.y - span.x) / 75.0, 2.0, 10.0);
    let stride = (span.y - span.x) / steps;
    var depth = 0.0;
    for (var i = 0; f32(i) < steps; i++) {
        let segment = min(1.0, steps - f32(i)) * stride;
        let p = camera + ray * (span.x + f32(i) * stride + 0.5 * segment);
        let uv = wind_uv(p.xz);
        let bank = cloud_noise(uv, 38.0);
        let wisp = cloud_noise(uv + vec2<f32>(0.0, globals.sky_phase.z), 110.0);
        let y = f32(globals.camera_anchor.y) + p.y - valley;
        let ceiling = 16.0 + 103.0 * bank + 22.0 * wisp;
        let layer = smoothstep(-12.0, 7.0, y) * (1.0 - smoothstep(ceiling - 32.0, ceiling, y));
        depth += segment * layer * smoothstep(0.32, 0.72, bank * 0.7 + wisp * 0.3);
    }
    let mist = globals.horizon_color.rgb * 0.68 + globals.sky_light.rgb * 0.55;
    let transmission = exp(-depth * 0.013 * globals.weather.x);
    let opacity = 1.0 - transmission;
    // 预乘散射色 + 剩余透射率：雾既遮住身后的云，也让背景按同样的透射率变淡。
    return vec4<f32>(base.rgb * transmission + mist * opacity, base.a * transmission);
}


// ---------------- 方块云 ----------------
// 三层云底由 CPU 按温湿度、降水、季节和锋面生成。每层都是 MC 风格的平面方块云：
// 只和视线求交一次，云格占据的世界空间 XZ 单元决定是否有云，不再做体积步进。
const CLOUD_CELL_PERIOD: i32 = 480;

struct CloudLighting {
    sun_tint: vec3<f32>,
    facing: f32,
    gate: f32,
}

fn cloud_lighting(ray: vec3<f32>) -> CloudLighting {
    let low_sun = 1.0 - smoothstep(0.04, 0.44, globals.sun.y);
    let ray_flat = ray.xz / max(length(ray.xz), 0.0001);
    let sun_flat = globals.sun.xz / max(length(globals.sun.xz), 0.0001);
    let azimuth = max(dot(ray_flat, sun_flat), 0.0);
    let elevation_fade = exp(-max(ray.y, 0.0) * 1.85);
    let directional = mix(max(dot(ray, globals.sun.xyz), 0.0), azimuth * elevation_fade,
        low_sun * smoothstep(0.10, 0.42, length(globals.sun.xz)));

    let red = vec3<f32>(0.95, 0.065, 0.006);
    let orange = vec3<f32>(1.50, 0.23, 0.006);
    let yellow = vec3<f32>(1.55, 1.18, 0.006);
    let warm = mix(mix(red, orange, smoothstep(0.0, 0.48, directional)), yellow,
        smoothstep(0.54, 0.92, directional));
    let dawn_gate = smoothstep(0.015, 0.38, directional);
    let sun_tint = mix(vec3<f32>(1.26, 1.29, 1.34), warm * dawn_gate, low_sun);
    return CloudLighting(sun_tint, directional, mix(1.0, dawn_gate, low_sun));
}

// 云层越高越早接住地平线下的阳光：低层仍留在深蓝暗部，高层先染上红金色。
fn cloud_sunlight(height: f32) -> f32 {
    let rise = 0.025 - 0.205 * height;
    return smoothstep(rise, rise + 0.12, globals.sun.y);
}

fn cloud_color(lighting: CloudLighting, light: f32, height: f32) -> vec3<f32> {
    let altitude = clamp(height, 0.0, 1.0);
    let daylight = smoothstep(0.045, 0.44, globals.sun.y);
    let dawn_level = mix(0.16, 1.0, smoothstep(-0.24, -0.045, globals.sun.y));
    let high_side = smoothstep(0.02, 0.90, altitude);
    let away = mix(0.25, 1.0, smoothstep(0.0, 0.55, lighting.facing));
    let dawn_ambient = mix(vec3<f32>(0.018, 0.038, 0.105),
        vec3<f32>(0.095, 0.185, 0.40), high_side) * dawn_level * away;
    let sky_fill = vec3<f32>(0.025, 0.050, 0.110) * lighting.facing * dawn_level
        * mix(0.35, 1.0, high_side);
    let day_ambient = mix(vec3<f32>(0.24, 0.32, 0.46),
        vec3<f32>(0.44, 0.52, 0.68), high_side);
    let ambient = mix(dawn_ambient + sky_fill, day_ambient, daylight)
        * (1.0 - 0.24 * globals.weather.z);
    let direct = clamp(light, 0.0, 1.0) * cloud_sunlight(height);
    let visible_direct = direct * lighting.gate * (1.0 - 0.48 * globals.weather.z);
    let ambient_weight = max(1.0 - 1.18 * visible_direct, 0.06);
    return ambient * ambient_weight + lighting.sun_tint * visible_direct;
}

fn cloud_cell_size(layer: i32) -> f32 {
    if layer == 0 { return 10.0; }
    if layer == 1 { return 12.0; }
    return 16.0;
}

fn cloud_seed(layer: i32) -> vec2<f32> {
    let index = f32(layer);
    return vec2<f32>(17.3 + index * 41.7, 9.4 + index * 23.9);
}

// 把世界坐标量化到固定大小的云格。风让整张格网按整数格向东移动，并在周期边界无缝回绕。
fn cloud_cell(world_xz: vec2<f32>, layer: i32) -> vec2<i32> {
    let size = cloud_cell_size(layer);
    let raw = vec2<i32>(floor(world_xz / size));
    let drift = i32(floor(globals.sky_phase.z * f32(CLOUD_CELL_PERIOD)));
    let x = (raw.x + drift) % CLOUD_CELL_PERIOD;
    let z = raw.y % CLOUD_CELL_PERIOD;
    return vec2<i32>(select(x, x + CLOUD_CELL_PERIOD, x < 0),
        select(z, z + CLOUD_CELL_PERIOD, z < 0));
}

fn cloud_lattice(cell: vec2<i32>, cells: i32, seed: vec2<f32>) -> f32 {
    let wrapped = vec2<f32>(f32(cell.x % cells), f32(cell.y % cells));
    return hash21(wrapped + seed);
}

// 周期值噪声在云格中心取值，等值线再量化到整格：云团因此由完整的方块拼成。
fn cloud_periodic_noise(cell: vec2<i32>, cells: i32, seed: vec2<f32>) -> f32 {
    let p = vec2<f32>(cell) * (f32(cells) / f32(CLOUD_CELL_PERIOD));
    let low = vec2<i32>(floor(p));
    var local = fract(p);
    local = local * local * (vec2<f32>(3.0) - 2.0 * local);
    let a = cloud_lattice(low, cells, seed);
    let b = cloud_lattice(low + vec2<i32>(1, 0), cells, seed);
    let c = cloud_lattice(low + vec2<i32>(0, 1), cells, seed);
    let d = cloud_lattice(low + vec2<i32>(1, 1), cells, seed);
    return mix(mix(a, b, local.x), mix(c, d, local.x), local.y);
}

fn cloud_occupied(world_xz: vec2<f32>, layer: i32, coverage: f32) -> bool {
    if coverage <= 0.02 { return false; }
    let cell = cloud_cell(world_xz, layer);
    if layer == 1 {
        return mid_cloud_occupied(cell, coverage);
    }
    let seed = cloud_seed(layer);
    let broad = cloud_periodic_noise(cell, 32, seed);
    let detail = cloud_periodic_noise(cell, 64, seed + vec2<f32>(7.1, 3.7));
    let shape = broad * 0.68 + detail * 0.32;
    let threshold = mix(0.72, 0.32, clamp(coverage, 0.0, 1.0));
    return shape > threshold;
}

// C1：中层由彼此分离的云团组成。覆盖率控制候选格点上“生成云团”的概率，
// 而不是在一整张连续噪声面上挖洞；每个云团有独立的长宽与间隔。
fn mid_cloud_occupied(cell: vec2<i32>, coverage: f32) -> bool {
    let spacing = 16;
    let sites = CLOUD_CELL_PERIOD / spacing;
    let probability = pow(clamp(coverage, 0.0, 1.0), 0.85);
    let base = vec2<i32>(cell.x / spacing, cell.y / spacing);
    let center_cell = vec2<f32>(cell) + vec2<f32>(0.5);
    for (var oz = -1; oz <= 1; oz++) {
        for (var ox = -1; ox <= 1; ox++) {
            let raw = base + vec2<i32>(ox, oz);
            let wrapped = vec2<i32>(
                (raw.x + sites) % sites,
                (raw.y + sites) % sites);
            let seed = cloud_seed(1);
            let site = vec2<f32>(wrapped);
            if hash21(site + seed) > probability { continue; }
            let jitter = vec2<f32>(
                hash21(site + seed + vec2<f32>(37.1, 19.3)),
                hash21(site + seed + vec2<f32>(11.7, 53.9))) - vec2<f32>(0.5);
            let center = (vec2<f32>(raw) + vec2<f32>(0.5)) * f32(spacing) + jitter * 4.8;
            let extent = vec2<f32>(
                hash21(site + seed + vec2<f32>(71.3, 5.1)),
                hash21(site + seed + vec2<f32>(23.9, 89.7)));
            let half_size = vec2<f32>(3.0, 3.0) + extent * vec2<f32>(2.2, 2.5);
            let offset = abs(center_cell - center);
            if offset.x <= half_size.x && offset.y <= half_size.y {
                return true;
            }
        }
    }
    return false;
}

fn cloud_layer_height(layer: i32) -> f32 {
    if layer == 0 { return 0.22; }
    if layer == 1 { return 0.58; }
    return 1.20;
}

// 返回预乘散射色与剩余透射率。位于云下时命中云底，从云上俯视时命中云顶。
fn block_clouds(ray: vec3<f32>, dist: f32) -> vec4<f32> {
    let camera = globals.camera_pos_far.xyz;
    let anchor = vec3<f32>(f32(globals.camera_anchor.x), f32(globals.camera_anchor.y),
        f32(globals.camera_anchor.z));
    let camera_y = f32(globals.camera_anchor.y) + camera.y;
    let lighting = cloud_lighting(ray);
    var scatter = vec3<f32>(0.0);
    var trans = 1.0;
    for (var order = 0; order < 3; order++) {
        // 由近到远叠加：向上先遇到低层，向下先遇到高层。
        let layer = select(order, 2 - order, ray.y < 0.0);
        let deck = globals.cloud_layers[layer];
        let coverage = deck.y;
        if coverage <= 0.02 { continue; }
        let base = deck.x;
        let top = base + deck.z;
        var travel = -1.0;
        var top_hit = false;
        if ray.y > 0.0003 {
            travel = (base - camera_y) / ray.y;
        } else if ray.y < -0.0003 {
            travel = (top - camera_y) / ray.y;
            top_hit = true;
        } else if camera_y >= base && camera_y <= top {
            travel = 0.0;
        }
        if travel < 0.0 || travel >= dist { continue; }
        let position = camera + ray * travel;
        let world_xz = anchor.xz + position.xz;
        if !cloud_occupied(world_xz, layer, coverage) { continue; }
        let height = cloud_layer_height(layer);
        let face_light = select(0.84, 1.0, top_hit);
        let grain = 0.94 + 0.12 * hash21(vec2<f32>(cloud_cell(world_xz, layer)) + cloud_seed(layer));
        let color = cloud_color(lighting, face_light, height) * grain;
        let fade = 1.0 - smoothstep(12000.0, 20000.0, travel);
        let opacity = 0.90 * fade;
        scatter += trans * opacity * color;
        trans *= 1.0 - opacity;
        if trans < 0.02 { break; }
    }
    return vec4<f32>(scatter, trans);
}

// 方块云沿太阳方向投到地表：使用与渲染云格相同的周期格网、覆盖率与风相位。
fn cloud_shadow(world: vec3<f32>) -> f32 {
    let sun = globals.sun.xyz;
    if sun.y <= 0.035 || globals.fog.w >= 1.0 {
        return 1.0;
    }
    let anchor = vec3<f32>(f32(globals.camera_anchor.x), f32(globals.camera_anchor.y),
        f32(globals.camera_anchor.z));
    let world_y = f32(globals.camera_anchor.y) + world.y;
    var trans = 1.0;
    for (var layer = 0; layer < 3; layer++) {
        let deck = globals.cloud_layers[layer];
        if deck.y <= 0.02 { continue; }
        let height = deck.x - world_y;
        if height <= 0.0 { continue; }
        let travel = height / sun.y;
        if travel > 24000.0 { continue; }
        let world_xz = anchor.xz + world.xz + sun.xz * travel;
        if cloud_occupied(world_xz, layer, deck.y) {
            trans *= 0.30;
        }
    }
    let strength = smoothstep(0.035, 0.18, sun.y);
    return 1.0 - 0.76 * strength * (1.0 - trans);
}
