//! 渲染与生成共用的 LOD 布局。
//!
//! 只由两个数字决定：全细节半径 `detail` 和加载/可见半径 `distance`（都按区块算）。
//! 其余全部推导，避免「渲染 LOD、生成 LOD、雾、远裁剪面」各算一套而互相不一致。
//!
//! # 分层规则
//!
//! 从 `detail` 开始，**距离每翻一倍，网格步长翻一倍**：
//!
//! ```text
//! detail = 16, distance = 96
//! 0..16   step 1
//! 16..32  step 2
//! 32..64  step 4
//! 64..96  step 8   ← 最后一层在 distance 处截断
//! ```
//!
//! 这样每一层里的一个方块，在屏幕上的角尺寸大致相同，误差不会随距离突然跳变。
//! 最后一个区间按实际 `distance` 截断，所以任意加载半径都适用；步长封顶 16，
//! 再远也不会粗到把地形削平。
//!
//! # 派生的距离
//!
//! - **生成精度**：区块的列采样步长取同一簇在渲染时使用的步长（最多 8），
//!   保证网格不会比底层数据更细。
//! - **雾**：从最后一层开始（最多不超过 75% 半径）渐变到 95% 半径，遮住最外圈。
//! - **远裁剪面**：比地形范围多留 64 方块，避免 LOD 半径大于 1000 时被裁掉。

use crate::world::coords::CHUNK_SIZE_X;

/// 一个聚簇 = 4×4 个区块。渲染和生成都按聚簇决定步长。
pub const CLUSTER_CHUNKS: i32 = 4;
/// 网格步长上限。再粗的方块会在屏幕上有明显空洞。
pub const MAX_STEP: i32 = 16;
/// 切档滞回（区块）。没有它，相机在分界线附近微动就会反复重建网格。
pub const LOD_HYST: f32 = 8.0;

