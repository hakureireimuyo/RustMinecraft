// Alternative indices only. The game shaders still own traversal and optical depth.
fn brick_word(p: vec3<i32>, page: i32) -> i32 {
    let x = p.x % 16;
    let z = p.z % 16;
    let tile = z / 4 * 4 + x / 4;
    return page * 3584 + p.y / 8 * 256 + tile * 16 + z % 4 * 4 + x % 4;
}

fn spread2(v: i32) -> i32 {
    return (v & 1) | ((v & 2) << 1u) | ((v & 4) << 2u) | ((v & 8) << 3u);
}

fn morton_word(p: vec3<i32>, page: i32) -> i32 {
    let xz = spread2(p.x) | (spread2(p.z) << 1u);
    let section = page * 7 + p.y / 16;
    return section * 512 + (xz / 4 * 8) + (p.y / 8 % 2 * 4) + xz % 4;
}

fn brick_cell(p: vec3<i32>) -> u32 {
    let tile = (p.y / 4 * 20 + p.z / 4) * 20 + p.x / 4;
    return u32(tile * 64 + (p.y % 4 * 4 + p.z % 4) * 4 + p.x % 4);
}

fn spread3(v: i32) -> i32 {
    return (v & 1) | ((v & 2) << 2u) | ((v & 4) << 4u) | ((v & 8) << 6u);
}

fn morton_cell(p: vec3<i32>) -> u32 {
    let section = (p.y / 16 * 5 + p.z / 16) * 5 + p.x / 16;
    return u32(section * 4096 + spread3(p.x) + (spread3(p.z) << 1u) + (spread3(p.y) << 2u));
}
