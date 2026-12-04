// 第 3 步：第一个三角形
//
// 顶点着色器 vs 片元着色器：
//   - 顶点着色器：每个顶点跑一次，输出「裁剪空间坐标」(clip space)
//   - 然后 GPU 做光栅化：把三角形拆成像素，并在三角形内部**插值**顶点数据
//   - 片元着色器：每个像素跑一次，决定颜色
//
// 插值就是为什么三个顶点给三种颜色，屏幕上会出现渐变。

struct VertexInput {
    @location(0) position: vec3<f32>,
    @location(1) color: vec3<f32>,
};

struct VertexOutput {
    // @builtin(position) 是必须的：GPU 靠它做光栅化。
    // 注意 wgpu 的裁剪空间：x/y ∈ [-1, 1]，**y 朝上**，z ∈ [0, 1]（0 是近平面）。
    // 这和 Vulkan / DX 的 z 范围、y 方向都不同，是 wgpu 会在内部帮你转换的部分。
    @builtin(position) clip_position: vec4<f32>,
    // 普通 user-defined 输出会被线性插值后传给片元着色器
    @location(0) color: vec3<f32>,
};

@vertex
fn vs_main(in: VertexInput) -> VertexOutput {
    var out: VertexOutput;
    // w = 1.0 表示这是一个「点」而不是方向向量（透视除法时才不会被扭曲）。
    out.clip_position = vec4<f32>(in.position, 1.0);
    out.color = in.color;
    return out;
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    // 输出 alpha = 1.0。颜色值是线性的，surface 是 sRGB 格式时 GPU 会自动编码。
    return vec4<f32>(in.color, 1.0);
}
