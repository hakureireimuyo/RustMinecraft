struct LocalLight {
    position_range: vec4<f32>,
    energy_radius: vec4<f32>,
};
struct LocalGrid {
    origin_size: vec4<i32>,
    spans: array<vec2<u32>, 343>,
    lights: array<LocalLight>,
};
@group(3) @binding(4) var<storage, read> local_grid: LocalGrid;

fn local_irradiance(world: vec3<f32>, normal: vec3<f32>) -> vec3<f32> {
    let size = local_grid.origin_size.w;
    var result = vec3<f32>(0.0);
    if size == 0 { return result; }
    let p = world + vec3<f32>(globals.camera_anchor.xyz - local_grid.origin_size.xyz);
    let cell = vec3<i32>(floor(p / 16.0));
    if any(cell < vec3<i32>(0)) || any(cell >= vec3<i32>(size)) { return result; }
    let span = local_grid.spans[(cell.y * size + cell.z) * size + cell.x];
    for (var i = 0u; i < span.y; i++) {
        let light = local_grid.lights[span.x + i];
        let delta = light.position_range.xyz - p;
        let d2 = dot(delta, delta);
        let range = light.position_range.w;
        let facing = dot(normal, delta);
        if facing <= 0.0 || d2 >= range * range { continue; }
        let r = light.energy_radius.w;
        let cosine = facing * inverseSqrt(max(d2, 1e-6));
        let fade = 1.0 - d2 / (range * range);
        let weight = 4.0 * cosine * fade * fade / (1.0 + r * r + d2);
        result += light.energy_radius.rgb * weight;
    }
    return result;
}
