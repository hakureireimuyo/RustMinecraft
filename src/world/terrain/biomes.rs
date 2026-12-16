//! 群系地貌：大尺度气候权重决定六种主导地貌。
//!
//! 高度按连续权重叠加，山麓和干草原在相邻气候之间独立塑形。
//! 主导群系保留给洞穴、空岛等区域许可；调试可强制单一群系权重。

mod tuning;
use tuning::*;
use super::cell_hash;
use super::climate::{self, Biome, BiomeWeights};
use super::density::smoothstep;
use super::features::{self, CavePolicy};
use crate::world::noise::Perlin;
use crate::world::surface::Surface;

const KARST_SEED: u32 = 0x6b2f_91d3;
const VOLCANO_SEED: u32 = 0x51e7_2a4f;

#[derive(Clone, Copy, Debug, Default)]
pub(in crate::world) struct Habitat {
    pub trees: f32,
    pub grass: f32,
    pub lavender: f32,
    pub grass_color: [f32; 3],
}

pub(super) struct BiomeSample {
    pub height: f32,
    pub surface: Surface,
    pub cave_policy: CavePolicy,
    pub biome: Biome,
    pub habitat: Habitat,
}

pub(super) fn sample(
    seed: u32,
    noise: &Perlin,
    persistence: f32,
    forced: Option<Biome>,
    x: f32,
    z: f32,
) -> BiomeSample {
    let weights = climate::weights_with(noise, x, z, forced);
    let (biome, _) = weights.dominant();
    let mut base = 0.0;
    let mut feature = 0.0;
    let mut mesa_active = false;
    let mut karst_rock = false;
    let mut ice_cover = 0.0;

    let w_plains = weights.get(Biome::Plains);
    if w_plains > 0.0 {
        base += w_plains * plains_base(noise, persistence, x, z);
    }

    let w_steppe = weights.get(Biome::Steppe);
    if w_steppe > 0.0 {
        base += w_steppe * steppe_base(noise, persistence, x, z);
    }

    let w_desert = weights.get(Biome::Desert);
    if w_desert > 0.0 {
        base += w_desert * desert_base(noise, persistence, x, z);
        let sand = DUNES.contribution(w_desert);
        if sand > 0.0 {
            feature += sand * dunes(seed, noise, x, z);
        }
        let plateau = MESA.contribution(w_desert);
        if plateau > 0.0 {
            let rock = smoothstep(
                noise.get(x / MESA_REGION + 43.1, z / MESA_REGION - 28.7),
                0.05, 0.35,
            );
            let mesa = features::mesa(seed, noise, x, z).unwrap_or(0.0) * rock * plateau * MESA_GAIN;
            feature += mesa;
            mesa_active = mesa > MESA_ROCK_HEIGHT;
        }
    }

    let w_karst = weights.get(Biome::Karst);
    if w_karst > 0.0 {
        base += w_karst * karst_base(noise, persistence, x, z);
        let strength = TOWERS.contribution(w_karst);
        if strength > 0.0 {
            let towers = strength * karst(seed, noise, x, z);
            feature += towers;
            karst_rock = towers > TOWER_ROCK_HEIGHT;
        }
    }

    let w_alpine = weights.get(Biome::Alpine);
    if w_alpine > 0.0 {
        base += w_alpine * alpine_base(noise, persistence, x, z);
        let strength = VALLEYS.contribution(w_alpine);
        if strength > 0.0 {
            let (valley, depth) = alpine_valley(noise, x, z);
            feature -= strength * depth * valley;
            ice_cover = smoothstep(strength * valley, ICE_COVER.start, ICE_COVER.full);
        }
    }

    let w_volcanic = weights.get(Biome::Volcanic);
    if w_volcanic > 0.0 {
        base += w_volcanic * volcanic_base(noise, persistence, x, z);
        let strength = CONES.contribution(w_volcanic);
        if strength > 0.0 {
            feature += strength * volcanic_cones(seed, noise, x, z);
        }
    }

    // 交界处形成独立的宽缓丘陵，山麓先起伏，再进入深切谷和陡峭塔峰。
    let temperate = w_plains + w_karst + w_steppe;
    let mut transition = 0.0;
    for (overlap, (scale, amplitude)) in [
        (w_desert * temperate, STEPPE),
        (w_alpine * (1.0 - w_alpine), FOOTHILLS),
        (w_karst * w_plains, LIMESTONE_HILLS),
        (w_volcanic * (1.0 - w_volcanic), ASH_SLOPES),
    ] {
        if overlap > 0.0 {
            let hills = noise.fbm(x / scale + 8.3, z / scale - 26.9, 3, 2.0, persistence);
            transition += 4.0 * overlap * amplitude * hills;
        }
    }
    let height = base + transition + feature;
    let surface = if mesa_active || karst_rock {
        Surface::Bare
    } else if ice_cover > 0.65 {
        Surface::Ice
    } else if w_alpine >= 0.85 {
        Surface::Snow
    } else if w_volcanic >= 0.85 {
        Surface::Basalt
    } else if w_desert >= 0.85 {
        Surface::Sand
    } else if w_steppe >= STEPPE_SURFACE {
        Surface::DryGrass
    } else {
        Surface::Grass
    };
    let cave_policy = match biome {
        Biome::Volcanic => CavePolicy::Disabled,
        Biome::Alpine => CavePolicy::UndergroundOnly { min_cover: 32 },
        Biome::Desert if mesa_active => CavePolicy::Allowed,
        Biome::Desert => CavePolicy::UndergroundOnly { min_cover: 24 },
        Biome::Plains | Biome::Karst | Biome::Steppe => CavePolicy::Allowed,
    };
    let habitat = if matches!(surface, Surface::Grass | Surface::DryGrass) {
        habitat(weights, noise, x, z, height, feature)
    } else {
        Habitat::default()
    };
    BiomeSample { height, surface, cave_policy, biome, habitat }
}

