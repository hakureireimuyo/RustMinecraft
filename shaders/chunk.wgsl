// 区块渲染：纹理数组 + 固定面明暗 + AO
//
// 纹理数组（texture_2d_array）与图集的区别：
//   - 图集：一张大图，UV 要在整图范围内换算，mip 会把相邻格子混在一起
//   - 数组：N 张同尺寸贴图叠成「层」，每层有自己的 mip 链，完全不渗色
//
// 采样时多一个参数：层索引（对应方块的贴图编号）

struct Globals {
    view_proj: mat4x4<f32>,
    camera_pos: vec4<f32>,
};

@group(0) @binding(0) var<uniform> globals: Globals;

// 纹理数组：D2 的 array 版本
@group(1) @binding(0) var block_textures: texture_2d_array<f32>;
@group(1) @binding(1) var block_sampler: sampler;

struct VertexInput {
    @location(0) position: vec3<f32>, // 世界坐标
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>, // 层内 0..1
    @location(3) ao: f32,
    @location(4) layer: u32, // 第几层贴图
    // RGBA8（Unorm8x4）会在这里自动变成 vec4<f32>，每个分量 0..1
    @location(5) tint: vec4<f32>, // 顶点色乘数
};

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) normal: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) ao: f32,
    // 整数不能插值 → 必须 flat（同一个三角形内取第一个顶点的值）
    @location(3) @interpolate(flat) layer: u32,
    @location(4) tint: vec4<f32>,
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

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    let shade = face_shade(normalize(in.normal));
    let ao = 0.15 + 0.85 * in.ao * in.ao;

    // 第 3 个参数是数组层索引；mip 由硬件按屏幕像素密度自动选择
    let texel = textureSample(block_textures, block_sampler, in.uv, in.layer);

    // 贴图 × 顶点色（草顶面靠它把灰度图染成绿色）× 面明暗 × AO
    let lit = texel.rgb * in.tint.rgb * shade * ao;

    // 输出线性颜色；surface 是 sRGB 格式，硬件自动做 linear → sRGB 编码
    return vec4<f32>(lit, 1.0);
}
