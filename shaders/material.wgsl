const HEIGHT_HALF_RANGE: f32 = 1.0 / 64.0;

// Intersect the view ray with nearest-neighbor height columns. Visiting texel boundaries
// rather than fixed depth layers keeps the 16px steps sharp at oblique angles.
fn parallax_hit(in: VertexOutput, footprint: f32, dist: f32) -> vec4<f32> {
    let size = vec2<f32>(f32(in.face_info.y));
    let view = normalize(globals.camera_pos_far.xyz - in.world_pos);
    let facing = dot(view, in.normal);
    // Fade unresolved pixels, grazing angles and distant LOD instead of stretching the edge.
    let strength = smoothstep(0.06, 0.20, facing)
        * (1.0 - smoothstep(0.4, 1.0, footprint * size.x))
        * (1.0 - smoothstep(60.0, 140.0, dist));
    let half_range = strength * HEIGHT_HALF_RANGE;
    if half_range == 0.0 { return vec4<f32>(in.uv, 0, 0); }
    var view_uv = face_uv(in.face_info.x, view);
    if in.tangent.w != 0.0 {
        let bitangent = cross(in.normal, in.tangent.xyz) * in.tangent.w;
        view_uv = vec2<f32>(dot(in.tangent.xyz, view), dot(bitangent, view));
    }
    let offset = view_uv * half_range / max(facing, 0.12);
    let start = (in.uv + offset) * size;
    let ray = -2.0 * offset * size;
    let step_dir = sign(ray);
    var cell = floor(start);
    let inv_speed = 1.0 / max(abs(ray), vec2<f32>(1e-8));
    var boundary = select(start - cell, cell + 1.0 - start, ray > vec2<f32>(0.0)) * inv_speed;
    boundary = select(vec2<f32>(1e20), boundary, abs(ray) > vec2<f32>(1e-8));
    var entry = 0.0;
    var wall = vec2<f32>(0.0);
    for (var i = 0u; i < 2u * in.face_info.y + 2u; i++) {
        let pixel_uv = (cell + 0.5) / size;
        // Heights are raw bytes, sampled at native texel centers.
        let h = textureSampleLevel(normal_height, block_sampler, pixel_uv, in.layer, 0.0).a * 255.0;
        let signed_height = (h - 128.0) / select(128.0, 127.0, h >= 128.0);
        let top = (1.0 - signed_height) * 0.5;
        if top <= min(boundary.x, boundary.y) {
            if top < entry { return vec4<f32>(pixel_uv, wall); }
            return vec4<f32>((start + ray * top) / size, 0, 0);
        }
        if boundary.x < boundary.y {
            entry = boundary.x;
            boundary.x += inv_speed.x;
            cell.x += step_dir.x;
            wall = vec2<f32>(-step_dir.x, 0.0);
        } else {
            entry = boundary.y;
            boundary.y += inv_speed.y;
            cell.y += step_dir.y;
            wall = vec2<f32>(0.0, -step_dir.y);
        }
    }
    return vec4<f32>(in.uv, 0, 0);
}

// Transpose of the face UV projection: the exported DirectX green axis follows PNG rows.
fn tangent_to_world(in: VertexOutput, xy: vec2<f32>) -> vec3<f32> {
    if in.tangent.w != 0.0 {
        return in.tangent.xyz * xy.x + cross(in.normal, in.tangent.xyz) * in.tangent.w * xy.y;
    }
    let face = in.face_info.x;
    return vec3<f32>(
        dot(xy, face_uv(face, vec3<f32>(1, 0, 0))),
        dot(xy, face_uv(face, vec3<f32>(0, 1, 0))),
        dot(xy, face_uv(face, vec3<f32>(0, 0, 1)))
    );
}

