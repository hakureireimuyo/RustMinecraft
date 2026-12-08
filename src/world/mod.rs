//! 世界层：纯 CPU 数据结构 + 几何生成，**不碰 GPU**。
//!
//! 子模块分工：
//! - `coords`  : 世界坐标 / 区块坐标 / 局部坐标的换算（坐标系是第一大坑）
//! - `block`   : 方块 ID 与属性表（贴图层、颜色乘数）
//! - `chunk`   : 16×512×16 的方块数组
//! - `terrain` : 地形生成（纯函数，同种子 = 同地形）
//! - `mesher`  : 区块 → 顶点/索引（面剔除 + 贪心合并 + AO）
//!
//! # 流式加载
//!
//! 世界是「无限」的：地形生成是纯函数，任意区块坐标都能现算。
//! 所以 `World` 只需要维护一个「当前已加载的区块集合」：
//!
//! ```text
//! 每帧：
//!   generate_area(相机所在区块, R+1)   ← 多生成一圈，供邻居查询使用
//!   unload_outside(相机所在区块, R+2)  ← 卸载更远的，避免频繁抖动
//! ```
//!
//! 生成半径比可见半径大 1，是因为区块边缘的方块要查隔壁区块的方块
//! （否则接缝处会多出一堵墙）。这就是 `has_neighbors` 存在的原因：
//! **只有 8 个邻居都加载好的区块，才可以生成网格。**

pub mod block;
pub mod chunk;
pub mod coords;
pub mod mesher;
pub mod noise;
pub mod surface;
pub mod terrain;

use std::collections::HashMap;
use std::time::Instant;

use block::BlockId;
use chunk::Chunk;
use coords::{CHUNK_SIZE_Y, ChunkPos};
use surface::{ColumnStep, SolidSpan, SurfaceChunk};
use terrain::{MapKind, Terrain};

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

/// 区块的两种精度。
///
/// - `Full`    ：完整 16×512×16 方块数组（256 KiB），供全细节 mesh 与方块编辑
/// - `Surface` ：逐列实心区间（大小随洞穴与空岛数量变化），远景 LOD 用
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ChunkKind {
    Full,
    Surface,
}

#[derive(Clone, Copy)]
enum GenerationTarget {
    Full,
    Surface(ColumnStep),
}

pub enum ChunkSlot {
    Full(Box<Chunk>),
    Surface(Box<SurfaceChunk>),
}

impl ChunkSlot {
    #[inline]
    pub fn get(&self, x: usize, y: usize, z: usize) -> BlockId {
        match self {
            ChunkSlot::Full(c) => c.get(x, y, z),
            ChunkSlot::Surface(c) => c.get(x, y, z),
        }
    }

    #[inline]
    fn surface(&self) -> &SurfaceChunk {
        match self {
            ChunkSlot::Full(c) => c.surface(),
            ChunkSlot::Surface(c) => c,
        }
    }

    pub fn max_y(&self) -> usize {
        match self {
            ChunkSlot::Full(c) => c.max_y(),
            ChunkSlot::Surface(c) => c.max_y(),
        }
    }

    pub fn kind(&self) -> ChunkKind {
        match self {
            ChunkSlot::Full(_) => ChunkKind::Full,
            ChunkSlot::Surface(_) => ChunkKind::Surface,
        }
    }

    pub fn byte_size(&self) -> usize {
        match self {
            ChunkSlot::Full(c) => c.byte_size(),
            ChunkSlot::Surface(c) => c.byte_size(),
        }
    }
}

pub struct World {
    chunks: HashMap<ChunkPos, ChunkSlot>,
    terrain: Terrain,
    refined: Vec<ChunkPos>,
    memory_bytes: usize,
    /// 待生成的区块及目标精度，按由近到远排列。
    queue: Vec<(ChunkPos, GenerationTarget)>,
    cursor: usize,
    queue_center: Option<ChunkPos>,
    queue_detail: i32,
    queue_load: i32,
    /// 上一次检查「全细节区是否都升级完」时相机所在区块
    full_center: Option<ChunkPos>,
    full_count: usize,
    surface_count: usize,
}

impl World {
    pub fn new(seed: u32) -> Self {
        Self::with_map(seed, MapKind::Natural)
    }

