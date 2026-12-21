// 天空盒远云在日月星空之后、地平线雾色之前合成。cover 为天气给出的单一覆盖率。
// 编译顺序为 lighting.wgsl → cloud.wgsl → sky.wgsl。

struct CloudLighting {
    sun_tint: vec3<f32>,
    facing: f32,
    gate: f32,
};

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

// ---------------- 天空盒远景：只采样的二维环幕 ----------------

// 方位周期与整数格宽一致，绕一整圈回到同一纹素；纵向只表达画面上的云顶与云底。
fn panorama_hash(cell: vec2<i32>, period: i32, salt: f32) -> f32 {
    let wrapped = ((cell.x % period) + period) % period;
    return hash21(vec2<f32>(f32(wrapped), f32(cell.y)) + vec2<f32>(salt, salt * 1.73));
}

fn panorama_noise(azimuth: f32, elevation: f32, period: i32, salt: f32) -> f32 {
    let metrics = vec2<f32>(f32(period), f32(period) * 0.46);
    let uv = vec2<f32>(azimuth, elevation) * metrics;
    let cell = vec2<i32>(floor(uv));
    var local = fract(uv);
    local = local * local * (vec2<f32>(3.0) - 2.0 * local);
    let a = panorama_hash(cell, period, salt);
    let b = panorama_hash(cell + vec2<i32>(1, 0), period, salt);
    let c = panorama_hash(cell + vec2<i32>(0, 1), period, salt);
    let d = panorama_hash(cell + vec2<i32>(1, 1), period, salt);
    return mix(mix(a, b, local.x), mix(c, d, local.x), local.y);
}

const CLOUD_TAU: f32 = 6.28318530718;
const CLOUD_CELL_ASPECT: f32 = 0.46;
const CLOUD_DENSITY_CUTOFF: f32 = 0.28;
const CLOUD_BASE_MIN: f32 = -0.30;
const CLOUD_BASE_MAX: f32 = -0.02;
const CLOUD_THICKNESS_MIN: f32 = 0.09;
const CLOUD_THICKNESS_MAX: f32 = 0.32;

struct CloudCellular {
    first: f32,
    second: f32,
    offset: vec2<f32>,
    tone: f32,
};

fn ring_hash(cell: i32, period: i32, salt: f32) -> f32 {
    let wrapped = ((cell % period) + period) % period;
    return hash21(vec2<f32>(f32(wrapped), salt));
}

/// 一维方位周期场，用来给不同云团分配独立的底高、厚度和存在区间。
fn ring_noise(azimuth: f32, cells: i32, salt: f32) -> f32 {
    let p = azimuth * f32(cells);
    let cell = i32(floor(p));
    var local = fract(p);
    local = local * local * (3.0 - 2.0 * local);
    return mix(ring_hash(cell, cells, salt), ring_hash(cell + 1, cells, salt), local);
}

// 轮廓和迎光坡度必须采样同一个周期场，否则明暗边界会偏离云团。
fn cloud_cluster_wave(azimuth: f32) -> f32 {
    return ring_noise(azimuth, 5, 13.7);
}

