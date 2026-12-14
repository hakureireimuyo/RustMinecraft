use rayon::prelude::*;
use std::time::Instant;

use crate::lod::{LodLayout, chunk_cluster_distance_blocks};

use super::{
    Chunk, ChunkKind, ChunkPos, ChunkSlot, ColumnStep, GenerationTarget, World,
    surface::SurfaceChunk,
};

/// 已有列数据能否满足目标精度：细的可以当粗的用，粗的不能补出细节。
///
/// 现在没有方块更新机制，同一份 LOD 数据可以一直复用；
/// 只有需要更高精度时才重新生成，并把更细的结果写回缓存。
fn surface_satisfies(surface: &SurfaceChunk, target: GenerationTarget) -> bool {
    match target {
        GenerationTarget::Full => surface.step() == ColumnStep::Exact,
        GenerationTarget::Surface(step) => surface.step() as u8 <= step as u8,
    }
}

fn slot_for(surface: SurfaceChunk, target: GenerationTarget, height: usize) -> Option<ChunkSlot> {
    surface_satisfies(&surface, target).then(|| match target {
        GenerationTarget::Full => {
            ChunkSlot::Full(Box::new(Chunk::from_surface_ready(surface, height)))
        }
        GenerationTarget::Surface(_) => ChunkSlot::Surface(Box::new(surface)),
    })
}

/// 相机移动超过这么多区块才重建待办队列
const QUEUE_SLACK: i32 = 4;

fn batch_width() -> usize {
    rayon::current_num_threads().min(12)
}

/// 全细节精度要多铺出去的生成页数及其方块换算。
///
/// 渲染层是按**聚簇中心距离**决定 step 的，而一个聚簇是 4×4 生成页：
/// 中心到最远角是 `√2 × 2 ≈ 2.83` 页，再加邻居查询要的一圈。
/// 所以 `detail_radius` 边上那些聚簇内部，离相机最远的页实际在
/// `detail_radius + 3.83` 页处。它们也必须是完整区块，
/// 否则 step=1 拿不到方块数组。
const FULL_MARGIN_CHUNKS: i32 = 4;
const FULL_MARGIN_BLOCKS: i32 = FULL_MARGIN_CHUNKS * super::coords::GENERATION_PAGE_X as i32;

fn ceil_div(n: i32, d: i32) -> i32 {
    n.div_euclid(d) + i32::from(n.rem_euclid(d) != 0)
}

impl World {
    /// 流式生成：按由近到远的顺序，补上缺失的区块。
    ///
    /// 半径都以**方块**计：
    /// - `detail_radius_blocks` 以内（+邻居余量）生成 **完整** 区块
    /// - `detail_radius_blocks` 到 `load_radius_blocks` 之间生成 **表面** 区块
    ///
    /// 启动和移动都使用相同的逐帧预算，优先处理相机附近的区块。
    /// 在并行小批次之间检查截止时间，不打断已开始的区块生成。
    /// 返回本次替换了地表内容的坐标，不含首次加载或复用精确地表的升级。
    pub fn stream(
        &mut self,
        center: ChunkPos,
        detail_radius_blocks: i32,
        load_radius_blocks: i32,
        budget_full: usize,
        budget_surface: usize,
        deadline: Instant,
    ) -> Vec<ChunkPos> {
        let mut refined = Vec::new();
        let center_moved = match self.queue_center {
            Some(c) => (c.x - center.x).abs() > QUEUE_SLACK || (c.z - center.z).abs() > QUEUE_SLACK,
            None => true,
        };
        let radius_changed = self.queue_detail_blocks != detail_radius_blocks
            || self.queue_load_blocks != load_radius_blocks;

        if center_moved || radius_changed {
            if self.queue_center.is_some() {
                let dropped = self.pending_count() as u64;
                if center_moved {
                    self.dropped_camera_move += dropped;
                } else {
                    self.dropped_radius_change += dropped;
                }
            }
            self.rebuild_queue(center, detail_radius_blocks, load_radius_blocks);
            self.unload_outside(center, load_radius_blocks + 2 * super::coords::GENERATION_PAGE_X as i32);
            self.full_center = None;
        }

        let mut made_full = 0usize;
        let mut made_surface = 0usize;

        let width = batch_width();
        let mut batch = Vec::new();
        while self.cursor < self.queue.len() {
            let (pos, target) = self.queue[self.cursor];
            let satisfied = match self.chunks.get(&pos) {
                Some(ChunkSlot::Full(_)) => true,
                Some(ChunkSlot::Surface(surface)) => surface_satisfies(surface, target),
                None => false,
            };
            if satisfied {
                self.cursor += 1;
                continue;
            }
            if Instant::now() >= deadline {
                break;
            }

            if let GenerationTarget::Surface(_) = target {
                if made_surface >= budget_surface {
                    break;
                }
                made_surface += 1;
            } else {
                if made_full >= budget_full {
                    break;
                }
                made_full += 1;
            }
            batch.push((pos, target));
            self.cursor += 1;
            if batch.len() == width {
                self.generate_batch(batch.drain(..), &mut refined);
            }
        }
        self.generate_batch(batch, &mut refined);

        // 相机还未移动到重建队列的阈值时，用剩余预算补齐新进入近景的区块。
        let remaining = budget_full - made_full;
        if remaining > 0 && self.full_center != Some(center) && Instant::now() < deadline {
            self.full_center = Some(center);
            self.upgrade_full_region(
                center,
                detail_radius_blocks + FULL_MARGIN_BLOCKS,
                remaining,
                deadline,
                &mut refined,
            );
        }
        refined
    }

