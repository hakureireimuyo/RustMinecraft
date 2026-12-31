// Adapted from Mellow 3.5.1, Copyright (c) 2026 TheCMK, MIT (see LICENSE).
// Clear Overworld, scheme 1, full moon, static shadows and no optional PBR.

struct ReferenceSky {
    top: vec3<f32>,
    ground: vec3<f32>,
    glare: vec3<f32>,
    ambient: vec3<f32>,
    direct: vec3<f32>,
};

fn pack_linear(c: vec3<f32>) -> vec3<f32> {
    return c * (c * (c * 0.305306011 + 0.682171111) + 0.012522878);
}

fn reference_sky(phase: f32, biome_sky: vec3<f32>) -> ReferenceSky {
    // shaders.properties uses linear worldTime for palette weights, but the
    // curved sunAngleAtHome for the fade at the horizon.
    let tau = 6.28318530718;
    let strength = min(2.0 * abs(sin(phase * tau)), 1.0);
    let night = select(0.0, strength, phase >= 0.5);
    let day = strength - night;
    let dusk = select(0.0, 1.0 - strength, phase >= 1.0/3.0 && phase < 2.0/3.0);
    let dawn = 1.0 - strength - dusk;
    let d = phase - 0.25;
    let e = 0.5 - cos(d * 3.1415) * 0.5;
    let height = sin(((2.0 * d + e) / 3.0 + 0.25) * tau);

    let top = pack_linear(vec3<f32>(0.0, 0.30, 0.5)) * dawn
        + pack_linear(vec3<f32>(0.17, 0.35, 0.7)) * day
        + pack_linear(vec3<f32>(0.0, 0.15, 0.25)) * dusk
        + pack_linear(vec3<f32>(0.0, 0.025, 0.075)) * night;
    let ground = pack_linear(vec3<f32>(0.5, 0.4, 0.38)) * dawn
        + pack_linear(vec3<f32>(0.5, 0.55, 0.6)) * day
        + pack_linear(vec3<f32>(0.3, 0.25, 0.25)) * dusk
        + pack_linear(vec3<f32>(0.15, 0.2, 0.25)) * night;
    let tinted = mix(top, biome_sky, 0.3);
    let weights = vec3<f32>(0.299, 0.587, 0.114);
    let zenith = tinted * (dot(top, weights) / (dot(tinted, weights) + 1e-9));
    let glare = pack_linear(vec3<f32>(0.8, 0.45, 0.0)) * (dawn + dusk) * (dawn + dusk);
    let ambient = pack_linear(vec3<f32>(0.4 * dawn + 0.55 * day + 0.45 * dusk + 0.2 * night));
    let sun = pack_linear(vec3<f32>(0.8, 0.6, 0.4)) * dawn
        + pack_linear(vec3<f32>(1.2, 1.1, 1.0)) * day
        + pack_linear(vec3<f32>(0.8, 0.5, 0.2)) * dusk;
    let moon = pack_linear(vec3<f32>(0.4, 0.4, 0.5));
    let direct = select(moon, sun, height > 0.0) * smoothstep(0.0, 0.2, abs(height));
    return ReferenceSky(zenith, ground, glare, ambient, direct);
}

fn reference_horizon(sky: ReferenceSky, cosine: f32) -> vec3<f32> {
    let facing = clamp(cosine, -1.0, 1.0) * 0.5 + 0.5;
    return sky.ground + sky.glare * facing * facing;
}

fn reference_environment(sky: ReferenceSky, ray: vec3<f32>, sun: vec3<f32>) -> vec3<f32> {
    let y = max(0.0, ray.y + 0.1);
    return mix(sky.top, reference_horizon(sky, dot(ray, sun)), 0.03 / (y*y + 0.03));
}

fn reference_fill(sky: ReferenceSky, n: vec3<f32>, sun: vec3<f32>) -> vec3<f32> {
    let hemisphere = mix(reference_horizon(sky, dot(n, sun)), sky.top, n.y * 0.5 + 0.5);
    return mix(sky.ambient, hemisphere, 0.4);
}

fn reference_lightmap(levels: vec2<f32>) -> vec2<f32> {
    // FAST_LIGHTMAP: level -> 16 * level -> texel center in a 16 by 16 map.
    let uv = levels * (16.0 / 256.0) + 0.03125;
    let light = max(uv * 1.06667 - 0.0625, vec2<f32>(0.0));
    return vec2<f32>(pow(light.x, 4.0001 - 1.6), light.y);
}

struct ReferenceLight {
    ambient: vec3<f32>,
    direct: vec3<f32>,
    local: vec3<f32>,
    visibility: f32,
};

fn reference_light(albedo: vec3<f32>, lm: vec2<f32>, fill: vec3<f32>,
                   direct: vec3<f32>, ndl: f32, shadows: bool) -> ReferenceLight {
    let shadow = select(1.0, smoothstep(0.85, 0.96, lm.y), shadows);
    let visibility = select(0.0, shadow, ndl > -1e-6);
    // MIN_LIGHT_AMOUNT = 0.15, host screen brightness = 0.5, night vision off.
    let minimum = pack_linear(vec3<f32>(0.15 + 0.5 * 0.1 - 0.1));
    let ambient = albedo * mix(minimum, fill, lm.y);
    let local = albedo * pack_linear(vec3<f32>(1.0, 0.75, 0.5)) * lm.x;
    return ReferenceLight(ambient, albedo * direct * max(ndl, 0.0) * visibility, local, visibility);
}
