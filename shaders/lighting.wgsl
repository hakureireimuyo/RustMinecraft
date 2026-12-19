struct Globals {
    view_proj: mat4x4<f32>,
    camera_pos_far: vec4<f32>,
    camera_anchor: vec4<i32>,
    snapshot_face_camera: vec4<f32>,
    weather: vec4<f32>,
    moisture_map: vec4<f32>,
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
};

@group(0) @binding(0) var<uniform> globals: Globals;
@group(0) @binding(1) var moisture_texture: texture_2d<f32>;
@group(0) @binding(2) var moisture_sampler: sampler;

@group(3) @binding(0) var shadow_map: texture_depth_2d_array;
@group(3) @binding(1) var shadow_sampler: sampler_comparison;

// 颜色与强度由 CPU 的太阳高度角调色板给出（见 src/render/sky.rs）。
const GROUND_BOUNCE: vec3<f32> = vec3<f32>(0.25, 0.20, 0.155);
const MOON_LIGHT: vec3<f32> = vec3<f32>(0.20, 0.30, 0.58);

fn ambient_light(n: vec3<f32>, visibility: f32) -> vec3<f32> {
    // 侧壁能看到明亮的地平线。背阳一侧在晨昏时更多地受冷色天光影响。
    let facing = max(dot(n.xz, globals.sun.xz), 0.0);
    let horizon = mix(globals.horizon_color.rgb, globals.zenith_color.rgb,
        globals.sky_phase.y * (1.0 - facing) * 0.8);
    let sunlight = max(dot(n, globals.sun.xyz), 0.0) * visibility * globals.sky_params.w
        * (1.0 - globals.weather.z);
    let fill = mix(horizon, globals.zenith_color.rgb, 0.22);
    let fill_strength = 0.74 * globals.sky_light.w * (1.0 - sunlight) + globals.sky_phase.x;
    let sky = globals.sky_light.rgb + fill * fill_strength;
    let sky_weight = 0.5 + 0.5 * n.y + 0.24 * (1.0 - abs(n.y));
    let ground = mix(globals.sky_light.rgb * 0.32, GROUND_BOUNCE * globals.sky_light.w,
        globals.sky_params.w);
    return mix(ground, sky, sky_weight);
}

fn sun_color() -> vec3<f32> {
    return globals.sun_light.rgb;
}

fn direct_light(n: vec3<f32>) -> vec3<f32> {
    let ndl = dot(n, globals.sun.xyz);
    return sun_color() * (globals.sun_light.w * max(ndl, 0.0))
        + MOON_LIGHT * (0.14 * (1.0 - globals.sky_params.w) * max(-ndl, 0.0));
}

// 经典模式直接输出到屏幕，控制日照曝光并保留夜间可见度。
fn classic_light(sky: vec3<f32>, sun: vec3<f32>, ao: f32) -> vec3<f32> {
    let night = vec3<f32>(0.055, 0.075, 0.10) * globals.sky_phase.x;
    return (sky * 0.94 + night) * ao + sun * 0.57;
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
    let radius = texel * 0.75;
    let ndotl = max(dot(normal, globals.sun.xyz), 0.0);
    let depth_bias = 0.00012 + (1.0 - ndotl) * 0.00012;
    let depth = p.z - depth_bias;
    let visible =
        textureSampleCompareLevel(shadow_map, shadow_sampler, uv + vec2<f32>(-radius.x, -radius.y), layer, depth)
        + textureSampleCompareLevel(shadow_map, shadow_sampler, uv + vec2<f32>( radius.x, -radius.y), layer, depth)
        + textureSampleCompareLevel(shadow_map, shadow_sampler, uv + vec2<f32>(-radius.x,  radius.y), layer, depth)
        + textureSampleCompareLevel(shadow_map, shadow_sampler, uv + vec2<f32>( radius.x,  radius.y), layer, depth);
    let filtered = visible * 0.25;
    return mix(filtered, 1.0, smoothstep(0.82, 1.0, edge));
}

