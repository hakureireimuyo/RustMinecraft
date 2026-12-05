//! 世界层：纯 CPU 数据结构 + 几何生成，**不碰 GPU**。
//!
//! 分层意义：世界数据可以脱离显卡单独测试（生成器、mesher 都能单测），
//! 渲染层只是消费者的下游。
//!
//! 子模块分工：
//! - `coords`  : 世界坐标 / 区块坐标 / 局部坐标的换算（坐标系是第一大坑）
//! - `block`   : 方块 ID 与属性表
//! - `chunk`   : 16×64×16 的方块数组
//! - `terrain` : 地形生成（确定性函数）
//! - `mesher`  : 区块 → 顶点/索引（**遮挡面剔除**）
//!
//! `World` 是唯一知道「区块之间如何相邻」的地方：mesher 查边界邻居时必须经过它。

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
}

impl World {
    pub fn new() -> Self {
        Self {
            chunks: HashMap::new(),
        }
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

    /// 遍历所有区块（顺序不确定，渲染层不关心）
    pub fn chunks(&self) -> impl Iterator<Item = (&ChunkPos, &Chunk)> {
        self.chunks.iter()
    }

    /// **世界坐标**查方块，会跨区块。
    ///
    /// 未加载的区块返回空气：这样区块边缘会「多画」一层外表面，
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

    /// 生成以原点为中心的 `radius` 圈区块（正方形，共 (2r+1)² 个）。
    pub fn generate(&mut self, seed: u32, radius: i32) {
        for cz in -radius..=radius {
            for cx in -radius..=radius {
                let pos = ChunkPos::new(cx, cz);
                let chunk = terrain::generate_chunk(pos, seed);
                self.chunks.insert(pos, chunk);
            }
        }
    }
}

impl Default for World {
    fn default() -> Self {
        Self::new()
    }
}
