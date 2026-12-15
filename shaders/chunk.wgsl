// 区块渲染：顶点定点压缩 + 每聚簇原点 uniform
//
// 顶点只有 12 字节：
//   @location(0) 局部坐标（Uint16x4，方块单位）
//   @location(1) 打包字段（面序号 / AO 档 / 贴图层 / 面积）
//
// 世界坐标 = 局部坐标 + 聚簇原点（@group(2) 的 uniform）
// 法线和 UV 都不再存储，而是从「面序号 + 世界坐标」推导出来。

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

@group(1) @binding(0) var block_textures: texture_2d_array<f32>;
@group(1) @binding(1) var block_sampler: sampler;

// 每个可绘制批次一个（xyz = 世界整数原点，w 保留）；用实例索引索引只读 storage buffer。
struct ClusterOrigin {
    origin: vec4<i32>,
};

@group(2) @binding(0) var<storage, read> cluster_origins: array<ClusterOrigin>;
@group(3) @binding(0) var shadow_map: texture_depth_2d_array;
@group(3) @binding(1) var shadow_sampler: sampler_comparison;

struct MaterialFace {
    layer: u32,
    resolution: u32,
    height: u32,
    normal_ao: u32,
};
@group(1) @binding(2) var normal_height: texture_2d_array<f32>;
@group(1) @binding(3) var surface_params: texture_2d_array<f32>;
@group(1) @binding(4) var<storage, read> face_materials: array<MaterialFace>;
@group(1) @binding(5) var block_linear_sampler: sampler;

const ALPHA_CUTOFF: f32 = 0.5;

struct CascadeMatrix {
    view_proj: mat4x4<f32>,
};
@group(3) @binding(0) var<uniform> cascade_matrix: CascadeMatrix;

fn material_for(packed: u32, face: u32) -> MaterialFace {
    let block = (packed >> 8u) & 0xffffu;
    return face_materials[block * 6u + face];
}

struct VertexInput {
    @location(0) local_pos: vec4<u32>,
    @location(1) packed: u32,
};

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) @interpolate(flat) normal: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) ao: f32,
    @location(3) @interpolate(flat) layer: u32,
    @location(4) world_pos: vec3<f32>,
    @location(5) area: f32,
    @location(6) @interpolate(flat) sky_light: vec3<f32>,
    @location(7) @interpolate(flat) sun_light: vec3<f32>,
    @location(8) @interpolate(flat) face_info: vec4<u32>, // face, native size, height present, normal/AO present
    @location(9) @interpolate(flat) world_i: vec3<i32>,
    @location(10) @interpolate(flat) block: u32,
    @location(11) @interpolate(flat) forest_coverage: f32,
};

// 面序号 → 法线（顺序必须和 Rust 侧 FACES 一致）
fn face_normal(f: u32) -> vec3<f32> {
    switch f {
        case 0u: { return vec3<f32>(1.0, 0.0, 0.0); }
        case 1u: { return vec3<f32>(-1.0, 0.0, 0.0); }
        case 2u: { return vec3<f32>(0.0, 1.0, 0.0); }
        case 3u: { return vec3<f32>(0.0, -1.0, 0.0); }
        case 4u: { return vec3<f32>(0.0, 0.0, 1.0); }
        default: { return vec3<f32>(0.0, 0.0, -1.0); }
    }
}

// 面序号 + 世界整数坐标 → 贴图 UV；相移不随相机锚点变化。
fn face_uv_int(f: u32, p: vec3<i32>) -> vec2<f32> {
    return face_uv(f, vec3<f32>(f32(p.x), f32(p.y), f32(p.z)));
}

// 面序号 + 世界坐标 → 贴图 UV（按方块平铺，配合 Repeat）
fn face_uv(f: u32, p: vec3<f32>) -> vec2<f32> {
    switch f {
        case 0u: { return vec2<f32>(-p.z, -p.y); }
        case 1u: { return vec2<f32>(p.z, -p.y); }
        case 2u: { return vec2<f32>(p.x, p.z); }
        case 3u: { return vec2<f32>(p.x, -p.z); }
        case 4u: { return vec2<f32>(p.x, -p.y); }
        default: { return vec2<f32>(-p.x, -p.y); }
    }
}

