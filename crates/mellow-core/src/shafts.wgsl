// Screen-space crepuscular rays (Kenny Mitchell, GPU Gems 3, Ch. 13) with
// homogeneous clip-space sunbeam marching, 2x2 depth ridge occlusion, IGN jitter
// and per-sample Henyey-Greenstein Mie forward-scattering phase function.

struct DisplayParams {
    sun_clip: vec4<f32>,
    sun_dir_strength: vec4<f32>,
    shaft_color_g: vec4<f32>,
    viewport: vec4<f32>,
    dir_view_proj: mat4x4<f32>,
    dir_inv_view_proj: mat4x4<f32>,
};

const SHAFT_SAMPLES: u32 = 32u;
const SHAFT_DENSITY: f32 = 0.98;
const SHAFT_DECAY: f32 = 0.955;
// (1 - 0.955) / (1 - 0.955^32) = 0.05839 normalizes the unoccluded geometric sum to 1.
const SHAFT_WEIGHT: f32 = 0.05839;
const SHAFT_MAX_SPAN_RAD: f32 = 0.48;

fn shaft_ign(pixel: vec2<f32>) -> f32 {
    return fract(52.9829189 * fract(dot(pixel, vec2<f32>(0.06711056, 0.00583715))));
}

fn mie_phase_hg(cos_gamma: f32, g: f32) -> f32 {
    let g2 = g * g;
    let denom = max(1.0 + g2 - 2.0 * g * cos_gamma, 1e-4);
    let raw = (1.0 - g2) / (denom * sqrt(denom));
    let scaled = raw / 22.5;
    return min(scaled, 1.35) * smoothstep(0.15, 0.55, cos_gamma);
}

fn shaft_edge_fade(uv: vec2<f32>) -> f32 {
    if uv.x <= 0.0 || uv.x >= 1.0 || uv.y <= 0.0 || uv.y >= 1.0 {
        return 0.0;
    }
    return smoothstep(0.0, 0.045, uv.x)
        * smoothstep(1.0, 0.955, uv.x)
        * smoothstep(0.0, 0.045, uv.y)
        * smoothstep(1.0, 0.955, uv.y);
}

// 2x2 full-resolution depth check anti-aliases jagged voxel ridge silhouettes.
fn sky_occlusion_2x2(uv: vec2<f32>, full_dim: vec2<i32>) -> f32 {
    let base = vec2<i32>(uv * vec2<f32>(full_dim) - vec2<f32>(0.5));
    let hi = full_dim - vec2<i32>(1);
    let c00 = clamp(base, vec2<i32>(0), hi);
    let c10 = clamp(base + vec2<i32>(1, 0), vec2<i32>(0), hi);
    let c01 = clamp(base + vec2<i32>(0, 1), vec2<i32>(0), hi);
    let c11 = clamp(base + vec2<i32>(1, 1), vec2<i32>(0), hi);
    let s00 = select(0.0, 1.0, textureLoad(depth_tex, c00, 0) >= 0.99999);
    let s10 = select(0.0, 1.0, textureLoad(depth_tex, c10, 0) >= 0.99999);
    let s01 = select(0.0, 1.0, textureLoad(depth_tex, c01, 0) >= 0.99999);
    let s11 = select(0.0, 1.0, textureLoad(depth_tex, c11, 0) >= 0.99999);
    return 0.25 * (s00 + s10 + s01 + s11);
}

