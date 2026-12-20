//! 大尺度气候场与群系权重。
//!
//! 先算区域抬升与上风向山脊，再由纬度、海拔和海洋水汽估计温度与降雨。
//! 雨量扣除蒸发和排水后决定土壤湿度。气候量采用归一化游戏单位。
//! 全部采样只取决于世界坐标和种子，远近景与负坐标使用相同规则。

use super::density::smoothstep;
use crate::noise::Perlin;

const WARP_SCALE: f32 = 3400.0;
const WARP_AMP: f32 = 900.0;
const UPLIFT_SCALE: f32 = 11500.0;
const MOISTURE_SCALE: f32 = 9000.0;
const PROVINCE_SCALE: f32 = 15000.0;
const VOLCANIC_RAMP: (f32, f32) = (0.19, 0.43);

// Soil moisture intervals must stay disjoint to leave a semi-arid belt.
const DESERT_EDGE: (f32, f32) = (0.22, 0.37);
const GRASS_EDGE: (f32, f32) = (0.46, 0.58);
pub const BIOME_COUNT: usize = 9;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Biome {
    Plains,
    Desert,
    Karst,
    Alpine,
    Volcanic,
    Steppe,
    Forest,
    Marsh,
    Badlands,
}

impl Biome {
    pub const ALL: [Self; BIOME_COUNT] = [
        Self::Plains,
        Self::Desert,
        Self::Karst,
        Self::Alpine,
        Self::Volcanic,
        Self::Steppe,
        Self::Forest,
        Self::Marsh,
        Self::Badlands,
    ];

    const DOMINANT_ORDER: [Self; BIOME_COUNT] = [
        Self::Volcanic,
        Self::Alpine,
        Self::Desert,
        Self::Steppe,
        Self::Karst,
        Self::Plains,
        Self::Forest,
        Self::Marsh,
        Self::Badlands,
    ];

    pub fn index(self) -> usize {
        self as usize
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Plains => "plains",
            Self::Desert => "desert",
            Self::Karst => "karst",
            Self::Alpine => "alpine",
            Self::Volcanic => "volcanic",
            Self::Steppe => "steppe",
            Self::Forest => "forest",
            Self::Marsh => "marsh",
            Self::Badlands => "badlands",
        }
    }

    pub fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|biome| biome.name() == name)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct BiomeWeights {
    values: [f32; BIOME_COUNT],
}

impl BiomeWeights {
    fn from_values(values: [f32; BIOME_COUNT]) -> Self {
        Self { values }
    }

    pub fn single(biome: Biome) -> Self {
        let mut values = [0.0; BIOME_COUNT];
        values[biome.index()] = 1.0;
        Self { values }
    }

    pub fn get(self, biome: Biome) -> f32 {
        self.values[biome.index()]
    }

    #[cfg(test)]
    pub fn sum(self) -> f32 {
        self.values.iter().sum()
    }

    /// 相等时按 `DOMINANT_ORDER` 取优先级最高的。
    pub fn dominant(self) -> (Biome, f32) {
        let mut best = Biome::DOMINANT_ORDER[0];
        let mut max = self.get(best);
        for biome in Biome::DOMINANT_ORDER.into_iter().skip(1) {
            let value = self.get(biome);
            if value > max {
                best = biome;
                max = value;
            }
        }
        (best, max)
    }
}

#[cfg(test)]
pub fn weights(noise: &Perlin, x: f32, z: f32) -> BiomeWeights {
    weights_with(noise, x, z, None)
}

pub fn weights_with(noise: &Perlin, x: f32, z: f32, forced: Option<Biome>) -> BiomeWeights {
    sample(noise, x, z, forced).weights
}

#[derive(Clone, Copy, Debug)]
pub struct Climate {
    pub weights: BiomeWeights,
    pub temperature: f32,
    pub rainfall: f32,
    pub soil: f32,
    pub relief: f32,
    pub highland_core: f32,
}

fn uplift(noise: &Perlin, x: f32, z: f32) -> f32 {
    let fold = noise.get(x / UPLIFT_SCALE + 31.4, z / UPLIFT_SCALE - 17.2);
    // 大陆尺度的隆起将相邻褶皱连成高原，外围保留低地和独立的丘陵带。
    let continent = noise.get(x / 36000.0 + 4.0, z / 36000.0 - 7.0);
    let uplift = 0.38 * smoothstep(continent, 0.08, 0.46);
    uplift - fold
}

fn alpine_weight(lift: f32) -> f32 {
    1.0 - smoothstep(-lift, -0.24, 0.04)
}

