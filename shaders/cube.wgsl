// 第 4 步：带相机矩阵与简单光照的立方体
//
// 顶点着色器负责「空间变换」，片元着色器负责「每个像素的颜色」。
//
// 变换链：
//   model * position      → 世界空间
//   view_proj * 世界坐标   → 裁剪空间（GPU 随后自动 ÷w → NDC → 屏幕）

struct Globals {
    view_proj: mat4x4<f32>,
    model: mat4x4<f32>,
    camera_pos: vec4<f32>,
};

// group 0 / binding 0 —— 必须和 Rust 侧 BindGroupLayout 完全对应
@group(0) @binding(0) var<uniform> globals: Globals;

struct VertexInput {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) color: vec3<f32>,
};

struct VertexOutput {
    // 裁剪空间坐标，GPU 靠它做光栅化与深度测试
    @builtin(position) clip_position: vec4<f32>,
    // 下面两个会被线性插值后交给片元着色器
    @location(0) normal: vec3<f32>,
    @location(1) color: vec3<f32>,
};

@vertex
fn vs_main(in: VertexInput) -> VertexOutput {
    var out: VertexOutput;

    let world_position = globals.model * vec4<f32>(in.position, 1.0);
    out.clip_position = globals.view_proj * world_position;

    // 法线是「方向」，所以 w = 0：只受旋转影响，不受平移影响。
    // ⚠️ 如果模型矩阵含非等比缩放，必须用它的逆转置矩阵变换法线，否则法线会歪。
    out.normal = (globals.model * vec4<f32>(in.normal, 0.0)).xyz;
    out.color = in.color;
    return out;
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    // 一个写死的平行光方向（世界空间，指向光来的方向）
    let light_dir = normalize(vec3<f32>(0.45, 1.0, 0.35));
    let n = normalize(in.normal);

    // Lambert 漫反射：夹角越小越亮；背面（dot < 0）截断为 0
    let diffuse = max(dot(n, light_dir), 0.0);

    // 环境光保证背光面不是纯黑，还能看出轮廓
    let ambient = 0.35;
    let lit = in.color * (ambient + diffuse * 0.75);

    return vec4<f32>(lit, 1.0);
}