    /// 把全细节区里精度不够的区块升级成完整区块。
    ///
    /// 预算用不完就下一帧接着补（把 `full_center` 清空让它重新扫）。
    fn upgrade_full_region(
        &mut self,
        center: ChunkPos,
        radius_blocks: i32,
        budget: usize,
        deadline: Instant,
        refined: &mut Vec<ChunkPos>,
    ) {
        let page = super::coords::GENERATION_PAGE_X as i64;
        let r2 = i64::from(radius_blocks) * i64::from(radius_blocks);
        let max_ring = ceil_div(radius_blocks, page as i32);
        let mut made = 0usize;

        let width = batch_width();
        let mut batch = Vec::with_capacity(width);
        'region: for dz in -max_ring..=max_ring {
            for dx in -max_ring..=max_ring {
                let d2 = ((dx as i64) * (dx as i64) + (dz as i64) * (dz as i64))
                    .checked_mul(page * page)
                    .expect("全细节区域距离溢出");
                if d2 > r2 {
                    continue;
                }
                let pos = ChunkPos::new(center.x + dx, center.z + dz);
                if matches!(self.chunks.get(&pos), Some(ChunkSlot::Full(_))) {
                    continue;
                }
                if made >= budget || Instant::now() >= deadline {
                    // 这一帧的额度用完了，下一帧从头再扫（已 Full 的会直接跳过）
                    self.full_center = None;
                    break 'region;
                }
                batch.push((pos, GenerationTarget::Full));
                if batch.len() == width {
                    self.generate_batch(batch.drain(..), refined);
                }
                made += 1;
            }
        }
        self.generate_batch(batch, refined);
    }

    pub(super) fn generate_batch(
        &mut self,
        batch: impl IntoIterator<Item = (ChunkPos, GenerationTarget)>,
        refined: &mut Vec<ChunkPos>,
    ) {
        struct Job {
            pos: ChunkPos,
            target: GenerationTarget,
            /// 缓存里已有的精度；写入更低精度的结果时用它避免覆盖更细的数据。
            cached_step: Option<ColumnStep>,
        }

        let mut jobs = Vec::new();
        let mut ready = Vec::new();
        for (pos, target) in batch {
            let mut cached_step = None;
            if let Some(slot) = self.chunks.remove(&pos) {
                match slot {
                    ChunkSlot::Surface(surface) => {
                        self.surface_count -= 1;
                        self.memory_bytes = self.memory_bytes.saturating_sub(surface.byte_size());
                        cached_step = Some(surface.step());
                        if let Some(slot) = slot_for(*surface, target, self.height) {
                            ready.push((pos, slot));
                            continue;
                        }
                        refined.push(pos);
                    }
                    ChunkSlot::Full(_) => unreachable!("full chunk is already loaded"),
                }
            }
            jobs.push(Job {
                pos,
                target,
                cached_step,
            });
        }

        #[derive(Clone, Copy)]
        enum CacheOutcome {
            NotUsed,
            Hit,
            Miss,
        }

        // 磁盘读取和地形生成都放在工作线程里：缓存命中时不需要等整个批次串行读盘。
        let height = self.height;
        let generated: Vec<_> = jobs
            .into_par_iter()
            .map(|job| {
                let mut cached_step = job.cached_step;
                let mut cache_outcome = CacheOutcome::NotUsed;
                if let Some(store) = &self.store {
                    cache_outcome = CacheOutcome::Miss;
                    match store.load(job.pos) {
                        Ok(Some(surface)) => {
                            let step = surface.step();
                            if let Some(slot) = slot_for(surface, job.target, height) {
                                return (job.pos, slot, cached_step, true, CacheOutcome::Hit);
                            }
                            cached_step = Some(step);
                        }
                        Ok(None) => {}
                        Err(err) => log::warn!("读取地形缓存失败，改为重新生成: {err}"),
                    }
                }
                let slot = match job.target {
                    GenerationTarget::Full => {
                        ChunkSlot::Full(Box::new(self.terrain.generate_chunk(job.pos)))
                    }
                    GenerationTarget::Surface(step) => ChunkSlot::Surface(Box::new(
                        self.terrain.generate_far_surface(job.pos, step),
                    )),
                };
                (job.pos, slot, cached_step, false, cache_outcome)
            })
            .collect();
        for (pos, slot, cached_step, from_cache, cache_outcome) in generated {
            match cache_outcome {
                CacheOutcome::Hit => self.cache_hits += 1,
                CacheOutcome::Miss => self.cache_misses += 1,
                CacheOutcome::NotUsed => {}
            }
            if from_cache {
                self.insert_slot(pos, slot);
                continue;
            }
            if let Some(store) = &self.store {
                let surface = match &slot {
                    ChunkSlot::Full(chunk) => chunk.surface(),
                    ChunkSlot::Surface(surface) => surface,
                };
                let keep = cached_step.map_or(true, |step| surface.step() as u8 <= step as u8);
                if keep && let Err(err) = store.save(pos, surface) {
                    log::warn!("写入地形缓存失败: {err}");
                }
            }
            self.insert_slot(pos, slot);
        }
        for (pos, slot) in ready {
            self.insert_slot(pos, slot);
        }
    }

    fn insert_slot(&mut self, pos: ChunkPos, slot: ChunkSlot) {
        self.memory_bytes += slot.byte_size();
        match slot.kind() {
            ChunkKind::Full => self.full_count += 1,
            ChunkKind::Surface => self.surface_count += 1,
        }
        self.chunks.insert(pos, slot);
    }

    /// 重建待办队列：按同心环从内到外排列，近的优先
    ///
    /// 只收录**圆内**的区块（`dx² + dz² ≤ r²`）。
    /// 用方形的话，对角方向的加载半径会是正方向的 1.41 倍，
    /// 转头时远角的地形会突然出现 —— 就是「转角装卸」那个观感问题。
    pub(super) fn rebuild_queue(
        &mut self,
        center: ChunkPos,
        detail_radius_blocks: i32,
        load_radius_blocks: i32,
    ) {
        let page = super::coords::GENERATION_PAGE_X as i64;
        let outer_blocks = load_radius_blocks.saturating_add(page as i32);
        let detail_blocks = detail_radius_blocks.saturating_add(FULL_MARGIN_BLOCKS);
        let outer2 = i64::from(outer_blocks) * i64::from(outer_blocks);
        let detail2 = i64::from(detail_blocks) * i64::from(detail_blocks);
        // 远景生成精度直接取渲染同一簇的步长：网格永远不会比底层列数据更细。
        let layout = LodLayout::from_block_radii(detail_radius_blocks, load_radius_blocks);
        let outer_rings = ceil_div(outer_blocks, page as i32);
        let side = (2 * outer_rings + 1) as usize;
        let mut queue = Vec::with_capacity(side * side);

        for ring in 0..=outer_rings {
            for dz in -ring..=ring {
                let stride = if dz.abs() == ring { 1 } else { 2 * ring };
                for dx in (-ring..=ring).step_by(stride as usize) {
                    let d2_pages =
                        (dx as i64) * (dx as i64) + (dz as i64) * (dz as i64);
                    let d2_blocks = d2_pages.checked_mul(page * page).expect("加载半径平方溢出");
                    if d2_blocks > outer2 {
                        continue;
                    }
                    let pos = ChunkPos::new(center.x + dx, center.z + dz);
                    let target = if d2_blocks <= detail2 {
                        GenerationTarget::Full
                    } else {
                        GenerationTarget::Surface(if !self.terrain.approximate_far() {
                            ColumnStep::Exact
                        } else {
                            let distance = chunk_cluster_distance_blocks(
                                (center.x, center.z),
                                (pos.x, pos.z),
                            );
                            match layout.generation_step_blocks(distance) {
                                1 => ColumnStep::Exact,
                                2 => ColumnStep::Two,
                                4 => ColumnStep::Four,
                                _ => ColumnStep::Eight,
                            }
                        })
                    };
                    queue.push((pos, target));
                }
            }
        }

        self.queue = queue;
        self.cursor = 0;
        self.queue_built_at = Some(Instant::now());
        self.queue_center = Some(center);
        self.queue_detail_blocks = detail_radius_blocks;
        self.queue_load_blocks = load_radius_blocks;
    }

    /// 卸载超出半径的区块（圆形，半径比加载半径大一些，避免来回抖动）。
    pub fn unload_outside(&mut self, center: ChunkPos, radius_blocks: i32) {
        let page = super::coords::GENERATION_PAGE_X as i64;
        let r2 = i64::from(radius_blocks) * i64::from(radius_blocks);
        let mut removed_full = 0usize;
        let mut removed_surface = 0usize;
        self.chunks.retain(|pos, slot| {
            let dx = (pos.x - center.x) as i64;
            let dz = (pos.z - center.z) as i64;
            let d2_blocks = (dx * dx + dz * dz)
                .checked_mul(page * page)
                .expect("卸载半径平方溢出");
            let keep = d2_blocks <= r2;
            if !keep {
                match slot.kind() {
                    ChunkKind::Full => removed_full += 1,
                    ChunkKind::Surface => removed_surface += 1,
                }
                self.memory_bytes = self.memory_bytes.saturating_sub(slot.byte_size());
            }
            keep
        });
        self.full_count -= removed_full;
        self.surface_count -= removed_surface;
    }
}
