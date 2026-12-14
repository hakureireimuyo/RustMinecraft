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

use crate::units::{
    GENERATION_PAGE_X, GENERATION_PAGE_Z, RENDER_CLUSTER_BLOCKS, RENDER_CLUSTER_CHUNKS,
};

/// 网格步长上限。再粗的方块会在屏幕上有明显空洞。
pub const MAX_STEP: i32 = 16;
/// 切档滞回（生成页）与换算后的方块距离。
pub const LOD_HYST_CHUNKS: f32 = 8.0;
/// 切档滞回（方块）。
pub const LOD_HYST_BLOCKS: f32 = LOD_HYST_CHUNKS * GENERATION_PAGE_X as f32;

const FOG_START_RATIO: f32 = 0.5;
const FOG_END_RATIO: f32 = 0.95;
const FOG_START_MAX_RATIO: f32 = 0.75;
const ZFAR_MARGIN_BLOCKS: f32 = 64.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Band {
    /// 区间起点（方块，含）
    pub start_blocks: f32,
    /// 区间终点（方块，含）
    pub end_blocks: f32,
    pub step: i32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LodLayout {
    detail_blocks: i32,
    distance_blocks: i32,
    bands: Vec<Band>,
}

impl LodLayout {
    /// 以方块半径构造；生成页只在设置/CLI 入口换算一次。
    pub fn from_block_radii(detail_blocks: i32, distance_blocks: i32) -> Self {
        let detail_blocks = detail_blocks.max(1);
        let distance_blocks = distance_blocks.max(detail_blocks);
        let mut bands = Vec::with_capacity(6);
        let mut start = 0.0f32;
        let mut step = 1;
        let distance = distance_blocks as f32;
        while start < distance {
            // 第一层铺到全细节半径；之后每层的终点是上一层的两倍。
            let end = if start == 0.0 {
                detail_blocks as f32
            } else if step >= MAX_STEP {
                distance
            } else {
                (start * 2.0).min(distance)
            };
            bands.push(Band {
                start_blocks: start,
                end_blocks: end,
                step,
            });
            start = end;
            step = (step * 2).min(MAX_STEP);
        }
        Self {
            detail_blocks,
            distance_blocks,
            bands,
        }
    }

    /// 兼容旧设置和命令行的“生成页半径”入口。
    pub fn from_chunk_radii(detail_chunks: i32, distance_chunks: i32) -> Self {
        let detail_chunks = detail_chunks.max(1);
        let distance_chunks = distance_chunks.max(detail_chunks);
        let detail_blocks = detail_chunks
            .checked_mul(GENERATION_PAGE_X as i32)
            .expect("全细节半径超出方块范围");
        let distance_blocks = distance_chunks
            .checked_mul(GENERATION_PAGE_Z as i32)
            .expect("加载半径超出方块范围");
        Self::from_block_radii(detail_blocks, distance_blocks)
    }

    pub fn detail_blocks(&self) -> i32 {
        self.detail_blocks
    }

    pub fn distance_blocks(&self) -> i32 {
        self.distance_blocks
    }

    pub fn detail_chunks(&self) -> i32 {
        (self.detail_blocks as f32 / GENERATION_PAGE_X as f32).round() as i32
    }

    pub fn distance_chunks(&self) -> i32 {
        (self.distance_blocks as f32 / GENERATION_PAGE_Z as f32).round() as i32
    }

    pub fn bands(&self) -> &[Band] {
        &self.bands
    }

    /// 该方块距离应使用的步长。
    pub fn step_at_blocks(&self, blocks: f32) -> i32 {
        self.bands
            .iter()
            .find(|b| blocks <= b.end_blocks)
            .map_or(MAX_STEP, |b| b.step)
    }

    /// 带滞回的选档：`current` 只要仍落在自己档位的外扩区间内就不变。
    pub fn step_hysteretic_blocks(&self, current: Option<i32>, blocks: f32) -> i32 {
        let raw = self.step_at_blocks(blocks);
        let Some(c) = current else {
            return raw;
        };
        if c == raw {
            return c;
        }
        self.bands
            .iter()
            .find(|b| b.step == c)
            .filter(|b| {
                blocks <= b.end_blocks + LOD_HYST_BLOCKS
                    && blocks + LOD_HYST_BLOCKS > b.start_blocks
            })
            .map_or(raw, |_| c)
    }

    /// 远景生成列采样步长：与渲染步长一致，但只支持 1/2/4/8。
    pub fn generation_step_blocks(&self, blocks: f32) -> i32 {
        self.step_at_blocks(blocks).min(8)
    }

    /// 地形水平半径（方块）。
    pub fn extent_blocks(&self) -> f32 {
        self.distance_blocks as f32
    }

    /// 远裁剪面覆盖水平半径与整个世界垂直高差组成的视线距离。
    pub fn zfar_blocks(&self, world_height: usize) -> f32 {
        self.extent_blocks().hypot(world_height as f32) + ZFAR_MARGIN_BLOCKS
    }

    /// 雾的起止距离（方块），终点严格小于远裁剪面。
    pub fn fog_blocks(&self) -> (f32, f32) {
        let extent = self.extent_blocks();
        let last_start = self.bands.last().map_or(0.0, |b| b.start_blocks);
        let end = (extent * FOG_END_RATIO).max(16.0);
        let start = last_start
            .max(extent * FOG_START_RATIO)
            .min(extent * FOG_START_MAX_RATIO)
            .min(end - 1.0)
            .max(0.0);
        (start, end)
    }

    /// `1<256 2<512 4<1024 8<1536`（方块），可直接显示在调试面板里。
    pub fn summary(&self) -> String {
        let mut out = String::new();
        for band in &self.bands {
            if !out.is_empty() {
                out.push(' ');
            }
            out.push_str(&format!("{}<{}", band.step, band.end_blocks.round() as i32));
        }
        out
    }
}

/// 渲染聚簇坐标 → 生成页索引（渲染层与远景生成共用）。
pub fn cluster_of_chunk(x: i32, z: i32) -> (i32, i32) {
    (
        x.div_euclid(RENDER_CLUSTER_CHUNKS as i32),
        z.div_euclid(RENDER_CLUSTER_CHUNKS as i32),
    )
}

/// 两个渲染聚簇在「聚簇环」上的距离（方块）。
///
/// 相机所在聚簇与目标聚簇的索引差 × 聚簇边长。渲染选档和远景生成都必须用这一个函数，
/// 否则同一簇会拿到不同精度。
pub fn cluster_ring_distance_blocks(a: (i32, i32), b: (i32, i32)) -> f32 {
    let dx = i64::from(a.0) - i64::from(b.0);
    let dz = i64::from(a.1) - i64::from(b.1);
    let dx = (dx * RENDER_CLUSTER_BLOCKS as i64) as f64;
    let dz = (dz * RENDER_CLUSTER_BLOCKS as i64) as f64;
    (dx * dx + dz * dz).sqrt() as f32
}

/// 某生成页所属聚簇到相机所在聚簇的距离（方块）。
pub fn chunk_cluster_distance_blocks(camera_chunk: (i32, i32), chunk: (i32, i32)) -> f32 {
    cluster_ring_distance_blocks(
        cluster_of_chunk(camera_chunk.0, camera_chunk.1),
        cluster_of_chunk(chunk.0, chunk.1),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bands_tile_the_radius_and_double_the_step() {
        for (detail, distance) in [(16, 96), (16, 192), (8, 40), (2, 11), (32, 32)] {
            let layout = LodLayout::from_chunk_radii(detail, distance);
            let bands = layout.bands();
            assert!(!bands.is_empty());
            assert_eq!(bands[0].start_blocks, 0.0);
            assert_eq!(bands.last().unwrap().end_blocks, distance as f32 * 16.0);
            for pair in bands.windows(2) {
                assert_eq!(pair[0].end_blocks, pair[1].start_blocks, "interval gap at {detail}/{distance}");
                assert_eq!(pair[1].step, (pair[0].step * 2).min(MAX_STEP));
            }
            for band in bands {
                assert!(band.start_blocks < band.end_blocks);
            }
            assert_eq!(layout.step_at_blocks(0.0), 1);
            assert_eq!(
                layout.step_at_blocks(layout.extent_blocks()),
                bands.last().unwrap().step
            );
        }
    }

    #[test]
    fn default_chunk_and_block_radii_produce_the_same_layout_and_fog() {
        let from_chunks = LodLayout::from_chunk_radii(16, 96);
        let from_blocks = LodLayout::from_block_radii(256, 1536);
        assert_eq!(from_chunks, from_blocks);
        assert_eq!(from_chunks.extent_blocks(), 1536.0);
        assert_eq!(from_chunks.detail_blocks(), 256);
        assert_eq!(from_chunks.fog_blocks(), (1024.0, 1459.2));
        let height = crate::units::DEFAULT_WORLD_HEIGHT;
        assert!(from_chunks.zfar_blocks(height) > from_chunks.extent_blocks().hypot(height as f32));
        assert!(from_chunks.fog_blocks().1 < from_chunks.zfar_blocks(height));
        assert!(from_chunks.zfar_blocks(2048) > from_chunks.zfar_blocks(height));
        assert_eq!((from_chunks.detail_chunks(), from_chunks.distance_chunks()), (16, 96));
    }

    #[test]
    fn arbitrary_radii_keep_inner_bands_stable() {
        let short = LodLayout::from_chunk_radii(16, 40);
        let long = LodLayout::from_chunk_radii(16, 192);
        assert_eq!(short.bands()[0], long.bands()[0]);
        assert_eq!(short.bands()[1], long.bands()[1]);
        assert_eq!(short.step_at_blocks(39.0 * 16.0), 4);
        assert_eq!(long.step_at_blocks(39.0 * 16.0), 4);
        assert_eq!(long.step_at_blocks(100.0 * 16.0), 8);
        assert_eq!(long.step_at_blocks(192.0 * 16.0), 16);
        // 步长封顶后不再继续变粗。
        let extreme = LodLayout::from_chunk_radii(2, 192);
        assert_eq!(extreme.bands().last().unwrap().step, MAX_STEP);
        assert_eq!(extreme.step_at_blocks(180.0 * 16.0), MAX_STEP);
    }

    #[test]
    fn hysteresis_holds_the_current_band_just_past_its_edge() {
        let layout = LodLayout::from_chunk_radii(16, 96);
        assert_eq!(layout.step_hysteretic_blocks(None, 33.0 * 16.0), 4);
        // 32..64 生成页是 step 4；从远处退回 33 时仍保留 4 的邻居档（step 2）一段时间。
        assert_eq!(layout.step_hysteretic_blocks(Some(2), 33.0 * 16.0), 2);
        assert_eq!(layout.step_hysteretic_blocks(Some(2), 41.0 * 16.0), 4);
        assert_eq!(layout.step_hysteretic_blocks(Some(4), 63.0 * 16.0), 4);
        assert_eq!(layout.step_hysteretic_blocks(Some(4), 73.0 * 16.0), 8);
    }

    #[test]
    fn generation_steps_never_exceed_the_column_lod_and_fog_fits_inside_the_far_plane() {
        for (detail, distance) in [(16, 96), (16, 192), (2, 192), (32, 32)] {
            let layout = LodLayout::from_chunk_radii(detail, distance);
            for d in 0..=distance {
                let blocks = d as f32 * 16.0;
                let step = layout.step_at_blocks(blocks);
                assert_eq!(layout.generation_step_blocks(blocks), step.min(8));
            }
            let (start, end) = layout.fog_blocks();
            assert!(start >= 0.0 && start < end, "fog {start}..{end}");
            assert!(end <= layout.extent_blocks());
            let height = crate::units::DEFAULT_WORLD_HEIGHT;
            assert!(layout.zfar_blocks(height) > layout.extent_blocks());
            assert!(end < layout.zfar_blocks(height));
        }
    }

    #[test]
    fn cluster_distance_quantizes_to_four_page_rings_in_blocks() {
        assert_eq!(cluster_of_chunk(-1, 7), (-1, 1));
        assert_eq!(cluster_of_chunk(0, 0), (0, 0));
        assert_eq!(cluster_ring_distance_blocks((0, 0), (1, 0)), 64.0);
        assert_eq!(
            cluster_ring_distance_blocks((0, 0), (1, 1)),
            (64.0f32 * 64.0 * 2.0).sqrt()
        );
        assert_eq!(chunk_cluster_distance_blocks((0, 0), (7, 0)), 64.0);
        assert_eq!(chunk_cluster_distance_blocks((0, 0), (8, 0)), 128.0);
    }
}
