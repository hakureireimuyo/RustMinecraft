// 泛光的可分离高斯模糊：水平 / 垂直共用一条管线，方向由 uniform 给出。

struct BlurParams {
    // xy = 一个纹素的 UV 步长
    step: vec4<f32>,
};

@group(0) @binding(0) var src_tex: texture_2d<f32>;
@group(0) @binding(1) var linear_sampler: sampler;
@group(0) @binding(2) var<uniform> blur: BlurParams;

@vertex
fn vs_post(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    let corner = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    return vec4<f32>(corner * 2.0 - 1.0, 0.0, 1.0);
}

@fragment
fn fs_blur(@builtin(position) pixel: vec4<f32>) -> @location(0) vec4<f32> {
    let uv = pixel.xy / vec2<f32>(textureDimensions(src_tex));
    let step = blur.step.xy;
    var color = textureSample(src_tex, linear_sampler, uv).rgb * 0.227027;
    color += (textureSample(src_tex, linear_sampler, uv + step * 1.384615).rgb
        + textureSample(src_tex, linear_sampler, uv - step * 1.384615).rgb) * 0.316216;
    color += (textureSample(src_tex, linear_sampler, uv + step * 3.230769).rgb
        + textureSample(src_tex, linear_sampler, uv - step * 3.230769).rgb) * 0.070270;
    return vec4<f32>(color, 1.0);
}
