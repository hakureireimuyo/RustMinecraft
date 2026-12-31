override LOCAL_OCCLUSION: bool = true;
override LOCAL_GLASS_FILTER: bool = true;

struct LocalLight {
    position_range: vec4<f32>,
    energy_radius: vec4<f32>,
};
struct LocalGrid {
    origin_size: vec4<i32>,
    spans: array<vec2<u32>, 343>,
    padding: vec2<u32>,
    absorption: array<vec4<f32>, 5>,
    masks: array<u32, 175616>, // 7 x 7 pages, eight 4-bit masks per word
    occupied: array<vec2<u32>, 5488>,
    lights: array<LocalLight>,
};

// Trace only the finite segment. The source voxel must not occlude its own light.
fn local_transmission(start: vec3<f32>, target_pos: vec3<f32>) -> vec3<f32> {
    var tau = vec3<f32>(0.0);
    var border = 0.0;
    var inside = false;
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
    // Ray-local only. A valid first address can be zero, and a valid word can be all air.
    var previous_word = 0xffffffffu;
    var word = 0u;
    for (var i = 0; i < steps.x + steps.y + steps.z; i++) {
        if all(cell == source) { break; }
        let exit = min(1.0, min(next.x, min(next.y, next.z)));
        if exit > t && all(cell >= vec3<i32>(0)) && all(cell < vec3<i32>(size * 16)) {
            let page = (cell.z / 16) * size + cell.x / 16;
            let address = local_word(cell, page);
            if !LOCAL_WORD_CACHE || address != previous_word {
                word = local_grid.masks[observe(cell, address)];
                previous_word = address;
                on_local_word();
            }
            let mask = (word >> local_shift(cell)) & 15u;
            on_local_read(cell, mask);
            if mask == 3u { return vec3<f32>(0.0); }
            let is_glass = mask > 3u;
            if LOCAL_GLASS_FILTER {
                if inside != is_glass && t > 0.0 {
                    border = max(border, glass_border(start + delta * t));
                }
                inside = is_glass;
                if is_glass {
                    tau += local_grid.absorption[mask - 3u].rgb * (exit - t);
                }
            }
            if mask == 1u || mask == 2u {
                let y0 = start.y + delta.y * t;
                let y1 = start.y + delta.y * exit;
                let mid = f32(cell.y) + 0.5;
                if (mask == 1u && min(y0, y1) < mid) || (mask == 2u && max(y0, y1) > mid) {
                    return vec3<f32>(0.0);
                }
            }
        }
        if exit >= 1.0 { break; }
        let crossed = next <= vec3<f32>(exit);
        cell += select(vec3<i32>(0), step, crossed);
        next += select(vec3<f32>(0.0), abs(inv), crossed);
        t = exit;
    }
    if !LOCAL_GLASS_FILTER || !any(tau > vec3<f32>(0.0)) { return vec3<f32>(1.0); }
    // The loop stops on entry to the source cell, including glass touching the lamp.
    if inside { border = max(border, glass_border(start + delta * t)); }
    return filtered_glass_light(vec4<f32>(exp(-tau * length(delta)), border));
}

fn local_irradiance(world: vec3<f32>, normal: vec3<f32>, geometric: vec3<f32>, dist: f32) -> vec3<f32> {
    let size = local_grid.origin_size.w;
    var result = vec3<f32>(0.0);
    if size == 0 { return result; }
    let p = world + vec3<f32>(globals.camera_anchor.xyz - local_grid.origin_size.xyz);
    let cell = vec3<i32>(floor(p / 16.0));
    if any(cell < vec3<i32>(0)) || any(cell >= vec3<i32>(size)) { return result; }
    let span = local_grid.spans[(cell.y * size + cell.z) * size + cell.x];
    on_span(span.y);
    if span.y == 0u { return result; }
    let start = p + geometric * 0.001;
    let origin = vec3<i32>(floor(start));
    let row = (cell.z * size + cell.x) * 112 + clamp(origin.y, 0, 111);
    var occupied = vec2<u32>(0u);
    if LOCAL_OCCLUSION { occupied = local_grid.occupied[row]; }
    let lod = smoothstep(16.0, 48.0, dist);
    let threshold = lod * 0.0006;
    for (var i = 0u; i < span.y; i++) {
        let light = local_grid.lights[span.x + i];
        let delta = light.position_range.xyz - p;
        let d2 = dot(delta, delta);
        let range = abs(light.position_range.w);
        let facing = dot(normal, delta);
        if facing <= 0.0 || d2 >= range * range { continue; }
        let r = light.energy_radius.w;
        let cosine = facing * inverseSqrt(max(d2, 1e-6));
        let fade = 1.0 - d2 / (range * range);
        let weight = 4.0 * cosine * fade * fade / (1.0 + r * r + d2);
        // A conservative peak before occlusion. Fade only the weakest distant contributions.
        let energy = light.energy_radius.rgb;
        let peak = max(energy.r, max(energy.g, energy.b)) * weight;
        if peak <= threshold { continue; }
        on_eligible();
        var transmission = vec3<f32>(1.0);
        if LOCAL_OCCLUSION && light.position_range.w > 0.0 {
            let target_cell = vec3<i32>(floor(light.position_range.xyz));
            var trace = range > 16.0 || origin.y != target_cell.y;
            if !trace && all(occupied != vec2<u32>(0u)) {
                // Inclusive X/Z intervals, modulo 32. Require overlap on both axes.
                let lo = vec2<u32>(min(origin.xz, target_cell.xz)) & vec2<u32>(31u);
                let hi = vec2<u32>(max(origin.xz, target_cell.xz)) & vec2<u32>(31u);
                let ones = vec2<u32>(0xffffffffu);
                let left = ones << lo;
                let right = ones >> (vec2<u32>(31u) - hi);
                let bits = select(left & right, left | right, lo > hi);
                trace = all((occupied & bits) != vec2<u32>(0u));
            }
            if trace {
                let cached = cached_visibility(span.x + i, origin - target_cell);
                if cached == 2u { continue; }
                if cached == 0u {
                    on_local_segment(origin, target_cell);
                    transmission = local_transmission(start, light.position_range.xyz);
                    on_local_trace(transmission);
                }
            }
        }
        let contribution = select(1.0, smoothstep(threshold, max(2.0 * threshold, 1e-9), peak), lod > 0.0);
        result += energy * weight * contribution * transmission;
    }
    return result;
}
