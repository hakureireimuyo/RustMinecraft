use super::{Perlin, cell_hash, density::smoothstep};

// 地形调用方通过此处查询候选特征，精细与粗略的列写入规则留在各自模块。
pub use super::cave::{CavePolicy, ENTRANCE_RADIUS, any_entrance, cave, cave_at_step};
pub use super::island::{ISLAND_CELL, IslandSite, island, island_cell, island_site};

// Keep centers in the middle half of their cell, so a finite footprint never needs neighbor lookups.
pub(super) fn candidate(
    seed: u32,
    x: f32,
    z: f32,
    side: f32,
    odds: u32,
) -> Option<(u32, f32, f32)> {
    let (cx, cz) = ((x / side).floor(), (z / side).floor());
    let (hash, dx, dz) = candidate_offset(seed, cx as i32, cz as i32, side, odds)?;
    Some((hash, x - cx * side - dx, z - cz * side - dz))
}

pub(super) fn candidate_offset(
    seed: u32,
    cx: i32,
    cz: i32,
    side: f32,
    odds: u32,
) -> Option<(u32, f32, f32)> {
    let hash = cell_hash(seed, cx, cz);
    if hash % odds != 0 {
        return None;
    }
    let offset = |bits| side * (0.25 + ((hash >> bits) & 255u32) as f32 / 512.0);
    Some((hash, offset(8), offset(16)))
}

/// 候选格中心到边界至少 256 格。外围碎石坡在半径 240 格内淡出。
pub fn mesa(seed: u32, noise: &Perlin, x: f32, z: f32) -> Option<f32> {
    let (hash, dx, dz) = candidate(seed ^ 0xb441_3d2a, x, z, 1024.0, 4)?;
    let distance_sq = dx * dx + dz * dz;
    if distance_sq >= 240.0 * 240.0 {
        return None;
    }
    let (sin, cos) = ((hash & 255) as f32 * std::f32::consts::PI / 256.0).sin_cos();
    let major = 155.0 + ((hash >> 24) & 15) as f32 * 2.5;
    let minor = 102.0 + ((hash >> 4) & 15) as f32 * 4.0;
    let u = (dx * cos + dz * sin) / major;
    let v = (dz * cos - dx * sin) / minor;
    // 大尺度侵蚀形成突出岬角，小尺度侵蚀打断崖线。两层岩壁共用轮廓。
    let lobes = noise.get(x / 86.0 + 3.7, z / 86.0 - 18.3);
    let notches = noise.get(x / 34.0 - 51.6, z / 34.0 + 7.8);
    let radius = (u * u + v * v).sqrt() + 0.14 * lobes + 0.045 * notches;
    if radius >= 1.36 {
        return None;
    }
    // 相对当地地面抬升。崖脚与台面平滑衔接，只在两条岩层边界留短崖。
    let rim = 0.55 + 0.08 * notches;
    let summit = 12.0 + (hash >> 28) as f32 * 0.5;
    let height = 22.0 * (1.0 - smoothstep(radius, 0.82, 1.36))
        + 15.0 * (1.0 - smoothstep(radius, 0.93, 0.99))
        + summit * (1.0 - smoothstep(radius, rim, rim + 0.08));
    Some(height * (1.0 - smoothstep(distance_sq, 210.0 * 210.0, 240.0 * 240.0)))
}