fn coast(noise: &Perlin, x: f32, z: f32) -> f32 {
    noise.get(x / 1900.0 + 41.04, z / 1900.0 + 32.06)
}

pub fn ocean(noise: &Perlin, x: f32, z: f32) -> f32 {
    smoothstep(coast(noise, x, z), 0.18, 0.55)
}

pub fn plateau(weights: BiomeWeights) -> f32 {
    smoothstep(
        weights.get(Biome::Alpine) + weights.get(Biome::Volcanic),
        0.52,
        0.96,
    )
}

pub fn marine_exposure(noise: &Perlin, x: f32, z: f32, weights: BiomeWeights) -> f32 {
    // 海岸在完全淹没前就有海洋水汽输入，高原内部排除海洋。
    smoothstep(coast(noise, x, z), 0.17, 0.47) * (1.0 - plateau(weights))
}

fn precipitation(vapor: f32, elevation: f32, upwind: f32, barrier: f32) -> f32 {
    let rise = (elevation - upwind) / 100.0;
    let shadow = (barrier - elevation).max(0.0) / 100.0;
    (vapor + 0.26 * rise - 0.24 * shadow).clamp(0.0, 1.0)
}

pub fn sample(noise: &Perlin, x: f32, z: f32, forced: Option<Biome>) -> Climate {
    if let Some(biome) = forced {
        let soil = match biome {
            Biome::Desert | Biome::Badlands => 0.15,
            Biome::Steppe | Biome::Karst => 0.40,
            Biome::Forest | Biome::Marsh => 0.85,
            _ => 0.60,
        };
        return Climate {
            weights: BiomeWeights::single(biome),
            temperature: if biome == Biome::Alpine { 0.1 } else { 0.7 },
            rainfall: soil,
            soil,
            relief: 0.0,
            highland_core: if biome == Biome::Alpine { 1.0 } else { 0.0 },
        };
    }
    let wx = x + WARP_AMP * noise.get(x / WARP_SCALE + 13.7, z / WARP_SCALE - 21.4);
    let wz = z + WARP_AMP * noise.get(x / WARP_SCALE - 37.2, z / WARP_SCALE + 19.6);

    // Repeating equator-to-pole belts on an unbounded plane. Longitude shifts
    // the prevailing wind; a westward sample follows its local direction.
    let latitude = (z * (std::f32::consts::PI / 32768.0)).sin().abs();
    let longitude = x * (std::f32::consts::TAU / 65536.0);
    let drift = 0.35 * longitude.sin() + 0.2 * latitude;
    let lift = uplift(noise, wx, wz);
    let range = alpine_weight(lift);
    // 山脉权重饱和以后，只有向高原腹地继续隆起的部分能形成主峰。
    let highland_core = smoothstep(lift, 0.24, 0.48);
    let hills = noise.get(wx / 2350.0 + 17.3, wz / 2350.0 - 9.6);
    let relief = 17.0 * hills;
    let elevation = 114.0 + 101.0 * range + relief;
    let upwind = |distance: f32| {
        let u = wx - distance;
        let v = wz - distance * drift;
        114.0
            + 101.0 * alpine_weight(uplift(noise, u, v))
            + 17.0 * noise.get(u / 2350.0 + 17.3, v / 2350.0 - 9.6)
    };
    let near = upwind(1100.0);
    let barrier = near.max(upwind(3100.0));
    let marine = smoothstep(coast(noise, x - 900.0, z - 900.0 * drift), 0.02, 0.48);
    let temperature = (0.93 - 0.56 * latitude - 0.004 * (elevation - 110.0)).clamp(0.0, 1.0);
    let transport = noise.get(wx / MOISTURE_SCALE - 58.7, wz / MOISTURE_SCALE + 26.9);
    let vapor = 0.58 + 0.86 * transport + 0.16 * marine - 0.09 * latitude;
    let rainfall = precipitation(vapor, elevation, near, barrier);
    let soil = (rainfall - 0.15 * temperature - 0.06 * hills).clamp(0.0, 1.0);

    let province = noise.get(wx / PROVINCE_SCALE + 12.8, wz / PROVINCE_SCALE - 44.6);
    let volcanic = smoothstep(province, VOLCANIC_RAMP.0, VOLCANIC_RAMP.1);
    let free = 1.0 - volcanic;
    let alpine = free * range;
    let warm = (free - alpine).max(0.0);
    let arid = 1.0 - smoothstep(soil, DESERT_EDGE.0, DESERT_EDGE.1);
    let green = smoothstep(soil, GRASS_EDGE.0, GRASS_EDGE.1);
    let dry = warm * arid;
    let semi = warm * (1.0 - arid - green).max(0.0);
    let wet = warm * green;

    let rock = noise.get(wx / 1750.0 - 31.6, wz / 1750.0 + 64.8);
    let limestone = smoothstep(rock, 0.01, 0.32) * smoothstep(elevation, 110.0, 121.0);
    let karst = semi * limestone * (1.0 - smoothstep(soil, 0.35, 0.49));
    let badlands = dry * smoothstep(hills, 0.08, 0.38);
    let marsh = wet * smoothstep(soil, 0.60, 0.81) * (1.0 - smoothstep(hills, -0.36, -0.08));
    let forest = (wet - marsh) * smoothstep(soil, 0.53, 0.78);
    let weights = BiomeWeights::from_values([
        wet - marsh - forest,
        dry - badlands,
        karst,
        alpine,
        volcanic,
        semi - karst,
        forest,
        marsh,
        badlands,
    ]);
    Climate {
        weights,
        temperature,
        rainfall,
        soil,
        relief,
        highland_core,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rain_shadow_drains_the_leeward_side() {
        let windward = precipitation(0.5, 190.0, 110.0, 110.0);
        let plain = precipitation(0.5, 110.0, 110.0, 110.0);
        let leeward = precipitation(0.5, 110.0, 150.0, 190.0);
        assert!(windward > plain && plain > leeward);
    }

    #[test]
    fn desert_and_grassland_are_separated_by_dry_country() {
        let noise = Perlin::new(42);
        let mut longest = 0;
        let mut run = 0;
        for x in -3600..=-1840 {
            let c = sample(&noise, x as f32, -8192.0, None);
            if c.weights.dominant().0 == Biome::Steppe {
                run += 1;
                longest = longest.max(run);
            } else {
                run = 0;
            }
        }
        assert_eq!(
            weights(&noise, -3600.0, -8192.0).dominant().0,
            Biome::Desert
        );
        assert_eq!(
            weights(&noise, -1840.0, -8192.0).dominant().0,
            Biome::Plains
        );
        assert!(longest > 800, "steppe width {longest}");
    }

    #[test]
    fn weights_are_finite_normalized_across_large_windows() {
        for seed in [42, 999, 20261208] {
            let noise = Perlin::new(seed);
            for z in (-12288..12288).step_by(64) {
                for x in (-12288..12288).step_by(64) {
                    let c = sample(&noise, x as f32, z as f32, None);
                    let w = c.weights;
                    assert!(w.get(Biome::Karst) == 0.0 || c.soil < 0.49);
                    assert!(w.get(Biome::Desert) == 0.0 || w.get(Biome::Plains) == 0.0);
                    assert!((w.sum() - 1.0).abs() < 1e-5, "{w:?}");
                    for biome in Biome::ALL {
                        let value = w.get(biome);
                        assert!(
                            value.is_finite() && (0.0..=1.0).contains(&value),
                            "{biome:?} {value}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn weights_are_deterministic_and_support_negative_coordinates() {
        let noise = Perlin::new(42);
        for (x, z) in [
            (0.0, 0.0),
            (-1.0, -1.0),
            (-16384.0, 12288.0),
            (512.5, -768.25),
        ] {
            let first = weights(&noise, x, z);
            let again = weights(&noise, x, z);
            assert_eq!(first.values, again.values);
            assert_eq!(first.dominant().0, again.dominant().0);
        }
    }

    #[test]
    fn dominant_tie_priority_is_stable() {
        let tied = BiomeWeights::from_values([0.25, 0.25, 0.25, 0.25, 0.0, 0.0, 0.0, 0.0, 0.0]);
        assert_eq!(tied.dominant().0, Biome::Alpine);
        let all = BiomeWeights::from_values([0.1; BIOME_COUNT]);
        assert_eq!(all.dominant().0, Biome::Volcanic);
        let warm_dry = BiomeWeights::from_values([0.0, 0.25, 0.25, 0.0, 0.0, 0.25, 0.0, 0.0, 0.0]);
        assert_eq!(warm_dry.dominant().0, Biome::Desert);
    }

    #[test]
    fn forced_biome_returns_only_that_weather_weight() {
        let noise = Perlin::new(42);
        for biome in Biome::ALL {
            let weights = weights_with(&noise, 123.0, -456.0, Some(biome));
            assert_eq!(weights.dominant().0, biome);
            assert!((weights.sum() - 1.0).abs() < 1e-6);
            for other in Biome::ALL {
                assert_eq!(weights.get(other), if other == biome { 1.0 } else { 0.0 });
            }
        }
        for name in Biome::ALL {
            assert_eq!(Biome::named(name.name()), Some(name));
        }
        assert_eq!(Biome::named("unknown"), None);
    }

    fn weighted_diameter_percentiles(mut areas: Vec<usize>, cell_area: f64) -> [f64; 3] {
        areas.sort_unstable();
        let total: f64 = areas.iter().map(|&a| a as f64 * cell_area).sum();
        if total <= 0.0 {
            return [0.0; 3];
        }
        let percentile = |fraction: f64| {
            let mut cumulative = 0.0;
            for &area in &areas {
                let value = area as f64 * cell_area;
                cumulative += value;
                if cumulative >= total * fraction {
                    return 2.0 * (value / std::f64::consts::PI).sqrt() / 1000.0;
                }
            }
            0.0
        };
        [percentile(0.25), percentile(0.5), percentile(0.9)]
    }

    #[test]
    #[ignore = "climate distribution report"]
    fn climate_distribution_report() {
        let extent = 49152;
        let step = 64;
        let size = (2 * extent / step) as usize;
        for seed in [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 42, 999, 20261208] {
            let noise = Perlin::new(seed);
            let mut grid = vec![0u8; size * size];
            for iz in 0..size {
                for ix in 0..size {
                    let x = -extent + ix as i32 * step;
                    let z = -extent + iz as i32 * step;
                    grid[iz * size + ix] =
                        weights(&noise, x as f32, z as f32).dominant().0.index() as u8;
                }
            }
            let mut visited = vec![false; size * size];
            let mut components: [Vec<usize>; BIOME_COUNT] = std::array::from_fn(|_| Vec::new());
            let mut shares = [0usize; BIOME_COUNT];
            for start in 0..size * size {
                if visited[start] {
                    continue;
                }
                let biome = grid[start] as usize;
                visited[start] = true;
                let mut stack = vec![start];
                let mut area = 0usize;
                let mut touches_border = false;
                while let Some(cell) = stack.pop() {
                    area += 1;
                    let (ix, iz) = (cell % size, cell / size);
                    touches_border |= ix == 0 || ix + 1 == size || iz == 0 || iz + 1 == size;
                    let mut push = |nx: i32, nz: i32| {
                        if !(0..size as i32).contains(&nx) || !(0..size as i32).contains(&nz) {
                            return;
                        }
                        let next = nz as usize * size + nx as usize;
                        if !visited[next] && grid[next] as usize == biome {
                            visited[next] = true;
                            stack.push(next);
                        }
                    };
                    push(ix as i32 - 1, iz as i32);
                    push(ix as i32 + 1, iz as i32);
                    push(ix as i32, iz as i32 - 1);
                    push(ix as i32, iz as i32 + 1);
                }
                shares[biome] += area;
                if !touches_border {
                    components[biome].push(area);
                }
            }
            let cell_area = (step * step) as f64;
            let mut runs = Vec::new();
            let mut push_runs = |line: Vec<u8>| {
                let mut start = 0;
                while start < line.len() {
                    let mut end = start + 1;
                    while end < line.len() && line[end] == line[start] {
                        end += 1;
                    }
                    if start > 0 && end < line.len() {
                        runs.push((end - start) * step as usize);
                    }
                    start = end;
                }
            };
            for iz in 0..size {
                push_runs((0..size).map(|ix| grid[iz * size + ix]).collect());
            }
            for ix in 0..size {
                push_runs((0..size).map(|iz| grid[iz * size + ix]).collect());
            }
            runs.sort_unstable();
            let run_percentile = |p: usize| runs[runs.len() * p / 100] as f64 / 1000.0;
            println!(
                "seed {seed} runs P25/P50/P90 = {:.1}/{:.1}/{:.1} km",
                run_percentile(25),
                run_percentile(50),
                run_percentile(90)
            );
            for biome in Biome::ALL {
                let areas = std::mem::take(&mut components[biome.index()]);
                let complete_area: usize = areas.iter().sum();
                let diameter = weighted_diameter_percentiles(areas.clone(), cell_area);
                let fragments: usize = areas
                    .iter()
                    .copied()
                    .filter(|&a| (a as f64 * cell_area) < 512.0 * 512.0)
                    .sum();
                let p50_diameter = diameter[1];
                println!(
                    "  {:8} share={:.1}% complete={} complete_share={:.1}% D25/50/90={:.1}/{:.1}/{:.1}km frag={:.1}%",
                    biome.name(),
                    100.0 * shares[biome.index()] as f64 / (size * size) as f64,
                    areas.len(),
                    100.0 * complete_area as f64 / (size * size) as f64,
                    diameter[0],
                    diameter[1],
                    diameter[2],
                    100.0 * fragments as f64 / complete_area.max(1) as f64,
                );
                let _ = p50_diameter;
            }
        }
    }
}
