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
@group(0) @binding(4) var depth_tex: SceneDepth;

@vertex
fn vs_post(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    let corner = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    return vec4<f32>(corner * 2.0 - 1.0, 0.0, 1.0);
}

// 每个泛光像素覆盖 4x4 场景像素。四次双线性采样分别覆盖一个 2x2 象限，
// 避免移动的高光在中心采样点之间被整片漏掉。
fn bloom_source(uv: vec2<f32>, size: vec2<f32>) -> vec3<f32> {
    let offset = 0.25 / size;
    let diagonal = vec2<f32>(offset.x, -offset.y);
    return 0.25 * (
        textureSampleLevel(scene_tex, linear_sampler, uv - offset, 0.0).rgb
        + textureSampleLevel(scene_tex, linear_sampler, uv + offset, 0.0).rgb
        + textureSampleLevel(scene_tex, linear_sampler, uv - diagonal, 0.0).rgb
        + textureSampleLevel(scene_tex, linear_sampler, uv + diagonal, 0.0).rgb
    );
}

// 先对整个覆盖区滤波，再按亮度提取，阈值两侧用二次曲线平滑过渡。
@fragment
fn fs_bright(@builtin(position) pixel: vec4<f32>) -> @location(0) vec4<f32> {
    let uv = pixel.xy / post.c.zw;
    let color = max(bloom_source(uv, post.c.zw) * post.a.x, vec3<f32>(0.0));
    let luma = max(dot(color, vec3<f32>(0.2126, 0.7152, 0.0722)), 1e-5);
    let knee = 0.28;
    let excess = luma - post.b.y;
    let soft = clamp(excess + knee, 0.0, 2.0 * knee);
    let weight = max(excess, soft * soft / (4.0 * knee)) / luma;
    return vec4<f32>(min(color * weight, vec3<f32>(65504.0)), 1.0);
}

// AgX 风格近似：收窄色域后在对数曝光域做 S 曲线，18% 灰映射回 18%。
fn filmic(color: vec3<f32>) -> vec3<f32> {
    let gray = vec3<f32>(luma(color));
    let inset = mix(gray, color, 0.86);
    let stops = log2(max(inset, vec3<f32>(1e-8)) / 0.18);
    let mapped = 1.0 / (1.0 + (0.82 / 0.18) * exp2(-1.22 * stops));
    let saturation = mix(1.0 / 0.86, 1.0, smoothstep(0.55, 0.95, luma(mapped)));
    return max(mix(vec3<f32>(luma(mapped)), mapped, saturation), vec3<f32>(0.0));
}

fn scene_hdr(uv: vec2<f32>) -> vec3<f32> {
    let base = textureSample(scene_tex, linear_sampler, uv).rgb * post.a.x;
    let bloom = textureSample(bloom_tex, linear_sampler, uv).rgb * post.a.y;
    return max(base + bloom, vec3<f32>(0.0));
}

fn display(uv: vec2<f32>) -> vec3<f32> {
    return filmic(scene_hdr(uv));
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

fn load_depth(coord: vec2<i32>) -> f32 {
    let dim = vec2<i32>(textureDimensions(depth_tex));
    return textureLoad(depth_tex, clamp(coord, vec2<i32>(0), dim - vec2<i32>(1)), 0);
}

fn depth_position(coord: vec2<i32>, depth: f32) -> vec3<f32> {
    let dim = vec2<f32>(textureDimensions(depth_tex));
    let uv = (vec2<f32>(coord) + vec2<f32>(0.5)) / dim;
    let ndc = vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, depth, 1.0);
    let world = post.inv_view_proj * ndc;
    return world.xyz / world.w;
}

fn neighbor_position(coord: vec2<i32>, center: vec3<f32>) -> vec3<f32> {
    let d = load_depth(coord);
    if d >= 0.99999 {
        return center;
    }
    return depth_position(coord, d);
}

// 屏幕空间接触遮蔽：用深度重建近处表面，凹角和物体根部按半球遮挡压暗。
fn contact_ao(pixel: vec2<f32>) -> f32 {
    if post.d.x <= 0.0 {
        return 1.0;
    }
    let coord = vec2<i32>(i32(pixel.x), i32(pixel.y));
    let depth = load_depth(coord);
    if depth >= 0.99999 {
        return 1.0;
    }
    let center = depth_position(coord, depth);
    let fade = 1.0 - smoothstep(60.0, 180.0, length(center));
    if fade <= 0.0 {
        return 1.0;
    }
    let right = neighbor_position(coord + vec2<i32>(1, 0), center);
    let left = neighbor_position(coord + vec2<i32>(-1, 0), center);
    let down = neighbor_position(coord + vec2<i32>(0, 1), center);
    let up = neighbor_position(coord + vec2<i32>(0, -1), center);
    let raw = cross(right - left, down - up);
    let length_raw = length(raw);
    if length_raw < 1e-6 {
        return 1.0;
    }
    var normal = raw / length_raw;
    if dot(normal, center) > 0.0 {
        normal = -normal;
    }
    let dirs = array<vec2<f32>, 8>(
        vec2<f32>(1.0, 0.0),
        vec2<f32>(-1.0, 0.0),
        vec2<f32>(0.0, 1.0),
        vec2<f32>(0.0, -1.0),
        vec2<f32>(0.7071, 0.7071),
        vec2<f32>(-0.7071, 0.7071),
        vec2<f32>(0.7071, -0.7071),
        vec2<f32>(-0.7071, -0.7071),
    );
    let radius = post.d.y;
    var occlusion = 0.0;
    for (var i = 0u; i < 8u; i++) {
        for (var step = 1u; step <= 3u; step++) {
            let offset = dirs[i] * f32(step) * 2.0;
            let q_coord = coord + vec2<i32>(i32(round(offset.x)), i32(round(offset.y)));
            let q_depth = load_depth(q_coord);
            if q_depth >= 0.99999 {
                continue;
            }
            let delta = depth_position(q_coord, q_depth) - center;
            let dist = length(delta);
            if dist < 0.02 || dist > radius {
                continue;
            }
            let above = dot(delta, normal) / dist;
            occlusion += max(above - 0.06, 0.0) * (1.0 - dist / radius);
        }
    }
    return 1.0 - clamp(occlusion * (post.d.x / 24.0), 0.0, 0.55) * fade;
}

@fragment
fn fs_composite(@builtin(position) pixel: vec4<f32>) -> @location(0) vec4<f32> {
    let uv = pixel.xy / post.b.zw;
    if post.c.x > 0.5 {
        // 调试模式直通：AO / 法线 / 块色这类视图必须保持原值。
        return vec4<f32>(textureSample(scene_tex, linear_sampler, uv).rgb, 1.0);
    }
    var color = fxaa(uv) * contact_ao(pixel.xy);
    color = mix(vec3<f32>(luma(color)), color, post.a.z);
    // 以 0.18 中灰为轴做（默认 1.0 时不动），保留暗部层次。
    color = (color - vec3<f32>(0.18)) * post.a.w + vec3<f32>(0.18);
    let balance = mix(vec3<f32>(0.95, 0.99, 1.04), vec3<f32>(1.015, 1.0, 0.985), post.c.y);
    color *= balance;
    let centered = uv - vec2<f32>(0.5);
    let vignette = 1.0 - post.b.x * smoothstep(0.32, 0.86, length(centered) * 1.35);
    color = max(color * vignette + dither(pixel.xy), vec3<f32>(0.0));
    // 交换链是 sRGB 格式：这里输出线性值，硬件负责编码。
    return vec4<f32>(color, 1.0);
}
