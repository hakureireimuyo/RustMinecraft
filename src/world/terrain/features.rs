use super::cell_hash;
use std::ops::Range;

// Keep centers in the middle half of their cell, so a finite footprint never needs neighbor lookups.
fn candidate(seed: u32, x: f32, z: f32, side: f32, odds: u32) -> Option<(u32, f32, f32)> {
    let (cx, cz) = ((x / side).floor(), (z / side).floor());
    let hash = cell_hash(seed, cx as i32, cz as i32);
    if hash % odds != 0 {
        return None;
    }
    let offset = |bits| side * (0.25 + ((hash >> bits) & 255u32) as f32 / 512.0);
    Some((hash, x - cx * side - offset(8), z - cz * side - offset(16)))
}

/// 双层台地。轮廓扰动的最大范围小于 256 格，崖线完全位于候选格内。
pub(super) fn mesa(seed: u32, x: f32, z: f32) -> Option<f32> {
    let (hash, dx, dz) = candidate(seed ^ 0xb441_3d2a, x, z, 1024.0, 4)?;
    if dx.abs() > 220.0 || dz.abs() > 180.0 {
        return None;
    }
    let u = (dx + 12.0 * (dz / 32.0).sin()) / 192.0;
    let v = (dz + 9.0 * (dx / 23.0).sin()) / 152.0;
    let radius = u.powi(4) + v.powi(4);
    if radius > 1.0 {
        return None;
    }
    let summit = 276.0 + (hash >> 28) as f32 * 2.0;
    Some(if radius > 0.48 { summit - 42.0 } else { summit })
}

pub(super) fn cave(
    seed: u32,
    x: f32,
    z: f32,
    height: usize,
    allowed: bool,
) -> Option<Range<usize>> {
    if !allowed {
        return None;
    }
    let (hash, dx, dz) = candidate(seed ^ 0xa317_621b, x, z, 160.0, 3)?;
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
    let entrance = hash & 3 == 0 && dx * dx + dz * dz < 9.0;
    Some(center - half..if entrance { height } else { center + half })
}

pub(super) fn island(seed: u32, x: f32, z: f32) -> Option<(f32, f32)> {
    let (hash, dx, dz) = candidate(seed ^ 0x79d2_1395, x, z, 768.0, 8)?;
    let r2 = (dx / 40.0).powi(2) + (dz / 30.0).powi(2);
    (r2 < 1.0).then(|| (365.0 + (hash >> 27) as f32, 22.0 * (1.0 - r2)))
}
