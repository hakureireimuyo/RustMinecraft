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
    shadow_depth: vec4<f32>,
    shadow_texel: vec4<f32>,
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
    let transmission = exp(-depth * 0.013 * globals.weather.x);
    let opacity = 1.0 - transmission;
    // 预乘合成：雾遮住身后的云，同时保留已有云层剩余的透射率。
    return vec4<f32>(base.rgb * transmission + mist * opacity,
        base.a * transmission + opacity);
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
    // 低太阳高度角时，贴着地平线的光线要走很远才碰到云底。截到 4.8 km
    // 会在云层之前停止步进，日轮就永远不会被晨昏云遮住。
    let span = layer_range(ray.y, min(12000.0, dist), bottom, bottom + 400.0);
    var color = base;
    if ray.y > 0.0 { color = high_clouds(color, ray, dist); }
    if span.y > span.x {
        let steps = clamp((span.y - span.x) / 42.0, 12.0, 48.0);
        let stride = (span.y - span.x) / steps;
        var trans = 1.0;
        var scatter = vec3<f32>(0.0);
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
            let fade = 1.0 - smoothstep(8000.0, 12000.0, travel);
            // 预乘输出只累计散射光和不透明度。旧写法把 alpha 也混进颜色累加器，
            // 远处 fade < 1 时多出的 alpha 会抬高总透射率，云反而越远越透明。
            let opacity = 1.0 - exp(-0.017 * segment * density * fade);
            scatter += trans * opacity * cloud_color(ray, light);
            trans *= 1.0 - opacity;
            if trans < 0.015 { break; }
        }
        color = vec4<f32>(scatter + color.rgb * trans, color.a * trans);
    }
    if ray.y < 0.0 { color = high_clouds(color, ray, dist); }
    return color;
}