// Cook-Torrance direct specular (GGX distribution, Schlick Fresnel and Smith visibility).
fn specular_sun(geometric: vec3<f32>, n: vec3<f32>, view: vec3<f32>,
                roughness: f32, f0: vec3<f32>) -> vec3<f32> {
    let l = globals.sun.xyz;
    let facing = dot(n, view);
    let nl = dot(n, l);
    // 几何背光面不查阴影，不能让扰动法线从背面接到太阳。分母保护也不能把背视面翻到正面。
    if dot(geometric, l) <= 0.0 || nl <= 0.0 || facing <= 0.0 || globals.sun_light.w <= 0.0 {
        return vec3<f32>(0.0);
    }
    let halfway = l + view;
    let len2 = dot(halfway, halfway);
    if len2 <= 1e-12 { return vec3<f32>(0.0); }
    let h = halfway * inverseSqrt(len2);
    let nv = max(facing, 0.001);
    let nh = clamp(dot(n, h), 0.0, 1.0);
    let a2 = pow(max(roughness, 0.08), 4.0);
    let d = 1.0 + nh * nh * (a2 - 1.0);
    let distribution = a2 / max(3.14159 * d * d, 1e-8);
    let visibility = 0.5 / max(nl * sqrt(nv*nv*(1.0-a2)+a2) + nv * sqrt(nl*nl*(1.0-a2)+a2), 0.0001);
    let fresnel = f0 + (1.0-f0) * pow(1.0-clamp(dot(view,h),0.0,1.0),5.0);
    return sun_color() * globals.sun_light.w * nl * distribution * visibility * fresnel;
}

// 两个宏观尺度共用绝对世界坐标与地形种子：4～32 方块轻微色差，
// 64～512 方块按海拔和坡度在湿润绿、干燥暖色和裸岩色之间过渡。
fn macro_tint(world_abs: vec3<f32>, normal: vec3<f32>) -> vec3<f32> {
    let seed = globals.terrain_seed.x;
    let seed_offset = vec2<f32>(f32(seed & 0xffffu), f32(seed >> 16u)) * 0.013;
    let xz = world_abs.xz;
    let mid = value_noise(xz / 18.0 + seed_offset) * 2.0 - 1.0;
    let low = value_noise(xz / 160.0 + seed_offset * 2.3) * 2.0 - 1.0;
    let altitude = clamp((world_abs.y - 72.0) / 180.0, 0.0, 1.0);
    let slope = 1.0 - clamp(abs(normal.y), 0.0, 1.0);
    let dryness = clamp(0.42 + 0.28 * low + 0.22 * altitude, 0.0, 1.0);
    let lush = vec3<f32>(0.97, 1.0, 0.93);
    let dry = vec3<f32>(1.05, 0.98, 0.86);
    let rock = vec3<f32>(0.96, 0.96, 1.0);
    let broad = mix(lush, dry, dryness);
    let tint = mix(broad, rock, smoothstep(0.35, 0.75, slope) * 0.35);
    return tint * vec3<f32>(1.0 + 0.04 * mid, 1.0 + 0.035 * mid, 1.0 + 0.02 * mid);
}

// 近景保持最近邻放大的像素边缘；屏幕足迹变大后过渡到全线性各向异性采样。
// 只在过渡带同时采样两次，近/远各自只采样一次。
fn sample_color_blended(uv: vec2<f32>, layer: u32, dx: vec2<f32>, dy: vec2<f32>, weight: f32) -> vec4<f32> {
    if weight <= 0.0 {
        return textureSampleGrad(block_textures, block_sampler, uv, layer, dx, dy);
    }
    let filtered = textureSampleGrad(block_textures, block_linear_sampler, uv, layer, dx, dy);
    if weight >= 1.0 {
        return filtered;
    }
    let sharp = textureSampleGrad(block_textures, block_sampler, uv, layer, dx, dy);
    return mix(sharp, filtered, weight);
}

