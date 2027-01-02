@group(0) @binding(0) var source: texture_2d<f32>;
@group(0) @binding(1) var bilinear: sampler;
@group(0) @binding(2) var detail: texture_2d<f32>;
@group(0) @binding(3) var depth_tex: SceneDepth;
@group(0) @binding(4) var<uniform> shaft_params: DisplayParams;
@group(0) @binding(5) var shaft_tex: texture_2d<f32>;

struct Screen {
    @builtin(position) pixel: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_post(@builtin(vertex_index) index: u32) -> Screen {
    let corner = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    return Screen(vec4<f32>(corner * 2.0 - 1.0, 0.0, 1.0), vec2<f32>(corner.x, 1.0 - corner.y));
}

@fragment
fn fs_shafts(s: Screen) -> @location(0) vec4<f32> {
    return vec4<f32>(evaluate_crepuscular_rays(s.uv, s.pixel.xy), 1.0);
}

@fragment
fn fs_shaft_blur(s: Screen) -> @location(0) vec4<f32> {
    return vec4<f32>(blur_shafts_3x3(source, bilinear, s.uv), 1.0);
}

@fragment
fn fs_down_first(s: Screen) -> @location(0) vec4<f32> {
    let scene_down = bloom_prefilter(reference_down(source, bilinear, s.uv));
    let shafts = textureSampleLevel(detail, bilinear, s.uv, 0.0).rgb * 0.65;
    return vec4<f32>(scene_down + shafts, 1.0);
}

@fragment
fn fs_down(s: Screen) -> @location(0) vec4<f32> {
    return vec4<f32>(reference_down(source, bilinear, s.uv), 1.0);
}

@fragment
fn fs_up(s: Screen) -> @location(0) vec4<f32> {
    let base = textureLoad(detail, vec2<i32>(s.pixel.xy), 0).rgb;
    return vec4<f32>(base + reference_up(source, bilinear, s.uv), 1.0);
}

@fragment
fn fs_composite(s: Screen) -> @location(0) vec4<f32> {
    let shafts = textureSampleLevel(shaft_tex, bilinear, s.uv, 0.0).rgb;
    let scene = textureLoad(source, vec2<i32>(s.pixel.xy), 0).rgb + shafts;
    let raw_bloom = textureSampleLevel(detail, bilinear, s.uv, 0.0).rgb;
    // 低太阳时抑制大半径天空泛光深入暗山体剪影内部造成的粉橙雾洗，保留山脊光纱与昼夜火把泛光。
    let low_sun_guard = clamp(shaft_params.sun_dir_strength.w, 0.0, 1.0);
    let silhouette_guard = mix(1.0, clamp(reference_luma(scene) * 8.5 + 0.16, 0.16, 1.0), low_sun_guard);
    let bloom = mix(scene * 3.0, raw_bloom, silhouette_guard);
    let gl_pixel = vec2<f32>(s.pixel.x, f32(textureDimensions(source).y) - s.pixel.y);
    let encoded = reference_display(scene, bloom) + reference_noise(gl_pixel);
    let c = clamp(encoded, vec3<f32>(0.0), vec3<f32>(1.0));
    // Only sRGB targets encode on store. Other targets take the display values directly.
    if !SRGB_TARGET {
        return vec4<f32>(c, 1.0);
    }
    let linear = select(pow((c + 0.055) / 1.055, vec3<f32>(2.4)), c / 12.92, c <= vec3<f32>(0.04045));
    return vec4<f32>(linear, 1.0);
}
