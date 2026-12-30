@group(0) @binding(1) var shadow_map: texture_depth_2d_array;
@group(0) @binding(2) var shadow_sampler: sampler_comparison;

struct Surface {
    @builtin(position) clip: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) color: vec4<f32>,
    @location(3) emission_roughness: vec4<f32>,
};

@vertex
fn vs_shadow(@location(0) p: vec3<f32>, @builtin(instance_index) layer: u32)
    -> @builtin(position) vec4<f32> {
    return globals.light_view_proj[layer] * vec4<f32>(p, 1.0);
}

@vertex
fn vs_surface(@location(0) p: vec3<f32>, @location(1) n: vec3<f32>,
              @location(2) color: vec4<f32>, @location(3) material: vec4<f32>) -> Surface {
    return Surface(globals.view_proj * vec4<f32>(p, 1.0), p, n, color, material);
}

struct Lighting {
    ambient: vec3<f32>,
    direct: vec3<f32>,
    local: vec3<f32>,
    visibility: f32,
    filter_rgb: vec3<f32>,
};

fn evaluate(s: Surface) -> Lighting {
    let n = normalize(s.normal);
    let view = globals.eye.xyz - s.world;
    let dist = length(view);
    let visibility = sun_visibility(s.world, n, dist);
    let filter_rgb = sun_filter(s.world, n, visibility);
    let fill = glass_fill_visibility(visibility, filter_rgb);
    let spec = specular_sun(n, n, normalize(view), s.emission_roughness.w, vec3<f32>(0.04));
    var local = vec3<f32>(0.0);
    if globals.material_flags.y != 0u {
        local = local_irradiance(s.world, n, n, dist);
    }
    return Lighting(s.color.rgb * ambient_light(n, fill),
        (s.color.rgb * direct_light(n) + spec) * visibility * filter_rgb,
        s.color.rgb * local, visibility, filter_rgb);
}

@fragment
fn fs_surface(s: Surface) -> @location(0) vec4<f32> {
    let l = evaluate(s);
    let emission = s.emission_roughness.rgb;
    var color = l.ambient + l.direct + l.local + emission;
    switch globals.material_flags.x {
        case 1u: { color = l.ambient; }
        case 2u: { color = l.direct; }
        case 3u: { color = l.local; }
        case 4u: { color = vec3<f32>(l.visibility); }
        case 5u: { color = l.filter_rgb; }
        case 6u: { color = emission; }
        default: {}
    }
    return vec4<f32>(color, s.color.a);
}

struct Sky {
    @invariant @builtin(position) clip: vec4<f32>,
    @location(0) direction: vec3<f32>,
};

@vertex
fn vs_sky(@builtin(vertex_index) i: u32) -> Sky {
    let corner = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    let clip = vec4<f32>(corner * 2.0 - 1.0, 1.0, 1.0);
    let world = globals.inv_view_proj * clip;
    return Sky(clip, world.xyz / world.w - globals.eye.xyz);
}

@fragment
fn fs_sky(s: Sky) -> @location(0) vec4<f32> {
    return vec4<f32>(air_color(normalize(s.direction)), 1.0);
}

fn shadow_distance(world: vec3<f32>, dist: f32) -> f32 { return dist; }
