// 区块网格渲染
//
// 与第 6 步的实例化版本相比，实例输入被去掉了：
// 顶点位置**已经是世界坐标**（mesher 直接烘焙），
// 所以顶点着色器里只剩下一次 view_proj 乘法。
//
// 代价与收益：
// - 收益：被遮挡的面根本不存在，三角形数和顶点数大幅下降
// - 代价：区块不能独立移动（不过地图本来就不动）；坐标精度受 f32 限制

struct Globals {
    view_proj: mat4x4<f32>,
    camera_pos: vec4<f32>,
};

@group(0) @binding(0) var<uniform> globals: Globals;

struct VertexInput {
    @location(0) position: vec3<f32>, // 世界坐标
    @location(1) normal: vec3<f32>,
    @location(2) color: vec3<f32>,
};

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) normal: vec3<f32>,
    @location(1) color: vec3<f32>,
};

@vertex
fn vs_main(in: VertexInput) -> VertexOutput {
    var out: VertexOutput;
    out.clip_position = globals.view_proj * vec4<f32>(in.position, 1.0);
    out.normal = in.normal;
    out.color = in.color;
    return out;
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    // 方向光（世界空间常量）
    let light_dir = normalize(vec3<f32>(0.45, 1.0, 0.35));
    let n = normalize(in.normal);

    // Lambert 漫反射 + 环境光
    let diffuse = max(dot(n, light_dir), 0.0);
    let ambient = 0.35;
    let lit = in.color * (ambient + diffuse * 0.75);

    // 输出线性颜色；surface 是 sRGB 格式，硬件自动编码
    return vec4<f32>(lit, 1.0);
}
