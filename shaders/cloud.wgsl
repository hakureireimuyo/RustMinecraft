// 两层云：最远层直接画在天空盒的地平线下缘，近景云团由实例化粗方盒组成。
// 本文件由 lighting.wgsl、chunk.wgsl、material.wgsl 之后拼接进同一个场景着色器。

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
// 地形边界与数学地平线之间有负仰角差；云层从这里开始淡入，填补天空盒底部的环带。
const CLOUD_HORIZON_START: f32 = -0.32;
const CLOUD_HORIZON_FULL: f32 = -0.015;

struct CloudCellular {
    first: f32,
    second: f32,
    offset: vec2<f32>,
    radius: f32,
    tone: f32,
};

/// 周期 Worley 场：返回最近、次近云泡特征点的距离，以及从特征点到采样点的方向。
/// 半径和色调由每个特征点独立决定，云泡因此有大小差异，F2-F1 则给出相邻云泡间的凹谷。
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
            let feature = vec2<f32>(
                f32(cell.x) + 0.15 + 0.70 * jitter.x,
                f32(cell.y) + 0.15 + 0.70 * jitter.y,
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
    // 半径大于半格间距，相邻泡体的密度底座会重叠成连续积云，而不是互相分离的圆斑。
    let radius = 0.82 + 0.46 * hash21(nearest_id + vec2<f32>(3.4, 41.3));
    let tone = hash21(nearest_id + vec2<f32>(27.1, 13.9));
    return CloudCellular(first, second, nearest_offset, radius, tone);
}

/// 独立的宏观高度窗口，只负责把远景云群限制在低空环幕；局部细节强弱由云体内部的
/// 垂直结构权重控制，二者不混用。
fn cloud_horizon_envelope(elevation: f32) -> f32 {
    let lower = smoothstep(CLOUD_HORIZON_START, CLOUD_HORIZON_FULL, elevation);
    let upper = 1.0 - smoothstep(0.10, 0.30, elevation);
    return lower * upper;
}

