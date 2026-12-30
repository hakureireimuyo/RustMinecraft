// A 4x4x4 tile uses bit x + 4*z + 16*y in each of two 64-bit planes.
const PRECHECK_UNKNOWN = 0u;
const PRECHECK_CLEAR = 1u;
const PRECHECK_BLOCKED = 2u;

struct Prediction {
    outcome: u32,
    tile_reads: u32,
};

fn tile_interval(lo: vec3<u32>, hi: vec3<u32>) -> vec2<u32> {
    let x = (15u << lo.x) & (15u >> (3u - hi.x));
    let z = (65535u << (4u * lo.z)) & (65535u >> (4u * (3u - hi.z)));
    let xz = (x * 0x1111u) & z;
    let y = (15u << lo.y) & (15u >> (3u - hi.y));
    let pair = vec2<u32>(y, y >> 2u);
    return vec2<u32>(xz) * ((pair & vec2<u32>(1u)) | ((pair & vec2<u32>(2u)) << vec2<u32>(15u)));
}

fn nonempty_lanes(v: vec4<u32>) -> u32 {
    let bits = select(vec4<u32>(0u), vec4<u32>(1u, 2u, 4u, 8u), v != vec4<u32>(0u));
    return bits.x | bits.y | bits.z | bits.w;
}

// A single non-solid cell disqualifies its entire X, Y and Z cross sections.
fn hole_planes(holes: vec2<u32>) -> vec3<u32> {
    let both = vec4<u32>(holes.x | holes.y);
    return vec3<u32>(
        nonempty_lanes(both & vec4<u32>(0x11111111u, 0x22222222u, 0x44444444u, 0x88888888u)),
        nonempty_lanes(holes.xxyy & vec4<u32>(0xffffu, 0xffff0000u, 0xffffu, 0xffff0000u)),
        nonempty_lanes(both & vec4<u32>(0x000f000fu, 0x00f000f0u, 0x0f000f00u, 0xf000f000u))
    );
}

fn predict_local(origin: vec3<i32>, source: vec3<i32>, side: i32) -> Prediction {
    let lo = min(origin, source);
    let hi = max(origin, source);
    let span = hi - lo;
    // The experiment covers at most five tiles per axis. Never clamp an unsupported ray.
    if any(lo < vec3<i32>(0)) || any(hi >= vec3<i32>(side)) || any(span > vec3<i32>(16)) {
        return Prediction(PRECHECK_UNKNOWN, 0u);
    }
    if all(origin == source) { return Prediction(PRECHECK_CLEAR, 0u); }
    let base = (lo / 4) * 4;
    let lamp_tile = (source / 4) * 4;
    let lamp = vec3<u32>(source - lamp_tile);
    let lamp_bit = tile_interval(lamp, lamp);
    // Only strictly interior planes must be crossed for a positive distance.
    let ones = vec3<u32>(1u);
    var solid = (((ones << vec3<u32>(span)) - ones) & ~ones) << vec3<u32>(lo - base);
    var empty = true;
    var reads = 0u;
    let tiles = side / 4;
    for (var y = base.y; y <= hi.y; y += 4) {
        for (var z = base.z; z <= hi.z; z += 4) {
            for (var x = base.x; x <= hi.x; x += 4) {
                let p = vec3<i32>(x, y, z);
                let a = vec3<u32>(max(lo - p, vec3<i32>(0)));
                let b = vec3<u32>(min(hi - p, vec3<i32>(3)));
                let box_bits = tile_interval(a, b);
                let tile = local_occupancy[((y / 4) * tiles + z / 4) * tiles + x / 4];
                reads += 1u;
                let ignore = select(vec2<u32>(0u), lamp_bit, all(p == lamp_tile));
                if any(((tile.xy | tile.zw) & box_bits & ~ignore) != vec2<u32>(0u)) {
                    empty = false;
                }
                let holes = box_bits & ~(tile.xy & tile.zw);
                solid &= ~(hole_planes(holes) << vec3<u32>(p - base));
                // More tiles cannot remove an obstacle or seal a known hole.
                if !empty && all(solid == vec3<u32>(0u)) {
                    return Prediction(PRECHECK_UNKNOWN, reads);
                }
            }
        }
    }
    if empty { return Prediction(PRECHECK_CLEAR, reads); }
    return Prediction(select(PRECHECK_UNKNOWN, PRECHECK_BLOCKED, any(solid != vec3<u32>(0u))), reads);
}
