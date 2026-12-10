//! 三维密度扰动：在高度场附近叠加低频 3D 噪声，让地表出现悬崖、悬垂与岩洞。
//!
//! 密度写成「表面位移」的形式，与 MC 的 `sloped_cheese` 同构但只用一项：
//!
//! ```text
//! 方块 (x, y, z) 为实心  ⇔  height(x, z) + wobble(x, y, z) > y
//! ```
//!
//! 想折出悬垂，等值面必须在竖直方向多值，也就是 `|dWobble/dy| > 1`。
//! 所以噪声的竖直波长必须明显小于位移幅度：这里位移约 ±14 方块、竖直尺度 12 方块。
//! 水平尺度取得大得多（80 方块），悬崖和拱洞才是连贯的形体而不是噪点。
//!
//! # 为什么按粗网格采样
//!
//! 与 MC 的 `upscale` 一致：密度不在每个体素上直接算噪声，而是按世界对齐的网格
//! 采样再做三线性插值，一个区块只需要几百次噪声。
//!
//! 竖直间距比 MC 的 8 更细（取 4）是有意的：格子内部扰动只能线性变化，
//! 格子越高，悬垂越容易被插值抹平。
//!
//! 网格对齐世界坐标，相邻区块在共享边界上得到同一批值，接缝处不会错位。
//! 远处 LOD 仍然走纯高度场，粗采样区域不会补出悬垂——见 README 的 LOD 说明。

use std::ops::Range;
use std::sync::OnceLock;

use crate::world::coords::{CHUNK_SIZE_X, CHUNK_SIZE_Y, CHUNK_SIZE_Z};
use crate::world::noise::Perlin;

/// 采样网格间距（方块）。
///
/// 竖直方向比 MC 的 8 更细是有意的：格子内部扰动只能线性变化，格子越高悬垂越容易被抹平。
/// 水平方向取 8 仍然远小于 80 的特征尺度，插值误差看不出来，却能省下大量采样。
const CELL_X: usize = 8;
const CELL_Y: usize = 4;
const CELL_Z: usize = 8;
const GRID_X: usize = CHUNK_SIZE_X / CELL_X + 1;
const GRID_Y: usize = CHUNK_SIZE_Y / CELL_Y + 1;
const GRID_Z: usize = CHUNK_SIZE_Z / CELL_Z + 1;

/// 地表位移的幅度系数（方块）。3D 梯度噪声的实际取值约为 ±0.55，所以真实位移约 ±14。
const AMPLITUDE: f32 = 26.0;

/// 位移的硬上限（方块），保证扫描带宽一定能覆盖所有折返高度。
const MAX_DISPLACEMENT: f32 = 16.0;

/// 扰动可能影响到的竖直范围：之外必然实心（下方）或必然空气（上方）。
///
/// 必须大于 [`MAX_DISPLACEMENT`]。`solid_ranges` 只扫描这个带宽，带外直接按结论生成区间。
pub(super) const BAND: usize = 18;

/// 水平特征尺度大一些，保证形体连贯。
const HORIZONTAL_SCALE: f32 = 80.0;
/// 竖直特征尺度要小到让 `|dWobble/dy|` 超过 1，否则只能得到起伏而折不出悬垂。
const VERTICAL_SCALE: f32 = 12.0;

type Layer = [[f32; GRID_X]; GRID_Z];

static ENABLED: OnceLock<bool> = OnceLock::new();

/// `MC_WOBBLE=0` 关掉 3D 扰动，退回纯高度场，用于对比改前改后的地貌。
pub(super) fn enabled() -> bool {
    *ENABLED.get_or_init(|| std::env::var("MC_WOBBLE").map_or(true, |value| value != "0"))
}

pub(super) struct Volume<'a> {
    noise: &'a Perlin,
    /// 区块原点，网格按它对齐世界坐标。
    origin: (i32, i32),
    /// 按 y 层惰性生成：一个区块的扫描带只跨十来层。
    ///
    /// 用 `Option` 槽而不是马上填满：为一棵树临时建一个 Volume 时不需要任何初始化开销。
    layers: Vec<Option<Layer>>,
}