// 先求气候适生度，再扣除高海拔、岩坡与冠层占用，最后由各物种采样。
fn habitat(weights: BiomeWeights, noise: &Perlin, x: f32, z: f32, height: f32, feature: f32) -> Habitat {
    let plains = weights.get(Biome::Plains);
    let karst = weights.get(Biome::Karst);
    let steppe = weights.get(Biome::Steppe);
    let moisture = smoothstep(plains + karst + 0.7 * steppe, 0.15, 0.94);
    let shelter = (1.0 - smoothstep(height, 155.0, 225.0))
        * (1.0 - smoothstep(feature, 2.0, 8.0));
    let grove = noise.get(x / WOODLAND_SCALE + 19.7, z / WOODLAND_SCALE - 5.3);
    let woodland = smoothstep(grove, -0.34, 0.25);
    let trees = (plains * PLAINS_TREES + karst * KARST_TREES + steppe * STEPPE_TREES)
        * moisture
        * shelter
        * woodland;
    let exposure = noise.get(x / MEADOW_SCALE - 12.7, z / MEADOW_SCALE + 21.3);
    let meadow = smoothstep(exposure, -0.45, 0.35) * (1.0 - trees);
    let grass = moisture * (0.12 + 0.50 * meadow);
    let lavender = moisture * shelter
        * (plains + 0.25 * karst + 0.15 * steppe)
        * (1.0 - woodland * 0.9);
    let dry = weights.get(Biome::Desert) + 0.55 * steppe;
    let grass_color = [0.10 + dry * 0.32, 0.23 + dry * 0.09, 0.038 + dry * 0.08];
    Habitat { trees, grass, lavender, grass_color }
}

fn plains_base(noise: &Perlin, persistence: f32, x: f32, z: f32) -> f32 {
    let rolling = noise.fbm(x / PLAINS.scale + 8.7, z / PLAINS.scale - 4.3, 2, 2.0, persistence);
    let detail = noise.fbm(x / PLAINS.detail_scale - 13.1, z / PLAINS.detail_scale + 21.6, 2, 2.0, persistence);
    let basin = smoothstep(
        noise.get(x / BASIN_SCALE - 71.3, z / BASIN_SCALE + 33.7),
        0.18,
        0.55,
    );
    PLAINS.elevation + PLAINS.amplitude * rolling + PLAINS.detail_amplitude * detail - BASIN_DEPTH * basin
}

fn steppe_base(noise: &Perlin, persistence: f32, x: f32, z: f32) -> f32 {
    let rolling = noise.fbm(x / STEPPE_RELIEF.scale + 21.4, z / STEPPE_RELIEF.scale - 6.8, 2, 2.0, persistence);
    let detail = noise.get(x / STEPPE_RELIEF.detail_scale - 7.5, z / STEPPE_RELIEF.detail_scale + 18.2);
    let swale = smoothstep(
        noise.get(x / STEPPE_SWALE_SCALE + 41.2, z / STEPPE_SWALE_SCALE - 17.8),
        0.18,
        0.52,
    );
    STEPPE_RELIEF.elevation
        + STEPPE_RELIEF.amplitude * rolling
        + STEPPE_RELIEF.detail_amplitude * detail
        - STEPPE_SWALE_DEPTH * swale
}

