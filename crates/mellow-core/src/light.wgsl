const GROUND_BOUNCE: vec3<f32> = vec3<f32>(0.25, 0.20, 0.155);
const MOON_LIGHT: vec3<f32> = vec3<f32>(0.20, 0.30, 0.58);

fn ambient_light(n: vec3<f32>, visibility: f32) -> vec3<f32> {
    let twilight = clamp(globals.sky_phase.y, 0.0, 1.0);
    let facing = max(dot(n.xz, globals.sun.xz), 0.0);
    // 阴影与背光面看不到被山脊挡住的低空日周暖霞，只接收天顶与冷色天光。
    let cool = mix(globals.horizon_color.rgb, globals.zenith_color.rgb, clamp(twilight * 0.96, 0.0, 0.96));
    let toward = mix(globals.horizon_color.rgb, globals.zenith_color.rgb,
        twilight * (1.0 - facing) * 0.8);
    let horizon = mix(cool, toward, visibility);
    let fill = mix(horizon, globals.zenith_color.rgb, 0.22);
    let fill_strength = 0.38 * globals.sky_light.w + globals.sky_phase.x;
    let sky = globals.sky_light.rgb + fill * fill_strength;
    let sky_weight = 0.5 + 0.5 * n.y + 0.24 * (1.0 - abs(n.y));
    let bounce_vis = mix(1.0, mix(0.26, 1.0, visibility), twilight);
    let ground = mix(globals.sky_light.rgb * 0.30, GROUND_BOUNCE * globals.sky_light.w * bounce_vis,
        globals.sky_params.w);
    return mix(ground, sky, sky_weight) * mix(0.42, 1.0, visibility);
}

fn sun_color() -> vec3<f32> {
    return globals.sun_light.rgb;
}

fn direct_light(n: vec3<f32>) -> vec3<f32> {
    let ndl = dot(n, globals.sun.xyz);
    return sun_color() * (globals.sun_light.w * max(ndl, 0.0))
        + MOON_LIGHT * (0.14 * (1.0 - globals.sky_params.w) * max(-ndl, 0.0));
}

// 超出 1024 格级联阴影半径后，低太阳下的背光山体体素台阶（+Y 水平面与掠射山谷立面）
// 缺少逐格阴影贴图自遮挡，需按太阳仰角、法线掠射角和挡日视线方位恢复遮挡，衔接近景阴影。
fn far_sun_visibility(world: vec3<f32>, ndl: f32) -> f32 {
    let low_sun = 1.0 - smoothstep(0.03, 0.25, globals.sun.y);
    if low_sun <= 0.0 {
        return 1.0;
    }
    let step_exposed = smoothstep(0.16, 0.48, ndl);
    let ray = world - mellow_observer();
    let ray_xz = ray.xz / max(length(ray.xz), 0.0001);
    let sun_xz = globals.sun.xz / max(length(globals.sun.xz), 0.0001);
    let blocking_side = smoothstep(0.20, 0.68, dot(ray_xz, sun_xz));
    let world_y = world.y + f32(globals.camera_anchor.y);
    let crest = smoothstep(f32(globals.camera_anchor.w) + 60.0,
                           f32(globals.camera_anchor.w) + 210.0, world_y);
    let ridge_vis = step_exposed * mix(mix(0.32, 1.0, crest), 0.0, blocking_side * 0.94);
    return mix(1.0, ridge_vis, low_sun);
}

fn sun_visibility(world: vec3<f32>, normal: vec3<f32>, dist: f32) -> f32 {
    // 太阳落到地平线下以后直射可见度为 0，进入深夜后再平滑回到中性环境光权重，避免日落瞬间跳亮。
    if globals.sun_light.w <= 0.0 {
        return clamp(globals.sky_phase.x, 0.0, 1.0);
    }
    let ndl = dot(normal, globals.sun.xyz);
    if ndl <= 0.0 {
        return 0.0;
    }
    let self_vis = smoothstep(0.0, 0.08, ndl);
    if globals.sun.w == 0.0 {
        return self_vis;
    }
    let d = shadow_distance(world, dist);
    let start = globals.shadow_splits * 0.82;
    let end = globals.shadow_splits * 0.98;
    let far_vis = self_vis * far_sun_visibility(world, ndl);
    if d >= end.w { return far_vis; }
    if d <= start.x { return self_vis * cascade_visibility(world, normal, 0); }
    if d < end.x {
        return self_vis * mix(cascade_visibility(world, normal, 0), cascade_visibility(world, normal, 1),
                              smoothstep(start.x, end.x, d));
    }
    if d <= start.y { return self_vis * cascade_visibility(world, normal, 1); }
    if d < end.y {
        return self_vis * mix(cascade_visibility(world, normal, 1), cascade_visibility(world, normal, 2),
                              smoothstep(start.y, end.y, d));
    }
    if d <= start.z { return self_vis * cascade_visibility(world, normal, 2); }
    if d < end.z {
        return self_vis * mix(cascade_visibility(world, normal, 2), cascade_visibility(world, normal, 3),
                              smoothstep(start.z, end.z, d));
    }
    return mix(self_vis * cascade_visibility(world, normal, 3), far_vis, smoothstep(start.w, end.w, d));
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
    return textureSampleCompareLevel(shadow_map, shadow_sampler, uv, layer, depth);
}