// 轴对齐的法线在整张面上不变，冷暖光照在顶点阶段算一次。
// 颜色与强度由 CPU 的太阳高度角调色板给出（见 src/render/sky.rs）。
const GROUND_BOUNCE: vec3<f32> = vec3<f32>(0.21, 0.17, 0.14);
const MOON_LIGHT: vec3<f32> = vec3<f32>(0.20, 0.30, 0.58);

fn ambient_light(n: vec3<f32>) -> vec3<f32> {
    let ground = GROUND_BOUNCE * globals.sky_light.w;
    return mix(ground, globals.sky_light.rgb, n.y * 0.5 + 0.5);
}

fn sun_color() -> vec3<f32> {
    return globals.sun_light.rgb;
}

fn direct_light(n: vec3<f32>) -> vec3<f32> {
    let ndl = dot(n, globals.sun.xyz);
    return sun_color() * (globals.sun_light.w * max(ndl, 0.0))
        + MOON_LIGHT * (0.14 * (1.0 - globals.sky_params.w) * max(-ndl, 0.0));
}

@vertex
fn vs_main(in: VertexInput, @builtin(instance_index) instance_index: u32) -> VertexOutput {
    var out: VertexOutput;

    let face = (in.packed >> 0u) & 0x7u;
    let ao_level = (in.packed >> 3u) & 0x7u;
    let material = material_for(in.packed, face);
    let area = (in.packed >> 24u) & 0xFFu;

    // 局部整数坐标 → 世界整数坐标 → 相对相机锚点的渲染坐标。
    let local_i = vec3<i32>(i32(in.local_pos.x), i32(in.local_pos.y), i32(in.local_pos.z));
    let world_i = local_i + cluster_origins[instance_index].origin.xyz;
    let world = vec3<f32>(world_i - globals.camera_anchor.xyz);

    let normal = face_normal(face);
    out.clip_position = globals.view_proj * vec4<f32>(world, 1.0);
    if globals.snapshot_face_camera.w > 0.5
        && dot(normal, globals.snapshot_face_camera.xyz - world) <= 0.0
    {
        // Keep the source camera's backface result frozen while the observer moves.
        out.clip_position = vec4<f32>(2.0, 2.0, 2.0, 1.0);
    }
    out.normal = normal;
    out.uv = face_uv_int(face, world_i);
    out.ao = f32(ao_level) * 0.25;
    out.layer = material.layer;
    out.block = (in.packed >> 8u) & 0xffffu;
    out.forest_coverage = f32(in.local_pos.w) / 255.0;
    out.world_pos = world;
    out.world_i = world_i;
    out.area = f32(area);
    out.face_info = vec4<u32>(face, material.resolution, material.height, material.normal_ao);
    if globals.material_flags.z != 0u {
        out.sky_light = ambient_light(normal);
        out.sun_light = direct_light(normal);
    }
    return out;
}

// 固定面明暗：顶 1.0 / 底 0.5 / ±Z 0.8 / ±X 0.6
fn face_shade(n: vec3<f32>) -> f32 {
    let top = max(n.y, 0.0) * 1.0;
    let bottom = max(-n.y, 0.0) * 0.5;
    let sides_z = abs(n.z) * 0.8;
    let sides_x = abs(n.x) * 0.6;
    return top + bottom + sides_z + sides_x;
}

@vertex
fn vs_shadow(in: VertexInput, @builtin(instance_index) instance_index: u32) -> ShadowVertexOutput {
    let face = (in.packed >> 0u) & 0x7u;
    let material = material_for(in.packed, face);
    let local_i = vec3<i32>(i32(in.local_pos.x), i32(in.local_pos.y), i32(in.local_pos.z));
    let world_i = local_i + cluster_origins[instance_index].origin.xyz;
    let world = vec3<f32>(world_i - globals.camera_anchor.xyz);
    var out: ShadowVertexOutput;
    out.position = cascade_matrix.view_proj * vec4<f32>(world, 1.0);
    out.uv = face_uv_int(face, world_i);
    out.layer = material.layer;
    return out;
}

struct ShadowVertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) @interpolate(flat) layer: u32,
};

@fragment
fn fs_shadow(in: ShadowVertexOutput) {
    let alpha = textureSample(block_textures, block_sampler, in.uv, in.layer).a;
    if alpha < ALPHA_CUTOFF {
        discard;
    }
}

