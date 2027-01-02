// Adapted from Mellow 3.5.1, Copyright (c) 2026 TheCMK, MIT (see LICENSE).
// composite2..7: downsample the whole scene, then accumulate three scales.
fn reference_down(src: texture_2d<f32>, bilinear: sampler, uv: vec2<f32>) -> vec3<f32> {
    let d = 1.0 / vec2<f32>(textureDimensions(src));
    var color = textureSampleLevel(src, bilinear, uv, 0.0).rgb;
    for (var i = 0u; i < 4u; i++) {
        let offset = vec2<f32>(select(-1.0, 1.0, (i & 1u) != 0u),
                               select(-1.0, 1.0, (i & 2u) != 0u)) * d;
        color += textureSampleLevel(src, bilinear, uv + offset * 2.0, 0.0).rgb * 0.125;
        color += textureSampleLevel(src, bilinear, uv + offset, 0.0).rgb * 0.5;
    }
    color += textureSampleLevel(src, bilinear, uv + vec2<f32>(2.0*d.x, 0.0), 0.0).rgb * 0.25;
    color += textureSampleLevel(src, bilinear, uv - vec2<f32>(2.0*d.x, 0.0), 0.0).rgb * 0.25;
    color += textureSampleLevel(src, bilinear, uv + vec2<f32>(0.0, 2.0*d.y), 0.0).rgb * 0.25;
    color += textureSampleLevel(src, bilinear, uv - vec2<f32>(0.0, 2.0*d.y), 0.0).rgb * 0.25;
    return color / 4.5;
}

// 限制首级全图泛光的极端日轮峰值，避免大半径三级泛光洗白相邻的暗山脊剪影。
fn bloom_prefilter(color: vec3<f32>) -> vec3<f32> {
    let l = max(reference_luma(color), 1e-5);
    let excess = max(l - 1.5, 0.0);
    let compressed = l / (1.0 + excess * 0.45);
    return color * (compressed / l);
}

fn reference_up(src: texture_2d<f32>, bilinear: sampler, uv: vec2<f32>) -> vec3<f32> {
    let d = 0.66 / vec2<f32>(textureDimensions(src));
    let other = vec2<f32>(d.x, -d.y);
    return (textureSampleLevel(src, bilinear, uv + d, 0.0).rgb
          + textureSampleLevel(src, bilinear, uv - d, 0.0).rgb
          + textureSampleLevel(src, bilinear, uv + other, 0.0).rgb
          + textureSampleLevel(src, bilinear, uv - other, 0.0).rgb) * 0.25;
}

fn reference_luma(color: vec3<f32>) -> f32 {
    return dot(color, vec3<f32>(0.299, 0.587, 0.114));
}

// Uchimura 2017, adapted from dmnsgn/glsl-tone-map (Damien Seguin, MIT).
// Default peak/contrast = 1, linear section = 0.4, pedestal = 0.
fn reference_tonemap(hdr: vec3<f32>) -> vec3<f32> {
    let x = max(hdr, vec3<f32>(0.0));
    let mid = 0.22;
    let shoulder = mid + (1.0 - mid) * 0.4;
    let toe = mid * pow(x / mid, vec3<f32>(1.33));
    let low = mix(toe, x, smoothstep(vec3<f32>(0.0), vec3<f32>(mid), x));
    let high = 1.0 - (1.0 - shoulder) * exp((shoulder - x) / (1.0 - shoulder));
    return select(low, high, x >= vec3<f32>(shoulder));
}

// Returns display-encoded values. Only the host knows whether its target is sRGB.
fn reference_display(scene: vec3<f32>, bloom_sum: vec3<f32>) -> vec3<f32> {
    let bloom = bloom_sum / 3.0;
    let amount = clamp((0.5 * reference_luma(bloom) + 0.5) * (0.4 / 1.667), 0.0, 0.26);
    let hdr = mix(scene, bloom, amount) * 1.7;
    let color = pow(reference_tonemap(hdr), vec3<f32>(1.0 / 2.2));
    let low = min(color.r, min(color.g, color.b));
    let high = max(color.r, max(color.g, color.b));
    let vibrance = (1.0 - clamp(high - low, 0.0, 1.0)) * clamp(1.0 - high, 0.0, 1.0)
        * reference_luma(color) * 5.0;
    return mix(color, mix(vec3<f32>((low + high) * 0.5), color, 1.2), vibrance);
}

fn reference_noise(pixel: vec2<f32>) -> f32 {
    let noise = fract(52.9829189 * fract(dot(pixel, vec2<f32>(0.06711056, 0.00583715))));
    return (noise - 0.5) / 128.0;
}
