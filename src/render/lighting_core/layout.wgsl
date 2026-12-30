fn local_word(cell: vec3<i32>, page: i32) -> u32 {
    let column = (cell.z % 16) * 16 + cell.x % 16;
    return u32((page * 256 + column) * 14 + cell.y / 8);
}

fn sun_cell(cell: vec3<i32>, side: i32) -> u32 {
    return u32((cell.y * side + cell.z) * side + cell.x);
}
