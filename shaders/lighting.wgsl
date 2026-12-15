struct Globals {
    view_proj: mat4x4<f32>,
    camera_pos_far: vec4<f32>,
    camera_anchor: vec4<i32>,
    snapshot_face_camera: vec4<f32>,
    sky_color: vec4<f32>,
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

@group(3) @binding(0) var shadow_map: texture_depth_2d_array;
@group(3) @binding(1) var shadow_sampler: sampler_comparison;

// 颜色与强度由 CPU 的太阳高度角调色板给出（见 src/render/sky.rs）。
const GROUND_BOUNCE: vec3<f32> = vec3<f32>(0.25, 0.20, 0.155);
const MOON_LIGHT: vec3<f32> = vec3<f32>(0.20, 0.30, 0.58);

fn ambient_light(n: vec3<f32>) -> vec3<f32> {
    let sky_weight = n.y * 0.5 + 0.5;
    let sky = globals.sky_light.rgb * sky_weight;
    let ground = mix(globals.sky_light.rgb * 0.32, GROUND_BOUNCE * globals.sky_light.w,
        globals.sky_params.w);
    // 侧面接受少量有方向的天光，正午也能看清两面墙的转角。
    return sky * (1.0 - 0.16 * n.x * n.x) + ground * (1.0 - sky_weight);
}

fn sun_color() -> vec3<f32> {
    return globals.sun_light.rgb;
}

fn direct_light(n: vec3<f32>) -> vec3<f32> {
    let ndl = dot(n, globals.sun.xyz);
    return sun_color() * (globals.sun_light.w * max(ndl, 0.0))
        + MOON_LIGHT * (0.14 * (1.0 - globals.sky_params.w) * max(-ndl, 0.0));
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
    let transmission = exp(-0.0002 * dist * density * mean);
    let edge = smoothstep(globals.fog.y * 0.8, globals.fog.y, dist);
    let surface = mix(air_color(ray), color, transmission * (1.0 - edge));
    return overlay_clouds(surface, ray, dist);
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

fn cloud_density(local: vec2<f32>) -> f32 {
    let anchor = globals.camera_anchor.xz & vec2<i32>(i32(CLOUD_PERIOD) - 1);
    let uv = (vec2<f32>(anchor) + local) / CLOUD_PERIOD - vec2<f32>(globals.sky_phase.z, 0.0);
    let weather = cloud_noise(uv, 4.0);
    let broad = cloud_noise(uv, 20.0);
    let detail = cloud_noise(uv, 96.0);
    return smoothstep(0.49, 0.73, weather * 0.22 + broad * 0.60 + detail * 0.18);
}

fn cloud_shadow(world: vec3<f32>) -> f32 {
    let height = CLOUD_HEIGHT - (f32(globals.camera_anchor.y) + world.y);
    let sun = globals.sun.xyz;
    if height <= 0.0 || sun.y <= 0.035 {
        return 1.0;
    }
    let hit = world.xz + sun.xz * (height / sun.y);
    let strength = smoothstep(0.035, 0.18, sun.y) * smoothstep(0.0, 30.0, height);
    return 1.0 - 0.58 * strength * cloud_density(hit);
}

// 穿过云面时，天空和地形沿同一条视线合成；靠近云面时淡出薄层。
fn overlay_clouds(base: vec3<f32>, ray: vec3<f32>, dist: f32) -> vec3<f32> {
    let camera = globals.camera_pos_far.xyz;
    let height = CLOUD_HEIGHT - (f32(globals.camera_anchor.y) + camera.y);
    if height * ray.y <= 0.0 || abs(ray.y) < 0.001 {
        return base;
    }
    let travel = height / ray.y;
    if travel >= dist || travel >= 12000.0 {
        return base;
    }
    let density = cloud_density(camera.xz + ray.xz * travel);
    let fade = smoothstep(0.0, 45.0, abs(height)) * smoothstep(0.0, 40.0, dist - travel)
        * (1.0 - smoothstep(3500.0, 12000.0, travel));
    let day = globals.sky_params.w;
    let cloud = mix(vec3<f32>(0.032, 0.045, 0.10), vec3<f32>(1.12, 1.16, 1.22), day);
    let warm = mix(cloud, vec3<f32>(1.24, 0.51, 0.26), globals.sky_phase.y * day);
    let shade = select(1.0, 1.0 - 0.27 * density, height > 0.0);
    return mix(base, warm * shade, density * fade * 0.85);
}
