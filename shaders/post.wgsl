// HDR 后处理：泛光阈值、软高光压缩、FXAA、调色、暗角与抖动。
//
// 场景先画进 Rgba16Float，高光（太阳、反射）可以超过 1.0。
// 这里只压超过 1 的部分：暗部和中间调保持原值，交给交换链的 sRGB 编码，
// 这样不会像直接套 ACES 那样把阴影压成一片黑。

struct PostParams {
    // x 曝光、y 泛光强度、z 饱和度、w 对比度
    a: vec4<f32>,
    // x 暗角、y 泛光阈值、z 全分辨率宽、w 全分辨率高
    b: vec4<f32>,
    // x 调试直通、y 时间、z 泛光宽、w 泛光高
    c: vec4<f32>,
};

@group(0) @binding(0) var scene_tex: texture_2d<f32>;
@group(0) @binding(1) var linear_sampler: sampler;
@group(0) @binding(2) var<uniform> post: PostParams;
@group(0) @binding(3) var bloom_tex: texture_2d<f32>;

@vertex
fn vs_post(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    let corner = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    return vec4<f32>(corner * 2.0 - 1.0, 0.0, 1.0);
}

// 一半分辨率的亮度提取；软阈值避免泛光阈值边缘出现一圈硬边。
@fragment
fn fs_bright(@builtin(position) pixel: vec4<f32>) -> @location(0) vec4<f32> {
    let uv = pixel.xy / post.c.zw;
    let color = max(textureSample(scene_tex, linear_sampler, uv).rgb * post.a.x, vec3<f32>(0.0));
    let luma = max(dot(color, vec3<f32>(0.2126, 0.7152, 0.0722)), 1e-5);
    let weight = max(luma - post.b.y, 0.0) / luma;
    return vec4<f32>(color * weight, 1.0);
}

// 只把超过 1.0 的高光往回收，0..1 的暗部与中间调完全不动。
fn soft_clip(color: vec3<f32>) -> vec3<f32> {
    let over = max(color - vec3<f32>(1.0), vec3<f32>(0.0));
    return min(color, vec3<f32>(1.0)) + over / (vec3<f32>(1.0) + over * 0.6);
}

fn scene_hdr(uv: vec2<f32>) -> vec3<f32> {
    let base = textureSample(scene_tex, linear_sampler, uv).rgb * post.a.x;
    let bloom = textureSample(bloom_tex, linear_sampler, uv).rgb * post.a.y;
    return max(base + bloom, vec3<f32>(0.0));
}

fn display(uv: vec2<f32>) -> vec3<f32> {
    return soft_clip(scene_hdr(uv));
}

fn luma(color: vec3<f32>) -> f32 {
    return dot(color, vec3<f32>(0.2126, 0.7152, 0.0722));
}

// 轻量 FXAA：只在高对比边缘混一点邻域平均，不追求锐利度。
fn fxaa(uv: vec2<f32>) -> vec3<f32> {
    let texel = 1.0 / post.b.zw;
    let center = display(uv);
    let nw = display(uv + vec2<f32>(-1.0, -1.0) * texel);
    let ne = display(uv + vec2<f32>(1.0, -1.0) * texel);
    let sw = display(uv + vec2<f32>(-1.0, 1.0) * texel);
    let se = display(uv + vec2<f32>(1.0, 1.0) * texel);
    let low = min(luma(center), min(min(luma(nw), luma(ne)), min(luma(sw), luma(se))));
    let high = max(luma(center), max(max(luma(nw), luma(ne)), max(luma(sw), luma(se))));
    let edge = smoothstep(0.02, 0.22, high - low);
    let average = (nw + ne + sw + se) * 0.25;
    return mix(center, average, edge * 0.45);
}

fn dither(pixel: vec2<f32>) -> f32 {
    let noise = fract(sin(dot(pixel, vec2<f32>(12.9898, 78.233))) * 43758.5453);
    return (noise - 0.5) / 255.0;
}

@fragment
fn fs_composite(@builtin(position) pixel: vec4<f32>) -> @location(0) vec4<f32> {
    let uv = pixel.xy / post.b.zw;
    if post.c.x > 0.5 {
        // 调试模式直通：AO / 法线 / 块色这类视图必须保持原值。
        return vec4<f32>(textureSample(scene_tex, linear_sampler, uv).rgb, 1.0);
    }
    var color = fxaa(uv);
    color = mix(vec3<f32>(luma(color)), color, post.a.z);
    // 以 0.18 中灰为轴做（默认 1.0 时不动），保留暗部层次。
    color = (color - vec3<f32>(0.18)) * post.a.w + vec3<f32>(0.18);
    // 极轻的暖色偏移，让直射光和环境光不在中间灰上打架。
    color *= vec3<f32>(1.02, 1.0, 0.985);
    let centered = uv - vec2<f32>(0.5);
    let vignette = 1.0 - post.b.x * smoothstep(0.32, 0.86, length(centered) * 1.35);
    color = max(color * vignette + dither(pixel.xy), vec3<f32>(0.0));
    // 交换链是 sRGB 格式：这里输出线性值，硬件负责编码。
    return vec4<f32>(color, 1.0);
}