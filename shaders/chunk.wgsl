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
    sky_color: vec4<f32>,
    light_view_proj: mat4x4<f32>,
    sun: vec4<f32>,
};

@group(0) @binding(0) var<uniform> globals: Globals;

@group(1) @binding(0) var block_textures: texture_2d_array<f32>;
@group(1) @binding(1) var block_sampler: sampler;

// 每个聚簇一个（xyz = 聚簇原点，w 保留）
struct ClusterOrigin {
    origin: vec4<f32>,
};

@group(2) @binding(0) var<uniform> cluster: ClusterOrigin;
@group(3) @binding(0) var shadow_map: texture_depth_2d;
@group(3) @binding(1) var shadow_sampler: sampler_comparison;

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
const SUN_COLOR: vec3<f32> = vec3<f32>(1.00, 0.79, 0.55);
const SKY_LIGHT: vec3<f32> = vec3<f32>(0.42, 0.53, 0.68);
const GROUND_BOUNCE: vec3<f32> = vec3<f32>(0.21, 0.17, 0.14);

@vertex
fn vs_main(in: VertexInput) -> VertexOutput {
    var out: VertexOutput;

    let face = (in.packed >> 0u) & 0x7u;
    let ao_level = (in.packed >> 3u) & 0x7u;
    let layer = (in.packed >> 8u) & 0xFFu;
    let area = (in.packed >> 16u) & 0xFFu;

    // 局部坐标（整数）→ 世界坐标
    let local = vec3<f32>(f32(in.local_pos.x), f32(in.local_pos.y), f32(in.local_pos.z));
    let world = local + cluster.origin.xyz;

    out.clip_position = globals.view_proj * vec4<f32>(world, 1.0);
    let normal = face_normal(face);
    out.normal = normal;
    out.uv = face_uv(face, world);
    out.ao = f32(ao_level) * 0.25;
    out.layer = layer;
    out.world_pos = world;
    out.area = f32(area);
    out.sky_light = mix(GROUND_BOUNCE, SKY_LIGHT, normal.y * 0.5 + 0.5);
    out.sun_light = SUN_COLOR * (0.80 * max(dot(normal, globals.sun.xyz), 0.0));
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
fn vs_shadow(in: VertexInput) -> @builtin(position) vec4<f32> {
    let world = vec3<f32>(in.local_pos.xyz) + cluster.origin.xyz;
    return globals.light_view_proj * vec4<f32>(world, 1.0);
}

fn sun_visibility(world: vec3<f32>, normal: vec3<f32>) -> f32 {
    if globals.sun.w == 0.0 || dot(normal, globals.sun.xyz) <= 0.0 {
        return 1.0;
    }
    let p = (globals.light_view_proj * vec4<f32>(world + normal * 0.10, 1.0)).xyz;
    let edge = max(abs(p.x), abs(p.y));
    if edge >= 1.0 || p.z <= 0.0 || p.z >= 1.0 {
        return 1.0;
    }
    let uv = p.xy * vec2<f32>(0.5, -0.5) + vec2<f32>(0.5);
    // 线性深度比较过滤四个相邻样本，阴影范围边缘平滑淡出。
    let visible = textureSampleCompareLevel(shadow_map, shadow_sampler, uv, p.z - 0.00012);
    return mix(visible, 1.0, smoothstep(0.80, 1.0, edge));
}

// ---------------- 模式 0：最终画面 ----------------
@fragment
fn fs_textured(in: VertexOutput) -> @location(0) vec4<f32> {
    let texel = textureSample(block_textures, block_sampler, in.uv, in.layer);
    let dist = distance(globals.camera_pos_far.xyz, in.world_pos);

    // 粗 LOD 没有 AO。近处缝隙压暗，远处平滑过渡到无遮挡。
    let occlusion = (1.0 - in.ao * in.ao) * (1.0 - smoothstep(100.0, 210.0, dist));
    let light = in.sky_light * (1.0 - 0.78 * occlusion)
              + in.sun_light * (1.0 - 0.62 * occlusion) * sun_visibility(in.world_pos, in.normal);
    let lit_color = texel.rgb * light;

    // 在同一线性色彩空间中混合雾色和天空清屏色。
    let fog = smoothstep(0.12, 0.88, dist / globals.camera_pos_far.w);
    return vec4<f32>(mix(lit_color, globals.sky_color.rgb, fog * fog), 1.0);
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
    let cell = floor(in.world_pos.xz / 16.0);
    let h = fract(sin(dot(cell, vec2<f32>(12.9898, 78.233))) * 43758.5453);
    let rgb = vec3<f32>(h, fract(h * 7.31), fract(h * 3.17));
    return vec4<f32>(rgb * 0.55 + 0.2, 1.0);
}
