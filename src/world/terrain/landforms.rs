//! 地貌参数表：气候噪声 → 地表高度与洞穴许可。
//!
//! 结构对齐 Minecraft 1.18+ 的 noise router：几条 2D 气候噪声各自负责一件事，
//! 用 [`super::density`] 的曲线原语生成基础剖面，再按区域塑造丘陵与山系。
//!
//! | 噪声 | 作用 | 对应 MC |
//! | --- | --- | --- |
//! | `continents` | 平原 115 / 高原 209 两个基准平台 | `offset` 样条 |
//! | `erosion` | 起伏闸门，低侵蚀才抬成山带 | `factor` 样条 |
//! | `ridges` | 山带内部的脊线形状 | `jaggedness` |
//! | `valleys` | 谷线距离，切出宽谷与窄峡谷 | 河道侵蚀 |
//! | `detail` | fBm 细节，避免控制点之间过于光滑 | `base_3d_noise` |
//!

use super::density::{Climate, curve, smoothstep};
use crate::world::noise::Perlin;

// ---- 噪声尺度与相位 ----
// 相位一律用非整数：梯度噪声在整数格点上恒为 0，正频率落在格点上会刷出网格（见 noise.rs）。
const CONTINENTS_SCALE: f32 = 450.0;
const CONTINENTS_PHASE: (f32, f32) = (21.3, -13.7);
const EROSION_SCALE: f32 = 310.0;
const EROSION_PHASE: (f32, f32) = (-42.5, 31.2);
const RIDGES_SCALE: f32 = 200.0;
const RIDGES_PHASE: (f32, f32) = (4.8, 60.3);
const VALLEYS_SCALE: f32 = 480.0;
const VALLEYS_PHASE: (f32, f32) = (-9.7, -36.1);
const DETAIL_SCALE: f32 = 110.0;
const DETAIL_OCTAVES: u32 = 3;
const DETAIL_LACUNARITY: f32 = 2.0;

// ---- 平台高度 ----
const PLAINS_HEIGHT: f32 = 115.0;
const PLATEAU_LIFT: f32 = 94.0;
const DETAIL_LIFT: f32 = 9.0;
/// 大陆性噪声里「平原 → 高原」的过渡区间。
const PLATEAU_RAMP: (f32, f32) = (-0.12, 0.26);

// ---- 山带 ----
/// 侵蚀噪声的过渡区间：低于起点完全平坦，越过终点达到满幅山带。
const RANGE_RAMP: (f32, f32) = (-0.12, 0.64);
const RANGE_LIFT: f32 = 26.0;
const RIDGE_HEIGHT: f32 = 132.0;
const RANGE_DETAIL: f32 = 15.0;
/// `|ridge|` 超过这个值山脊就衰减到 0，用来把脊线收窄。
const RIDGE_CREST: f32 = 0.63;

// ---- 谷地 ----
const VALLEY_FLOOR: f32 = 76.0;
const VALLEY_FLOOR_LIFT: f32 = 50.0;
const VALLEY_DETAIL: f32 = 4.0;
/// 谷线距离小于这个值时谷壁权重为 0，露出河床。
const VALLEY_INNER: f32 = 0.035;
/// 谷壁外沿的基准值；高原上收窄，山体越高越宽（保证粗采样也能分辨两岸）。
const VALLEY_EDGE: f32 = 0.46;
const VALLEY_NARROWING: f32 = 0.16;
const VALLEY_SLOPE: f32 = 1.0 / 400.0;
/// 河床下切：谷线附近为 1，离开 `CHANNEL_RAMP` 终点后为 0。
const CHANNEL_RAMP: (f32, f32) = (0.015, 0.18);
const VALLEY_CUT: f32 = 38.0;

// ---- 洞穴许可 ----
/// 只允许高原内部和已被切开的谷底长洞穴，山带与开阔平原不长。
const CAVE_RANGE_LIMIT: f32 = 0.1;
const CAVE_PLATEAU_MIN: f32 = 0.85;
const CAVE_WALL_MAX: f32 = 0.22;

// ---- 控制点表 ----

/// 平原 → 高原的缓动：0 = 平原，1 = 高原。
static PLATEAU_CURVE: &[(f32, f32)] = &[(PLATEAU_RAMP.0, 0.0), (PLATEAU_RAMP.1, 1.0)];

/// 脊线形状：脊心 1，离脊线 `RIDGE_CREST` 之后为 0。
static CREST_CURVE: &[(f32, f32)] = &[(0.0, 1.0), (RIDGE_CREST, 0.0)];

/// 河床下切权重：谷心 1，离开 [`CHANNEL_RAMP`] 终点后 0。
static CHANNEL_CURVE: &[(f32, f32)] = &[(CHANNEL_RAMP.0, 1.0), (CHANNEL_RAMP.1, 0.0)];

