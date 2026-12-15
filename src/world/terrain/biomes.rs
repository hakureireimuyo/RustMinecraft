//! 群系地貌：大尺度气候权重决定五种主导地貌。
//!
//! 每个群系先给出连续母体高度 `B_i`，局部子地貌 `F_ij` 只在对应主导权重
//! 超过 0.5 后通过启用曲线平滑出现。高度按权重混合，精确列、粗生成页和
//! 远景瓦片共用同一个纯函数。

use super::cell_hash;
use super::climate::{self, feature_activation, Biome};
use super::density::smoothstep;
use super::features::{self, CavePolicy};
use crate::world::noise::Perlin;
use crate::world::surface::Surface;

const DUNE_WAVELENGTH: f32 = 84.0;
const KARST_CELL: f32 = 150.0;
const KARST_SEED: u32 = 0x6b2f_91d3;
const VOLCANO_CELL: f32 = 1100.0;
const VOLCANO_SEED: u32 = 0x51e7_2a4f;

pub(super) struct BiomeSample {
    pub height: f32,
    pub surface: Surface,
    pub cave_policy: CavePolicy,
    pub biome: Biome,
    pub tree_density: f32,
}

pub(super) fn sample(
    seed: u32,
    noise: &Perlin,
    persistence: f32,
    x: f32,
    z: f32,
) -> BiomeSample {
    let weights = climate::weights(noise, x, z);
    let (biome, _) = weights.dominant();
    let mut base = 0.0;
    let mut feature = 0.0;
    let mut mesa_active = false;
    let mut karst_rock = false;
    let mut alpine_ice = false;

    let w_plains = weights.get(Biome::Plains);
    if w_plains > 0.0 {
        base += w_plains * plains_base(noise, persistence, x, z);
    }

    let w_desert = weights.get(Biome::Desert);
    if w_desert > 0.0 {
        base += w_desert * desert_base(noise, persistence, x, z);
        let activation = feature_activation(w_desert);
        if activation > 0.0 {
            let dunes = dunes(seed, noise, x, z);
            let rock = smoothstep(
                noise.get(x / 2600.0 + 43.1, z / 2600.0 - 28.7),
                0.05,
                0.35,
            );
            let mesa = features::mesa(seed, noise, x, z).unwrap_or(0.0) * rock;
            feature += w_desert * activation * (dunes + mesa);
            mesa_active = mesa * activation > 6.0;
        }
    }

    let w_karst = weights.get(Biome::Karst);
    if w_karst > 0.0 {
        base += w_karst * karst_base(noise, persistence, x, z);
        let activation = feature_activation(w_karst);
        if activation > 0.0 {
            let towers = karst(seed, noise, x, z);
            feature += w_karst * activation * towers;
            karst_rock = towers * activation > 6.0;
        }
    }

    let w_alpine = weights.get(Biome::Alpine);
    if w_alpine > 0.0 {
        base += w_alpine * alpine_base(noise, persistence, x, z);
        let activation = feature_activation(w_alpine);
        if activation > 0.0 {
            let (valley, depth) = alpine_valley(noise, x, z);
            feature -= w_alpine * activation * depth * valley;
            alpine_ice = valley > 0.55 && activation > 0.5;
        }
    }

    let w_volcanic = weights.get(Biome::Volcanic);
    if w_volcanic > 0.0 {
        base += w_volcanic * volcanic_base(noise, persistence, x, z);
        let activation = feature_activation(w_volcanic);
        if activation > 0.0 {
            feature += w_volcanic * activation * volcanic_cones(seed, noise, x, z);
        }
    }

    let surface = match biome {
        Biome::Plains => Surface::Grass,
        Biome::Desert if mesa_active => Surface::Bare,
        Biome::Desert => Surface::Sand,
        Biome::Karst if karst_rock => Surface::Bare,
        Biome::Karst => Surface::Grass,
        Biome::Alpine if alpine_ice => Surface::Ice,
        Biome::Alpine => Surface::Snow,
        Biome::Volcanic => Surface::Basalt,
    };
    let cave_policy = match biome {
        Biome::Volcanic => CavePolicy::Disabled,
        Biome::Alpine => CavePolicy::UndergroundOnly { min_cover: 32 },
        Biome::Desert if mesa_active => CavePolicy::Allowed,
        Biome::Desert => CavePolicy::UndergroundOnly { min_cover: 24 },
        Biome::Plains | Biome::Karst => CavePolicy::Allowed,
    };
    let tree_density = match (biome, surface) {
        (Biome::Plains, Surface::Grass) => 1.0,
        (Biome::Karst, Surface::Grass) => 0.35,
        _ => 0.0,
    };

    BiomeSample {
        height: base + feature,
        surface,
        cave_policy,
        biome,
        tree_density,
    }
}

fn plains_base(noise: &Perlin, persistence: f32, x: f32, z: f32) -> f32 {
    let rolling = noise.fbm(x / 1800.0 + 8.7, z / 1800.0 - 4.3, 2, 2.0, persistence);
    let detail = noise.fbm(x / 520.0 - 13.1, z / 520.0 + 21.6, 2, 2.0, persistence);
    let basin = smoothstep(
        noise.get(x / 1500.0 - 71.3, z / 1500.0 + 33.7),
        0.18,
        0.55,
    );
    112.0 + 20.0 * rolling + 4.0 * detail - 16.0 * basin
}

fn desert_base(noise: &Perlin, persistence: f32, x: f32, z: f32) -> f32 {
    let swell = noise.fbm(x / 2300.0 + 17.2, z / 2300.0 - 9.8, 2, 2.0, persistence);
    let detail = noise.get(x / 780.0 + 26.4, z / 780.0 - 5.3);
    124.0 + 16.0 * swell + 3.0 * detail
}

