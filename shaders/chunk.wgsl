// 区块网格渲染：纹理图集 + 固定面明暗 + 顶点 AO
//
// 两个 bind group 的分工：
//   group 0 → 每帧都变的相机数据（uniform buffer）
//   group 1 → 不常变的纹理资源（图集 + 采样器）
// 这样每帧只更新 group 0，group 1 建一次就够。

struct Globals {
    view_proj: mat4x4<f32>,
    camera_pos: vec4<f32>,
};

@group(0) @binding(0) var<uniform> globals: Globals;

// 图集是 sRGB 格式的纹理，采样时硬件会自动把 sRGB 解码成线性值
@group(1) @binding(0) var atlas: texture_2d<f32>;
@group(1) @binding(1) var atlas_sampler: sampler;

struct VertexInput {
    @location(0) position: vec3<f32>, // 世界坐标
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>, // 已算好半像素内缩的图集 UV
    @location(3) ao: f32,
};

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) normal: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) ao: f32,
};

@vertex
fn vs_main(in: VertexInput) -> VertexOutput {
    var out: VertexOutput;
    out.clip_position = globals.view_proj * vec4<f32>(in.position, 1.0);
    out.normal = in.normal;
    out.uv = in.uv;
    out.ao = in.ao;
    return out;
}

// 固定面明暗：法线是轴对齐单位向量，恰好只有一项非零。
// 顶 1.0 / 底 0.5 / ±Z 0.8 / ±X 0.6
fn face_shade(n: vec3<f32>) -> f32 {
    let top = max(n.y, 0.0) * 1.0;
    let bottom = max(-n.y, 0.0) * 0.5;
    let sides_z = abs(n.z) * 0.8;
    let sides_x = abs(n.x) * 0.6;
    return top + bottom + sides_z + sides_x;
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    let shade = face_shade(normalize(in.normal));

    // AO 曲线：平方 + 0.15 下限，让墙角明显变暗但不会死黑
    let ao = 0.15 + 0.85 * in.ao * in.ao;

    // 最近邻采样：像素风的关键。texel 已经在图集里，直接取色
    let texel = textureSample(atlas, atlas_sampler, in.uv);

    let lit = texel.rgb * shade * ao;

    // 输出线性颜色；surface 是 sRGB 格式，硬件会自动做 linear → sRGB 编码
    return vec4<f32>(lit, 1.0);
}
