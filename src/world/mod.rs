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
pub mod terrain;

use std::collections::HashMap;

use block::BlockId;
use chunk::Chunk;
use coords::{CHUNK_SIZE_Y, ChunkPos};

pub struct World {
    chunks: HashMap<ChunkPos, Chunk>,
    seed: u32,
}

impl World {
    pub fn new(seed: u32) -> Self {
        Self {
            chunks: HashMap::new(),
            seed,
        }
    }

    pub fn seed(&self) -> u32 {
        self.seed
    }

    pub fn chunk(&self, pos: ChunkPos) -> Option<&Chunk> {
        self.chunks.get(&pos)
    }

    pub fn chunk_mut(&mut self, pos: ChunkPos) -> Option<&mut Chunk> {
        self.chunks.get_mut(&pos)
    }

    pub fn insert(&mut self, pos: ChunkPos, chunk: Chunk) {
        self.chunks.insert(pos, chunk);
    }

    /// 遍历所有已加载区块（顺序不确定）
    pub fn chunks(&self) -> impl Iterator<Item = (&ChunkPos, &Chunk)> {
        self.chunks.iter()
    }

    pub fn loaded_count(&self) -> usize {
        self.chunks.len()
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
            Some(chunk) => chunk.get_local(
                ChunkPos::local_x(wx) as i32,
                wy,
                ChunkPos::local_z(wz) as i32,
            ),
            None => block::AIR,
        }
    }

    /// 生成单个区块（若尚未存在）。返回是否真的生成了。
    pub fn ensure_chunk(&mut self, pos: ChunkPos) -> bool {
        if self.chunks.contains_key(&pos) {
            return false;
        }
        let chunk = terrain::generate_chunk(pos, self.seed);
        self.chunks.insert(pos, chunk);
        true
    }

    /// 生成以 `center` 为中心、半径 `radius` 的方形区域（共 (2r+1)² 个区块）。
    pub fn generate_area(&mut self, center: ChunkPos, radius: i32) {
        for cz in center.z - radius..=center.z + radius {
            for cx in center.x - radius..=center.x + radius {
                self.ensure_chunk(ChunkPos::new(cx, cz));
            }
        }
    }

    /// 卸载超出半径的区块（保留半径比生成半径大一些，避免来回抖动）。
    pub fn unload_outside(&mut self, center: ChunkPos, radius: i32) {
        self.chunks
            .retain(|pos, _| (pos.x - center.x).abs() <= radius && (pos.z - center.z).abs() <= radius);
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
