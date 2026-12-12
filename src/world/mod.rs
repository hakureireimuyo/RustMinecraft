//! 世界层：纯 CPU 数据结构 + 几何生成，**不碰 GPU**。
//!
//! 子模块分工：
//! - `coords`  : 世界坐标 / 区块坐标 / 局部坐标的换算（坐标系是第一大坑）
//! - `block`   : 方块 ID 与属性表（贴图层、颜色乘数）
//! - `chunk`   : 16×512×16 的方块数组
//! - `terrain` : 地形生成（纯函数，相同生成参数 = 相同地形）
//! - `mesher`  : 区块 → 顶点/索引（面剔除 + 贪心合并 + AO）
//! - `streaming`：按帧预算加载、升级和卸载区块
//! - `occlusion`：区块遮挡采样与视线查询
//!
//! # 流式加载
//!
//! 世界是「无限」的：地形生成是纯函数，任意区块坐标都能现算。
//! 所以 `World` 只需要维护一个「当前已加载的区块集合」：
//!
//! ```text
//! 每帧：
//!   stream 按预算补齐加载半径 R+1 内的区块，供邻居查询使用
//!   重建队列时卸载半径 R+2 外的区块，避免频繁抖动
//! ```
//!
//! 生成半径比可见半径大 1，是因为区块边缘的方块要查隔壁区块的方块
//! （否则接缝处会多出一堵墙）。这就是 `has_neighbors` 存在的原因：
//! **只有 8 个邻居都加载好的区块，才可以生成网格。**

mod bake;
mod binary;
pub mod block;
pub mod chunk;
pub mod coords;
pub mod mesher;
pub mod noise;
mod occlusion;
pub mod scene;
pub mod spec;
mod store;
mod streaming;
#[cfg(feature = "rerun")]
pub(crate) mod viz;
pub mod surface;
pub mod terrain;

use std::collections::HashMap;

use block::BlockId;
use chunk::Chunk;
use coords::{CHUNK_SIZE_Y, ChunkPos};
use surface::{ColumnStep, SolidSpan, SurfaceChunk};
mod source;
pub use source::{Algorithm, MapKind};
pub use store::ChunkStore;
use source::TerrainSource;
use terrain::TerrainConfig;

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
    terrain: TerrainSource,
    /// 地形缓存；预览、导出和匿名的临时世界没有。
    store: Option<ChunkStore>,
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
    pub fn preview(config: TerrainConfig, kind: MapKind, profile: crate::preview::Preview) -> Self {
        let mut world = Self::with_map(config, kind);
        let half = profile.size.half_chunks();
        for z in -half..half {
            world.generate_batch((-half..half).map(|x| {
                (ChunkPos::new(x, z), GenerationTarget::Surface(profile.generation))
            }), &mut Vec::new());
        }
        world
    }

    pub fn new(seed: u32) -> Self {
        Self::with_map(TerrainConfig::from_seed(seed), MapKind::Natural)
    }

    pub fn with_map(config: TerrainConfig, kind: MapKind) -> Self {
        Self {
            chunks: HashMap::new(),
            terrain: TerrainSource::new(config, kind),
            store: None,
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

    /// 带磁盘缓存的流式世界：生成的列数据写入 `store`，启动时优先读回。
    pub fn with_store(config: TerrainConfig, kind: MapKind, store: ChunkStore) -> Self {
        Self {
            store: Some(store),
            ..Self::with_map(config, kind)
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
mod tests;