fn base_air_color(ray: vec3<f32>) -> vec3<f32> {
    let twilight = clamp(globals.sky_phase.y, 0.0, 1.0);
    let solar_flat = globals.sun.xz / max(length(globals.sun.xz), 0.0001);
    let ray_flat = ray.xz / max(length(ray.xz), 0.0001);
    let toward = max(dot(ray_flat, solar_flat), 0.0);
    let above_horizon = max(ray.y, 0.0);

    let separation = smoothstep(0.015, 0.24, twilight);
    let warm_side = pow(toward, 2.6);
    let cool_horizon = globals.zenith_color.rgb * 1.55 + globals.sky_light.rgb * 0.22;
    // 黄金时刻在太阳方位压低地平线蓝绿散射分量，避免经 Mellow 1.7x 曝光与 Uchimura 压缩后日周天空过早发白。
    let golden = twilight * (1.0 - smoothstep(0.02, 0.22, globals.sun.y));
    let warm_horizon = globals.horizon_color.rgb * mix(vec3<f32>(1.0), vec3<f32>(0.92, 0.72, 0.48), golden * warm_side);
    let horizon = mix(warm_horizon, cool_horizon,
        separation * (1.0 - warm_side));
    let sky = mix(horizon, globals.zenith_color.rgb, smoothstep(-0.035, 0.56, ray.y));

    let low_band = exp(-above_horizon * 6.2);
    let red_glow = pow(toward, 3.0) * low_band;
    let gold_glow = pow(toward, 14.0) * exp(-above_horizon * 10.0);
    let dawn = twilight * (1.0 - smoothstep(0.10, 0.48, globals.sun.y));
    let glow = vec3<f32>(0.11, 0.025, 0.006) * red_glow
        + vec3<f32>(0.14, 0.068, 0.014) * gold_glow;
    return sky + glow * dawn;
}

// 山体遮挡低太阳时，通往山体表面的视线空气柱落入山体自身本影（Hillaire 2020），
// 仅保留各向同性的冷色多散射天光基底，单次前向散射交给按深度遮挡积分的丁达尔体积光束。
fn umbra_air_color(ray: vec3<f32>) -> vec3<f32> {
    let cool_horizon = globals.zenith_color.rgb * 1.45 + globals.sky_light.rgb * 0.24;
    return mix(cool_horizon, globals.zenith_color.rgb, smoothstep(-0.035, 0.56, ray.y));
}

// CIE 标准一般天空（ISO 15469:2004 / CIE S 011）第 12 类标准晴空散射指标。
fn sky_indicatrix(cos_gamma: f32) -> f32 {
    let c = clamp(cos_gamma, -1.0, 1.0);
    let gamma = acos(c);
    return 1.0 + 10.0 * (exp(-3.0 * gamma) - exp(-3.0 * 1.5707964)) + 0.45 * c * c;
}

// 天空背景辐射：保留色调映射线性对比区间内的日周光晕基底，主要日周前向光柱由丁达尔通道按山脊遮挡叠加。
fn sky_radiance(ray: vec3<f32>) -> vec3<f32> {
    let base = base_air_color(ray);
    let twilight = clamp(globals.sky_phase.y, 0.0, 1.0);
    let dawn = twilight * (1.0 - smoothstep(0.10, 0.48, globals.sun.y));
    let above = smoothstep(-0.04, 0.01, globals.sun.y);
    let aureole = max(sky_indicatrix(dot(ray, normalize(globals.sun.xyz))) - 1.0, 0.0) / 10.36;
    let sun_tint = mix(globals.horizon_color.rgb, globals.sun_light.rgb, 0.52);
    return base + sun_tint * (0.24 * aureole * dawn * above);
}

fn specular_sun(geometric: vec3<f32>, n: vec3<f32>, view: vec3<f32>,
                roughness: f32, f0: vec3<f32>) -> vec3<f32> {
    let l = globals.sun.xyz;
    let facing = dot(n, view);
    let nl = dot(n, l);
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
