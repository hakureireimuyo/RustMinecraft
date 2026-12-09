use std::time::Instant;

use crate::lod::{LodLayout, chunk_cluster_distance};

use super::{Chunk, ChunkKind, ChunkPos, ChunkSlot, ColumnStep, GenerationTarget, World};

/// 相机移动超过这么多区块才重建待办队列
const QUEUE_SLACK: i32 = 4;

/// 全细节精度要多铺出去的区块数。
///
/// 渲染层是按**聚簇中心距离**决定 step 的，而一个聚簇是 4×4 区块：
/// 中心到最远角是 `√2 × 2 ≈ 2.83` 区块，再加邻居查询要的一圈。
/// 所以 `detail_radius` 边上那些聚簇内部，离相机最远的 chunk 实际在
/// `detail_radius + 3.83` 处。它们也必须是完整区块，
/// 否则 step=1 拿不到方块数组。
const FULL_MARGIN: i32 = 4;

impl World {
    /// 流式生成：按由近到远的顺序，补上缺失的区块。
    ///
    /// - `detail_radius` 以内（+1 圈邻居）生成 **完整** 区块
    /// - `detail_radius` 到 `load_radius` 之间生成 **表面** 区块
    ///
    /// 启动和移动都使用相同的逐帧预算，优先处理相机附近的区块。
    /// 在区块之间检查截止时间，不打断单个区块的生成。
    pub fn stream(
        &mut self,
        center: ChunkPos,
        detail_radius: i32,
        load_radius: i32,
        budget_full: usize,
        budget_surface: usize,
        deadline: Instant,
    ) {
        self.refined.clear();
        let stale = match self.queue_center {
            Some(c) => {
                (c.x - center.x).abs() > QUEUE_SLACK || (c.z - center.z).abs() > QUEUE_SLACK
            }
            None => true,
        } || self.queue_detail != detail_radius
            || self.queue_load != load_radius;

        if stale {
            self.rebuild_queue(center, detail_radius, load_radius);
            self.unload_outside(center, load_radius + 2);
            self.full_center = None;
        }

        let mut made_full = 0usize;
        let mut made_surface = 0usize;

        while self.cursor < self.queue.len() {
            let (pos, target) = self.queue[self.cursor];
            let satisfied = match self.chunks.get(&pos) {
                Some(ChunkSlot::Full(_)) => true,
                // 只有 Surface 不够 —— 需要升级成全细节
                Some(ChunkSlot::Surface(s)) => matches!(target, GenerationTarget::Surface(step) if
                    s.step == step || (s.step != ColumnStep::Exact && (s.step as usize) < step as usize)),
                None => false,
            };
            if satisfied {
                self.cursor += 1;
                continue;
            }
            if Instant::now() >= deadline {
                break;
            }

            if let GenerationTarget::Surface(step) = target {
                if made_surface >= budget_surface {
                    break;
                }
                let chunk = self.terrain.generate_far_surface(pos, step);
                self.memory_bytes += chunk.byte_size();
                if let Some(old) = self.chunks.insert(pos, ChunkSlot::Surface(Box::new(chunk))) {
                    self.refined.push(pos);
                    self.memory_bytes -= old.byte_size();
                } else {
                    self.surface_count += 1;
                }
                made_surface += 1;
            } else {
                if made_full >= budget_full {
                    break;
                }
                self.make_full(pos);
                made_full += 1;
            }
            self.cursor += 1;
        }

        // 相机还未移动到重建队列的阈值时，用剩余预算补齐新进入近景的区块。
        let remaining = budget_full - made_full;
        if remaining > 0 && self.full_center != Some(center) && Instant::now() < deadline {
            self.full_center = Some(center);
            self.upgrade_full_region(center, detail_radius + FULL_MARGIN, remaining, deadline);
        }
    }

