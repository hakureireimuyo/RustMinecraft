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
    let half_range = strength / 16.0;
    if half_range == 0.0 { return vec4<f32>(in.uv, 0, 0); }
    let offset = face_uv(in.face_info.x, view) * half_range / max(facing, 0.12);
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
fn tangent_to_world(face: u32, xy: vec2<f32>) -> vec3<f32> {
    return vec3<f32>(
        dot(xy, face_uv(face, vec3<f32>(1, 0, 0))),
        dot(xy, face_uv(face, vec3<f32>(0, 1, 0))),
        dot(xy, face_uv(face, vec3<f32>(0, 0, 1)))
    );
}

// Cook-Torrance direct specular (GGX distribution, Schlick Fresnel and Smith visibility).
fn specular_sun(n: vec3<f32>, view: vec3<f32>, roughness: f32, f0: vec3<f32>) -> vec3<f32> {
    let l = globals.sun.xyz;
    let h = normalize(l + view + vec3<f32>(0, 1e-6, 0));
    let nv = max(dot(n, view), 0.001);
    let nl = max(dot(n, l), 0.0);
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

// ---------------- 模式 0：最终画面 ----------------
// Layer zero is the missing texture. Keep resource pack colors on bound faces;
// blocks without a material pack fall back to a flat linear color.
fn block_color(in: VertexOutput, sampled: vec3<f32>) -> vec3<f32> {
    let leaves = vec3<f32>(0.027, 0.145, 0.019);
    var color = sampled;
    if in.layer == 0u {
        switch in.block {
            case 1u: { color = vec3<f32>(0.20, 0.20, 0.21); } // stone
            case 2u: { color = vec3<f32>(0.16, 0.085, 0.045); } // dirt
            case 3u: { color = vec3<f32>(0.062, 0.17, 0.040); } // grass
            case 4u: { color = vec3<f32>(0.19, 0.095, 0.039); } // jungle_log
            case 5u: { color = leaves; } // oak_leaves
            case 6u: { color = vec3<f32>(0.76, 0.52, 0.18); } // glowstone
            case 7u: { color = vec3<f32>(0.46, 0.36, 0.20); } // sand
            case 8u: { color = vec3<f32>(0.055, 0.055, 0.064); } // basalt
            case 9u: { color = vec3<f32>(0.72, 0.75, 0.79); } // snow
            case 10u: { color = vec3<f32>(0.30, 0.50, 0.62); } // ice
            default: {}
        }
    }
    // 草甸随水分和海拔变化，先进入干草原、苔原或灰土，再露出矿质地表。
    if in.block == 3u && in.normal.y > 0.0 {
        let climate = in.climate;
        let total = dot(climate, vec3<f32>(1.0));
        if total > 0.0 {
            let weights = climate / total;
            let meadow = vec3<f32>(0.26, 0.225, 0.070) * weights.x
                + vec3<f32>(0.21, 0.26, 0.19) * weights.y
                + vec3<f32>(0.14, 0.125, 0.092) * weights.z;
            let mineral = vec3<f32>(0.46, 0.36, 0.20) * weights.x
                + vec3<f32>(0.72, 0.75, 0.79) * weights.y
                + vec3<f32>(0.055, 0.055, 0.064) * weights.z;
            let xz = in.world_pos.xz + vec2<f32>(globals.camera_anchor.xz);
            let exposure = value_noise(xz / 95.0) + 0.35 * value_noise(xz / 24.0) - 0.675;
            let t = total + 0.48 * exposure * total * max(0.85 - total, 0.0);
            let ground = mix(meadow, mineral, smoothstep(0.38, 0.85, t));
            color = mix(color, ground, smoothstep(0.0, 0.53, t));
        }
    }
    return mix(color, leaves, in.forest_coverage);
}

@fragment
fn fs_textured(in: VertexOutput) -> @location(0) vec4<f32> {
    // 梯度必须在视差偏移前取得，高度读取保持独立且不参与颜色/法线的采样器过渡。
    let dx = dpdx(in.uv);
    let dy = dpdy(in.uv);
    let dist = distance(globals.camera_pos_far.xyz, in.world_pos);
    if globals.material_flags.z == 0u {
        let shade = face_shade(in.normal);
        let color = textureSampleGrad(block_textures, block_sampler, in.uv, in.layer, dx, dy);
        if color.a < ALPHA_CUTOFF {
            discard;
        }
        // 面亮度按显示空间设计，在线性颜色中近似平方后相乘。
        let corner = mix(0.48, 1.0, in.ao);
        let daylight = mix(0.14, 1.0, globals.sky_params.w);
        let lit = block_color(in, color.rgb) * (shade * shade * corner * daylight);
        let fog = smoothstep(globals.fog.x, globals.fog.y, dist);
        return vec4<f32>(mix(lit, globals.sky_color.rgb, fog * fog), 1.0);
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
        if wall { surface_normal = tangent_to_world(in.face_info.x, hit.zw); }
    }
    var material_ao = 1.0;
    if globals.material_flags.y != 0u && in.face_info.w != 0u {
        let data = sample_normal_height_blended(uv, in.layer, dx, dy, linear_weight);
        material_ao = data.b;
        if !wall {
            // 远景的细节法线会以像素级频率闪烁，按距离收回到平面法线。
            let detail = 1.0 - smoothstep(110.0, 240.0, dist);
            let xy = (data.rg * 255.0 - 128.0) / 127.0 * detail;
            surface_normal = normalize(tangent_to_world(in.face_info.x, xy)
                + in.normal * sqrt(max(1.0 - dot(xy,xy), 0.0)));
        }
    }
    let texel = sample_color_blended(uv, in.layer, dx, dy, linear_weight);
    if texel.a < ALPHA_CUTOFF {
        discard;
    }
    let albedo = block_color(in, texel.rgb) * macro_color;

    // 粗 LOD 没有 AO。近处缝隙压暗，远处平滑过渡到无遮挡。
    let occlusion = (1.0 - in.ao * in.ao) * (1.0 - smoothstep(100.0, 210.0, dist));
    let visibility = sun_visibility(in.world_pos, in.normal, dist);
    var sky_light = in.sky_light;
    var sun_light = in.sun_light;
    if any(surface_normal != in.normal) {
        sky_light = ambient_light(surface_normal);
        sun_light = direct_light(surface_normal);
    }
    let ambient = sky_light * (1.0 - 0.68 * occlusion) * material_ao;
    let direct = sun_light * (1.0 - 0.32 * occlusion) * visibility;
    var lit_color = albedo * (ambient + direct);
    if globals.material_flags.y != 0u {
        let p = sample_surface_blended(uv, in.layer, dx, dy, linear_weight);
        let roughness = (1.0 - p.r) * (1.0 - p.r);
        let f0 = mix(vec3<f32>(p.g), albedo, p.b);
        let view = normalize(globals.camera_pos_far.xyz - in.world_pos);
        let specular = specular_sun(surface_normal, view, roughness, f0)
            * visibility * (1.0 - smoothstep(80.0, 220.0, dist));
        lit_color = lit_color * (1.0 - p.b) * (1.0 - f0)
            + specular + albedo * p.a;
    }

    return vec4<f32>(atmosphere(lit_color, in.world_pos, dist), 1.0);
}
