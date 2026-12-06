//! 世界层：纯 CPU 数据结构 + 几何生成，**不碰 GPU**。
//!
//! 子模块分工：
//! - `coords`  : 世界坐标 / 区块坐标 / 局部坐标的换算（坐标系是第一大坑）
//! - `block`   : 方块 ID 与属性表（贴图层、颜色乘数）
//! - `chunk`   : 16×128×16 的方块数组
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

use block::BlockId;
use chunk::Chunk;
use coords::{CHUNK_SIZE_Y, ChunkPos};
use surface::SurfaceChunk;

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
/// - `Full`    ：完整 16×256×16 方块数组（128 KB），供全细节 mesh 与方块编辑
/// - `Surface` ：只有逐列高度 + 顶层方块（~1 KB），远景 LOD 用
///
/// 远景用 `Surface` 是「超远视距」的前提：
/// 半径 96 区块一共 3.7 万个区块，全用 Full 要 4.7 GB，
/// 用 Surface 只要 37 MB。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ChunkKind {
    Full,
    Surface,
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
    pub fn height(&self, x: usize, z: usize) -> usize {
        match self {
            ChunkSlot::Full(c) => c.column_height(x, z),
            ChunkSlot::Surface(c) => c.column_height(x, z),
        }
    }

    #[inline]
    pub fn top_id(&self, x: usize, z: usize) -> BlockId {
        match self {
            ChunkSlot::Full(c) => c.column_top_id(x, z),
            ChunkSlot::Surface(c) => c.column_top_id(x, z),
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
    seed: u32,
    /// 待生成的区块，已按「由近到远」排好；`true` = 需要全细节
    queue: Vec<(ChunkPos, bool)>,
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
        Self {
            chunks: HashMap::new(),
            seed,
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

    pub fn seed(&self) -> u32 {
        self.seed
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

    pub fn full_count(&self) -> usize {
        self.full_count
    }

    pub fn surface_count(&self) -> usize {
        self.surface_count
    }

    /// 已加载地形数据的总字节数（估算）
    pub fn memory_bytes(&self) -> usize {
        self.chunks.values().map(|s| s.byte_size()).sum()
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

    /// 该世界坐标所在列的地表高度与顶部方块（未加载返回 `(0, AIR)`）。
    ///
    /// 这是 LOD mesher 的主要数据入口：所有「找一根柱子多高」的活
    /// 都变成一次 HashMap 查询 + 一次数组读，不再逐层扫。
    pub fn column(&self, wx: i32, wz: i32) -> (usize, BlockId) {
        let pos = ChunkPos::from_block(wx, wz);
        match self.chunks.get(&pos) {
            Some(slot) => {
                let (x, z) = (ChunkPos::local_x(wx), ChunkPos::local_z(wz));
                (slot.height(x, z), slot.top_id(x, z))
            }
            None => (0, block::AIR),
        }
    }

    /// 流式生成：按由近到远的顺序，补上缺失的区块。
    ///
    /// - `detail_radius` 以内（+1 圈邻居）生成 **完整** 区块
    /// - `detail_radius` 到 `load_radius` 之间生成 **表面** 区块
    ///
    /// 每帧只花 `budget_full` / `budget_surface` 个名额，
    /// 所以相机移动时不会卡顿；启动时传一个很大的预算就能一次生成完。
    pub fn stream(
        &mut self,
        center: ChunkPos,
        detail_radius: i32,
        load_radius: i32,
        budget_full: usize,
        budget_surface: usize,
    ) {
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
        }

        // 全细节区必须全部是完整区块。
        //
        // 待办队列只在相机移动超过 QUEUE_SLACK 时才重建，
        // 中间这段慢速移动里，新进入全细节区的 Surface 区块不会被队列覆盖，
        // 于是渲染层拿着 step=1 却只能拿到高度图 —— 表现为「靠近才补全」。
        // 所以这里单独按相机位置补一遍升级。
        if self.full_center != Some(center) {
            self.full_center = Some(center);
            self.upgrade_full_region(center, detail_radius + FULL_MARGIN, budget_full);
        }

        let mut made_full = 0usize;
        let mut made_surface = 0usize;

        while self.cursor < self.queue.len() {
            let (pos, want_full) = self.queue[self.cursor];
            let satisfied = match self.chunks.get(&pos) {
                Some(ChunkSlot::Full(_)) => true,
                // 只有 Surface 不够 —— 需要升级成全细节
                Some(ChunkSlot::Surface(_)) => !want_full,
                None => false,
            };
            if satisfied {
                self.cursor += 1;
                continue;
            }

            if want_full {
                if made_full >= budget_full {
                    break;
                }
                let chunk = terrain::generate_chunk(pos, self.seed);
                self.chunks.insert(pos, ChunkSlot::Full(Box::new(chunk)));
                self.full_count += 1;
                made_full += 1;
            } else {
                if made_surface >= budget_surface {
                    break;
                }
                let chunk = terrain::generate_surface(pos, self.seed);
                self.chunks.insert(pos, ChunkSlot::Surface(Box::new(chunk)));
                self.surface_count += 1;
                made_surface += 1;
            }
            self.cursor += 1;
        }
    }

    /// 把全细节区里精度不够的区块升级成完整区块。
    ///
    /// 预算用不完就下一帧接着补（把 `full_center` 清空让它重新扫）。
    fn upgrade_full_region(&mut self, center: ChunkPos, radius: i32, budget: usize) {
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
                if made >= budget {
                    // 这一帧的额度用完了，下一帧从头再扫（已 Full 的会直接跳过）
                    self.full_center = None;
                    return;
                }
                let chunk = terrain::generate_chunk(pos, self.seed);
                if let Some(old) = self.chunks.insert(pos, ChunkSlot::Full(Box::new(chunk))) {
                    if old.kind() == ChunkKind::Surface {
                        self.surface_count -= 1;
                    }
                }
                self.full_count += 1;
                made += 1;
            }
        }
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
        let side = (2 * outer + 1) as usize;
        let mut queue = Vec::with_capacity(side * side);

        for ring in 0..=outer {
            for dz in -ring..=ring {
                for dx in -ring..=ring {
                    if dx.abs() != ring && dz.abs() != ring {
                        continue;
                    }
                    let d2 = (dx as i64) * (dx as i64) + (dz as i64) * (dz as i64);
                    if d2 > outer2 {
                        continue;
                    }
                    let pos = ChunkPos::new(center.x + dx, center.z + dz);
                    let want_full = d2 <= detail2;
                    queue.push((pos, want_full));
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