/// 天空盒远景：宏观云团决定分布，Worley 云泡与多尺度起伏共同决定云体形状，
/// 各云泡的局部坡面再与太阳方向计算直接受光；低太阳逆光时另计遮挡与透射。
fn skybox_far_clouds(base: vec3<f32>, ray: vec3<f32>) -> vec3<f32> {
    if globals.cloud_environment.w < 0.5 {
        return base;
    }
    let low = clamp(globals.cloud_layers[0].y, 0.0, 1.0);
    let middle = clamp(globals.cloud_layers[1].y, 0.0, 1.0);
    let high = clamp(globals.cloud_layers[2].y, 0.0, 1.0);
    let cover = max(max(low, middle), high * 0.82);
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
    let altitude_window = cloud_horizon_envelope(elevation);
    if altitude_window <= 0.0001 {
        return base;
    }

    // L0：少数大型云团。这里只建立大尺度存在范围；下面所有高频层都不能在其间隙里造云。
    let macro_field = panorama_noise(azimuth, elevation, 7, 13.7);
    let macro_cut = mix(0.66, 0.44, cover);
    let macro_margin = macro_field - macro_cut;
    if macro_margin <= -0.085 {
        return base;
    }
    let macro_presence = smoothstep(-0.085, 0.105, macro_margin);

    // 中尺度域扭曲改变宏观云团内部云泡的分布，使轮廓既有隆起也有凹折。
    let warp_x = panorama_noise(azimuth, elevation, 24, 29.3);
    let warp_y = panorama_noise(azimuth, elevation, 24, 47.1);
    let warped_azimuth = fract(azimuth + (warp_x - 0.5) * 0.010);
    let warped_elevation = elevation + (warp_y - 0.5) * 0.012;

    // L1：云泡。半径逐特征点变化，次近邻距离在相邻泡体之间刻出凹谷。
    let billow_cell = cloud_cellular(warped_azimuth, warped_elevation, 128, 71.9);
    let radial = billow_cell.first / max(billow_cell.radius, 0.001);
    let cap = 1.0 - smoothstep(0.12, 1.0, radial);
    let crease = smoothstep(0.015, 0.34, billow_cell.second - billow_cell.first);
    let billow = cap * mix(0.30, 1.0, crease);

    // 垂直结构只调细节强度：底部平缓低对比，中上部隆起和凹谷逐渐完整。
    let upper_weight = smoothstep(-0.010, 0.125, elevation);
    let detail_gain = mix(0.24, 1.0, upper_weight);
    let billow_height = mix(0.50, billow, detail_gain);
    // 谷底保留较高的公共密度底座，凹谷只产生起伏和阴影，不再切断整座云团。
    let billow_density = 0.46 + 0.54 * billow_height;
    let coarse_density = macro_presence * billow_density * altitude_window;
    if coarse_density < 0.185 {
        return base;
    }

    // L2：中高频表面起伏，只调制已经存在的云泡，不改变宏观位置与间隙。
    let relief = panorama_noise(warped_azimuth, warped_elevation, 256, 51.7);

    // L3：更细的碎云结构；屏幕无法承载时通过角度像素覆盖衰减，避免高频闪烁。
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
    let mass = density - CLOUD_DENSITY_CUTOFF;
    if mass <= -0.05 {
        return base;
    }

    // L4：把太阳变换到当前视线的局部切平面。billow_light 是朝太阳的切向光。
    let sun_world = normalize(globals.sun.xyz);
    let ray_rotated = normalize(vec3<f32>(rotated.x, ray.y, rotated.y));
    let sun_rotated = vec3<f32>(
        sun_world.x * wind_cos - sun_world.z * wind_sin,
        sun_world.y,
        sun_world.x * wind_sin + sun_world.z * wind_cos,
    );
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

    // 每个云泡都是朝向观察者的半球：横向法线来自最近特征点的放射方向，
    // 法线朝向太阳的一侧独立变亮，另一侧和相邻泡之间的凹谷保持阴影。
    let radial_norm = clamp(radial, 0.0, 1.0);
    let offset_direction = billow_cell.offset
        / max(length(billow_cell.offset), 0.0001);
    let normal_z = sqrt(max(1.0 - radial_norm * radial_norm, 0.0));
    let dome_ndotl = dot(offset_direction, billow_light) * radial_norm
        + normal_z * front_light;

    // 低频场只补一个朝太阳的整体坡面；中高频起伏为每个云泡增加局部亮暗
    // 与褶皱阴影，不再对全部层级重复中心差分。
    let relief_step = 0.012;
    let macro_toward_sun = panorama_noise(
        azimuth + light_east * relief_step * CLOUD_CELL_ASPECT,
        elevation + light_up * relief_step,
        7,
        13.7,
    );
    let macro_slope = macro_toward_sun - macro_field;
    let relief_light = mix(0.16, 0.58, upper_weight) * (relief - 0.5);
    let fine_light = 0.12 * fine_resolved * (fine_effective - 0.5);
    let surface_ndotl = dome_ndotl * (0.82 + 0.36 * relief)
        - macro_slope * 24.0
        + relief_light
        + fine_light;
    let sun_visibility = smoothstep(-0.04, 0.10, sun_world.y);
    let lit_face = smoothstep(-0.055, 0.33, surface_ndotl) * sun_visibility;

    // 受光云泡保留清楚轮廓；背光面和云底允许更宽的羽化。
    let hard_edge = smoothstep(-0.045, 0.030, mass);
    let soft_edge = smoothstep(-0.050, 0.190, mass);
    let edge_alpha = mix(soft_edge, hard_edge, lit_face);
    if edge_alpha <= 0.0001 {
        return base;
    }

    let lighting = cloud_lighting(ray);

    // 太阳极低且隔着云看太阳时：厚云泡遮挡直接光，薄边允许红橙透射。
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
    painted *= 0.91 + 0.10 * relief + 0.05 * fine_effective + 0.04 * billow_cell.tone;

    painted *= 1.0 - 0.80 * occlusion;
    let ember = lighting.sun_tint * vec3<f32>(1.0, 0.58, 0.42);
    let solar_glow = smoothstep(-0.09, 0.035, sun_world.y);
    painted = mix(painted, ember, clamp(thin_transmission * solar_glow, 0.0, 0.92));

    // 天空色主要进入背光面、底部与软边；受光云泡保留亮白和局部色温对比。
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
// ---------------- 近景巨型云团：实例化粗方盒 ----------------

struct CloudClusterInput {
    @location(0) center_half_x: vec4<f32>,
    @location(1) half_yz_kind: vec4<f32>,
    @location(2) density_tone: vec4<f32>,
};

struct CloudClusterOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) world_pos: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) @interpolate(flat) kind: f32,
    @location(3) @interpolate(flat) density: f32,
    @location(4) @interpolate(flat) tone: f32,
};

