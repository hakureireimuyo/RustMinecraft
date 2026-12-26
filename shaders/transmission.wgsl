struct GlassVolume {
    origin: vec4<i32>,
    lo: vec4<i32>,
    hi: vec4<i32>,
    absorption: array<vec4<f32>, 5>,
    cells: array<u32>,
};
@group(3) @binding(3) var<storage, read> glass: GlassVolume;

// At a face crossing one coordinate is on the grid. The second closest
// grid plane gives the distance to the 1/16-block border on that face.
fn glass_border(point: vec3<f32>) -> f32 {
    let d = abs(point - round(point));
    let edge = max(min(d.x, d.y), min(max(d.x, d.y), d.z));
    return 1.0 - smoothstep(0.045, 0.080, edge);
}

fn filtered_glass_light(optical: vec4<f32>) -> vec3<f32> {
    return optical.rgb * (1.0 - 0.72 * optical.a);
}

// Clip the receiver-to-sun ray to the occupied box, then integrate optical depth.
fn glass_transmission(start: vec3<f32>, ray: vec3<f32>) -> vec4<f32> {
    let white = vec3<f32>(1.0);
    let lo = vec3<f32>(glass.lo.xyz);
    let hi = vec3<f32>(glass.hi.xyz);
    let parallel = abs(ray) < vec3<f32>(1e-7);
    if any(parallel & ((start < lo) | (start >= hi))) { return vec4<f32>(white, 0.0); }
    let inv = 1.0 / select(ray, white, parallel);
    let a = (lo - start) * inv;
    let b = (hi - start) * inv;
    let near = select(min(a, b), vec3<f32>(-1e8), parallel);
    let far = select(max(a, b), vec3<f32>(1e8), parallel);
    var t = max(0.0, max(near.x, max(near.y, near.z)));
    let end = min(far.x, min(far.y, far.z));
    if t >= end { return vec4<f32>(white, 0.0); }
    let step = vec3<i32>(sign(ray));
    var cell = vec3<i32>(clamp(floor(start + ray * t), lo, hi - white));
    let boundary = vec3<f32>(cell + max(step, vec3<i32>(0)));
    var next = select((boundary - start) * inv, vec3<f32>(1e8), parallel);
    let side = glass.origin.w;
    var previous = 0u;
    var border = 0.0;
    var tau = vec3<f32>(0.0);
    for (var i = 0; i < 3 * side; i++) {
        let exit = min(end, min(next.x, min(next.y, next.z)));
        let index = u32((cell.y * side + cell.z) * side + cell.x);
        let tint = (glass.cells[index / 10u] >> (3u * (index % 10u))) & 7u;
        if exit > t {
            // Only exposed faces cast a rim. Do not stack overlapping borders.
            if t > 0.0 && ((previous == 0u) != (tint == 0u)) {
                border = max(border, glass_border(start + ray * t));
            }
            previous = tint;
            tau += glass.absorption[tint].xyz * (exit - t);
        }
        if exit >= end { break; }
        let crossed = next <= vec3<f32>(exit);
        cell += select(vec3<i32>(0), step, crossed);
        if any(cell < glass.lo.xyz) || any(cell >= glass.hi.xyz) { break; }
        next += select(vec3<f32>(0.0), abs(inv), crossed);
        t = max(t, exit);
    }
    if previous != 0u {
        border = max(border, glass_border(start + ray * end));
    }
    return vec4<f32>(exp(-tau), border);
}

fn sun_filter(world: vec3<f32>, normal: vec3<f32>, visibility: f32) -> vec3<f32> {
    if globals.material_flags.w == 0u || visibility <= 0.0 || dot(normal, globals.sun.xyz) <= 0.0 {
        return vec3<f32>(1.0);
    }
    let start = world + vec3<f32>(globals.camera_anchor.xyz - glass.origin.xyz);
    return filtered_glass_light(glass_transmission(start, globals.sun.xyz));
}

// Use the least absorbed channel for the same neutral fill reduction as opaque shadows.
// Only the direct light receives the full RGB filter.
fn glass_fill_visibility(visibility: f32, transmission: vec3<f32>) -> f32 {
    let peak = max(transmission.r, max(transmission.g, transmission.b));
    return visibility * peak * peak;
}