/// 周期 Worley 场。特征点在完整格内随机移动，半径按 0.55～1.65 缩放，
/// 并各自拥有不同的横纵比例；偏移、半径、比例和色调都由最近特征点独立决定。
fn cloud_cellular(
    azimuth: f32,
    elevation: f32,
    cells: i32,
    salt: f32,
) -> CloudCellular {
    let grid = vec2<f32>(azimuth, elevation * CLOUD_CELL_ASPECT) * f32(cells);
    let base = vec2<i32>(floor(grid));
    var first = 1.0e9;
    var second = 1.0e9;
    var nearest_offset = vec2<f32>(0.0);
    var nearest_id = vec2<f32>(0.0);

    for (var dz: i32 = -1; dz <= 1; dz += 1) {
        for (var dx: i32 = -1; dx <= 1; dx += 1) {
            let cell = base + vec2<i32>(dx, dz);
            let wrapped = ((cell.x % cells) + cells) % cells;
            let id = vec2<f32>(f32(wrapped), f32(cell.y))
                + vec2<f32>(salt, salt * 1.73);
            let jitter = vec2<f32>(
                hash21(id + vec2<f32>(19.1, 7.7)),
                hash21(id + vec2<f32>(37.3, 23.9)),
            );
            // 几乎允许特征点落在整格任意位置，避免等间距圆心形成菱形行列。
            let feature = vec2<f32>(
                f32(cell.x) + 0.02 + 0.96 * jitter.x,
                f32(cell.y) + 0.02 + 0.96 * jitter.y,
            );
            let offset = grid - feature;
            let feature_distance = length(offset);
            if feature_distance < first {
                second = first;
                first = feature_distance;
                nearest_offset = offset;
                nearest_id = id;
            } else if feature_distance < second {
                second = feature_distance;
            }
        }
    }

    let scale = 0.92 * mix(0.55, 1.65, hash21(nearest_id + vec2<f32>(3.4, 41.3)));
    let stretch = vec2<f32>(
        mix(0.70, 1.35, hash21(nearest_id + vec2<f32>(11.7, 53.9))),
        mix(0.70, 1.35, hash21(nearest_id + vec2<f32>(47.3, 5.1))),
    );
    let axes = max(vec2<f32>(scale * stretch.x, scale * stretch.y), vec2<f32>(0.001));
    let normalized_offset = nearest_offset / axes;
    let radial = length(normalized_offset);
    let second_radial = second / max(scale, 0.001);
    let tone = hash21(nearest_id + vec2<f32>(27.1, 13.9));
    return CloudCellular(radial, second_radial, nearest_offset, tone);
}

/// 下虚上实：底部在 32% 高度内缓慢显现，顶部只在最后 8% 高度收边。
fn cloud_vertical_density(h: f32) -> f32 {
    let base = smoothstep(0.0, 0.32, h);
    let top = 1.0 - smoothstep(0.92, 1.0, h);
    return base * top;
}

// 密度减去截断阈值后仍需保留窄过渡带，供受光面和背光面使用不同的边缘宽度。
// 空样本的 density 为零，合成入口在计算受光前就能剔除。
struct CloudSurface {
    density: f32,
    cluster_wave: f32,
    cell: CloudCellular,
    upper_weight: f32,
    relief: f32,
    fine: f32,
    fine_resolved: f32,
}

fn sample_cloud_surface(azimuth: f32, elevation: f32, elevation_pixels: f32, cover: f32) -> CloudSurface {
    // 三个独立低频场决定云团位置、底部高度和厚度，不再共享统一仰角包络。
    let cluster_wave = cloud_cluster_wave(azimuth);
    let macro_cut = mix(0.67, 0.47, cover);
    let cluster_margin = cluster_wave - macro_cut;
    if cluster_margin <= 0.0 {
        return CloudSurface();
    }
    let macro_presence = smoothstep(0.0, 0.11, cluster_margin);

    let base_wave = ring_noise(azimuth, 7, 41.3);
    let growth_wave = ring_noise(azimuth, 4, 73.1);
    let cloud_base = mix(CLOUD_BASE_MIN, CLOUD_BASE_MAX, base_wave);
    let raw_thickness = mix(CLOUD_THICKNESS_MIN, CLOUD_THICKNESS_MAX, growth_wave);
    let cloud_thickness = raw_thickness * macro_presence;
    let macro_top = cloud_base + cloud_thickness;
    let max_crown_lift = 0.05 * macro_presence;
    if elevation <= cloud_base || elevation >= macro_top + max_crown_lift {
        return CloudSurface();
    }

    // 域扭曲只改变云泡坐标，宏观位置、底部和总体厚度保持独立。
    let warp_x = panorama_noise(azimuth, elevation, 24, 29.3);
    let warp_y = panorama_noise(azimuth, elevation, 24, 47.1);
    let warped_azimuth = fract(azimuth + (warp_x - 0.5) * 0.010);
    let warped_elevation = elevation + (warp_y - 0.5) * 0.012;

    // 随机位置、随机半径、随机横纵比例的云泡。F1 形成圆顶，F2-F1 形成融合凹谷。
    let billow_cell = cloud_cellular(warped_azimuth, warped_elevation, 112, 71.9);
    let radial = billow_cell.first;
    let cap = 1.0 - smoothstep(0.12, 1.0, radial);
    let gap = max(billow_cell.second - billow_cell.first, 0.0);
    let crease = smoothstep(0.015, 0.34, gap);
    let billow = cap * mix(0.30, 1.0, crease);

    // 云泡峰抬升本团局部顶部，凹谷压低顶部；底部保持相对平整。
    let crown_lift = macro_presence * (billow - 0.35) * 0.075;
    let local_top = macro_top + crown_lift;
    if elevation >= local_top {
        return CloudSurface();
    }
    let h = clamp((elevation - cloud_base) / max(local_top - cloud_base, 0.001), 0.0, 1.0);
    let vertical = cloud_vertical_density(h);

    // 相对高度 h 同时驱动非对称密度与内部细节强度。
    let upper_weight = smoothstep(0.08, 0.88, h);
    let detail_gain = mix(0.24, 1.0, upper_weight);
    let billow_height = mix(0.50, billow, detail_gain);
    let billow_density = 0.34 + 0.66 * billow_height;
    let coarse_density = macro_presence * vertical * billow_density;
    if coarse_density < 0.185 {
        return CloudSurface();
    }

    // 中高频层只调制已有云体，不改变云团位置；屏幕不足以承载时衰减细结构。
    let relief = panorama_noise(warped_azimuth, warped_elevation, 256, 51.7);
    let fine_span = abs(elevation_pixels) * 384.0 * CLOUD_CELL_ASPECT;
    let fine_resolved = 1.0 - smoothstep(0.38, 0.80, fine_span);
    var fine = 0.5;
    if fine_resolved > 0.001 {
        fine = panorama_noise(warped_azimuth, warped_elevation, 384, 91.7);
    }
    let fine_effective = mix(0.5, fine, fine_resolved);
    let relief_strength = mix(0.05, 0.23, upper_weight);
    let fine_strength = mix(0.015, 0.11, upper_weight) * fine_resolved;
    let relief_factor = 1.0 + (relief - 0.5) * 2.0 * relief_strength;
    let fine_factor = 1.0 + (fine_effective - 0.5) * 2.0 * fine_strength;
    let density = coarse_density * relief_factor * fine_factor;
    return CloudSurface(density, cluster_wave, billow_cell, upper_weight, relief, fine_effective, fine_resolved);
}