// 天空背景和远景共用同一方向的散射色；日落时主要向太阳一侧染暖。
fn air_color(ray: vec3<f32>) -> vec3<f32> {
    let alignment = clamp(dot(ray, globals.sun.xyz), 0.0, 1.0);
    let twilight = globals.sky_phase.y;
    let cool_horizon = globals.zenith_color.rgb * 0.7 + globals.sky_light.rgb * 0.65;
    let horizon = mix(globals.horizon_color.rgb, cool_horizon,
        twilight * (1.0 - alignment * alignment) * 0.72);
    let sky = mix(horizon, globals.zenith_color.rgb, smoothstep(-0.08, 0.72, ray.y));
    let glow = pow(alignment, 48.0) * globals.sky_params.w * 0.22;
    return sky + vec3<f32>(1.0, 0.48, 0.20) * glow;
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
const CLOUD_HEIGHT: f32 = 680.0;
const CLOUD_BOTTOM: f32 = CLOUD_HEIGHT - 110.0;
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
    return mix(vec4<f32>(mist, 0.0), base, exp(-depth * 0.013 * globals.weather.x));
}

// 气候固定在地表上，云的细节随风移动。
fn cloud_moisture(local: vec2<f32>) -> f32 {
    let uv = (local - globals.moisture_map.xy) * globals.moisture_map.z + 0.5;
    return textureSampleLevel(moisture_texture, moisture_sampler, uv, 0.0).r;
}

fn cloud_density(uv: vec2<f32>, moisture: f32) -> f32 {
    let weather = cloud_noise(uv, 4.0);
    let broad = cloud_noise(uv, 20.0);
    let detail = cloud_noise(uv, 96.0);
    let coverage = globals.weather.y + 0.32 * (moisture - 0.55);
    return weather * 0.20 + broad * 0.55 + detail * 0.25 + coverage;
}

fn cloud_shadow(world: vec3<f32>) -> f32 {
    let height = CLOUD_HEIGHT - (f32(globals.camera_anchor.y) + world.y);
    let sun = globals.sun.xyz;
    if height <= 0.0 || sun.y <= 0.035 || globals.fog.w >= 1.0 {
        return 1.0;
    }
    let hit = world.xz + sun.xz * (height / sun.y);
    let strength = smoothstep(0.035, 0.18, sun.y) * smoothstep(0.0, 30.0, height);
    let moisture = cloud_moisture(hit);
    let shade = smoothstep(0.45, 0.70, cloud_density(wind_uv(hit), moisture));
    return 1.0 - 0.54 * strength * shade * smoothstep(0.06, 0.56, moisture);
}

fn cloud_color(ray: vec3<f32>, light: f32) -> vec3<f32> {
    let day = globals.sky_params.w;
    let facing = max(dot(ray, globals.sun.xyz), 0.0);
    let low_sun = 1.0 - smoothstep(0.0, 0.38, abs(globals.sun.y));
    let warmth = low_sun * (0.46 + 0.54 * facing) * (1.0 - globals.weather.z);
    let gold = mix(vec3<f32>(1.48, 0.76, 0.61), vec3<f32>(1.65, 0.48, 0.19), globals.weather.w);
    let bright = mix(vec3<f32>(1.26, 1.29, 1.34), gold, warmth);
    let shade = mix(vec3<f32>(0.24, 0.32, 0.46), vec3<f32>(0.27, 0.115, 0.24), low_sun);
    let lit = mix(shade, bright, light) * (1.0 - 0.54 * globals.weather.z);
    return mix(vec3<f32>(0.012, 0.019, 0.048) * (0.6 + light), lit, day);
}