const FOG_START_RATIO: f32 = 0.5;
const FOG_END_RATIO: f32 = 0.95;
const FOG_START_MAX_RATIO: f32 = 0.75;
const ZFAR_MARGIN_BLOCKS: f32 = 64.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Band {
    /// 区间起点（区块，含）
    pub start: f32,
    /// 区间终点（区块，含）
    pub end: f32,
    pub step: i32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LodLayout {
    detail: i32,
    distance: i32,
    bands: Vec<Band>,
}

impl LodLayout {
    pub fn new(detail: i32, distance: i32) -> Self {
        let detail = detail.max(1);
        let distance = distance.max(detail);
        let mut bands = Vec::with_capacity(6);
        let mut start = 0.0;
        let mut step = 1;
        while start < distance as f32 {
            // 第一层铺到 detail；之后每层的终点是上一层的两倍。
            // 步长封顶后没必要再细分区间，直接把剩余距离并进最后一层。
            let end = if start == 0.0 {
                detail as f32
            } else if step >= MAX_STEP {
                distance as f32
            } else {
                (start * 2.0).min(distance as f32)
            };
            bands.push(Band {
                start,
                end,
                step,
            });
            start = end;
            step = (step * 2).min(MAX_STEP);
        }
        Self {
            detail,
            distance,
            bands,
        }
    }

    pub fn detail(&self) -> i32 {
        self.detail
    }

    pub fn distance(&self) -> i32 {
        self.distance
    }

    pub fn bands(&self) -> &[Band] {
        &self.bands
    }

    /// 该距离（区块）应使用的步长。
    pub fn step_at(&self, chunks: f32) -> i32 {
        self.bands
            .iter()
            .find(|b| chunks <= b.end)
            .map_or(MAX_STEP, |b| b.step)
    }

    /// 带滞回的选档：`current` 只要仍落在自己档位的外扩区间内就不变。
    pub fn step_hysteretic(&self, current: Option<i32>, chunks: f32) -> i32 {
        let raw = self.step_at(chunks);
        let Some(c) = current else {
            return raw;
        };
        if c == raw {
            return c;
        }
        self.bands
            .iter()
            .find(|b| b.step == c)
            .filter(|b| chunks <= b.end + LOD_HYST && chunks + LOD_HYST > b.start)
            .map_or(raw, |_| c)
    }

    /// 远景生成用的列采样步长：与渲染步长一致，但只支持 1/2/4/8。
    pub fn generation_step(&self, chunks: f32) -> i32 {
        self.step_at(chunks).min(8)
    }

    /// 地形半径（方块）。
    pub fn extent_blocks(&self) -> f32 {
        self.distance as f32 * CHUNK_SIZE_X as f32
    }

    /// 远裁剪面：覆盖整片地形并留一点余量。
    pub fn zfar_blocks(&self) -> f32 {
        self.extent_blocks() + ZFAR_MARGIN_BLOCKS
    }

    /// 雾的起止距离（方块），终点严格小于远裁剪面。
    pub fn fog_blocks(&self) -> (f32, f32) {
        let extent = self.extent_blocks();
        let last_start = self
            .bands
            .last()
            .map_or(0.0, |b| b.start * CHUNK_SIZE_X as f32);
        let end = (extent * FOG_END_RATIO).max(16.0);
        let start = last_start
            .max(extent * FOG_START_RATIO)
            .min(extent * FOG_START_MAX_RATIO)
            .min(end - 1.0)
            .max(0.0);
        (start, end)
    }

    /// `1<16 2<32 4<64 8<96`，可直接显示在调试面板里。
    pub fn summary(&self) -> String {
        let mut out = String::new();
        for band in &self.bands {
            if !out.is_empty() {
                out.push(' ');
            }
            out.push_str(&format!("{}<{}", band.step, band.end as i32));
        }
        out
    }
}

/// 区块 → 聚簇索引。
pub fn cluster_of_chunk(x: i32, z: i32) -> (i32, i32) {
    (x.div_euclid(CLUSTER_CHUNKS), z.div_euclid(CLUSTER_CHUNKS))
}

/// 两个聚簇在「聚簇环」上的距离（区块）。
///
/// 相机所在聚簇与目标聚簇的索引差 × 4。渲染选档和远景生成都必须用这一个函数，
/// 否则同一簇会拿到不同精度。
pub fn cluster_ring_distance(a: (i32, i32), b: (i32, i32)) -> f32 {
    let dx = ((a.0 - b.0) * CLUSTER_CHUNKS) as f32;
    let dz = ((a.1 - b.1) * CLUSTER_CHUNKS) as f32;
    (dx * dx + dz * dz).sqrt()
}

/// 某区块所属聚簇到相机所在聚簇的距离（区块）。
pub fn chunk_cluster_distance(camera_chunk: (i32, i32), chunk: (i32, i32)) -> f32 {
    cluster_ring_distance(cluster_of_chunk(camera_chunk.0, camera_chunk.1), cluster_of_chunk(chunk.0, chunk.1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bands_tile_the_radius_and_double_the_step() {
        for (detail, distance) in [(16, 96), (16, 192), (8, 40), (2, 11), (32, 32)] {
            let layout = LodLayout::new(detail, distance);
            let bands = layout.bands();
            assert!(!bands.is_empty());
            assert_eq!(bands[0].start, 0.0);
            assert_eq!(bands.last().unwrap().end, distance as f32);
            for pair in bands.windows(2) {
                assert_eq!(pair[0].end, pair[1].start, "interval gap at {detail}/{distance}");
                assert_eq!(pair[1].step, (pair[0].step * 2).min(MAX_STEP));
            }
            for band in bands {
                assert!(band.start < band.end);
            }
            assert_eq!(layout.step_at(0.0), 1);
            assert_eq!(layout.step_at(distance as f32), bands.last().unwrap().step);
        }
    }

    #[test]
    fn arbitrary_radii_keep_inner_bands_stable() {
        let short = LodLayout::new(16, 40);
        let long = LodLayout::new(16, 192);
        assert_eq!(short.bands()[0], long.bands()[0]);
        assert_eq!(short.bands()[1], long.bands()[1]);
        assert_eq!(short.step_at(39.0), 4);
        assert_eq!(long.step_at(39.0), 4);
        assert_eq!(long.step_at(100.0), 8);
        assert_eq!(long.step_at(192.0), 16);
        // 步长封顶后不再继续变粗。
        let extreme = LodLayout::new(2, 192);
        assert_eq!(extreme.bands().last().unwrap().step, MAX_STEP);
        assert_eq!(extreme.step_at(180.0), MAX_STEP);
    }

    #[test]
    fn hysteresis_holds_the_current_band_just_past_its_edge() {
        let layout = LodLayout::new(16, 96);
        assert_eq!(layout.step_hysteretic(None, 33.0), 4);
        // 32..64 是 step 4；从远处退回 33 时仍保留 4 的邻居档（step 2）一段时间。
        assert_eq!(layout.step_hysteretic(Some(2), 33.0), 2);
        assert_eq!(layout.step_hysteretic(Some(2), 41.0), 4);
        assert_eq!(layout.step_hysteretic(Some(4), 63.0), 4);
        assert_eq!(layout.step_hysteretic(Some(4), 73.0), 8);
    }

    #[test]
    fn generation_steps_never_exceed_the_column_lod_and_fog_fits_inside_the_far_plane() {
        for (detail, distance) in [(16, 96), (16, 192), (2, 192), (32, 32)] {
            let layout = LodLayout::new(detail, distance);
            for d in 0..=distance {
                let step = layout.step_at(d as f32);
                assert_eq!(layout.generation_step(d as f32), step.min(8));
            }
            let (start, end) = layout.fog_blocks();
            assert!(start >= 0.0 && start < end, "fog {start}..{end}");
            assert!(end <= layout.extent_blocks());
            assert!(layout.zfar_blocks() > layout.extent_blocks());
            assert!(end < layout.zfar_blocks());
        }
    }

    #[test]
    fn cluster_distance_quantizes_to_four_chunk_rings() {
        assert_eq!(cluster_of_chunk(-1, 7), (-1, 1));
        assert_eq!(cluster_of_chunk(0, 0), (0, 0));
        assert_eq!(cluster_ring_distance((0, 0), (1, 0)), 4.0);
        assert_eq!(cluster_ring_distance((0, 0), (1, 1)), (32.0f32).sqrt());
        assert_eq!(chunk_cluster_distance((0, 0), (7, 0)), 4.0);
        assert_eq!(chunk_cluster_distance((0, 0), (8, 0)), 8.0);
    }
}