fn evaluate_crepuscular_rays(uv: vec2<f32>, pixel: vec2<f32>) -> vec3<f32> {
    let strength = shaft_params.sun_dir_strength.w;
    let full_dim = vec2<i32>(textureDimensions(depth_tex));
    if strength <= 1e-4 {
        let _unused = textureSampleLevel(source, bilinear, uv, 0.0).r
            + textureLoad(depth_tex, vec2<i32>(0), 0);
        return vec3<f32>(0.0) * _unused;
    }

    let ndc = uv * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0);
    let unproj = shaft_params.dir_inv_view_proj * vec4<f32>(ndc, 0.5, 1.0);
    let ray = normalize(unproj.xyz / unproj.w);
    let sun = shaft_params.sun_dir_strength.xyz;
    let cos_gamma = clamp(dot(ray, sun), -1.0, 1.0);
    if cos_gamma <= 0.15 {
        return vec3<f32>(0.0);
    }

    let center_sky = sky_occlusion_2x2(uv, full_dim);
    let g = shaft_params.shaft_color_g.w;
    let gamma = max(acos(cos_gamma), 1e-4);
    let max_alpha = min(1.0, SHAFT_MAX_SPAN_RAD / gamma) * SHAFT_DENSITY;
    let c_pix = shaft_params.dir_view_proj * vec4<f32>(ray, 0.0);
    let c_sun = shaft_params.sun_clip;
    let jitter = shaft_ign(pixel);

    // 统一径向步进跨度避免轮廓分界线；地形像素每穿过一步遮挡山体就按本影指数衰减，
    // 让丁达尔光束自然贴合山脊轮廓边缘与垭口缺口平滑渐隐，不浸染深处暗山体。
    let terrain_step_atten = mix(0.76, 1.0, center_sky);
    var accum = 0.0;
    var decay = 1.0;
    var umbra_gate = 1.0;
    for (var i = 0u; i < SHAFT_SAMPLES; i++) {
        let alpha = ((f32(i) + jitter) / f32(SHAFT_SAMPLES)) * max_alpha;
        let c = mix(c_pix, c_sun, alpha);
        if c.w <= 1e-4 {
            break;
        }
        let sample_ndc = c.xy / c.w;
        let sample_uv = vec2<f32>(sample_ndc.x * 0.5 + 0.5, 0.5 - sample_ndc.y * 0.5);
        let edge = shaft_edge_fade(sample_uv);
        if edge > 0.0 {
            let sky_open = sky_occlusion_2x2(sample_uv, full_dim);
            if sky_open > 0.0 {
                let sample_dir = normalize(mix(ray, sun, alpha));
                let sample_phase = mie_phase_hg(clamp(dot(sample_dir, sun), -1.0, 1.0), g);
                let sky_hdr = textureSampleLevel(source, bilinear, sample_uv, 0.0).rgb;
                let sky_trans = clamp(reference_luma(sky_hdr) * 2.4, 0.45, 1.15);
                accum += sample_phase * sky_trans * sky_open * edge * decay * umbra_gate * SHAFT_WEIGHT;
            }
            umbra_gate *= mix(terrain_step_atten, 1.0, sky_open);
            if umbra_gate < 0.008 {
                break;
            }
        }
        decay *= SHAFT_DECAY;
    }

    let view_envelope = smoothstep(0.15, 0.62, cos_gamma);
    let target_gain = mix(0.40, 0.34, center_sky);
    return shaft_params.shaft_color_g.rgb * (accum * view_envelope * strength * target_gain);
}

fn blur_shafts_3x3(src: texture_2d<f32>, samp: sampler, uv: vec2<f32>) -> vec3<f32> {
    let texel = 1.0 / vec2<f32>(textureDimensions(src));
    let c = textureSampleLevel(src, samp, uv, 0.0).rgb * 0.25;
    let axis = (textureSampleLevel(src, samp, uv + vec2<f32>(texel.x, 0.0), 0.0).rgb
              + textureSampleLevel(src, samp, uv - vec2<f32>(texel.x, 0.0), 0.0).rgb
              + textureSampleLevel(src, samp, uv + vec2<f32>(0.0, texel.y), 0.0).rgb
              + textureSampleLevel(src, samp, uv - vec2<f32>(0.0, texel.y), 0.0).rgb) * 0.125;
    let diag = (textureSampleLevel(src, samp, uv + texel, 0.0).rgb
              + textureSampleLevel(src, samp, uv - texel, 0.0).rgb
              + textureSampleLevel(src, samp, uv + vec2<f32>(texel.x, -texel.y), 0.0).rgb
              + textureSampleLevel(src, samp, uv + vec2<f32>(-texel.x, texel.y), 0.0).rgb) * 0.0625;
    return c + axis + diag;
}
