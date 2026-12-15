use super::{Perlin, cell_hash, density::smoothstep};
use std::ops::Range;

const CAVE_CELL: i32 = 160;
const CAVE_SEED: u32 = 0xa317_621b;
pub(super) const ENTRANCE_RADIUS: i32 = 3;
pub(super) const ISLAND_CELL: f32 = 768.0;
const ISLAND_SEED: u32 = 0x79d2_1395;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CavePolicy {
    Allowed,
    UndergroundOnly { min_cover: usize },
    Disabled,
}

impl CavePolicy {
    pub(super) fn shafts_allowed(self) -> bool {
        matches!(self, Self::Allowed)
    }
}

// Keep centers in the middle half of their cell, so a finite footprint never needs neighbor lookups.
fn candidate(seed: u32, x: f32, z: f32, side: f32, odds: u32) -> Option<(u32, f32, f32)> {
    let (cx, cz) = ((x / side).floor(), (z / side).floor());
    let (hash, dx, dz) = candidate_offset(seed, cx as i32, cz as i32, side, odds)?;
    Some((hash, x - cx * side - dx, z - cz * side - dz))
}

fn candidate_offset(seed: u32, cx: i32, cz: i32, side: f32, odds: u32) -> Option<(u32, f32, f32)> {
    let hash = cell_hash(seed, cx, cz);
    if hash % odds != 0 {
        return None;
    }
    let offset = |bits| side * (0.25 + ((hash >> bits) & 255u32) as f32 / 512.0);
    Some((hash, offset(8), offset(16)))
}

/// 候选格中心到边界至少 256 格。外围碎石坡在半径 240 格内淡出。
pub(super) fn mesa(seed: u32, noise: &Perlin, x: f32, z: f32) -> Option<f32> {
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

pub(super) fn cave(
    seed: u32,
    x: f32,
    z: f32,
    height: usize,
    policy: CavePolicy,
) -> Option<Range<usize>> {
    cave_at_step(seed, x, z, height, policy, 1)
}

pub(super) fn cave_at_step(
    seed: u32,
    x: f32,
    z: f32,
    height: usize,
    policy: CavePolicy,
    step: i32,
) -> Option<Range<usize>> {
    if matches!(policy, CavePolicy::Disabled) {
        return None;
    }
    let (hash, dx, dz) = candidate(seed ^ CAVE_SEED, x, z, CAVE_CELL as f32, 3)?;
    let (u, v) = if hash & 0x8000_0000 == 0 {
        (dx, dz)
    } else {
        (dz, dx)
    };
    let r2 = (u / 34.0).powi(2) + ((v - 4.0 * (u / 10.0).sin()) / 13.0).powi(2);
    if r2 >= 1.0 {
        return None;
    }
    let depth = 38 + ((hash >> 25) & 15) as usize;
    let center = height.checked_sub(depth)?;
    let half = (8.0 * (1.0 - r2).sqrt()).round() as usize;
    if half == 0 || center < half + 6 {
        return None;
    }
    let floor = center - half;
    // A single wider cell would turn a narrow shaft into a square pit.
    let entrance = matches!(policy, CavePolicy::Allowed)
        && step <= 2 * ENTRANCE_RADIUS
        && in_entrance(hash, dx, dz);
    let mut top = if entrance { height } else { center + half };
    if let CavePolicy::UndergroundOnly { min_cover } = policy {
        top = top.min(height.saturating_sub(min_cover));
    }
    (top > floor).then_some(floor..top)
}

fn in_entrance(hash: u32, dx: f32, dz: f32) -> bool {
    hash & 3 == 0 && dx * dx + dz * dz < (ENTRANCE_RADIUS * ENTRANCE_RADIUS) as f32
}

// Visit integer columns in the candidate disks, including partial disks at tile edges.
pub(super) fn any_entrance(
    seed: u32,
    [ox, oz]: [i32; 2],
    width: i32,
    mut matches: impl FnMut(i32, i32) -> bool,
) -> bool {
    let cells = |start: i32| {
        start.div_euclid(CAVE_CELL)..=start.saturating_add(width - 1).div_euclid(CAVE_CELL)
    };
    let bounds = |center: f32, origin: i32| {
        let base = center.floor() as i32;
        let lo = base.saturating_sub(ENTRANCE_RADIUS).max(origin);
        let hi = base.saturating_add(ENTRANCE_RADIUS).min(origin.saturating_add(width - 1));
        lo..=hi
    };
    for cz in cells(oz) {
        for cx in cells(ox) {
            let x = cx as f32 * CAVE_CELL as f32;
            let z = cz as f32 * CAVE_CELL as f32;
            let Some((hash, dx, dz)) = candidate_offset(seed ^ CAVE_SEED, cx, cz, CAVE_CELL as f32, 3) else {
                continue;
            };
            if hash & 3 != 0 {
                continue;
            }
            for pz in bounds(z + dz, oz) {
                for px in bounds(x + dx, ox) {
                    if in_entrance(hash, px as f32 - x - dx, pz as f32 - z - dz) && matches(px, pz) {
                        return true;
                    }
                }
            }
        }
    }
    false
}

#[derive(Clone, Copy)]
pub(super) struct IslandSite {
    pub center_x: f32,
    pub center_z: f32,
    pub center_y: f32,
    pub radius_x: f32,
    pub radius_z: f32,
}

pub(super) fn island_cell(x: f32, z: f32) -> (i32, i32) {
    (
        (x / ISLAND_CELL).floor() as i32,
        (z / ISLAND_CELL).floor() as i32,
    )
}

pub(super) fn island_site(seed: u32, cx: i32, cz: i32) -> Option<IslandSite> {
    let (hash, dx, dz) = candidate_offset(seed ^ ISLAND_SEED, cx, cz, ISLAND_CELL, 8)?;
    Some(IslandSite {
        center_x: cx as f32 * ISLAND_CELL + dx,
        center_z: cz as f32 * ISLAND_CELL + dz,
        center_y: 365.0 + (hash >> 27) as f32,
        radius_x: 40.0,
        radius_z: 30.0,
    })
}

pub(super) fn island(seed: u32, x: f32, z: f32) -> Option<(f32, f32)> {
    let (cx, cz) = island_cell(x, z);
    let site = island_site(seed, cx, cz)?;
    let r2 = ((x - site.center_x) / site.radius_x).powi(2)
        + ((z - site.center_z) / site.radius_z).powi(2);
    (r2 < 1.0).then(|| (site.center_y, 22.0 * (1.0 - r2)))
}