pub(super) struct Relief {
    pub height: f32,
    pub caves_allowed: bool,
}

pub(super) fn sample(noise: &Perlin, persistence: f32, x: f32, z: f32) -> Relief {
    let climate = climate(noise, persistence, x, z);
    let range = smoothstep(climate.erosion, RANGE_RAMP.0, RANGE_RAMP.1);
    let variation = if range > CAVE_RANGE_LIMIT {
        mountain_variation(noise, x, z, climate, range)
    } else {
        0.0
    };
    profile(climate, variation)
}

/// 山地的区域变化，在主谷侵蚀前混入山体。相邻区域共享连续的低频权重。
fn mountain_variation(noise: &Perlin, x: f32, z: f32, climate: Climate, range: f32) -> f32 {
    let region = noise.get(x / 870.0 + 17.6, z / 870.0 - 23.2);
    let alpine = smoothstep(region, -0.32, 0.32);
    // 沿两个方向偏移采样位置，避免次级山脊沿噪声格点排列。
    let u = x + 49.0 * climate.detail;
    let v = z + 63.0 * noise.get(x / 168.0 - 9.4, z / 168.0 + 71.6);
    let hills = noise.get(u / 137.0 + 8.1, v / 137.0 - 33.7);
    let crest = curve(CREST_CURVE, climate.ridges.abs());
    let rolling = 24.0 + 44.0 * hills - 80.0 * crest;

    // 两组不同走向的山脊相交，主脊附近的支脊更高。沟谷沿坡向主谷逐渐加深。
    let spine = (1.0 - (climate.ridges + 0.24 * hills).abs()).max(0.0);
    let spur = noise.get((u + v) / 118.0 + 12.3, (u - v) / 176.0 - 4.7);
    let ribs = (1.0 - spur.abs()).powi(3);
    let gully = 1.0 - smoothstep(hills.abs(), 0.0, 0.24);
    let cut = 48.0 * gully * (1.0 - smoothstep(climate.valleys.abs(), 0.26, 0.75));
    let peaks = 91.0 * spine.powi(3) + 62.0 * ribs * spine - 48.0 * crest - cut;
    smoothstep(range, CAVE_RANGE_LIMIT, 0.55) * (rolling + alpine * (peaks - rolling))
}

fn profile(climate: Climate, variation: f32) -> Relief {
    let detail = climate.detail;

    // 平台基准高度：两个平台加上细节起伏。
    let plateau = curve(PLATEAU_CURVE, climate.continents);
    let base = PLAINS_HEIGHT + PLATEAU_LIFT * plateau + DETAIL_LIFT * detail;

    // 山带：脊线形状决定满幅起伏，侵蚀噪声决定抬多少。
    let crest = curve(CREST_CURVE, climate.ridges.abs());
    let range_inner = RANGE_LIFT + RIDGE_HEIGHT * crest + RANGE_DETAIL * detail;
    let range = smoothstep(climate.erosion, RANGE_RAMP.0, RANGE_RAMP.1);
    let relief = range * range_inner;
    // 支脊改变谷肩高度，主谷宽度仅由大尺度山带决定。
    let uncut = base + relief + range * variation;

    // 谷地：谷壁权重在河床与原始地形之间插值，高原再沿谷线额外下切。
    let valleys = climate.valleys.abs();
    let wall_high = VALLEY_EDGE - VALLEY_NARROWING * plateau + VALLEY_SLOPE * relief;
    let wall = smoothstep(valleys, VALLEY_INNER, wall_high);
    let floor = VALLEY_FLOOR + VALLEY_FLOOR_LIFT * plateau + VALLEY_DETAIL * detail;
    let incision = VALLEY_CUT * plateau * curve(CHANNEL_CURVE, valleys);
    let height = floor + wall * (uncut - floor) - incision;

    // 只有高原内部和已被切开的谷底，开阔平原与山带都不长洞穴。
    Relief {
        height,
        caves_allowed: range < CAVE_RANGE_LIMIT
            && (plateau > CAVE_PLATEAU_MIN || wall < CAVE_WALL_MAX),
    }
}