fn sample_normal_height_blended(uv: vec2<f32>, layer: u32, dx: vec2<f32>, dy: vec2<f32>, weight: f32) -> vec4<f32> {
    if weight <= 0.0 {
        return textureSampleGrad(normal_height, block_sampler, uv, layer, dx, dy);
    }
    let filtered = textureSampleGrad(normal_height, block_linear_sampler, uv, layer, dx, dy);
    if weight >= 1.0 {
        return filtered;
    }
    let sharp = textureSampleGrad(normal_height, block_sampler, uv, layer, dx, dy);
    return mix(sharp, filtered, weight);
}

fn sample_surface_blended(uv: vec2<f32>, layer: u32, dx: vec2<f32>, dy: vec2<f32>, weight: f32) -> vec4<f32> {
    if weight <= 0.0 {
        return textureSampleGrad(surface_params, block_sampler, uv, layer, dx, dy);
    }
    let filtered = textureSampleGrad(surface_params, block_linear_sampler, uv, layer, dx, dy);
    if weight >= 1.0 {
        return filtered;
    }
    let sharp = textureSampleGrad(surface_params, block_sampler, uv, layer, dx, dy);
    return mix(sharp, filtered, weight);
}

fn sample_emissive_blended(uv: vec2<f32>, layer: u32, dx: vec2<f32>, dy: vec2<f32>, weight: f32) -> vec4<f32> {
    if weight <= 0.0 {
        return textureSampleGrad(emissive_textures, block_sampler, uv, layer, dx, dy);
    }
    let filtered = textureSampleGrad(emissive_textures, block_linear_sampler, uv, layer, dx, dy);
    if weight >= 1.0 {
        return filtered;
    }
    let sharp = textureSampleGrad(emissive_textures, block_sampler, uv, layer, dx, dy);
    return mix(sharp, filtered, weight);
}

// ---------------- 模式 0：最终画面 ----------------
// Layer zero is the missing texture. Keep resource pack colors on bound faces;
// blocks without a material pack fall back to a flat linear color.
fn block_color(in: VertexOutput, sampled: vec3<f32>) -> vec3<f32> {
    let leaves = vec3<f32>(0.027, 0.145, 0.019);
    var color = sampled;
    if in.layer == 0u {
        color = unpack4x8unorm(in.fallback).rgb;
    }
    return mix(color, leaves, in.forest_coverage);
}

@fragment
fn fs_classic(in: VertexOutput) -> @location(0) vec4<f32> {
    let color = textureSample(block_textures, block_sampler, in.uv, in.layer);
    if color.a < ALPHA_CUTOFF {
        discard;
    }
    let light = face_shade(in.normal) * classic_brightness();
    return vec4<f32>(block_color(in, color.rgb) * light, 1.0);
}

@fragment
fn fs_classic_translucent(in: VertexOutput) -> @location(0) vec4<f32> {
    let color = textureSample(block_textures, block_sampler, in.uv, in.layer);
    if color.a <= 1.0 / 255.0 {
        discard;
    }
    let light = face_shade(in.normal) * classic_brightness();
    return vec4<f32>(block_color(in, color.rgb) * light, color.a);
}

