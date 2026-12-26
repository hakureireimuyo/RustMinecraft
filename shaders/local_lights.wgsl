struct LocalLight {
    position_range: vec4<f32>,
    energy_radius: vec4<f32>,
};
struct LocalGrid {
    origin_size: vec4<i32>,
    spans: array<vec2<u32>, 343>,
    padding: vec2<u32>,
    masks: array<u32, 87808>, // 7 x 7 pages, 16 x 16 columns, 7 vertical words
    lights: array<LocalLight>,
};
@group(3) @binding(4) var<storage, read> local_grid: LocalGrid;

// Trace only the finite segment. The source voxel must not occlude its own light.
fn local_blocked(start: vec3<f32>, target_pos: vec3<f32>) -> bool {
    let delta = target_pos - start;
    let parallel = abs(delta) < vec3<f32>(1e-7);
    let inv = 1.0 / select(delta, vec3<f32>(1.0), parallel);
    let step = vec3<i32>(sign(delta));
    var cell = vec3<i32>(floor(start));
    let source = vec3<i32>(floor(target_pos));
    let boundary = vec3<f32>(cell + max(step, vec3<i32>(0)));
    var next = select((boundary - start) * inv, vec3<f32>(1e8), parallel);
    var t = 0.0;
    let size = local_grid.origin_size.w;
    let steps = abs(source - cell);
    for (var i = 0; i < steps.x + steps.y + steps.z; i++) {
        if all(cell == source) { break; }
        let exit = min(1.0, min(next.x, min(next.y, next.z)));
        if exit > t && all(cell >= vec3<i32>(0)) && all(cell < vec3<i32>(size * 16)) {
            let page = (cell.z / 16) * size + cell.x / 16;
            let column = (cell.z % 16) * 16 + cell.x % 16;
            let word = local_grid.masks[(page * 256 + column) * size + cell.y / 16];
            let mask = (word >> u32(2 * (cell.y % 16))) & 3u;
            if mask == 3u { return true; }
            if mask != 0u {
                let y0 = start.y + delta.y * t;
                let y1 = start.y + delta.y * exit;
                let mid = f32(cell.y) + 0.5;
                if (mask == 1u && min(y0, y1) < mid) || (mask == 2u && max(y0, y1) > mid) {
                    return true;
                }
            }
        }
        if exit >= 1.0 { break; }
        let crossed = next <= vec3<f32>(exit);
        cell += select(vec3<i32>(0), step, crossed);
        next += select(vec3<f32>(0.0), abs(inv), crossed);
        t = exit;
    }
    return false;
}

fn local_irradiance(world: vec3<f32>, normal: vec3<f32>, geometric: vec3<f32>) -> vec3<f32> {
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
        let range = abs(light.position_range.w);
        let facing = dot(normal, delta);
        if facing <= 0.0 || d2 >= range * range { continue; }
        if light.position_range.w > 0.0 && local_blocked(p + geometric * 0.001, light.position_range.xyz) { continue; }
        let r = light.energy_radius.w;
        let cosine = facing * inverseSqrt(max(d2, 1e-6));
        let fade = 1.0 - d2 / (range * range);
        let weight = 4.0 * cosine * fade * fade / (1.0 + r * r + d2);
        result += light.energy_radius.rgb * weight;
    }
    return result;
}
