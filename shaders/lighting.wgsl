struct Globals {
    view_proj: mat4x4<f32>,
    camera_pos_far: vec4<f32>,
    camera_anchor: vec4<i32>,
    snapshot_face_camera: vec4<f32>,
    // 谷雾、地平线淡出、阴天程度、天空盒云量。与 Rust Globals 同步。
    weather: vec4<f32>,
    sky_light: vec4<f32>,
    sun_light: vec4<f32>,
    horizon_color: vec4<f32>,
    zenith_color: vec4<f32>,
    light_view_proj: array<mat4x4<f32>, 4>,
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

fn shadow_distance(world: vec3<f32>, dist: f32) -> f32 {
    // Frozen submissions keep the original shadow center even when the observer moves.
    if globals.snapshot_face_camera.w > 0.5 {
        return distance(world, globals.snapshot_face_camera.xyz);
    }
    return dist;
}

fn atmosphere(color: vec3<f32>, world: vec3<f32>, dist: f32) -> vec3<f32> {
    // 关闭远景大气或处于晴好基线之外时，不进入空气混色。
    if globals.fog.z <= 0.0 {
        return color;
    }
    let delta = world - globals.camera_pos_far.xyz;
    let ray = delta / max(dist, 0.0001);
    // 常态大气透视是纯距离消光：远物只被空气色着色，轮廓保持清晰。
    let optical_depth = globals.fog.z * dist;
    // 只有薄雾、浓雾、地面雾与风暴才叠加地平线遮盖，使远处物体真正变软。
    let edge = smoothstep(globals.fog.x, globals.fog.y, dist)
        * clamp(globals.weather.y, 0.0, 1.0);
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
const FOG_PERIOD: f32 = 16384.0;

fn fog_noise(uv: vec2<f32>, cells: f32) -> f32 {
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
    let anchor = globals.camera_anchor.xz & vec2<i32>(i32(FOG_PERIOD) - 1);
    return (vec2<f32>(anchor) + local) / FOG_PERIOD - vec2<f32>(globals.sky_phase.z, 0.0);
}

// 限制采样区间，避免俯视时跨过薄雾层，也支持相机位于雾中。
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
        let bank = fog_noise(uv, 38.0);
        let wisp = fog_noise(uv + vec2<f32>(0.0, globals.sky_phase.z), 110.0);
        let y = f32(globals.camera_anchor.y) + p.y - valley;
        let ceiling = 16.0 + 103.0 * bank + 22.0 * wisp;
        let layer = smoothstep(-12.0, 7.0, y) * (1.0 - smoothstep(ceiling - 32.0, ceiling, y));
        depth += segment * layer * smoothstep(0.32, 0.72, bank * 0.7 + wisp * 0.3);
    }
    let mist = globals.horizon_color.rgb * 0.68 + globals.sky_light.rgb * 0.55;
    let transmission = exp(-depth * 0.013 * globals.weather.x);
    let opacity = 1.0 - transmission;
    // 预乘散射色 + 剩余透射率：背景按相同透射率变淡。
    return vec4<f32>(base.rgb * transmission + mist * opacity, base.a * transmission);
}