fn shade_textured_surface(in: VertexOutput, alpha_blend: bool) -> vec4<f32> {
    // 梯度必须在视差偏移前取得，高度读取保持独立且不参与颜色/法线的采样器过渡。
    let dx = dpdx(in.uv);
    let dy = dpdy(in.uv);
    let dist = distance(globals.camera_pos_far.xyz, in.world_pos);
    // 跨越能见度边界的网格也跳过雾后的材质、视差和阴影采样。
    if globals.weather.y >= 1.0 && dist >= globals.fog.y {
        if alpha_blend {
            discard;
        }
        return vec4<f32>(haze_color(globals.horizon_color.rgb), 1.0);
    }
    let world_abs = in.world_pos + vec3<f32>(globals.camera_anchor.xyz);
    let macro_color = macro_tint(world_abs, in.normal);
    let texel_footprint = max(length(dx), length(dy)) * f32(in.face_info.y);
    let linear_weight = smoothstep(0.45, 0.85, texel_footprint);
    var uv = in.uv;
    var surface_normal = in.normal;
    var wall = false;
    if globals.material_flags.x != 0u && in.face_info.z != 0u {
        let hit = parallax_hit(in, max(length(dx), length(dy)), dist);
        uv = hit.xy;
        wall = any(hit.zw != vec2<f32>(0.0));
        if wall { surface_normal = tangent_to_world(in, hit.zw); }
    }
    var material_ao = 1.0;
    if globals.material_flags.y != 0u && in.face_info.w != 0u {
        let data = sample_normal_height_blended(uv, in.layer, dx, dy, linear_weight);
        material_ao = data.b;
        if !wall {
            // 远景的细节法线会以像素级频率闪烁，按距离收回到平面法线。
            let detail = 1.0 - smoothstep(110.0, 240.0, dist);
            let xy = (data.rg * 255.0 - 128.0) / 127.0 * detail;
            surface_normal = normalize(tangent_to_world(in, xy)
                + in.normal * sqrt(max(1.0 - dot(xy,xy), 0.0)));
        }
    }
    let texel = sample_color_blended(uv, in.layer, dx, dy, linear_weight);
    if alpha_blend {
        if texel.a <= 1.0 / 255.0 {
            discard;
        }
    } else if texel.a < ALPHA_CUTOFF {
        discard;
    }
    let albedo = block_color(in, texel.rgb) * macro_color;

    // 粗 LOD 没有 AO。近处缝隙压暗，远处平滑过渡到无遮挡。
    let occlusion = (1.0 - in.ao * in.ao) * (1.0 - smoothstep(100.0, 210.0, dist));
    let visibility = sun_visibility(in.world_pos, in.normal, dist);
    var sky_light = in.sky_light;
    var sun_light = in.sun_light;
    let normal_changed = any(surface_normal != in.normal);
    if normal_changed {
        sun_light = direct_light(surface_normal);
    }
    let transmission = sun_filter(in.world_pos, in.normal, visibility);
    let fill_visibility = glass_fill_visibility(visibility, transmission);
    if fill_visibility < 1.0 || normal_changed {
        sky_light = ambient_light(surface_normal, fill_visibility);
    }
    let ambient = sky_light * (1.0 - 0.68 * occlusion) * material_ao;
    let direct = sun_light * (1.0 - 0.32 * occlusion) * visibility * transmission;
    let local = local_irradiance(in.world_pos, surface_normal, in.normal, dist);
    let diffuse = albedo * (ambient + direct + local);
    var lit_color = diffuse;
    var out_alpha = select(1.0, texel.a, alpha_blend);
    if globals.material_flags.y != 0u {
        let p = sample_surface_blended(uv, in.layer, dx, dy, linear_weight);
        let roughness = (1.0 - p.r) * (1.0 - p.r);
        let f0 = mix(vec3<f32>(p.g), albedo, p.b);
        let view = normalize(globals.camera_pos_far.xyz - in.world_pos);
        let specular = specular_sun(in.normal, surface_normal, view, roughness, f0)
            * visibility * transmission * (1.0 - smoothstep(80.0, 220.0, dist));
        let base_lit = diffuse * (1.0 - p.b) * (1.0 - f0);
        let emissive = sample_emissive_blended(uv, in.layer, dx, dy, linear_weight).rgb;
        let additive = specular + emissive * in.emission_gain;
        if alpha_blend {
            let add_peak = max(additive.r, max(additive.g, additive.b));
            out_alpha = clamp(texel.a + add_peak, 0.0, 1.0);
            lit_color = (base_lit * texel.a + additive) / max(out_alpha, 0.0001);
        } else {
            lit_color = base_lit + additive;
        }
    }

    // 极光滑表面的掠射峰值可能超过 Rgba16Float 的有限范围，避免向泛光传入 Inf。
    let hdr = atmosphere(lit_color, in.world_pos, dist);
    return vec4<f32>(min(hdr, vec3<f32>(65504.0)), out_alpha);
}

