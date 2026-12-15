//! 区域地貌叠加：盆地、沙丘、喀斯特峰林、火山与冰川 U 形谷。
//!
//! 每个过程都有自己的低频区域掩码和独立相位，结果只依赖种子与绝对世界坐标。
//! 高度和覆盖材质一起返回，近景列、粗生成页与远景瓦片共用同一份结果。

use super::cell_hash;
use super::density::smoothstep;
use crate::world::noise::Perlin;
use crate::world::surface::Surface;

const BASIN_SCALE: f32 = 2100.0;
const DUNE_SCALE: f32 = 2500.0;
const DUNE_WAVELENGTH: f32 = 72.0;
const KARST_SCALE: f32 = 2400.0;
const KARST_CELL: f32 = 132.0;
const KARST_SEED: u32 = 0x6b2f_91d3;
const VOLCANO_CELL: f32 = 2048.0;
const VOLCANO_SEED: u32 = 0x51e7_2a4f;
const GLACIER_SCALE: f32 = 2300.0;
const GLACIER_SEED: u32 = 0x2d8c_7e19;

pub(super) struct BiomeSample {
    pub height: f32,
    pub surface: Surface,
    pub caves_allowed: bool,
}

pub(super) fn sample(
    seed: u32,
    noise: &Perlin,
    x: f32,
    z: f32,
    base: f32,
    caves_allowed: bool,
) -> BiomeSample {
    let mut height = base + basin(noise, x, z, base);
    let mut surface = Surface::Grass;
    let mut caves = caves_allowed;

    let cold = smoothstep(
        noise.get(x / GLACIER_SCALE + 17.9, z / GLACIER_SCALE - 43.2),
        0.00,
        0.34,
    );
    let (carve, ice) = glacier(seed, noise, x, z, height, cold);
    height += carve;
    if ice {
        surface = Surface::Ice;
    }

    let arid = smoothstep(
        noise.get(x / DUNE_SCALE + 58.4, z / DUNE_SCALE - 27.1),
        0.16,
        0.46,
    ) * (1.0 - smoothstep(height, 205.0, 275.0))
        * (1.0 - 0.7 * cold);
    if arid > 0.001 {
        let ridge = dunes(seed, noise, x, z);
        height += ridge * 15.0 * arid;
        if arid > 0.30 && ridge > 0.12 {
            surface = Surface::Sand;
        }
    }

    let karst_mask = smoothstep(
        noise.get(x / KARST_SCALE - 31.6, z / KARST_SCALE + 64.8),
        0.18,
        0.50,
    ) * (1.0 - smoothstep(height, 225.0, 315.0))
        * (1.0 - 0.55 * cold);
    if karst_mask > 0.001 {
        let peak = karst(seed, noise, x, z);
        let added = peak * karst_mask;
        height += added;
        if added > 6.0 {
            surface = Surface::Bare;
        }
    }

    if let Some((delta, basalt)) = volcano(seed, noise, x, z) {
        height += delta;
        if basalt {
            surface = Surface::Basalt;
            caves = false;
        }
    }

    let snowline = 285.0 + 25.0 * noise.get(x / 520.0 + 4.1, z / 520.0 - 9.7);
    if height > snowline && matches!(surface, Surface::Grass | Surface::Bare) {
        surface = Surface::Snow;
    }

    BiomeSample {
        height,
        surface,
        caves_allowed: caves,
    }
}

fn basin(noise: &Perlin, x: f32, z: f32, height: f32) -> f32 {
    let region = noise.get(x / BASIN_SCALE - 71.3, z / BASIN_SCALE + 33.7);
    let weight = smoothstep(region, 0.18, 0.55);
    if weight <= 0.0 || height > 230.0 {
        return 0.0;
    }
    let floor = 96.0 + 12.0 * noise.get(x / 310.0 + 5.7, z / 310.0 - 9.2);
    if height <= floor {
        return 0.0;
    }
    -((height - floor) * 0.70 * weight).min(52.0)
}

fn glacier(seed: u32, noise: &Perlin, x: f32, z: f32, height: f32, cold: f32) -> (f32, bool) {
    if cold <= 0.01 {
        return (0.0, false);
    }
    let high = smoothstep(height, 170.0, 240.0);
    if high <= 0.0 {
        return (0.0, false);
    }
    let (sin, cos) = axis(seed, GLACIER_SEED);
    let along = x * cos + z * sin;
    let across = -x * sin + z * cos;
    let meander = 190.0 * noise.get(along / 900.0 + 4.3, across / 640.0 - 8.1);
    let width = 145.0 + 45.0 * noise.get(x / 760.0 - 15.2, z / 760.0 + 26.4);
    let distance = (across + meander).abs() / width;
    if distance >= 1.15 {
        return (0.0, false);
    }
    let valley = 1.0 - smoothstep(distance, 0.36, 1.15);
    let depth =
        (40.0 + 18.0 * noise.get(x / 520.0 + 21.4, z / 520.0 - 3.8)) * cold * high;
    (-depth * valley, valley > 0.55 && cold > 0.25)
}

