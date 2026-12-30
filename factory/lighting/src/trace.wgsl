// Each invocation owns one count followed by its ordered (cell, word) pairs.
@group(0) @binding(5) var<storage, read_write> visits: array<vec2<u32>>;
var<private> base: u32;
var<private> hits: u32;

fn observe(p: vec3<i32>, address: u32) -> u32 {
    hits += 1u;
    let key = u32(p.x) | (u32(p.y) << 8u) | (u32(p.z) << 16u);
    visits[base + hits] = vec2<u32>(key, address);
    return address;
}