@fragment
fn fs_textured(in: VertexOutput) -> @location(0) vec4<f32> {
    return shade_textured_surface(in, false);
}

@fragment
fn fs_translucent(in: VertexOutput) -> @location(0) vec4<f32> {
    return shade_textured_surface(in, true);
}

@group(3) @binding(2) var opaque_depth: SceneDepth;

fn water_thickness(pixel: vec2<f32>, surface: vec3<f32>) -> f32 {
    let depth = textureLoad(opaque_depth, vec2<i32>(pixel), 0);
    let ndc = pixel / globals.sky_params.xy * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0);
    let behind = globals.inv_view_proj * vec4<f32>(ndc, depth, 1.0);
    return distance(behind.xyz / max(behind.w, 0.00001), surface);
}

// Water is submitted after opaque geometry, with depth testing and no depth writes.
@fragment
fn fs_water(in: VertexOutput) -> @location(0) vec4<f32> {
    if globals.material_flags.z == 0u {
        let tint = unpack4x8unorm(in.fallback).rgb * vec3<f32>(0.8, 0.82, 1.45);
        let alpha = select(0.78, 0.68, abs(in.normal.y) > 0.5);
        return vec4<f32>(tint * face_shade(in.normal) * classic_brightness(), alpha);
    }
    let eye = globals.camera_pos_far.xyz - in.world_pos;
    let dist = max(length(eye), 0.001);
    if globals.weather.y >= 1.0 && dist >= globals.fog.y {
        discard;
    }
    let view = eye / dist;
    let world = in.world_pos + vec3<f32>(globals.camera_anchor.xyz);
    let time = globals.sky_params.z;
    let fade = 1.0 - smoothstep(45.0, 210.0, dist);
    let waves = vec2<f32>(
        sin(dot(world.xz, vec2<f32>(1.8, 0.7)) + time * 1.6),
        cos(dot(world.xz, vec2<f32>(-0.6, 2.5)) - time * 1.2)
    ) * fade;
    let n = normalize(in.normal + vec3<f32>(waves.x, 0.0, waves.y) * 0.075);
    let fresnel = pow(1.0 - clamp(abs(dot(n, view)), 0.0, 1.0), 4.0);
    let sky = mix(globals.horizon_color.rgb, globals.zenith_color.rgb, abs(view.y));
    let glint = pow(max(dot(reflect(-view, n), globals.sun.xyz), 0.0), 128.0);
    let thickness = water_thickness(in.clip_position.xy, in.world_pos);
    let deep = 1.0 - exp(-0.11 * thickness);
    let ripple = value_noise(world.xz * 0.65 + waves * 0.4 + time * 0.12);
    let shallow = unpack4x8unorm(in.fallback).rgb * vec3<f32>(0.6, 1.65, 1.24);
    var color = mix(shallow, vec3<f32>(0.006, 0.073, 0.20), deep);
    color *= (0.18 + 0.82 * globals.sky_params.w) * (1.0 + fade * (ripple - 0.5) * 0.26);
    var alpha = mix(0.28, 0.94, deep) + 0.04 * fresnel;
    if abs(in.normal.y) < 0.5 {
        let across = dot(world.xz, abs(in.normal.zx));
        let flow = vec2<f32>(across * 2.8, world.y * 0.42 + time * 3.5);
        let streak = value_noise(flow) * 0.65 + value_noise(flow * 2.3) * 0.35;
        let foam = smoothstep(0.46, 0.82, streak) * fade;
        color = mix(shallow * globals.sky_params.w, globals.sky_light.rgb, 0.20 + 0.64 * foam);
        alpha = 0.65 + 0.23 * foam;
    }
    color = mix(color, sky, 0.045 + 0.48 * fresnel);
    color += sun_color() * globals.sun_light.w * glint * 0.65;
    return vec4<f32>(atmosphere(color, in.world_pos, dist), alpha);
}
