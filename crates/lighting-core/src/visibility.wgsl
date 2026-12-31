struct LocalVisibility {
    slots: array<u32, 21952>,
    rows: array<vec2<u32>>,
};

// 0 = exact traversal, 1 = clear, 2 = blocked. Never clamp an unsupported segment.
fn cached_visibility(index: u32, delta: vec3<i32>) -> u32 {
    let slot = local_visibility.slots[index];
    if slot == 0u || any(abs(delta) > vec3<i32>(15)) { return 0u; }
    let p = vec3<u32>(delta + vec3<i32>(15));
    let row = local_visibility.rows[(slot - 1u) * 1024u + p.z * 32u + p.x];
    return ((row.x >> p.y) & 1u) | (((row.y >> p.y) & 1u) << 1u);
}
