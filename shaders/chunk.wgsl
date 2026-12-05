// 区块网格渲染：MC 风格的固定面明暗 + 顶点 AO
//
// 为什么不用真实的 Lambert 光照？
// - 方块的面法线只有 6 种，逐像素算 dot(n, L) 的结果和「按面的朝向选一个常数」
//   几乎没有区别，但要多做几百万次乘加。
// - MC 的做法是给每个朝向一个固定系数：顶面 1.0、±Z 侧面 0.8、±X 侧面 0.6、底面 0.5。
//   便宜、稳定，并且在视觉上强化了「方块」的几何感。
// - 真正的方向性光照留给太阳、生物、实体的动态光照系统。

struct Globals {
    view_proj: mat4x4<f32>,
    camera_pos: vec4<f32>,
};

@group(0) @binding(0) var<uniform> globals: Globals;

struct VertexInput {
    @location(0) position: vec3<f32>, // 世界坐标
    @location(1) normal: vec3<f32>,
    @location(2) color: vec3<f32>,
    @location(3) ao: f32,
};

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) normal: vec3<f32>,
    @location(1) color: vec3<f32>,
    @location(2) ao: f32,
};

@vertex
fn vs_main(in: VertexInput) -> VertexOutput {
    var out: VertexOutput;
    out.clip_position = globals.view_proj * vec4<f32>(in.position, 1.0);
    out.normal = in.normal;
    out.color = in.color;
    // AO 会被线性插值，顶点阶段不做任何处理
    out.ao = in.ao;
    return out;
}

// 固定面明暗：法线是轴对齐单位向量，所以恰好只有一项非零。
// 无分支写法：顶 1.0 / 底 0.5 / ±Z 0.8 / ±X 0.6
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

    // AO 曲线：直接用 in.ao（1.0 / 0.75 / 0.5 / 0.25 / 0）对比太温和，
    // 平方后再留一个 0.15 的下限，让墙角明显变暗但不会死黑。
    //   无遮挡 1.00 → 1.00
    //   一侧遮挡 0.75 → 0.63
    //   两侧遮挡 0.50 → 0.36
    //   三角遮挡 0.25 → 0.20
    //   内凹角   0.00 → 0.15
    let ao = 0.15 + 0.85 * in.ao * in.ao;

    // 颜色 × 面朝向系数 × 环境光遮蔽
    let lit = in.color * shade * ao;

    // 输出线性颜色；surface 是 sRGB 格式，硬件会自动做 linear → sRGB 编码
    return vec4<f32>(lit, 1.0);
}
