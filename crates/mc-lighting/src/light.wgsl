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

fn sun_visibility(world: vec3<f32>, normal: vec3<f32>, dist: f32) -> f32 {
    if globals.sun.w == 0.0 || dot(normal, globals.sun.xyz) <= 0.0 {
        return 1.0;
    }
    let d = shadow_distance(world, dist);
    // Use constant layer indices so each path can load one uniform matrix directly.
    let start = globals.shadow_splits * 0.82;
    let end = globals.shadow_splits * 0.98;
    if d >= end.w { return 1.0; }
    if d <= start.x { return cascade_visibility(world, normal, 0); }
    if d < end.x {
        return mix(cascade_visibility(world, normal, 0), cascade_visibility(world, normal, 1),
                   smoothstep(start.x, end.x, d));
    }
    if d <= start.y { return cascade_visibility(world, normal, 1); }
    if d < end.y {
        return mix(cascade_visibility(world, normal, 1), cascade_visibility(world, normal, 2),
                   smoothstep(start.y, end.y, d));
    }
    if d <= start.z { return cascade_visibility(world, normal, 2); }
    if d < end.z {
        return mix(cascade_visibility(world, normal, 2), cascade_visibility(world, normal, 3),
                   smoothstep(start.z, end.z, d));
    }
    return mix(cascade_visibility(world, normal, 3), 1.0, smoothstep(start.w, end.w, d));
}

fn cascade_visibility(world: vec3<f32>, normal: vec3<f32>, layer: i32) -> f32 {
    let texel = globals.shadow_texel[layer];
    let slope = 1.0 - clamp(dot(normal, globals.sun.xyz), 0.0, 1.0);
    let offset = normal * (texel * (0.25 + 0.75 * slope));
    let p = (globals.light_view_proj[layer] * vec4<f32>(world + offset, 1.0)).xyz;
    if any(abs(p.xy) >= vec2<f32>(1.0)) || p.z <= 0.0 || p.z >= 1.0 {
        return 1.0;
    }
    let uv = p.xy * vec2<f32>(0.5, -0.5) + vec2<f32>(0.5);
    let depth = p.z - texel * (0.45 + 0.55 * slope) / globals.shadow_depth[layer];
    // A single linear comparison already filters the four neighboring depths.
    return textureSampleCompareLevel(shadow_map, shadow_sampler, uv, layer, depth);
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

// Cook-Torrance direct specular (GGX distribution, Schlick Fresnel and Smith visibility).
fn specular_sun(geometric: vec3<f32>, n: vec3<f32>, view: vec3<f32>,
                roughness: f32, f0: vec3<f32>) -> vec3<f32> {
    let l = globals.sun.xyz;
    let facing = dot(n, view);
    let nl = dot(n, l);
    // 几何背光面不查阴影，不能让扰动法线从背面接到太阳。分母保护也不能把背视面翻到正面。
    if dot(geometric, l) <= 0.0 || nl <= 0.0 || facing <= 0.0 || globals.sun_light.w <= 0.0 {
        return vec3<f32>(0.0);
    }
    let halfway = l + view;
    let len2 = dot(halfway, halfway);
    if len2 <= 1e-12 { return vec3<f32>(0.0); }
    let h = halfway * inverseSqrt(len2);
    let nv = max(facing, 0.001);
    let nh = clamp(dot(n, h), 0.0, 1.0);
    let a2 = pow(max(roughness, 0.08), 4.0);
    let d = 1.0 + nh * nh * (a2 - 1.0);
    let distribution = a2 / max(3.14159 * d * d, 1e-8);
    let visibility = 0.5 / max(nl * sqrt(nv*nv*(1.0-a2)+a2) + nv * sqrt(nl*nl*(1.0-a2)+a2), 0.0001);
    let fresnel = f0 + (1.0-f0) * pow(1.0-clamp(dot(view,h),0.0,1.0),5.0);
    return sun_color() * globals.sun_light.w * nl * distribution * visibility * fresnel;
}
