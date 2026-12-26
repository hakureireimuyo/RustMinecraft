struct GlassVolume {
    origin: vec4<i32>,
    lo: vec4<i32>,
    hi: vec4<i32>,
    absorption: array<vec4<f32>, 4>,
    cells: array<u32>,
};
@group(3) @binding(3) var<storage, read> glass: GlassVolume;

// Clip the receiver-to-sun ray to the occupied box, then integrate optical depth.
fn glass_transmission(start: vec3<f32>, ray: vec3<f32>) -> vec3<f32> {
    let white = vec3<f32>(1.0);
    let lo = vec3<f32>(glass.lo.xyz);
    let hi = vec3<f32>(glass.hi.xyz);
    let parallel = abs(ray) < vec3<f32>(1e-7);
    if any(parallel & ((start < lo) | (start >= hi))) { return white; }
    let inv = 1.0 / select(ray, white, parallel);
    let a = (lo - start) * inv;
    let b = (hi - start) * inv;
    let near = select(min(a, b), vec3<f32>(-1e8), parallel);
    let far = select(max(a, b), vec3<f32>(1e8), parallel);
    var t = max(0.0, max(near.x, max(near.y, near.z)));
    let end = min(far.x, min(far.y, far.z));
    if t >= end { return white; }
    let step = vec3<i32>(sign(ray));
    var cell = vec3<i32>(clamp(floor(start + ray * t), lo, hi - white));
    let boundary = vec3<f32>(cell + max(step, vec3<i32>(0)));
    var next = select((boundary - start) * inv, vec3<f32>(1e8), parallel);
    let side = glass.origin.w;
    var tau = vec3<f32>(0.0);
    for (var i = 0; i < 3 * side; i++) {
        let exit = min(end, min(next.x, min(next.y, next.z)));
        let index = u32((cell.y * side + cell.z) * side + cell.x);
        let tint = (glass.cells[index >> 4u] >> (2u * (index & 15u))) & 3u;
        tau += glass.absorption[tint].xyz * max(0.0, exit - t);
        if exit >= end { break; }
        let crossed = next <= vec3<f32>(exit);
        cell += select(vec3<i32>(0), step, crossed);
        if any(cell < glass.lo.xyz) || any(cell >= glass.hi.xyz) { break; }
        next += select(vec3<f32>(0.0), abs(inv), crossed);
        t = max(t, exit);
    }
    return exp(-tau);
}

fn sun_filter(world: vec3<f32>, normal: vec3<f32>, visibility: f32) -> vec3<f32> {
    if globals.material_flags.w == 0u || visibility <= 0.0 || dot(normal, globals.sun.xyz) <= 0.0 {
        return vec3<f32>(1.0);
    }
    let start = world + vec3<f32>(globals.camera_anchor.xyz - glass.origin.xyz);
    return glass_transmission(start, globals.sun.xyz);
}