// 两层高云：宽弧形卷云与受风切变拉长的羽状细丝。
fn high_clouds(base: vec4<f32>, ray: vec3<f32>, dist: f32) -> vec4<f32> {
    let camera = globals.camera_pos_far.xyz;
    let y = f32(globals.camera_anchor.y) + camera.y;
    if abs(ray.y) < 0.001 { return base; }
    var color = base;
    for (var i = 0; i < 2; i++) {
        let altitude = select(1560.0, 1190.0, (i == 1) != (ray.y < 0.0));
        let travel = (altitude - y) / ray.y;
        if travel <= 0.0 || travel >= dist { continue; }
        let position = camera.xz + ray.xz * travel;
        let moisture = cloud_moisture(position);
        let uv = wind_uv(position);
        let bend = cloud_noise(uv, 8.0) - 0.5;
        let veil = cloud_noise(uv + 0.24, 13.0);
        let warp = bend * 0.045 + 0.008 * cloud_noise(uv, 33.0) + 0.002 * cloud_noise(uv, 110.0);
        let curved = vec2<f32>(uv.x + uv.y, uv.y - uv.x + warp);
        let streak = cloud_noise(curved * vec2<f32>(1.0, 4.0), 18.0);
        let feather = cloud_noise(vec2<f32>(curved.x + curved.y, curved.y * 9.0), 29.0);
        let density = select(streak, feather * 0.65 + streak * 0.35, altitude < 1300.0);
        let strands = cloud_noise(curved * vec2<f32>(2.0, 10.0), 24.0);
        let alpha = smoothstep(0.42, 0.85, density + 0.22 * (strands - 0.5)) * smoothstep(0.26, 0.76, veil)
            * (1.0 - smoothstep(2400.0, 6000.0, travel))
            * smoothstep(0.0, 50.0, dist - travel)
            * smoothstep(0.0, 60.0, abs(altitude - y));
        color = mix(color, vec4<f32>(cloud_color(ray, 0.92), 0.0), alpha * mix(0.08, 0.56, moisture));
    }
    return color;
}

// 三维云体密度随高度收窄，沿光线积累消光，迎光侧额外采样一次遮挡。
fn cumulus(uv: vec2<f32>, h: f32, moisture: f32) -> f32 {
    let coverage = cloud_density(uv + vec2<f32>(h * 0.006, 0.0), moisture);
    let slice = h * 4.0;
    let offset = vec2<f32>(0.17, 0.31);
    let lower = uv + floor(slice) * offset;
    let erosion = mix(cloud_noise(lower, 175.0), cloud_noise(lower + offset, 175.0),
        smoothstep(0.0, 1.0, fract(slice)));
    let profile = smoothstep(0.0, 0.18, h) * (1.0 - smoothstep(0.32, 1.0, h));
    let detail = cloud_noise(uv + h * 0.012, 490.0);
    let shape = coverage + 0.19 * (erosion - 0.5) + 0.085 * (detail - 0.5);
    return smoothstep(0.46, 0.63, shape - 0.36 * (1.0 - profile)) * profile;
}

fn overlay_clouds(base: vec4<f32>, ray: vec3<f32>, dist: f32) -> vec4<f32> {
    let camera = globals.camera_pos_far.xyz;
    let bottom = CLOUD_BOTTOM;
    let span = layer_range(ray.y, min(4800.0, dist), bottom, bottom + 400.0);
    var color = base;
    if ray.y > 0.0 { color = high_clouds(color, ray, dist); }
    if span.y > span.x {
        let steps = clamp((span.y - span.x) / 42.0, 12.0, 48.0);
        let stride = (span.y - span.x) / steps;
        var trans = 1.0;
        var scatter = vec4<f32>(0.0);
        let sun = globals.sun.xyz;
        let rim = pow(max(dot(ray, sun), 0.0), 12.0);
        for (var i = 0; f32(i) < steps; i++) {
            let segment = min(1.0, steps - f32(i)) * stride;
            let travel = span.x + f32(i) * stride + 0.5 * segment;
            let p = camera + ray * travel;
            let moisture = cloud_moisture(p.xz);
            let thickness = mix(64.0, 400.0, moisture);
            let h = (f32(globals.camera_anchor.y) + p.y - bottom) / thickness;
            if h >= 1.0 || moisture < 0.06 { continue; }
            let uv = wind_uv(p.xz);
            let density = cumulus(uv, h, moisture) * smoothstep(0.06, 0.56, moisture);
            if density < 0.001 { continue; }
            let cover = cumulus(uv + sun.xz * (70.0 / CLOUD_PERIOD), h + sun.y * (70.0 / thickness), moisture);
            let light = clamp(0.69 + 0.42 * h - 0.75 * cover + rim * (1.0 - density), 0.0, 1.0);
            let fade = 1.0 - smoothstep(950.0, 4800.0, travel);
            let alpha = 1.0 - exp(-0.017 * segment * density * fade);
            scatter += trans * alpha * mix(base, vec4<f32>(cloud_color(ray, light), 0.0), fade);
            trans *= 1.0 - alpha;
            if trans < 0.015 { break; }
        }
        color = scatter + color * trans;
    }
    if ray.y < 0.0 { color = high_clouds(color, ray, dist); }
    return color;
}