struct CloudIllumination {
    lit_face: f32,
    sun_view: f32,
}

fn cloud_illumination(
    surface: CloudSurface,
    azimuth: f32,
    elevation: f32,
    rotated: vec2<f32>,
    ray_y: f32,
    sun_rotated: vec3<f32>,
) -> CloudIllumination {
    // 把太阳和视线旋转到同一风移坐标系，在云泡的切平面上估计受光。
    let ray_rotated = normalize(vec3<f32>(rotated.x, ray_y, rotated.y));
    let sun_view = dot(ray_rotated, sun_rotated);
    let toward_sun = sun_rotated - ray_rotated * sun_view;
    let tangent_length = length(toward_sun);
    let light_tangent = select(
        vec3<f32>(0.0, 1.0, 0.0),
        toward_sun / max(tangent_length, 0.0001),
        tangent_length > 0.0001,
    );
    let view_alpha = atan2(rotated.x, rotated.y);
    let east = vec3<f32>(cos(view_alpha), 0.0, -sin(view_alpha));
    let north = vec3<f32>(
        -sin(elevation) * sin(view_alpha),
        cos(elevation),
        -sin(elevation) * cos(view_alpha),
    );
    let light_east = dot(light_tangent, east);
    let light_up = dot(light_tangent, north);
    let anisotropic_light = vec2<f32>(
        light_east / CLOUD_TAU,
        light_up * CLOUD_CELL_ASPECT,
    );
    let anisotropic_length = length(anisotropic_light);
    let billow_light = select(
        vec2<f32>(0.0, 0.0),
        anisotropic_light / max(anisotropic_length, 0.0001) * tangent_length,
        anisotropic_length > 0.0001,
    );
    let front_light = -sun_view;
    let radial_norm = clamp(surface.cell.first, 0.0, 1.0);
    let offset_direction = surface.cell.offset
        / max(length(surface.cell.offset), 0.0001);
    let normal_z = sqrt(max(1.0 - radial_norm * radial_norm, 0.0));
    let dome_ndotl = dot(offset_direction, billow_light) * radial_norm
        + normal_z * front_light;

    let relief_step = 0.012;
    let cluster_toward_sun = cloud_cluster_wave(
        fract(azimuth + light_east * relief_step * CLOUD_CELL_ASPECT),
    );
    let macro_slope = cluster_toward_sun - surface.cluster_wave;
    let relief_light = mix(0.16, 0.58, surface.upper_weight) * (surface.relief - 0.5);
    let fine_light = 0.12 * surface.fine_resolved * (surface.fine - 0.5);
    let surface_ndotl = dome_ndotl * (0.82 + 0.36 * surface.relief)
        - macro_slope * 24.0
        + relief_light
        + fine_light;
    let sun_visibility = smoothstep(-0.04, 0.10, sun_rotated.y);
    let lit_face = smoothstep(-0.055, 0.33, surface_ndotl) * sun_visibility;
    return CloudIllumination(lit_face, sun_view);
}