impl<'a> Volume<'a> {
    pub(super) fn new(noise: &'a Perlin, ox: i32, oz: i32) -> Self {
        Self {
            noise,
            origin: (ox, oz),
            layers: vec![None; GRID_Y],
        }
    }

    pub(super) fn origin(&self) -> (i32, i32) {
        self.origin
    }

    /// 扫描 `lo..hi`，把密度为正（实心）的连续区间追加到 `out`。
    ///
    /// 调用方给 `height ± BAND` 的范围即可：带底必然实心、带顶必然空气。
    pub(super) fn solid_ranges(
        &mut self,
        x: usize,
        z: usize,
        surface: f32,
        lo: usize,
        hi: usize,
        out: &mut Vec<Range<usize>>,
    ) {
        out.clear();
        let mut start = None;
        let mut y = lo;
        let mut low = self.bilinear(x, z, lo / CELL_Y);
        while y < hi {
            let level = y / CELL_Y;
            let cell_end = ((level + 1) * CELL_Y).min(hi);
            let high = self.bilinear(x, z, level + 1);
            for yy in y..cell_end {
                let t = (yy % CELL_Y) as f32 / CELL_Y as f32;
                let solid = surface + low + (high - low) * t > yy as f32;
                match (solid, start) {
                    (true, None) => start = Some(yy),
                    (false, Some(begin)) => {
                        out.push(begin..yy);
                        start = None;
                    }
                    _ => {}
                }
            }
            low = high;
            y = cell_end;
        }
        if let Some(begin) = start {
            out.push(begin..hi);
        }
    }

    /// 该列最高实心方块之上的高度，用于把树栽在真正的表面上。
    pub(super) fn top_solid(
        &mut self,
        x: usize,
        z: usize,
        surface: f32,
        lo: usize,
        hi: usize,
    ) -> Option<usize> {
        // 自下而上按格子扫，和 `solid_ranges` 一样每个格子只算一次插值。
        let mut low = self.bilinear(x, z, lo / CELL_Y);
        let mut y = lo;
        let mut top = None;
        while y < hi {
            let level = y / CELL_Y;
            let cell_end = ((level + 1) * CELL_Y).min(hi);
            let high = self.bilinear(x, z, level + 1);
            for yy in y..cell_end {
                let t = (yy % CELL_Y) as f32 / CELL_Y as f32;
                if surface + low + (high - low) * t > yy as f32 {
                    top = Some(yy + 1);
                }
            }
            low = high;
            y = cell_end;
        }
        top
    }

    fn bilinear(&mut self, x: usize, z: usize, level: usize) -> f32 {
        let (gx, gz) = (x / CELL_X, z / CELL_Z);
        let (tx, tz) = (
            (x % CELL_X) as f32 / CELL_X as f32,
            (z % CELL_Z) as f32 / CELL_Z as f32,
        );
        let (nx, nz) = ((gx + 1).min(GRID_X - 1), (gz + 1).min(GRID_Z - 1));
        let layer = self.layer(level);
        let near_row = layer[gz];
        let far_row = layer[nz];
        let near = near_row[gx] + (near_row[nx] - near_row[gx]) * tx;
        let far = far_row[gx] + (far_row[nx] - far_row[gx]) * tx;
        near + (far - near) * tz
    }

    fn layer(&mut self, level: usize) -> &Layer {
        let level = level.min(GRID_Y - 1);
        let noise = self.noise;
        let (ox, oz) = self.origin;
        self.layers[level].get_or_insert_with(|| {
            let y = (level * CELL_Y) as f32;
            std::array::from_fn(|z| {
                std::array::from_fn(|x| {
                    let wx = (ox + (x * CELL_X) as i32) as f32;
                    let wz = (oz + (z * CELL_Z) as i32) as f32;
                    displacement(noise, wx, y, wz)
                })
            })
        })
    }
}

