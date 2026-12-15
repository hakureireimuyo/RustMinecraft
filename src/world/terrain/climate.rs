//! 大尺度气候场与群系权重。
//!
//! 所有场都是 `(x, z)` 的纯函数：先做固定幅度的 domain warp，再用约 9–15 km
//! 尺度的低频噪声划分温度、湿度和火山省。五个群系权重非负、和为 1，边界由
//! smoothstep 形成约 1–2 km 宽的连续过渡带。

use super::density::smoothstep;
use crate::world::noise::Perlin;

const WARP_SCALE: f32 = 3400.0;
const WARP_AMP: f32 = 900.0;
const TEMPERATURE_SCALE: f32 = 11500.0;
const MOISTURE_SCALE: f32 = 9000.0;
const PROVINCE_SCALE: f32 = 15000.0;

const VOLCANIC_RAMP: (f32, f32) = (0.24, 0.38);
const COLD_RAMP: (f32, f32) = (-0.18, -0.02);
const DRY_RAMP: (f32, f32) = (-0.18, -0.04);
const WET_RAMP: (f32, f32) = (0.10, 0.26);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Biome {
    Plains,
    Desert,
    Karst,
    Alpine,
    Volcanic,
}

impl Biome {
    pub(super) const ALL: [Self; 5] = [
        Self::Plains,
        Self::Desert,
        Self::Karst,
        Self::Alpine,
        Self::Volcanic,
    ];

    pub(super) fn index(self) -> usize {
        self as usize
    }

    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Plains => "plains",
            Self::Desert => "desert",
            Self::Karst => "karst",
            Self::Alpine => "alpine",
            Self::Volcanic => "volcanic",
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct BiomeWeights {
    values: [f32; 5],
}

impl BiomeWeights {
    fn new(plains: f32, desert: f32, karst: f32, alpine: f32, volcanic: f32) -> Self {
        Self {
            values: [plains, desert, karst, alpine, volcanic],
        }
    }

    pub(super) fn get(self, biome: Biome) -> f32 {
        self.values[biome.index()]
    }

    pub(super) fn sum(self) -> f32 {
        self.values.iter().sum()
    }

    /// 相等时按火山、高寒、荒漠、喀斯特、平原的顺序取优先级最高的。
    pub(super) fn dominant(self) -> (Biome, f32) {
        let mut best = Biome::Volcanic;
        let mut max = self.get(best);
        for biome in [Biome::Alpine, Biome::Desert, Biome::Karst, Biome::Plains] {
            let value = self.get(biome);
            if value > max {
                best = biome;
                max = value;
            }
        }
        (best, max)
    }
}

pub(super) fn weights(noise: &Perlin, x: f32, z: f32) -> BiomeWeights {
    let wx = x + WARP_AMP * noise.get(x / WARP_SCALE + 13.7, z / WARP_SCALE - 21.4);
    let wz = z + WARP_AMP * noise.get(x / WARP_SCALE - 37.2, z / WARP_SCALE + 19.6);
    let temperature = noise.get(wx / TEMPERATURE_SCALE + 31.4, wz / TEMPERATURE_SCALE - 17.2);
    let moisture = noise.get(wx / MOISTURE_SCALE - 58.7, wz / MOISTURE_SCALE + 26.9);
    let province = noise.get(wx / PROVINCE_SCALE + 12.8, wz / PROVINCE_SCALE - 44.6);

    let volcanic = smoothstep(province, VOLCANIC_RAMP.0, VOLCANIC_RAMP.1);
    let free = 1.0 - volcanic;
    let cold = 1.0 - smoothstep(temperature, COLD_RAMP.0, COLD_RAMP.1);
    let alpine = free * cold;
    let warm = (free - alpine).max(0.0);
    let dry = 1.0 - smoothstep(moisture, DRY_RAMP.0, DRY_RAMP.1);
    let wet = smoothstep(moisture, WET_RAMP.0, WET_RAMP.1);
    let desert = warm * dry;
    let karst = warm * wet;
    let plains = (warm - desert - karst).max(0.0);
    BiomeWeights::new(plains, desert, karst, alpine, volcanic)
}

/// 主导子地貌特征是否启用：严格从主导权重 0.5 起步。
pub(super) fn feature_activation(weight: f32) -> f32 {
    smoothstep(weight, 0.5, 0.85)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weights_are_finite_normalized_across_large_windows() {
        for seed in [42, 999, 20261208] {
            let noise = Perlin::new(seed);
            for z in (-12288..12288).step_by(64) {
                for x in (-12288..12288).step_by(64) {
                    let w = weights(&noise, x as f32, z as f32);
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
        for (x, z) in [(0.0, 0.0), (-1.0, -1.0), (-16384.0, 12288.0), (512.5, -768.25)] {
            let first = weights(&noise, x, z);
            let again = weights(&noise, x, z);
            assert_eq!(first.values, again.values);
            assert_eq!(first.dominant().0, again.dominant().0);
        }
    }

    #[test]
    fn dominant_tie_priority_is_stable() {
        let tied = BiomeWeights::new(0.25, 0.25, 0.25, 0.25, 0.0);
        assert_eq!(tied.dominant().0, Biome::Alpine);
        let all = BiomeWeights::new(0.2, 0.2, 0.2, 0.2, 0.2);
        assert_eq!(all.dominant().0, Biome::Volcanic);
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
                    grid[iz * size + ix] = weights(&noise, x as f32, z as f32)
                        .dominant()
                        .0
                        .index() as u8;
                }
            }
            let mut visited = vec![false; size * size];
            let mut components: [Vec<usize>; 5] = std::array::from_fn(|_| Vec::new());
            let mut shares = [0usize; 5];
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
            println!("seed {seed} runs P25/P50/P90 = {:.1}/{:.1}/{:.1} km", run_percentile(25), run_percentile(50), run_percentile(90));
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

    #[test]
    fn features_are_strictly_disabled_outside_the_dominant_region() {
        assert_eq!(feature_activation(0.0), 0.0);
        assert_eq!(feature_activation(0.49), 0.0);
        assert_eq!(feature_activation(0.5), 0.0);
        assert!(feature_activation(0.6) > 0.0);
        assert!(feature_activation(0.85) == 1.0);
    }
}