fn desert_base(noise: &Perlin, persistence: f32, x: f32, z: f32) -> f32 {
    let swell = noise.fbm(x / DESERT.scale + 17.2, z / DESERT.scale - 9.8, 2, 2.0, persistence);
    let detail = noise.get(x / DESERT.detail_scale + 26.4, z / DESERT.detail_scale - 5.3);
    DESERT.elevation + DESERT.amplitude * swell + DESERT.detail_amplitude * detail
}

fn dunes(seed: u32, noise: &Perlin, x: f32, z: f32) -> f32 {
    let (sin, cos) = axis(seed, 0x91d4_3b27);
    let across = x * cos + z * sin;
    let along = -x * sin + z * cos;
    let phase = across / DUNE_WAVELENGTH
        + 0.38 * noise.get(across / 230.0 + 12.3, along / 520.0 - 8.6);
    let p = phase - phase.floor();
    let ridge = if p < DUNE_CREST {
        smoothstep(p, 0.0, DUNE_CREST)
    } else {
        1.0 - smoothstep(p, DUNE_CREST, 1.0)
    };
    let amplitude = 0.72 + 0.28 * noise.get(x / 420.0 + 7.2, z / 420.0 - 33.9);
    ridge * amplitude * DUNE_HEIGHT
}

fn karst_base(noise: &Perlin, persistence: f32, x: f32, z: f32) -> f32 {
    let swell = noise.fbm(x / KARST.scale - 31.6, z / KARST.scale + 64.8, 2, 2.0, persistence);
    let detail = noise.get(x / KARST.detail_scale + 11.4, z / KARST.detail_scale - 22.7);
    KARST.elevation + KARST.amplitude * swell + KARST.detail_amplitude * detail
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
            let radius = TOWER_RADIUS.0 + ((hash >> 24) & 31u32) as f32 * ((TOWER_RADIUS.1 - TOWER_RADIUS.0) / 31.0);
            let distance = (x - center_x).hypot(z - center_z);
            if distance >= radius {
                continue;
            }
            let tower = TOWER_HEIGHT.0 + ((hash >> 29) & 7u32) as f32 * ((TOWER_HEIGHT.1 - TOWER_HEIGHT.0) / 7.0);
            let shape = 1.0 - smoothstep(distance, radius * 0.28, radius);
            let detail = 0.88 + 0.12 * noise.get(x / 96.0 + 2.7, z / 96.0 - 14.1);
            peak = peak.max(tower * detail * shape.powf(0.8));
        }
    }
    peak
}

fn alpine_base(noise: &Perlin, persistence: f32, x: f32, z: f32) -> f32 {
    let broad = noise.fbm(x / ALPINE.scale + 29.4, z / ALPINE.scale - 11.6, 2, 2.0, persistence);
    let spine = noise.get(x / ALPINE.detail_scale - 8.2, z / ALPINE.detail_scale + 15.9);
    let ridge = (1.0 - spine.abs()).powi(2);
    ALPINE.elevation + ALPINE.amplitude * broad + ALPINE.detail_amplitude * ridge
}

fn alpine_valley(noise: &Perlin, x: f32, z: f32) -> (f32, f32) {
    let wx = x + 420.0 * noise.get(x / 2200.0 + 14.8, z / 2200.0 - 27.1);
    let wz = z + 420.0 * noise.get(x / 2500.0 - 33.6, z / 2500.0 + 6.4);
    let curve = noise.get(wx / VALLEY_SCALE + 7.3, wz / VALLEY_SCALE - 19.4);
    let width = 0.85 + 0.30 * noise.get(x / 900.0 - 2.9, z / 900.0 + 11.2);
    let valley = 1.0 - smoothstep(curve.abs(), VALLEY_WIDTH.0 * width, VALLEY_WIDTH.1 * width);
    let depth = (58.0 + 16.0 * noise.get(x / 850.0 + 18.5, z / 850.0 - 4.7)).clamp(VALLEY_DEPTH.0, VALLEY_DEPTH.1);
    (valley, depth)
}