fn dunes(seed: u32, noise: &Perlin, x: f32, z: f32) -> f32 {
    let (sin, cos) = axis(seed, 0x91d4_3b27);
    let across = x * cos + z * sin;
    let along = -x * sin + z * cos;
    let phase = across / DUNE_WAVELENGTH
        + 0.38 * noise.get(across / 230.0 + 12.3, along / 520.0 - 8.6);
    let p = phase - phase.floor();
    let ridge = if p < 0.68 {
        smoothstep(p, 0.0, 0.68)
    } else {
        1.0 - smoothstep(p, 0.68, 1.0)
    };
    let amplitude = 0.72 + 0.28 * noise.get(x / 420.0 + 7.2, z / 420.0 - 33.9);
    ridge * amplitude * 22.0
}

fn karst_base(noise: &Perlin, persistence: f32, x: f32, z: f32) -> f32 {
    let swell = noise.fbm(x / 2000.0 - 31.6, z / 2000.0 + 64.8, 2, 2.0, persistence);
    let detail = noise.get(x / 520.0 + 11.4, z / 520.0 - 22.7);
    140.0 + 15.0 * swell + 3.0 * detail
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
            let tower = 44.0 + ((hash >> 29) & 7u32) as f32 * 7.0;
            let shape = 1.0 - smoothstep(distance, radius * 0.28, radius);
            let detail = 0.88 + 0.12 * noise.get(x / 96.0 + 2.7, z / 96.0 - 14.1);
            peak = peak.max(tower * detail * shape.powf(0.8));
        }
    }
    peak
}

fn alpine_base(noise: &Perlin, persistence: f32, x: f32, z: f32) -> f32 {
    let broad = noise.fbm(x / 2600.0 + 29.4, z / 2600.0 - 11.6, 2, 2.0, persistence);
    let spine = noise.get(x / 1100.0 - 8.2, z / 1100.0 + 15.9);
    let ridge = (1.0 - spine.abs()).powi(2);
    215.0 + 52.0 * broad + 30.0 * ridge
}

fn alpine_valley(noise: &Perlin, x: f32, z: f32) -> (f32, f32) {
    let wx = x + 420.0 * noise.get(x / 2200.0 + 14.8, z / 2200.0 - 27.1);
    let wz = z + 420.0 * noise.get(x / 2500.0 - 33.6, z / 2500.0 + 6.4);
    let curve = noise.get(wx / 1700.0 + 7.3, wz / 1700.0 - 19.4);
    let width = 0.85 + 0.30 * noise.get(x / 900.0 - 2.9, z / 900.0 + 11.2);
    let valley = 1.0 - smoothstep(curve.abs(), 0.055 * width, 0.32 * width);
    let depth = (58.0 + 16.0 * noise.get(x / 850.0 + 18.5, z / 850.0 - 4.7)).clamp(55.0, 80.0);
    (valley, depth)
}

fn volcanic_base(noise: &Perlin, persistence: f32, x: f32, z: f32) -> f32 {
    let swell = noise.fbm(x / 2300.0 + 37.6, z / 2300.0 - 16.3, 2, 2.0, persistence);
    let detail = noise.get(x / 720.0 - 12.8, z / 720.0 + 29.5);
    162.0 + 22.0 * swell + 4.0 * detail
}

fn volcanic_cones(seed: u32, noise: &Perlin, x: f32, z: f32) -> f32 {
    let (cx, cz) = (
        (x / VOLCANO_CELL).floor() as i32,
        (z / VOLCANO_CELL).floor() as i32,
    );
    let hash = cell_hash(seed ^ VOLCANO_SEED, cx, cz);
    if hash % 3 != 0 {
        return 0.0;
    }
    let jitter = |bits: u32| 0.25 + ((hash >> bits) & 255u32) as f32 / 510.0;
    let center_x = (cx as f32 + jitter(8)) * VOLCANO_CELL;
    let center_z = (cz as f32 + jitter(16)) * VOLCANO_CELL;
    let radius = 105.0 + ((hash >> 24) & 31u32) as f32 * 2.5;
    let distance = (x - center_x).hypot(z - center_z);
    if distance >= radius {
        return 0.0;
    }
    let height = 70.0 + ((hash >> 20) & 15u32) as f32 * 3.5;
    let t = 1.0 - distance / radius;
    let rim = radius * 0.23;
    let cone = height * t.powf(1.35);
    let bowl = 1.0 - smoothstep(distance, rim * 0.5, rim * 1.05);
    let delta = cone - height * 0.56 * bowl;
    let ridges = delta * 0.08 * noise.get(x / 64.0 + 6.3, z / 64.0 - 11.7) * t;
    (delta + ridges).max(0.0)
}

fn axis(seed: u32, salt: u32) -> (f32, f32) {
    let mixed = (seed ^ salt).wrapping_mul(0x9e37_79b9);
    let angle = (mixed >> 8) as f32 / (1u32 << 24) as f32 * std::f32::consts::TAU;
    angle.sin_cos()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn biome_samples_are_deterministic() {
        let noise = Perlin::new(42);
        let first = sample(42, &noise, 0.5, 123.0, -456.0);
        let again = sample(42, &noise, 0.5, 123.0, -456.0);
        assert_eq!(first.height, again.height);
        assert_eq!(first.surface, again.surface);
        assert_eq!(first.biome, again.biome);
        assert_eq!(first.cave_policy, again.cave_policy);
    }
}
