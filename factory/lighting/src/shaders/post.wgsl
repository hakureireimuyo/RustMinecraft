// HDR 后处理：泛光阈值、软高光压缩、FXAA、调色、暗角与抖动。
//
// 场景先画进 Rgba16Float，高光（太阳、反射）可以超过 1.0。
// 色调映射输出线性值，交给交换链做 sRGB 编码。

struct PostParams {
    // x 曝光、y 泛光强度、z 饱和度、w 对比度
    a: vec4<f32>,
    // x 暗角、y 泛光阈值、z 全分辨率宽、w 全分辨率高
    b: vec4<f32>,
    // x 调试直通、y 日照、z 泛光宽、w 泛光高
    c: vec4<f32>,
    // x 接触遮蔽强度、y 采样半径（方块）、zw 保留
    d: vec4<f32>,
    inv_view_proj: mat4x4<f32>,
};

@group(0) @binding(0) var scene_tex: texture_2d<f32>;
@group(0) @binding(1) var linear_sampler: sampler;
@group(0) @binding(2) var<uniform> post: PostParams;
@group(0) @binding(3) var bloom_tex: texture_2d<f32>;
@group(0) @binding(4) var depth_tex: texture_depth_2d;