    pub fn with_map(seed: u32, kind: MapKind) -> Self {
        Self {
            chunks: HashMap::new(),
            terrain: Terrain::new(seed, kind),
            refined: Vec::new(),
            memory_bytes: 0,
            queue: Vec::new(),
            cursor: 0,
            queue_center: None,
            queue_detail: -1,
            queue_load: -1,
            full_center: None,
            full_count: 0,
            surface_count: 0,
        }
    }

    pub fn slot(&self, pos: ChunkPos) -> Option<&ChunkSlot> {
        self.chunks.get(&pos)
    }

    /// 取完整区块（只有 `Full` 精度才有）。体素 mesher 必须用它。
    pub fn chunk(&self, pos: ChunkPos) -> Option<&Chunk> {
        match self.chunks.get(&pos) {
            Some(ChunkSlot::Full(c)) => Some(c),
            _ => None,
        }
    }

    pub fn chunks(&self) -> impl Iterator<Item = (&ChunkPos, &ChunkSlot)> {
        self.chunks.iter()
    }

    pub fn loaded_count(&self) -> usize {
        self.chunks.len()
    }

    pub fn set_generation_lod(&mut self, enabled: bool) {
        self.terrain.set_generation_lod(enabled);
        self.queue_center = None;
    }

    pub fn refined_this_frame(&self) -> &[ChunkPos] {
        &self.refined
    }

    pub fn full_count(&self) -> usize {
        self.full_count
    }

    pub fn surface_count(&self) -> usize {
        self.surface_count
    }

    /// 已加载地形数据的总字节数（估算）
    pub fn memory_bytes(&self) -> usize {
        self.memory_bytes
    }

    /// 还差多少个区块没生成
    pub fn pending_count(&self) -> usize {
        self.queue.len().saturating_sub(self.cursor)
    }

    /// **世界坐标**查方块，会跨区块。
    ///
    /// 未加载的区块返回空气：这样边缘会「多画」一层外表面，
    /// 视觉上被之后加载的邻区块挡住，属于安全的方向
    /// （反过来返回石头就会在接缝处留下空洞）。
    pub fn block_at(&self, wx: i32, wy: i32, wz: i32) -> BlockId {
        if wy < 0 || wy >= CHUNK_SIZE_Y as i32 {
            return block::AIR;
        }
        let pos = ChunkPos::from_block(wx, wz);
        match self.chunks.get(&pos) {
            Some(slot) => slot.get(
                ChunkPos::local_x(wx),
                wy as usize,
                ChunkPos::local_z(wz),
            ),
            None => block::AIR,
        }
    }

    fn column(&self, wx: i32, wz: i32) -> &[SolidSpan] {
        let pos = ChunkPos::from_block(wx, wz);
        self.chunks.get(&pos).map_or(&[], |slot| {
            slot.surface().column(ChunkPos::local_x(wx), ChunkPos::local_z(wz))
        })
    }

    /// 为保守的区块遮挡剔除采样地表与洞穴边界。
    pub(crate) fn occlusion_points(&self, pos: ChunkPos) -> Vec<glam::Vec3> {
        const GRID: [i32; 3] = [2, 8, 14];
        const MAX_POINTS: usize = 32;

        let (ox, oz) = pos.origin();
        let mut points = Vec::with_capacity(MAX_POINTS);
        let mut columns = Vec::with_capacity(GRID.len() * GRID.len());
        for z in GRID {
            for x in GRID {
                let column = self.column(ox + x, oz + z);
                columns.push((x, z, column));
                if let Some(top) = column.last() {
                    points.push(glam::Vec3::new(
                        (ox + x) as f32 + 0.5,
                        top.end as f32 - 0.02,
                        (oz + z) as f32 + 0.5,
                    ));
                }
            }
        }

        for (x, z, column) in columns {
            for pair in column.windows(2) {
                if pair[1].start - pair[0].end < 1 {
                    continue;
                }
                if points.len() + 2 > MAX_POINTS {
                    return points;
                }
                points.push(glam::Vec3::new(
                    (ox + x) as f32 + 0.5,
                    pair[0].end as f32 - 0.02,
                    (oz + z) as f32 + 0.5,
                ));
                points.push(glam::Vec3::new(
                    (ox + x) as f32 + 0.5,
                    pair[1].start as f32 + 0.02,
                    (oz + z) as f32 + 0.5,
                ));
            }
        }
        points
    }

