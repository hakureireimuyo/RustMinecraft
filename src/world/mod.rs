//! 世界层：纯 CPU 数据结构 + 几何生成，**不碰 GPU**。
//!
//! 子模块分工：
//! - `coords`  : 世界坐标 / 区块坐标 / 局部坐标的换算（坐标系是第一大坑）
//! - `block`   : 方块 ID 与属性表（贴图层、颜色乘数）
//! - `chunk`   : 精确列 + 稀疏 16³ 体素区段
//! - `terrain` : 地形生成（纯函数，相同生成参数 = 相同地形）
//! - `mesher`  : 区块 → 顶点/索引（面剔除 + 贪心合并 + AO）
//! - `streaming`：按帧预算加载、升级和卸载区块
//! - `occlusion`：区块遮挡采样与视线查询
//! - `vegetation`：分层生态与植被查询（树木、草本与花田）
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
mod database;
pub(crate) use database::maintenance;
pub mod block;
pub mod chunk;
pub mod light;
pub mod coords;
pub mod mesher;
mod occlusion;
pub mod scene;
mod selection;
pub mod spec;
pub mod state;
mod store;
mod streaming;
#[cfg(feature = "rerun")]
pub(crate) mod viz;
pub mod surface;
pub mod terrain;
pub mod vegetation;

use std::collections::HashMap;
use std::sync::Arc;

use block::BlockId;
use chunk::Chunk;
use coords::ChunkPos;
use crate::units::WorldBounds;
use surface::{ColumnStep, SolidSpan, SurfaceChunk};
mod source;
pub use source::{Algorithm, MapKind};
pub(crate) const FLAT_FLOOR: u16 = source::FLAT.end;
pub use store::{CacheKey, ChunkStore};
use source::TerrainSource;
use terrain::TerrainConfig;
use terrain::tile::{
    TILE_SUMMARY_VERSION,
    scheduler::{TileIdentity, TileScheduler},
};
use streaming::StreamState;
use vegetation::{
    PlantSource, VEGETATION_VERSION,
    scheduler::{SharedVegetationSource, VegetationIdentity, VegetationScheduler},
};