    /// 把全细节区里精度不够的区块升级成完整区块。
    ///
    /// 预算用不完就下一帧接着补（把 `full_center` 清空让它重新扫）。
    fn upgrade_full_region(&mut self, center: ChunkPos, radius: i32, budget: usize, deadline: Instant) {
        let r2 = (radius as i64) * (radius as i64);
        let mut made = 0usize;

        for dz in -radius..=radius {
            for dx in -radius..=radius {
                if (dx as i64) * (dx as i64) + (dz as i64) * (dz as i64) > r2 {
                    continue;
                }
                let pos = ChunkPos::new(center.x + dx, center.z + dz);
                if matches!(self.chunks.get(&pos), Some(ChunkSlot::Full(_))) {
                    continue;
                }
                if made >= budget || Instant::now() >= deadline {
                    // 这一帧的额度用完了，下一帧从头再扫（已 Full 的会直接跳过）
                    self.full_center = None;
                    return;
                }
                self.make_full(pos);
                made += 1;
            }
        }
    }

    pub(super) fn make_full(&mut self, pos: ChunkPos) {
        let chunk = match self.chunks.remove(&pos) {
            Some(ChunkSlot::Surface(surface)) => {
                self.surface_count -= 1;
                self.memory_bytes = self.memory_bytes.saturating_sub(surface.byte_size());
                if surface.step != ColumnStep::Exact {
                    self.refined.push(pos);
                    self.terrain.generate_chunk(pos)
                } else {
                    Chunk::from_surface(*surface)
                }
            }
            None => self.terrain.generate_chunk(pos),
            Some(ChunkSlot::Full(_)) => unreachable!("full chunk is already loaded"),
        };
        let bytes = chunk.byte_size();
        self.chunks.insert(pos, ChunkSlot::Full(Box::new(chunk)));
        self.memory_bytes += bytes;
        self.full_count += 1;
    }

    /// 重建待办队列：按同心环从内到外排列，近的优先
    ///
    /// 只收录**圆内**的区块（`dx² + dz² ≤ r²`）。
    /// 用方形的话，对角方向的加载半径会是正方向的 1.41 倍，
    /// 转头时远角的地形会突然出现 —— 就是「转角装卸」那个观感问题。
    fn rebuild_queue(&mut self, center: ChunkPos, detail_radius: i32, load_radius: i32) {
        let outer = load_radius + 1;
        let detail = detail_radius + FULL_MARGIN;
        let outer2 = (outer as i64) * (outer as i64);
        let detail2 = (detail as i64) * (detail as i64);
        // 远景生成精度直接取渲染同一簇的步长：网格永远不会比底层列数据更细。
        let layout = LodLayout::new(detail_radius, load_radius);
        let side = (2 * outer + 1) as usize;
        let mut queue = Vec::with_capacity(side * side);

        for ring in 0..=outer {
            for dz in -ring..=ring {
                let stride = if dz.abs() == ring { 1 } else { 2 * ring };
                for dx in (-ring..=ring).step_by(stride as usize) {
                    let d2 = (dx as i64) * (dx as i64) + (dz as i64) * (dz as i64);
                    if d2 > outer2 {
                        continue;
                    }
                    let pos = ChunkPos::new(center.x + dx, center.z + dz);
                    let target = if d2 <= detail2 {
                        GenerationTarget::Full
                    } else {
                        GenerationTarget::Surface(if !self.terrain.approximate_far() {
                            ColumnStep::Exact
                        } else {
                            let distance = chunk_cluster_distance((center.x, center.z), (pos.x, pos.z));
                            match layout.generation_step(distance) {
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
        self.queue_center = Some(center);
        self.queue_detail = detail_radius;
        self.queue_load = load_radius;
    }

    /// 卸载超出半径的区块（圆形，半径比加载半径大一些，避免来回抖动）。
    pub fn unload_outside(&mut self, center: ChunkPos, radius: i32) {
        let r2 = (radius as i64) * (radius as i64);
        let mut removed_full = 0usize;
        let mut removed_surface = 0usize;
        self.chunks.retain(|pos, slot| {
            let dx = (pos.x - center.x) as i64;
            let dz = (pos.z - center.z) as i64;
            let keep = dx * dx + dz * dz <= r2;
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
