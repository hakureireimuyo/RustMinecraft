// HUD 2D 几何底板与性能折线（屏幕空间纯色三角形，文字由 glyphon 独立绘制）
//
// 顶点坐标已在 CPU 侧由像素坐标转为 NDC，无深度测试，按图层顺序与文字交替混合。

struct VsIn {
    @location(0) pos: vec2<f32>,
    @location(1) color: vec4<f32>,
};

struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) color: vec4<f32>,
};

@vertex
fn vs_main(in: VsIn) -> VsOut {
    var out: VsOut;
    out.clip = vec4<f32>(in.pos, 0.0, 1.0);
    out.color = in.color;
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    return in.color;
}