/// 一列只采样一次气候噪声，之后整段塑形都在这些值上算。
fn climate(noise: &Perlin, persistence: f32, x: f32, z: f32) -> Climate {
    let at = |scale: f32, (phase_x, phase_z): (f32, f32)| {
        noise.get(x / scale + phase_x, z / scale + phase_z)
    };
    Climate {
        continents: at(CONTINENTS_SCALE, CONTINENTS_PHASE),
        erosion: at(EROSION_SCALE, EROSION_PHASE),
        ridges: at(RIDGES_SCALE, RIDGES_PHASE),
        valleys: at(VALLEYS_SCALE, VALLEYS_PHASE),
        detail: noise.fbm(
            x / DETAIL_SCALE,
            z / DETAIL_SCALE,
            DETAIL_OCTAVES,
            DETAIL_LACUNARITY,
            persistence,
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 重构前实现（逐点平滑 + 手写阈值）在种子 42 下的采样值。
    ///
    /// 阶段 0/1 只是把这些公式改写成「参数表 + 曲线原语」，行为必须保持一致，
    /// 这张表就是那次改写的回归锁。
    const BEFORE: [(f32, f32, f32, u8); 24] = [
        (-1196.3, -1205.1, 124.76048, 0),
        (725.9, -1205.1, 132.98009, 0),
        (176.7, -1067.8, 86.21667, 0),
        (-372.5, -930.5, 95.42191, 0),
        (-921.7, -793.2, 76.14619, 1),
        (1000.5, -793.2, 96.78599, 1),
        (451.3, -655.9, 115.10047, 0),
        (-97.9, -518.6, 110.17323, 0),
        (-647.1, -381.3, 77.18089, 0),
        (-1196.3, -244.0, 108.14668, 0),
        (725.9, -244.0, 249.79298, 0),
        (176.7, -106.7, 86.15798, 0),
        (-372.5, 30.6, 76.74445, 0),
        (-921.7, 167.9, 112.79121, 0),
        (1000.5, 167.9, 128.76376, 0),
        (451.3, 305.2, 239.34746, 0),
        (-97.9, 442.5, 124.60617, 0),
        (-647.1, 579.8, 151.26904, 0),
        (-1196.3, 717.1, 96.55605, 0),
        (725.9, 717.1, 116.17966, 0),
        (176.7, 854.4, 103.11846, 0),
        (-372.5, 991.7, 76.68802, 1),
        (-921.7, 1129.0, 172.05418, 1),
        (1000.5, 1129.0, 79.16167, 0),
    ];

    #[test]
    fn curve_rewrite_matches_previous_implementation() {
        let noise = Perlin::new(42);
        for (x, z, height, caves) in BEFORE {
            let relief = profile(climate(&noise, 0.5, x, z), 0.0);
            assert!(
                (relief.height - height).abs() < 2e-3,
                "({x}, {z}) 高度 {} 与旧实现的 {height} 不一致",
                relief.height
            );
            assert_eq!(
                relief.caves_allowed,
                caves == 1,
                "({x}, {z}) 洞穴许可不一致"
            );
        }
    }

    #[test]
    fn regional_relief_lowers_hills_and_raises_peaks_away_from_caves() {
        let noise = Perlin::new(42);
        let mut lowered = 0;
        let mut raised = 0;
        for z in (-2048..2048).step_by(32) {
            for x in (-2048..2048).step_by(32) {
                let (x, z) = (x as f32, z as f32);
                let base = profile(climate(&noise, 0.5, x, z), 0.0);
                let actual = sample(&noise, 0.5, x, z);
                assert_eq!(base.caves_allowed, actual.caves_allowed);
                if base.caves_allowed {
                    assert_eq!(base.height, actual.height);
                }
                assert!((1.0..500.0).contains(&actual.height));
                lowered += usize::from(actual.height < base.height - 20.0);
                raised += usize::from(actual.height > base.height + 20.0);
            }
        }
        assert!(lowered > 50 && raised > 50, "{lowered} lowered, {raised} raised");
    }

    #[test]
    fn landscape_contains_flat_uplands_lowlands_peaks_and_cut_valleys() {
        let noise = Perlin::new(42);
        let h = |x, z| sample(&noise, 0.5, x, z).height;
        let mut found = [false; 5];
        for z in (-1024..1024).step_by(8) {
            for x in (-1024..1024).step_by(8) {
                let (x, z) = (x as f32, z as f32);
                let y = h(x, z);
                let flat = [(16., 0.), (-16., 0.), (0., 16.), (0., -16.)]
                    .iter()
                    .all(|&(dx, dz)| (h(x + dx, z + dz) - y).abs() < 4.0);
                found[0] |= flat && (108.0..125.0).contains(&y);
                found[1] |= flat && (200.0..220.0).contains(&y);
                found[2] |= y > 300.0 && h(x - 64.0, z).max(h(x + 64.0, z)) < y - 25.0;
                for (dx, dz) in [(1., 0.), (0., 1.)] {
                    let rim = |r: f32| h(x + dx * r, z + dz * r).min(h(x - dx * r, z - dz * r)) - y;
                    found[3] |= y < 95.0 && flat && rim(96.) > 16.0;
                    found[4] |= rim(40.) > 48.0;
                }
            }
        }
        assert_eq!(found, [true; 5]);
    }
}