fn sun_visibility(world: vec3<f32>, normal: vec3<f32>, dist: f32) -> f32 {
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

struct SkyVertexOutput {
    @builtin(position) position: vec4<f32>,
};

@vertex
fn vs_sky(@builtin(vertex_index) vertex_index: u32) -> SkyVertexOutput {
    let positions = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(3.0, -1.0),
        vec2<f32>(-1.0, 3.0),
    );
    var out: SkyVertexOutput;
    out.position = vec4<f32>(positions[vertex_index], 0.0, 1.0);
    return out;
}

// 星点：把方向映射到立方体的 6 个面，再在面内切空间里取网格。
// 旧实现用 1/y 平面投影，低空会把格子拉得极细，转视角时星点会闪。
fn star_field(ray: vec3<f32>) -> vec2<f32> {
    let a = abs(ray);
    var face = 0u;
    var uv: vec2<f32>;
    if a.x >= a.y && a.x >= a.z {
        uv = ray.yz / max(a.x, 1e-5);
        face = select(1u, 0u, ray.x > 0.0);
    } else if a.y >= a.z {
        uv = ray.xz / max(a.y, 1e-5);
        face = select(3u, 2u, ray.y > 0.0);
    } else {
        uv = ray.xy / max(a.z, 1e-5);
        face = select(5u, 4u, ray.z > 0.0);
    }
    let cells = 30.0;
    let grid = (uv * 0.5 + 0.5) * cells;
    let cell = floor(grid);
    let local = fract(grid);
    let offset = vec2<f32>(f32(face) * 53.0, f32(face) * 17.0);
    let seed = hash21(cell + offset);
    let center = vec2<f32>(
        hash21(cell + offset + vec2<f32>(19.1, 7.7)),
        hash21(cell + offset + vec2<f32>(3.4, 41.3)),
    );
    // 星点只放在格子内部（留出大于半径的边距），跨格时不会被裁掉。
    let inside = step(0.2, center.x) * step(center.x, 0.8)
        * step(0.2, center.y) * step(center.y, 0.8);
    let present = step(0.7, seed);
    let shape = 1.0 - smoothstep(0.03, 0.09, distance(local, center));
    let brightness = mix(0.35, 1.0, hash21(cell + offset + vec2<f32>(7.3, 23.9)));
    return vec2<f32>(present * inside * shape * brightness, seed);
}

@fragment
fn fs_sky(@builtin(position) pixel: vec4<f32>) -> @location(0) vec4<f32> {
    let viewport = globals.sky_params.xy;
    let ndc = vec2<f32>(pixel.x / viewport.x * 2.0 - 1.0, 1.0 - pixel.y / viewport.y * 2.0);
    let world = globals.inv_view_proj * vec4<f32>(ndc, 0.5, 1.0);
    let ray = normalize(world.xyz / world.w - globals.camera_pos_far.xyz);
    let sun = normalize(globals.sun.xyz);
    let daylight = globals.sky_params.w;
    let night = globals.sky_phase.x;
    let twilight = globals.sky_phase.y;
    let vertical = smoothstep(-0.08, 0.72, ray.y);

    let horizon = globals.horizon_color.rgb;
    let zenith = globals.zenith_color.rgb;
    var color = mix(horizon, zenith, vertical);
    if globals.material_flags.z == 0u {
        let disc = smoothstep(0.9993, 0.9995, abs(dot(ray, sun)));
        let body = select(vec3<f32>(0.74, 0.82, 1.0), vec3<f32>(1.0, 0.96, 0.82), dot(ray, sun) > 0.0);
        return vec4<f32>(mix(color, body, disc * smoothstep(-0.02, 0.02, ray.y)), 1.0);
    }

    let sunset_band = twilight
        * pow(max(dot(normalize(vec3<f32>(sun.x, 0.0, sun.z) + vec3<f32>(1e-5, 0.0, 0.0)),
                    normalize(vec3<f32>(ray.x, 0.0, ray.z) + vec3<f32>(1e-5, 0.0, 0.0))), 0.0), 2.5)
        * (1.0 - smoothstep(0.0, 0.16, ray.y))
        * 0.85;
    color = mix(color, vec3<f32>(0.95, 0.34, 0.12), sunset_band);

    let sun_dot = dot(ray, sun);
    let sun_disc = smoothstep(cos(0.012), cos(0.008), sun_dot) * smoothstep(-0.10, 0.0, sun.y);
    let sun_halo = pow(max(sun_dot, 0.0), 48.0) * daylight * 0.22;
    color += vec3<f32>(1.0, 0.48, 0.20) * sun_halo;
    let disc_color = mix(globals.sun_light.rgb, vec3<f32>(1.0, 0.94, 0.82), 0.45);
    color = mix(color, disc_color, sun_disc);

    let moon_dot = dot(ray, -sun);
    let moon_disc = smoothstep(cos(0.014), cos(0.009), moon_dot) * night;
    let moon_halo = pow(max(moon_dot, 0.0), 36.0) * night * 0.12;
    color += vec3<f32>(0.38, 0.50, 0.85) * moon_halo;
    color = mix(color, vec3<f32>(0.72, 0.82, 1.0), moon_disc);

    if ray.y > -0.02 {
        let star = star_field(ray);
        let twinkle = 0.82 + 0.18 * sin(globals.sky_params.z * 1.1 + star.y * 6.28318);
        let horizon_fade = smoothstep(-0.02, 0.10, ray.y);
        color += vec3<f32>(0.64, 0.76, 1.0) * star.x * twinkle * night * horizon_fade;
    }

    if ray.y > -0.04 {
        let cloud_uv = ray.xz / max(ray.y + 0.24, 0.16) * 1.25
            + vec2<f32>(globals.sky_params.z * 0.008, globals.sky_params.z * 0.002);
        let broad = value_noise(cloud_uv * 2.2);
        let detail = value_noise(cloud_uv * 4.7 + vec2<f32>(13.7, 5.2));
        let cloud_shape = smoothstep(0.48, 0.74, broad * 0.74 + detail * 0.26);
        let cloud_alpha = cloud_shape * smoothstep(-0.04, 0.18, ray.y) * 0.68;
        let cloud_day = vec3<f32>(0.92, 0.94, 0.98);
        let cloud_night = vec3<f32>(0.045, 0.060, 0.12);
        var cloud_color = mix(cloud_night, cloud_day, daylight);
        // 霞光只染被太阳照到的云；太阳落下后云层转为暗蓝灰。
        cloud_color = mix(cloud_color, vec3<f32>(1.0, 0.40, 0.20), twilight * 0.38 * daylight);
        color = mix(color, cloud_color, cloud_alpha);
    }

    return vec4<f32>(color, 1.0);
}