// 天空只调用此入口。未命中的方向直接返回日月星空的线性颜色。
fn skybox_far_clouds(base: vec3<f32>, ray: vec3<f32>, cover: f32) -> vec3<f32> {
    if cover <= 0.02 {
        return base;
    }

    let turn = globals.sky_phase.z * CLOUD_TAU;
    let wind_cos = cos(turn);
    let wind_sin = sin(turn);
    let rotated = vec2<f32>(
        ray.x * wind_cos - ray.z * wind_sin,
        ray.x * wind_sin + ray.z * wind_cos,
    );
    let azimuth = fract(atan2(rotated.x, rotated.y) / CLOUD_TAU + 1.0);
    let elevation = asin(clamp(ray.y, -1.0, 1.0));
    let elevation_pixels = fwidth(elevation);

    let surface = sample_cloud_surface(azimuth, elevation, elevation_pixels, cover);
    let mass = surface.density - CLOUD_DENSITY_CUTOFF;
    if mass <= -0.05 {
        return base;
    }

    let sun_world = normalize(globals.sun.xyz);
    let sun_rotated = vec3<f32>(
        sun_world.x * wind_cos - sun_world.z * wind_sin,
        sun_world.y,
        sun_world.x * wind_sin + sun_world.z * wind_cos,
    );
    let illumination = cloud_illumination(surface, azimuth, elevation, rotated, ray.y, sun_rotated);
    let lit_face = illumination.lit_face;
    let sun_view = illumination.sun_view;
    let hard_edge = smoothstep(-0.045, 0.030, mass);
    let soft_edge = smoothstep(-0.050, 0.190, mass);
    let edge_alpha = mix(soft_edge, hard_edge, lit_face);
    if edge_alpha <= 0.0001 {
        return base;
    }

    let lighting = cloud_lighting(ray);
    let low_sun = 1.0 - smoothstep(0.08, 0.30, sun_world.y);
    let looking_through = smoothstep(0.12, 0.82, sun_view);
    let low_backlight = low_sun * looking_through;
    let optical_depth = smoothstep(0.0, 0.24, mass);
    let occlusion = low_backlight * optical_depth;
    let thin_transmission = low_backlight * pow(1.0 - optical_depth, 2.0);

    let core = smoothstep(0.015, 0.38, mass);
    let upper_face = max(lit_face * (0.68 + 0.32 * hard_edge), core * 0.20);
    let light = mix(0.48, 1.0, upper_face);
    let altitude = mix(0.30, 0.68, upper_face);
    var painted = cloud_color(lighting, light, altitude);
    painted *= 0.91 + 0.10 * surface.relief + 0.05 * surface.fine + 0.04 * surface.cell.tone;

    painted *= 1.0 - 0.80 * occlusion;
    let ember = lighting.sun_tint * vec3<f32>(1.0, 0.58, 0.42);
    let solar_glow = smoothstep(-0.09, 0.035, sun_world.y);
    painted = mix(painted, ember, clamp(thin_transmission * solar_glow, 0.0, 0.92));

    let distant_air = mix(air_color(ray), globals.horizon_color.rgb, 0.20);
    let air_mix = clamp(
        0.44 * (1.0 - lit_face)
            + 0.16 * (1.0 - upper_face)
            + 0.10 * (1.0 - hard_edge)
            + 0.08 * (1.0 - cover),
        0.035,
        0.72,
    );
    let visible_air_mix = air_mix * (1.0 - occlusion);
    painted = mix(painted, distant_air, visible_air_mix);
    let opacity = edge_alpha * mix(0.58, 0.94, cover);
    return mix(base, painted, opacity);
}