fn dunes(seed: u32, noise: &Perlin, x: f32, z: f32) -> f32 {
    let (sin, cos) = axis(seed, 0x91d4_3b27);
    let across = x * cos + z * sin;
    let along = -x * sin + z * cos;
    let phase = across / DUNE_WAVELENGTH
        + 0.35 * noise.get(across / 190.0 + 12.3, along / 430.0 - 8.6);
    let p = phase - phase.floor();
    let ridge = if p < 0.68 {
        smoothstep(p, 0.0, 0.68)
    } else {
        1.0 - smoothstep(p, 0.68, 1.0)
    };
    let amplitude = 0.74 + 0.26 * noise.get(x / 280.0 + 7.2, z / 280.0 - 33.9);
    ridge * amplitude
}

fn karst(seed: u32, noise: &Perlin, x: f32, z: f32) -> f32 {
    let fx = x / KARST_CELL;
    let fz = z / KARST_CELL;
    let (bx, bz) = (fx.floor() as i32, fz.floor() as i32);
    let mut peak = 0.0f32;
    for dz in -1..=1 {
        for dx in -1..=1 {
            let (cx, cz) = (bx + dx, bz + dz);
            let hash = cell_hash(seed ^ KARST_SEED, cx, cz);
            if hash % 5 < 2 {
                continue;
            }
            let jitter = |bits: u32| 0.25 + ((hash >> bits) & 255u32) as f32 / 510.0;
            let center_x = (cx as f32 + jitter(8)) * KARST_CELL;
            let center_z = (cz as f32 + jitter(16)) * KARST_CELL;
            let radius = 34.0 + ((hash >> 24) & 31u32) as f32 * 0.85;
            let distance = (x - center_x).hypot(z - center_z);
            if distance >= radius {
                continue;
            }
            let tower = 48.0 + ((hash >> 29) & 7u32) as f32 * 6.0;
            let shape = 1.0 - smoothstep(distance, radius * 0.28, radius);
            let detail = 0.88 + 0.12 * noise.get(x / 96.0 + 2.7, z / 96.0 - 14.1);
            peak = peak.max(tower * detail * shape.powf(0.8));
        }
    }
    peak
}

fn volcano(seed: u32, noise: &Perlin, x: f32, z: f32) -> Option<(f32, bool)> {
    let (cx, cz) = (
        (x / VOLCANO_CELL).floor() as i32,
        (z / VOLCANO_CELL).floor() as i32,
    );
    let hash = cell_hash(seed ^ VOLCANO_SEED, cx, cz);
    if hash % 12 != 0 {
        return None;
    }
    let jitter = |bits: u32| 0.25 + ((hash >> bits) & 255u32) as f32 / 510.0;
    let center_x = (cx as f32 + jitter(8)) * VOLCANO_CELL;
    let center_z = (cz as f32 + jitter(16)) * VOLCANO_CELL;
    let radius = 150.0 + ((hash >> 24) & 31u32) as f32 * 2.4;
    let distance = (x - center_x).hypot(z - center_z);
    if distance >= radius {
        return None;
    }
    let height = 78.0 + ((hash >> 20) & 15u32) as f32 * 3.2;
    let t = 1.0 - distance / radius;
    let rim = radius * 0.23;
    let cone = height * t.powf(1.35);
    let bowl = 1.0 - smoothstep(distance, rim * 0.5, rim * 1.05);
    let delta = cone - height * 0.56 * bowl;
    let ridges = delta * 0.08 * noise.get(x / 64.0 + 6.3, z / 64.0 - 11.7) * t;
    let delta = (delta + ridges).max(0.0);
    Some((delta, delta > 4.0))
}

fn axis(seed: u32, salt: u32) -> (f32, f32) {
    let mixed = (seed ^ salt).wrapping_mul(0x9e37_79b9);
    let angle = (mixed >> 8) as f32 / (1u32 << 24) as f32 * std::f32::consts::TAU;
    angle.sin_cos()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn counts(seed: u32) -> [usize; 5] {
        let noise = Perlin::new(seed);
        let mut found = [0usize; 5];
        for z in (-4096..4096).step_by(32) {
            for x in (-4096..4096).step_by(32) {
                let (x, z) = (x as f32, z as f32);
                let sample = sample(seed, &noise, x, z, 245.0, true);
                found[0] += usize::from(basin(&noise, x, z, 140.0) < -2.0);
                if sample.surface == Surface::Sand {
                    found[1] += 1;
                }
                if sample.surface == Surface::Ice {
                    found[2] += 1;
                }
                if sample.surface == Surface::Basalt {
                    found[3] += 1;
                }
                if sample.surface == Surface::Bare {
                    found[4] += 1;
                }
            }
        }
        found
    }

    #[test]
    fn each_landform_occurs_deterministically_for_both_test_seeds() {
        for seed in [42, 20261208] {
            let found = counts(seed);
            assert!(
                found.iter().all(|&count| count > 0),
                "seed {seed}: {found:?}"
            );
        }
        let noise = Perlin::new(42);
        let first = sample(42, &noise, 123.0, -456.0, 140.0, true);
        let again = sample(42, &noise, 123.0, -456.0, 140.0, true);
        assert_eq!(first.height, again.height);
        assert_eq!(first.surface, again.surface);
        assert_eq!(first.caves_allowed, again.caves_allowed);
    }
}