fn volcanic_base(noise: &Perlin, persistence: f32, x: f32, z: f32) -> f32 {
    let swell = noise.fbm(x / VOLCANIC.scale + 37.6, z / VOLCANIC.scale - 16.3, 2, 2.0, persistence);
    let detail = noise.get(x / VOLCANIC.detail_scale - 12.8, z / VOLCANIC.detail_scale + 29.5);
    VOLCANIC.elevation + VOLCANIC.amplitude * swell + VOLCANIC.detail_amplitude * detail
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
    let radius = CONE_RADIUS.0 + ((hash >> 24) & 31u32) as f32 * ((CONE_RADIUS.1 - CONE_RADIUS.0) / 31.0);
    let distance = (x - center_x).hypot(z - center_z);
    if distance >= radius {
        return 0.0;
    }
    let height = CONE_HEIGHT.0 + ((hash >> 20) & 15u32) as f32 * ((CONE_HEIGHT.1 - CONE_HEIGHT.0) / 15.0);
    let t = 1.0 - distance / radius;
    let rim = radius * 0.23;
    let cone = height * t.powf(1.35);
    let bowl = 1.0 - smoothstep(distance, rim * 0.5, rim * 1.05);
    let delta = cone - height * CRATER_DEPTH_RATIO * bowl;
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
    fn steppe_has_an_independent_climate_region_and_profile() {
        let noise = Perlin::new(42);
        let mut counts = [0usize; climate::BIOME_COUNT];
        for z in (-12288..12288).step_by(64) {
            for x in (-12288..12288).step_by(64) {
                let weights = climate::weights(&noise, x as f32, z as f32);
                counts[weights.dominant().0.index()] += 1;
            }
        }
        for biome in Biome::ALL {
            assert!(counts[biome.index()] > 0, "{biome:?} missing");
        }
        let (x, z) = (-2816.0, -8192.0);
        let weights = climate::weights(&noise, x, z);
        assert_eq!(weights.dominant().0, Biome::Steppe);
        let steppe = sample(42, &noise, 0.5, None, x, z);
        assert_eq!(steppe.biome, Biome::Steppe);
        assert_eq!(steppe.surface, Surface::DryGrass);
        assert!(steppe.habitat.grass > 0.0 && steppe.habitat.trees < 0.5);
        let desert = sample(42, &noise, 0.5, Some(Biome::Desert), x, z);
        assert_eq!(desert.biome, Biome::Desert);
        assert!(desert.habitat.grass == 0.0 && desert.habitat.trees == 0.0);
    }

    #[test]
    fn transition_profiles_have_independent_fades_and_intermediate_relief() {
        assert!(DUNES.contribution(0.4) > 0.0);
        assert!(VALLEYS.contribution(0.4) > 0.0);
        assert!(TOWERS.contribution(0.4) > 0.0);
        assert_eq!(MESA.contribution(0.4), 0.0);
        assert_eq!(CONES.contribution(0.4), 0.0);
        for fade in [DUNES, MESA, TOWERS, VALLEYS, CONES] {
            assert_eq!(fade.contribution(fade.start), 0.0);
            assert_eq!(fade.contribution(1.0), 1.0);
        }
        let noise = Perlin::new(42);
        let (x, z) = (-3176.0, -8192.0);
        let weights = climate::weights(&noise, x, z);
        let dry = weights.get(Biome::Desert);
        assert!((0.45..0.55).contains(&dry));
        let steppe = sample(42, &noise, 0.5, None, x, z);
        let simple_mix = weights.get(Biome::Plains) * plains_base(&noise, 0.5, x, z)
            + weights.get(Biome::Steppe) * steppe_base(&noise, 0.5, x, z)
            + dry * desert_base(&noise, 0.5, x, z)
            + DUNES.contribution(dry) * dunes(42, &noise, x, z);
        assert!((steppe.height - simple_mix).abs() > 0.01);
        assert!(steppe.habitat.grass > 0.0 && steppe.habitat.trees < 0.5);
    }

    #[test]
    fn biome_samples_are_deterministic() {
        let noise = Perlin::new(42);
        let first = sample(42, &noise, 0.5, None, 123.0, -456.0);
        let again = sample(42, &noise, 0.5, None, 123.0, -456.0);
        assert_eq!(first.height, again.height);
        assert_eq!(first.surface, again.surface);
        assert_eq!(first.biome, again.biome);
        assert_eq!(first.cave_policy, again.cave_policy);
    }
}