const CLOUD_CUBE_SIGNS = array<vec3<f32>, 36>(
    vec3<f32>(-1.0, 1.0, 1.0), vec3<f32>(1.0, 1.0, 1.0), vec3<f32>(1.0, 1.0, -1.0),
    vec3<f32>(-1.0, 1.0, 1.0), vec3<f32>(1.0, 1.0, -1.0), vec3<f32>(-1.0, 1.0, -1.0),
    vec3<f32>(-1.0, -1.0, -1.0), vec3<f32>(1.0, -1.0, -1.0), vec3<f32>(1.0, -1.0, 1.0),
    vec3<f32>(-1.0, -1.0, -1.0), vec3<f32>(1.0, -1.0, 1.0), vec3<f32>(-1.0, -1.0, 1.0),
    vec3<f32>(1.0, -1.0, -1.0), vec3<f32>(1.0, 1.0, -1.0), vec3<f32>(1.0, 1.0, 1.0),
    vec3<f32>(1.0, -1.0, -1.0), vec3<f32>(1.0, 1.0, 1.0), vec3<f32>(1.0, -1.0, 1.0),
    vec3<f32>(-1.0, -1.0, 1.0), vec3<f32>(-1.0, 1.0, 1.0), vec3<f32>(-1.0, 1.0, -1.0),
    vec3<f32>(-1.0, -1.0, 1.0), vec3<f32>(-1.0, 1.0, -1.0), vec3<f32>(-1.0, -1.0, -1.0),
    vec3<f32>(-1.0, -1.0, 1.0), vec3<f32>(1.0, -1.0, 1.0), vec3<f32>(1.0, 1.0, 1.0),
    vec3<f32>(-1.0, -1.0, 1.0), vec3<f32>(1.0, 1.0, 1.0), vec3<f32>(-1.0, 1.0, 1.0),
    vec3<f32>(1.0, -1.0, -1.0), vec3<f32>(-1.0, -1.0, -1.0), vec3<f32>(-1.0, 1.0, -1.0),
    vec3<f32>(1.0, -1.0, -1.0), vec3<f32>(-1.0, 1.0, -1.0), vec3<f32>(1.0, 1.0, -1.0),
);

const CLOUD_CUBE_NORMALS = array<vec3<f32>, 6>(
    vec3<f32>(0.0, 1.0, 0.0), vec3<f32>(0.0, -1.0, 0.0),
    vec3<f32>(1.0, 0.0, 0.0), vec3<f32>(-1.0, 0.0, 0.0),
    vec3<f32>(0.0, 0.0, 1.0), vec3<f32>(0.0, 0.0, -1.0),
);

@vertex
fn vs_cloud_cluster(@builtin(vertex_index) vertex: u32, instance: CloudClusterInput) -> CloudClusterOutput {
    let face = vertex / 6u;
    let center = vec3<f32>(instance.center_half_x.x, instance.center_half_x.y - f32(globals.camera_anchor.y),
        instance.center_half_x.z);
    let half = vec3<f32>(instance.center_half_x.w, instance.half_yz_kind.x, instance.half_yz_kind.y);
    let local = CLOUD_CUBE_SIGNS[vertex] * half;
    let world_pos = center + local;
    var out: CloudClusterOutput;
    out.position = globals.view_proj * vec4<f32>(world_pos, 1.0);
    out.world_pos = world_pos;
    out.normal = CLOUD_CUBE_NORMALS[face];
    out.kind = instance.half_yz_kind.z;
    out.density = instance.density_tone.x;
    out.tone = instance.density_tone.y;
    return out;
}

@fragment
fn fs_cloud_cluster(in: CloudClusterOutput) -> @location(0) vec4<f32> {
    // 云团不拥有另一个深度缓冲；地形遮挡由主场景已写好的不透明深度直接裁掉。
    let terrain_depth = textureLoad(opaque_depth, vec2<i32>(in.position.xy), 0);
    if in.position.z >= terrain_depth {
        discard;
    }
    let delta = in.world_pos - globals.camera_pos_far.xyz;
    let distance = length(delta);
    let ray = delta / max(distance, 0.0001);
    let fade = 1.0 - smoothstep(9000.0, 12000.0, distance);
    if fade <= 0.0 {
        return vec4<f32>(0.0);
    }

    let sun_flat = globals.sun.xz / max(length(globals.sun.xz), 0.0001);
    let facing = max(dot(in.normal.xz, sun_flat), 0.0);
    var face_light = mix(0.56, 0.88, facing);
    if in.normal.y > 0.5 {
        face_light = 1.0;
    } else if in.normal.y < -0.5 {
        face_light = 0.42;
    }
    let height = mix(0.25, 0.68, in.normal.y * 0.5 + 0.5);
    var color = cloud_color(cloud_lighting(ray), face_light, height);
    let grain = 0.92 + 0.14 * in.tone + select(0.0, 0.025, in.kind > 0.5);
    color *= grain;

    // 接近交接区时先向远景空气色靠拢再淡出，露出同一天气下已经画好的天空盒底层。
    let distance_haze = smoothstep(5200.0, 11000.0, distance) * 0.32;
    color = mix(color, haze_color(air_color(ray)), distance_haze);
    let opacity = 0.90 * fade * (0.74 + 0.20 * in.density);
    return vec4<f32>(color * opacity, opacity);
}
