struct MappedSurface {
    @builtin(position) clip: vec4<f32>,
    @location(0) color: vec4<f32>,
    @location(1) levels_ao: vec3<f32>,
    @location(2) lm: vec2<f32>,
    @location(3) fill: vec3<f32>,
    @location(4) direct: vec3<f32>,
    @location(5) ndl: f32,
};

fn clear_sky() -> ReferenceSky {
    return reference_sky(globals.sky_params.x, globals.zenith_color.rgb);
}

@vertex
fn vs_surface(@location(0) p: vec3<f32>, @location(1) normal: vec3<f32>,
              @location(2) color: vec4<f32>, @location(3) material: vec4<f32>) -> MappedSurface {
    let sky = clear_sky();
    let n = normalize(normal);
    let sun = globals.sun.xyz;
    let light = select(-sun, sun, sun.y >= 0.0);
    let fill = reference_fill(sky, n, sun);
    return MappedSurface(globals.view_proj * vec4<f32>(p, 1.0), color, material.xyz,
                         reference_lightmap(material.xy), fill, sky.direct, dot(n, light));
}

@fragment
fn fs_surface(s: MappedSurface) -> @location(0) vec4<f32> {
    let albedo = pack_linear(s.color.rgb * s.levels_ao.z);
    let l = reference_light(albedo, s.lm, s.fill, s.direct, s.ndl, globals.material_flags.z != 0u);
    let local = select(vec3<f32>(0.0), l.local, globals.material_flags.y != 0u);
    var color = l.ambient + l.direct + local;
    switch globals.material_flags.x {
        case 1u: { color = l.ambient; }
        case 2u: { color = l.direct; }
        case 3u: { color = local; }
        case 4u: { color = vec3<f32>(l.visibility); }
        case 5u: { color = vec3<f32>(s.levels_ao.y / 15.0); }
        case 6u: { color = vec3<f32>(s.levels_ao.x / 15.0); }
        case 7u: { color = vec3<f32>(s.levels_ao.z); }
        default: {}
    }
    return vec4<f32>(color, s.color.a);
}

@fragment
fn fs_sky(s: Sky) -> @location(0) vec4<f32> {
    return vec4<f32>(reference_environment(clear_sky(), normalize(s.direction), globals.sun.xyz), 1.0);
}
