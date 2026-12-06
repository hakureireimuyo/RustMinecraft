//! 轻量区块：**只存表面**，不存整根 16×256×16 的方块柱。
//!
//! # 为什么要它
//!
//! 一个完整区块是 `16 × 256 × 16 = 65536` 个 `u16`，128 KB。
//! 视距 32 区块（半径）= `65² = 4225` 个区块 ≈ **540 MB**，
//! 光启动就要生成 2.7 亿个方块。超远视距下这完全不可行。
//!
//! 但远处的地形根本不需要体素：我们的地形是高度场（没有洞穴、没有悬空），
//! 一根柱子只要两个数就能完全描述：
//!
//! ```text
//! heights[col]  该列地表高度（y < height 都是实心的）
//! tops[col]     该列最上面的方块 id（决定贴图）
//! ```
//!
//! 16×16 × (2 + 2) 字节 = **1 KB**，是完整区块的 1/128。
//! 生成成本也从 65536 次写入降到 256 次噪声计算。
//!
//! # 精度取舍
//!
//! `get()` 会把整根柱子都当成 `tops[col]`：
//! 地面以下本该是石头，这里也返回草方块。
//! 这在 LOD 粗网格里没有影响 —— 那套 mesher 只用「高度」和「顶部贴图」，
//! 侧面墙也用顶部方块的那一组贴图。
//!
//! 一旦这块区域进入全细节范围，`World` 会重新生成完整区块（升级），
//! 到时候石头/泥土/草就都正确了。

use crate::world::block::{self, BlockId};
use crate::world::coords::{CHUNK_SIZE_X, CHUNK_SIZE_Y, CHUNK_SIZE_Z};

pub struct SurfaceChunk {
    /// 逐列地表高度（`y < height` 都是实心），长度 256
    heights: Vec<u16>,
    /// 逐列最上面的方块 id，长度 256
    tops: Vec<BlockId>,
    max_y: usize,
}

impl SurfaceChunk {
    pub fn new() -> Self {
        Self {
            heights: vec![0; CHUNK_SIZE_X * CHUNK_SIZE_Z],
            tops: vec![block::AIR; CHUNK_SIZE_X * CHUNK_SIZE_Z],
            max_y: 0,
        }
    }

    pub fn set_column(&mut self, x: usize, z: usize, height: usize, top: BlockId) {
        let col = z * CHUNK_SIZE_X + x;
        let h = height.min(CHUNK_SIZE_Y) as u16;
        self.heights[col] = h;
        self.tops[col] = if h == 0 { block::AIR } else { top };
        if h as usize > self.max_y {
            self.max_y = h as usize;
        }
    }

    #[inline]
    pub fn column_height(&self, x: usize, z: usize) -> usize {
        self.heights[z * CHUNK_SIZE_X + x] as usize
    }

    #[inline]
    pub fn column_top_id(&self, x: usize, z: usize) -> BlockId {
        self.tops[z * CHUNK_SIZE_X + x]
    }

    /// 近似取方块：整根柱子都用顶部方块代替
    #[inline]
    pub fn get(&self, x: usize, y: usize, z: usize) -> BlockId {
        if y < self.column_height(x, z) {
            self.column_top_id(x, z)
        } else {
            block::AIR
        }
    }

    pub fn max_y(&self) -> usize {
        self.max_y
    }

    /// 这个轻量区块实际占用的字节数（方便在 HUD 里报内存）
    pub fn byte_size(&self) -> usize {
        self.heights.capacity() * 2 + self.tops.capacity() * 2
    }
}

impl Default for SurfaceChunk {
    fn default() -> Self {
        Self::new()
    }
}
