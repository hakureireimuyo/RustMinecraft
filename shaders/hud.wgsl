// HUD（屏幕空间文字）
//
// 顶点坐标已经是 NDC（CPU 侧算好），所以顶点着色器什么都不做。
// 没有任何深度测试 —— HUD 永远盖在最上层。

struct VsIn {
    @location(0) pos: vec2<f32>,   // 已经是 NDC
    @location(1) uv: vec2<f32>,
    @location(2) color: vec4<f32>,
};

struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
};

@vertex
fn vs_main(in: VsIn) -> VsOut {
    var out: VsOut;
    // z = 0 即可：没有深度缓冲
    out.clip = vec4<f32>(in.pos, 0.0, 1.0);
    out.uv = in.uv;
    out.color = in.color;
    return out;
}

// 字体图集是单通道（R8）的位图：1 = 有像素，0 = 透明
@group(0) @binding(0) var font_tex: texture_2d<f32>;
@group(0) @binding(1) var font_sampler: sampler;

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let coverage = textureSample(font_tex, font_sampler, in.uv).r;
    // 用顶点 alpha 控制整体透明度（背景板用低 alpha）
    return vec4<f32>(in.color.rgb, in.color.a * coverage);
}