    /// 沿 XZ 列追踪，并检查射线高度区间是否与实心段相交。
    /// 未加载列和树叶按可通视处理，避免错误剔除。
    pub(crate) fn ray_occluded(&self, from: [f32; 3], to: glam::Vec3) -> bool {
        const END_MARGIN: f32 = 1.0;
        const MAX_COLUMNS: usize = 4096;

        let delta = [to.x - from[0], to.y - from[1], to.z - from[2]];
        let length = (delta[0] * delta[0] + delta[1] * delta[1] + delta[2] * delta[2]).sqrt();
        if !length.is_finite() || length <= END_MARGIN {
            return false;
        }
        let end_t = 1.0 - END_MARGIN / length;

        let step_x = if delta[0] > 0.0 {
            1
        } else if delta[0] < 0.0 {
            -1
        } else {
            0
        };
        let step_z = if delta[2] > 0.0 {
            1
        } else if delta[2] < 0.0 {
            -1
        } else {
            0
        };
        let mut cell_x = from[0].floor() as i32;
        let mut cell_z = from[2].floor() as i32;
        if step_x < 0 && from[0] == cell_x as f32 {
            cell_x -= 1;
        }
        if step_z < 0 && from[2] == cell_z as f32 {
            cell_z -= 1;
        }

        let (delta_x, mut next_x) = if step_x == 0 {
            (f32::INFINITY, f32::INFINITY)
        } else {
            let boundary = if step_x > 0 { cell_x + 1 } else { cell_x };
            (1.0 / delta[0].abs(), (boundary as f32 - from[0]) / delta[0])
        };
        let (delta_z, mut next_z) = if step_z == 0 {
            (f32::INFINITY, f32::INFINITY)
        } else {
            let boundary = if step_z > 0 { cell_z + 1 } else { cell_z };
            (1.0 / delta[2].abs(), (boundary as f32 - from[2]) / delta[2])
        };

        let mut t = 0.0;
        for _ in 0..MAX_COLUMNS {
            let next_t = next_x.min(next_z).min(end_t);
            let y0 = from[1] + delta[1] * t;
            let y1 = from[1] + delta[1] * next_t;
            let ray_min_y = y0.min(y1);
            let ray_max_y = y0.max(y1);

            for span in self.column(cell_x, cell_z) {
                if !block::info(span.base).blocks_sight && !span.grassy {
                    continue;
                }
                let span_min_y = span.start as f32;
                let span_max_y = span.end as f32;
                let intersects = if (ray_max_y - ray_min_y).abs() < f32::EPSILON {
                    ray_min_y >= span_min_y && ray_min_y < span_max_y
                } else {
                    ray_max_y > span_min_y && ray_min_y < span_max_y
                };
                if intersects {
                    return true;
                }
            }

            if next_t >= end_t {
                return false;
            }
            if next_x < next_z {
                cell_x += step_x;
                t = next_x;
                next_x += delta_x;
            } else if next_z < next_x {
                cell_z += step_z;
                t = next_z;
                next_z += delta_z;
            } else {
                cell_x += step_x;
                cell_z += step_z;
                t = next_x;
                next_x += delta_x;
                next_z += delta_z;
            }
        }

        false
    }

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

