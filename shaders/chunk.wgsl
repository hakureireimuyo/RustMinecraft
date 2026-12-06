// 区块渲染：一个顶点着色器 + 多个片元入口（调试模式）
//
// 顶点阶段完全相同，只是片元阶段换成不同的可视化方式。
// 这样切换模式不需要重建网格，也不影响性能测量的可比性。

struct Globals {
    view_proj: mat4x4<f32>,
    camera_pos: vec4<f32>,
};

@group(0) @binding(0) var<uniform> globals: Globals;

@group(1) @binding(0) var block_textures: texture_2d_array<f32>;
@group(1) @binding(1) var block_sampler: sampler;

struct VertexInput {
    @location(0) position: vec3<f32>, // 世界坐标
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) ao: f32,
    @location(4) layer: u32,
    // rgb = 颜色乘数，a = 调试用：这个四边形的面积（方块数）
    @location(5) tint: vec4<f32>,
};

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) normal: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) ao: f32,
    @location(3) @interpolate(flat) layer: u32,
    @location(4) tint: vec4<f32>,
    @location(5) world_pos: vec3<f32>,
};

@vertex
fn vs_main(in: VertexInput) -> VertexOutput {
    var out: VertexOutput;
    out.clip_position = globals.view_proj * vec4<f32>(in.position, 1.0);
    out.normal = in.normal;
    out.uv = in.uv;
    out.ao = in.ao;
    out.layer = in.layer;
    out.tint = in.tint;
    out.world_pos = in.position;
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

fn ao_curve(ao: f32) -> f32 {
    return 0.15 + 0.85 * ao * ao;
}

// ---------------- 模式 0：最终画面 ----------------
@fragment
fn fs_textured(in: VertexOutput) -> @location(0) vec4<f32> {
    let shade = face_shade(normalize(in.normal));
    let ao = ao_curve(in.ao);
    let texel = textureSample(block_textures, block_sampler, in.uv, in.layer);
    return vec4<f32>(texel.rgb * in.tint.rgb * shade * ao, 1.0);
}

// ---------------- 模式 1/2：纯几何（Solid / Wireframe 共用） ----------------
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
// 每片方块 = 1，越大的合并矩形越暖（蓝 → 绿 → 黄 → 红）
@fragment
fn fs_quad_area(in: VertexOutput) -> @location(0) vec4<f32> {
    // tint 是 Unorm8x4：进到 shader 已经是 0..1，要先还原成 0..255
    let area = in.tint.a * 255.0;
    let t = clamp(area / 48.0, 0.0, 1.0);
    let r = clamp(t * 2.0, 0.0, 1.0);
    let g = clamp(2.0 - t * 4.0, 0.0, 1.0) + clamp(t * 4.0 - 2.0, 0.0, 1.0);
    let b = clamp(1.0 - t * 2.0, 0.0, 1.0);
    return vec4<f32>(vec3<f32>(r, g, b) * 0.9, 1.0);
}

// ---------------- 模式 6：区块随机色 ----------------
@fragment
fn fs_chunk_color(in: VertexOutput) -> @location(0) vec4<f32> {
    // 用世界坐标推出所属区块
    let cell = floor(in.world_pos.xz / 16.0);
    let h = fract(sin(dot(cell, vec2<f32>(12.9898, 78.233))) * 43758.5453);
    let rgb = vec3<f32>(h, fract(h * 7.31), fract(h * 3.17));
    return vec4<f32>(rgb * 0.55 + 0.2, 1.0);
}
