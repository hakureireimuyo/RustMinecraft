// 实例化渲染：一份立方体模板 + N 份实例数据
//
// 顶点着色器对「顶点 × 实例」的每个组合各跑一次：
//   vertex_index 由 draw 的顶点范围决定，instance_index 由实例范围决定。
// 着色器里不需要知道自己是第几个实例 —— GPU 会自动按 step_mode 换数据。

struct Globals {
    view_proj: mat4x4<f32>,
    camera_pos: vec4<f32>,
};

@group(0) @binding(0) var<uniform> globals: Globals;

struct VertexInput {
    // 来自顶点缓冲（step_mode = Vertex）
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) color: vec3<f32>,
    // 来自实例缓冲（step_mode = Instance）
    @location(3) offset_scale: vec4<f32>,
    @location(4) instance_color: vec4<f32>,
};

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) normal: vec3<f32>,
    @location(1) color: vec3<f32>,
};

@vertex
fn vs_main(in: VertexInput) -> VertexOutput {
    var out: VertexOutput;

    // 模型变换：先按 w 缩放，再平移到 xyz。
    // 因为不含旋转，法线不需要变换。
    let world_position = in.position * in.offset_scale.w + in.offset_scale.xyz;
    out.clip_position = globals.view_proj * vec4<f32>(world_position, 1.0);

    out.normal = in.normal;
    // 顶点色 × 实例色：这样同一个模板立方体能呈现出不同「材质」
    out.color = in.color * in.instance_color.rgb;
    return out;
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    let light_dir = normalize(vec3<f32>(0.45, 1.0, 0.35));
    let n = normalize(in.normal);

    let diffuse = max(dot(n, light_dir), 0.0);
    let ambient = 0.35;
    let lit = in.color * (ambient + diffuse * 0.75);

    return vec4<f32>(lit, 1.0);
}