    fn make_full(&mut self, pos: ChunkPos) {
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
        let far_band = i64::from((outer - detail).max(0));
        let medium2 = (i64::from(detail) + far_band / 3).pow(2);
        let coarse2 = (i64::from(detail) + 2 * far_band / 3).pow(2);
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
                        } else if d2 <= medium2 {
                            ColumnStep::Two
                        } else if d2 <= coarse2 {
                            ColumnStep::Four
                        } else {
                            ColumnStep::Eight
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

    /// 8 个邻居是否都已加载。网格生成必须等这个条件成立，
    /// 否则区块边缘的遮挡判断和 AO 都会算错。
    pub fn has_neighbors(&self, pos: ChunkPos) -> bool {
        for dz in -1..=1 {
            for dx in -1..=1 {
                if dx == 0 && dz == 0 {
                    continue;
                }
                if !self
                    .chunks
                    .contains_key(&ChunkPos::new(pos.x + dx, pos.z + dz))
                {
                    return false;
                }
            }
        }
        true
    }
}

impl Default for World {
    fn default() -> Self {
        Self::new(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::coords::{CHUNK_SIZE_X, CHUNK_SIZE_Z};

    #[test]
    fn occlusion_map_has_hidden_and_visible_targets_from_spawn() {
        let mut world = World::with_map(0, MapKind::OcclusionTest);
        for z in -2..=3 {
            for x in 0..=2 {
                let pos = ChunkPos::new(x, z);
                let surface = world.terrain.generate_surface(pos);
                world.chunks.insert(pos, ChunkSlot::Surface(Box::new(surface)));
            }
        }
        let eye = [8.0, 40.0, 56.0];
        // Probe the front faces of the towers, not points buried inside them.
        for (x, y, hidden) in [(8, 40, true), (8, 84, false), (46, 40, false)] {
            assert_ne!(world.block_at(x, y, -17), block::AIR);
            assert_eq!(world.ray_occluded(eye, glam::Vec3::new(x as f32, y as f32, -16.0)), hidden);
        }
    }

    #[test]
    fn initial_stream_loads_nearby_chunks_within_the_frame_budget() {
        let mut world = World::new(20261205);
        let center = ChunkPos::new(-1, 0);
        let deadline = Instant::now() + std::time::Duration::from_secs(10);

        world.stream(center, 16, 192, 2, 12, Instant::now());
        assert_eq!(world.loaded_count(), 0);
        world.stream(center, 16, 192, 2, 12, deadline);
        assert!(world.chunk(center).is_some());
        assert_eq!((world.loaded_count(), world.full_count()), (2, 2));

        for _ in 0..4 {
            world.stream(center, 16, 192, 2, 12, deadline);
        }
        assert!(world.has_neighbors(center));
        assert_eq!(world.full_count(), 10);
        assert!(world.pending_count() > 100_000);
    }

    #[test]
    fn generation_setting_replaces_distant_data_without_moving_the_camera() {
        let center = ChunkPos::new(0, 0);
        let far = ChunkPos::new(6, 0);
        let mut world = World::new(20261205);
        for (setting, expected) in [(false, ColumnStep::Exact), (true, ColumnStep::Four), (false, ColumnStep::Exact)] {
            world.set_generation_lod(setting);
            world.stream(center, 0, 6, 200, 200, Instant::now() + std::time::Duration::from_secs(30));
            let Some(ChunkSlot::Surface(s)) = world.slot(far) else { panic!("missing far chunk"); };
            assert_eq!(s.step, expected);
            assert!(world.chunk(center).is_some());
        }
    }

    #[test]
    fn generation_lod_stream_refines_to_the_original_world() {
        let seed = 20261205;
        let pos = ChunkPos::new(-22, 0);
        let mut world = World::with_map(seed, MapKind::GenerationLod);
        let exact = Terrain::new(seed, MapKind::Natural).generate_chunk(pos);
        let deadline = || Instant::now() + std::time::Duration::from_secs(30);
        for (cx, step) in [(0, ColumnStep::Eight), (-6, ColumnStep::Four), (-12, ColumnStep::Two)] {
            world.stream(ChunkPos::new(cx, 0), 0, 24, 200, 3000, deadline());
            let Some(ChunkSlot::Surface(far)) = world.slot(pos) else {
                panic!("missing distant surface");
            };
            assert_eq!(far.step, step);
            assert!((0..CHUNK_SIZE_Z).any(|z| {
                (0..CHUNK_SIZE_X).any(|x| far.column(x, z) != exact.surface().column(x, z))
            }));
        }
        world.stream(pos, 0, 24, 1, 0, deadline());
        assert!(world.refined_this_frame().contains(&pos));
        let near = world.chunk(pos).unwrap();
        for z in 0..CHUNK_SIZE_Z {
            for x in 0..CHUNK_SIZE_X {
                for y in 0..CHUNK_SIZE_Y {
                    assert_eq!(near.get(x, y, z), exact.get(x, y, z));
                }
            }
        }
    }

    #[test]
    fn upgrading_a_surface_keeps_its_spans_and_occupancy() {
        let pos = ChunkPos::new(-2, 1);
        let (x, z) = pos.origin();
        let mut world = World::new(20261205);
        let surface = world.terrain.generate_surface(pos);
        let spans = surface.column(0, 0).to_vec();
        world.chunks.insert(pos, ChunkSlot::Surface(Box::new(surface)));
        world.surface_count = 1;
        let before: Vec<_> = (0..CHUNK_SIZE_Y as i32).map(|y| world.block_at(x, y, z)).collect();

        world.make_full(pos);

        assert_eq!((world.full_count(), world.surface_count()), (1, 0));
        assert_eq!(world.column(x, z), spans);
        for (y, id) in before.into_iter().enumerate() {
            assert_eq!(world.block_at(x, y as i32, z), id);
        }
    }

    fn world_with_wall(
        pos: ChunkPos,
        block_id: BlockId,
        opening_z: Option<i32>,
    ) -> World {
        let mut world = World::new(0);
        let mut surface = SurfaceChunk::new();
        for z in 0..CHUNK_SIZE_Z as i32 {
            for x in 0..CHUNK_SIZE_X as i32 {
                if x == 6 && opening_z != Some(z) {
                    surface.push_column(&[SolidSpan {
                        start: 0,
                        end: CHUNK_SIZE_Y as u16,
                        base: block_id,
                        grassy: false,
                    }]);
                } else {
                    surface.push_column(&[]);
                }
            }
        }
        world
            .chunks
            .insert(pos, ChunkSlot::Surface(Box::new(surface)));
        world
    }

    #[test]
    fn line_of_sight_detects_solid_walls_but_respects_openings() {
        let from = [2.5, 10.0, 8.5];
        let to = glam::Vec3::new(13.5, 10.0, 8.5);

        let pos = ChunkPos::new(0, 0);
        assert!(world_with_wall(pos, block::STONE, None).ray_occluded(from, to));
        assert!(!world_with_wall(pos, block::STONE, Some(8)).ray_occluded(from, to));
    }

    #[test]
    fn cutout_foliage_does_not_count_as_a_solid_sight_blocker() {
        let world = world_with_wall(ChunkPos::new(0, 0), block::OAK_LEAVES, None);

        assert!(!world.ray_occluded([2.5, 10.0, 8.5], glam::Vec3::new(13.5, 10.0, 8.5)));
    }

    #[test]
    fn unloaded_columns_are_treated_as_open() {
        let world = World::new(0);

        assert!(!world.ray_occluded([-2.5, 10.0, 8.5], glam::Vec3::new(13.5, 10.0, 8.5)));
    }

    #[test]
    fn line_of_sight_works_across_negative_chunk_coordinates() {
        let world = world_with_wall(ChunkPos::new(-1, 0), block::STONE, None);

        assert!(world.ray_occluded(
            [-14.5, 10.0, 8.5],
            glam::Vec3::new(-1.5, 10.0, 8.5)
        ));
    }

    #[test]
    fn occlusion_samples_include_cave_floor_and_ceiling_surfaces() {
        let mut world = World::new(0);
        let mut surface = SurfaceChunk::new();
        let spans = [
            SolidSpan {
                start: 0,
                end: 5,
                base: block::STONE,
                grassy: false,
            },
            SolidSpan {
                start: 10,
                end: 20,
                base: block::STONE,
                grassy: false,
            },
        ];
        for _ in 0..CHUNK_SIZE_X * CHUNK_SIZE_Z {
            surface.push_column(&spans);
        }
        world
            .chunks
            .insert(ChunkPos::new(0, 0), ChunkSlot::Surface(Box::new(surface)));

        let samples = world.occlusion_points(ChunkPos::new(0, 0));
        assert!(samples.iter().any(|point| (point.y - 4.98).abs() < 0.001));
        assert!(samples.iter().any(|point| (point.y - 10.02).abs() < 0.001));
    }

    #[test]
    fn fixed_occlusion_workload_benchmark() {
        use std::hint::black_box;

        const WARMUP: usize = 10;
        const BATCHES: usize = 7;
        const ITERATIONS: usize = 50;

        let mut world = World::new(20261205);
        for z in -3..=3 {
            for x in -3..=3 {
                let pos = ChunkPos::new(x, z);
                let surface = world.terrain.generate_surface(pos);
                world
                    .chunks
                    .insert(pos, ChunkSlot::Surface(Box::new(surface)));
            }
        }
        let mut targets = Vec::new();
        for z in -2..=2 {
            for x in -2..=2 {
                let pos = ChunkPos::new(x, z);
                let points = world.occlusion_points(pos);
                if !points.is_empty() {
                    let mesh = mesher::build_mesh(&world, pos, true, [0; 3], 1).unwrap();
                    targets.push((pos, points, mesh.indices.len() / 3));
                }
            }
        }
        let from = [-8.0, 96.0, -8.0];
        let camera_xz = glam::Vec2::new(from[0], from[2]);
        let occluded: Vec<_> = targets
            .iter()
            .map(|(pos, points, _)| {
                let center = glam::Vec2::new(
                    pos.x as f32 * CHUNK_SIZE_X as f32 + CHUNK_SIZE_X as f32 * 0.5,
                    pos.z as f32 * CHUNK_SIZE_Z as f32 + CHUNK_SIZE_Z as f32 * 0.5,
                );
                camera_xz.distance(center) > 32.0
                    && points.iter().all(|point| world.ray_occluded(from, *point))
            })
            .collect();
        assert!(!targets.is_empty());
        let occluded_count = occluded.iter().filter(|occluded| **occluded).count();
        assert!(occluded_count > 0);
        assert!(occluded_count < targets.len());
        let total_triangles: usize = targets.iter().map(|(_, _, triangles)| triangles).sum();
        let culled_triangles: usize = targets
            .iter()
            .zip(&occluded)
            .filter_map(|((_, _, triangles), occluded)| occluded.then_some(*triangles))
            .sum();
        assert!(total_triangles > 0);

        for _ in 0..WARMUP {
            let mut triangles = 0usize;
            for ((pos, points, chunk_triangles), expected) in targets.iter().zip(&occluded) {
                let center = glam::Vec2::new(
                    pos.x as f32 * CHUNK_SIZE_X as f32 + CHUNK_SIZE_X as f32 * 0.5,
                    pos.z as f32 * CHUNK_SIZE_Z as f32 + CHUNK_SIZE_Z as f32 * 0.5,
                );
                let hidden = camera_xz.distance(center) > 32.0
                    && points.iter().all(|point| world.ray_occluded(from, *point));
                assert_eq!(hidden, *expected);
                if !hidden {
                    triangles += *chunk_triangles;
                }
            }
            black_box(triangles);
        }

        let mut baseline_batch_us = Vec::with_capacity(BATCHES);
        let mut occlusion_batch_us = Vec::with_capacity(BATCHES);
        for _ in 0..BATCHES {
            let start = Instant::now();
            for _ in 0..ITERATIONS {
                let triangles: usize = targets
                    .iter()
                    .map(|(_, _, chunk_triangles)| *chunk_triangles)
                    .sum();
                black_box(triangles);
            }
            baseline_batch_us.push(
                start.elapsed().as_secs_f64() * 1_000_000.0 / (ITERATIONS * targets.len()) as f64,
            );

            let start = Instant::now();
            for _ in 0..ITERATIONS {
                let mut triangles = 0usize;
                for ((pos, points, chunk_triangles), expected) in
                    targets.iter().zip(&occluded)
                {
                    let center = glam::Vec2::new(
                        pos.x as f32 * CHUNK_SIZE_X as f32 + CHUNK_SIZE_X as f32 * 0.5,
                        pos.z as f32 * CHUNK_SIZE_Z as f32 + CHUNK_SIZE_Z as f32 * 0.5,
                    );
                    let hidden = camera_xz.distance(center) > 32.0
                        && points.iter().all(|point| world.ray_occluded(from, *point));
                    debug_assert_eq!(hidden, *expected);
                    if !hidden {
                        triangles += *chunk_triangles;
                    }
                }
                black_box(triangles);
            }
            occlusion_batch_us.push(
                start.elapsed().as_secs_f64() * 1_000_000.0 / (ITERATIONS * targets.len()) as f64,
            );
        }
        baseline_batch_us.sort_by(f64::total_cmp);
        occlusion_batch_us.sort_by(f64::total_cmp);
        eprintln!(
            "fixed occlusion CPU comparison: no-cull bookkeeping {:.3} us/chunk, \
             LOS classification {:.2} us/chunk; \
             culled {}/{} chunks, {} of {} triangles ({:.1}%)",
            baseline_batch_us[BATCHES / 2],
            occlusion_batch_us[BATCHES / 2],
            occluded_count,
            targets.len(),
            culled_triangles,
            total_triangles,
            culled_triangles as f64 * 100.0 / total_triangles as f64
        );
    }
}