/// 区块的两种精度。
///
/// - `Full`    ：精确列 + 按需物化的 16³ 稀疏区段，供全细节 mesh 与方块查询
/// - `Surface` ：逐列实心区间（大小随洞穴与空岛数量变化），远景 LOD 用
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ChunkKind {
    Full,
    Surface,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GenerationTarget {
    Full,
    Surface(ColumnStep),
}

#[derive(Clone, Copy, Debug, Default)]
pub struct StreamStats {
    pub queue_depth: usize,
    /// 队首未完成任务的等待时间；队列为空时为 0。
    pub oldest_task_ms: f32,
    pub dropped_camera_move: u64,
    pub dropped_radius_change: u64,
    pub cache_hits: u64,
    pub cache_misses: u64,
    pub in_flight: usize,
    pub io_in_flight: usize,
    pub reserved_bytes: usize,
    pub max_reserved_bytes_seen: usize,
    pub dropped_stale: u64,
    pub deferred_backpressure: u64,
    pub cache_saves_dropped: u64,
    pub io_errors: u64,
}

impl StreamStats {
    pub fn cache_hit_rate(&self) -> f32 {
        let total = self.cache_hits + self.cache_misses;
        if total == 0 {
            0.0
        } else {
            self.cache_hits as f32 / total as f32
        }
    }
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
    pub(crate) fn surface(&self) -> &SurfaceChunk {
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

fn vegetation_world_id(seed: u32, height: usize, kind: &MapKind) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for byte in kind.name().as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash ^= u64::from(seed);
    hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    hash ^ (height as u64)
}

pub struct World {
    chunks: HashMap<ChunkPos, ChunkSlot>,
    terrain: Arc<TerrainSource>,
    height: usize,
    /// 地形缓存；预览、导出和匿名的临时世界没有。
    store: Option<Arc<ChunkStore>>,
    database: Option<database::Runtime>,
    pub(crate) storage_error: Option<String>,
    pub(crate) autosave_error: Option<String>,
    edited: Vec<ChunkPos>,
    pinned: std::collections::HashSet<ChunkPos>,
    memory_bytes: usize,
    stream: StreamState,
    tiles: TileScheduler,
    vegetation: VegetationScheduler,
    full_count: usize,
    surface_count: usize,
}

impl World {
    pub(crate) fn environment(&self, x: f32, z: f32, seconds: f32) -> terrain::Environment {
        match self.terrain.as_ref() {
            TerrainSource::Generated { terrain, .. } => terrain.environment(x, z, seconds),
            TerrainSource::Superflat { .. } | TerrainSource::Stored { .. } => {
                terrain::Environment::default()
            }
        }
    }

    pub(crate) fn dynamic_params(&self) -> mc_nature::DynamicParams {
        match self.terrain.as_ref() {
            TerrainSource::Generated { terrain, .. } => terrain.config.dynamic,
            TerrainSource::Superflat { .. } | TerrainSource::Stored { .. } => {
                mc_nature::DynamicParams::default()
            }
        }
    }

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
        let height = config.height;
        let world_id = vegetation_world_id(config.seed, height, &kind);
        let terrain = Arc::new(TerrainSource::new(config, kind));
        let vegetation_source: SharedVegetationSource = match terrain.as_ref() {
            TerrainSource::Superflat { .. } | TerrainSource::Stored { .. } => {
                Arc::new(PlantSource::empty(config.seed))
            }
            TerrainSource::Generated { terrain, .. } => {
                Arc::new(PlantSource::on_terrain(config.seed, terrain.clone()))
            }
        };
        let vegetation = VegetationScheduler::new(
            vegetation_source,
            VegetationIdentity {
                world: world_id,
                seed: config.seed,
                version: VEGETATION_VERSION,
            },
        );
        let tiles = TileScheduler::new(
            terrain.clone(),
            TileIdentity {
                world: world_id,
                height,
                version: TILE_SUMMARY_VERSION,
            },
        );
        Self {
            chunks: HashMap::new(),
            terrain,
            height,
            store: None,
            database: None,
            storage_error: None,
            autosave_error: None,
            edited: Vec::new(),
            pinned: Default::default(),
            memory_bytes: 0,
            stream: StreamState::new(),
            tiles,
            vegetation,
            full_count: 0,
            surface_count: 0,
        }
    }

    pub fn vegetation(&self) -> &VegetationScheduler {
        &self.vegetation
    }

    pub fn vegetation_mut(&mut self) -> &mut VegetationScheduler {
        &mut self.vegetation
    }

    pub fn tile_scheduler(&self) -> &TileScheduler {
        &self.tiles
    }

    pub fn tile_scheduler_mut(&mut self) -> &mut TileScheduler {
        &mut self.tiles
    }

    pub fn set_vegetation_source(
        &mut self,
        source: SharedVegetationSource,
        identity: VegetationIdentity,
    ) {
        self.vegetation.switch_source(source, identity);
    }

    /// 带磁盘缓存的流式世界：生成的列数据写入 `store`，启动时优先读回。
    pub fn with_store(config: TerrainConfig, kind: MapKind, store: ChunkStore) -> Self {
        assert_eq!(store.key().height(), config.height);
        assert_eq!(store.key().seed(), config.seed);
        Self {
            store: Some(Arc::new(store)),
            ..Self::with_map(config, kind)
        }
    }

    /// 可视化/性能日志读取最近一次流式队列的真实预算与丢弃统计。
    pub fn stream_limits(&self) -> streaming::StreamLimits {
        self.stream.limits
    }

    pub fn set_stream_limits(&mut self, limits: streaming::StreamLimits) {
        self.stream.limits = limits;
    }

    pub fn height(&self) -> usize {
        self.height
    }

    pub fn tile_summary(
        &self,
        key: terrain::tile::TileKey,
    ) -> Result<terrain::tile::TileSummary, String> {
        terrain::tile::saved_summary(&self.terrain, key, self.tiles.database.as_ref())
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

    /// Exact state only. A preview cannot establish even an empty voxel.
    pub fn state_at(&self, x: i32, y: i32, z: i32) -> Option<block::StateId> {
        let y = usize::try_from(y).ok()?;
        let sections = self.chunk(ChunkPos::from_block(x, z))?.sections();
        let side = sections.side();
        sections.voxel_state(
            y / side,
            [ChunkPos::local_x(x), y % side, ChunkPos::local_z(z)],
        )
    }

    pub fn chunks(&self) -> impl Iterator<Item = (&ChunkPos, &ChunkSlot)> {
        self.chunks.iter()
    }

    pub fn loaded_count(&self) -> usize {
        self.chunks.len()
    }

    pub fn set_generation_lod(&mut self, enabled: bool) {
        Arc::make_mut(&mut self.terrain).set_generation_lod(enabled);
        self.invalidate_stream();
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
        self.stream.pending
    }

    pub fn stream_stats(&self) -> StreamStats {
        self.build_stream_stats()
    }

    /// **世界坐标**查方块，会跨区块。
    ///
    /// 未加载的区块返回空气：这样边缘会「多画」一层外表面，
    /// 视觉上被之后加载的邻区块挡住，属于安全的方向
    /// （反过来返回石头就会在接缝处留下空洞）。
    pub fn block_at(&self, wx: i32, wy: i32, wz: i32) -> BlockId {
        if !WorldBounds::for_height(self.height).contains(wy) {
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

    /// 草本只依附实际草面，树干、树冠和空岛都不能作为地面。
    pub fn ground_height_at(&self, x: f32, z: f32) -> Option<f32> {
        let wx = x.floor() as i32;
        let wz = z.floor() as i32;
        let column = self.column(wx, wz);
        let ground = column.iter().find(|span| span.surface.supports_grass())?;
        let top = ground.end;
        if column.iter().any(|span| span.start <= top && span.end > top) {
            return None;
        }
        Some(f32::from(top))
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