/// 两个八度的 3D 噪声，归一化并截断到 ±[`MAX_DISPLACEMENT`]。
fn displacement(noise: &Perlin, x: f32, y: f32, z: f32) -> f32 {
    let (sx, sy, sz) = (
        x / HORIZONTAL_SCALE,
        y / VERTICAL_SCALE,
        z / HORIZONTAL_SCALE,
    );
    // 每层加不同的相位偏移，避免两个八度在格点上重合出条纹（同 noise.rs 的 fbm）。
    let base = noise.get3(sx + 11.3, sy - 21.8, sz + 38.4);
    let detail = noise.get3(sx * 2.0 - 47.1, sy * 2.0 + 63.7, sz * 2.0 - 14.2);
    ((base + 0.5 * detail) / 1.5 * AMPLITUDE).clamp(-MAX_DISPLACEMENT, MAX_DISPLACEMENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SURFACE: f32 = 120.0;

    #[test]
    fn displacement_stays_within_the_band() {
        let noise = Perlin::new(7);
        for i in 0..2000 {
            let x = (i as f32 * 3.7) - 1200.0;
            let y = (i as f32 * 13.1) % 500.0;
            let z = (i as f32 * 9.3) - 900.0;
            let value = displacement(&noise, x, y, z);
            assert!(value.abs() <= MAX_DISPLACEMENT, "{value}");
        }
    }

    /// 相邻区块在共享边界上必须算出同一批网格值，否则接缝会错位。
    #[test]
    fn grid_agrees_at_negative_chunk_border() {
        let noise = Perlin::new(19);
        let mut left = Volume::new(&noise, -16, -32);
        let mut right = Volume::new(&noise, 0, -32);
        for level in [0, 7, 26, 45, 64] {
            for z in 0..CHUNK_SIZE_Z {
                assert_eq!(
                    left.bilinear(CHUNK_SIZE_X, z, level),
                    right.bilinear(0, z, level)
                );
            }
        }
    }

    /// 悬垂：同一列里会有两段实心，中间夹空气。
    #[test]
    fn terrain_folds_into_overhangs() {
        let noise = Perlin::new(42);
        let (mut overhangs, mut columns) = (0, 0);
        for chunk_z in -8..8 {
            for chunk_x in -8..8 {
                let (ox, oz) = (chunk_x * 16, chunk_z * 16);
                let mut volume = Volume::new(&noise, ox, oz);
                let mut ranges = Vec::new();
                let lo = (SURFACE as usize).saturating_sub(BAND);
                let hi = (SURFACE as usize) + BAND;
                for z in 0..CHUNK_SIZE_Z {
                    for x in 0..CHUNK_SIZE_X {
                        volume.solid_ranges(x, z, SURFACE, lo, hi, &mut ranges);
                        columns += 1;
                        overhangs += usize::from(ranges.len() > 1);
                    }
                }
            }
        }
        assert!(
            overhangs > columns / 100,
            "16x16 区块里只有 {overhangs}/{columns} 列出现悬垂"
        );
    }

    /// 扫描带之外是隐式结论：带底必然实心、带顶必然空气。
    #[test]
    fn ranges_stay_ordered_inside_the_band() {
        let noise = Perlin::new(3);
        let mut volume = Volume::new(&noise, 0, 0);
        let mut ranges = Vec::new();
        let lo = (SURFACE as usize) - BAND;
        let hi = (SURFACE as usize) + BAND;
        for z in 0..CHUNK_SIZE_Z {
            for x in 0..CHUNK_SIZE_X {
                volume.solid_ranges(x, z, SURFACE, lo, hi, &mut ranges);
                assert!(ranges.windows(2).all(|pair| pair[0].end <= pair[1].start));
                assert!(
                    ranges
                        .iter()
                        .all(|range| range.start >= lo && range.end <= hi)
                );
                assert!(ranges.first().is_none_or(|range| range.start == lo));
            }
        }
    }
}