// ---------------- 模式 1/2：纯几何 ----------------
@fragment
fn fs_solid(in: VertexOutput) -> @location(0) vec4<f32> {
    let shade = face_shade(normalize(in.normal));
    return vec4<f32>(vec3<f32>(0.8, 0.8, 0.8) * shade, 1.0);
}

// ---------------- 模式 3：AO ----------------
@fragment
fn fs_ao(in: VertexOutput) -> @location(0) vec4<f32> {
    return vec4<f32>(vec3<f32>(in.ao), 1.0);
}

// ---------------- 模式 4：法线 ----------------
@fragment
fn fs_normal(in: VertexOutput) -> @location(0) vec4<f32> {
    return vec4<f32>(normalize(in.normal) * 0.5 + vec3<f32>(0.5), 1.0);
}

// ---------------- 模式 5：四边形面积热力图 ----------------
@fragment
fn fs_quad_area(in: VertexOutput) -> @location(0) vec4<f32> {
    let t = clamp(in.area / 48.0, 0.0, 1.0);
    let r = clamp(t * 2.0, 0.0, 1.0);
    let g = clamp(2.0 - t * 4.0, 0.0, 1.0) + clamp(t * 4.0 - 2.0, 0.0, 1.0);
    let b = clamp(1.0 - t * 2.0, 0.0, 1.0);
    return vec4<f32>(vec3<f32>(r, g, b) * 0.9, 1.0);
}

// ---------------- 模式 6：区块随机色 ----------------
@fragment
fn fs_chunk_color(in: VertexOutput) -> @location(0) vec4<f32> {
    let p = in.world_i.xz;
    let side = vec2<i32>(16);
    let quotient = p / side;
    let remainder = p - quotient * side;
    let cell_i = select(quotient, quotient - vec2<i32>(1), remainder < vec2<i32>(0));
    let cell = vec2<f32>(f32(cell_i.x), f32(cell_i.y));
    let h = fract(sin(dot(cell, vec2<f32>(12.9898, 78.233))) * 43758.5453);
    let rgb = vec3<f32>(h, fract(h * 7.31), fract(h * 3.17));
    return vec4<f32>(rgb * 0.55 + 0.2, 1.0);
}
