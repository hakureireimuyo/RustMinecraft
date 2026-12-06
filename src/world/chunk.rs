//! 区块：一根 16 × 64 × 16 的方块柱。
//!
//! 存储布局：一维 `Vec<BlockId>`，索引公式
//!
//! ```text
//! idx = (y * CHUNK_SIZE_Z + z) * CHUNK_SIZE_X + x
//! ```
//!
//! 一维平铺的好处：一块连续内存、可 `Vec<u16>` 直接传、cache line 利用率高。
//! 如果用 `[[[BlockId; 16]; 16]; 64]`，类型安全但整体会在栈上，得再套 `Box`。
//!
//! `max_y` 缓存：mesher 只需要遍历到「最高非空气方块」，
//! 剩下的全是空气，跳过能省掉 70% 以上的邻居查询。

use crate::world::block::{self, BlockId};
use crate::world::coords::{CHUNK_SIZE_X, CHUNK_SIZE_Y, CHUNK_SIZE_Z};

pub struct Chunk {
    blocks: Vec<BlockId>,
    /// 最高非空气方块的上边界（不含）
    max_y: usize,
    /// 逐列地表高度（`y < heights[col]` 的方块都是实心的）。
    ///
    /// 这一份缓存让 LOD 和跨区块查询变成 O(1)：
    /// 以前 heightmap mesher 为了找一根柱子最高的实心方块，
    /// 要从 255 往下逐格查，一个 16×16 区块就是几万次采样。
    /// 现在直接读一个 u16。
    heights: Vec<u16>,
}

impl Chunk {
    pub fn new() -> Self {
        Self {
            blocks: vec![block::AIR; CHUNK_SIZE_X * CHUNK_SIZE_Y * CHUNK_SIZE_Z],
            max_y: 0,
            heights: vec![0; CHUNK_SIZE_X * CHUNK_SIZE_Z],
        }
    }

    #[inline]
    pub fn index(x: usize, y: usize, z: usize) -> usize {
        (y * CHUNK_SIZE_Z + z) * CHUNK_SIZE_X + x
    }

    #[inline]
    pub fn get(&self, x: usize, y: usize, z: usize) -> BlockId {
        self.blocks[Self::index(x, y, z)]
    }

    pub fn set(&mut self, x: usize, y: usize, z: usize, id: BlockId) {
        self.blocks[Self::index(x, y, z)] = id;
        if id != block::AIR {
            let col = z * CHUNK_SIZE_X + x;
            if y + 1 > self.heights[col] as usize {
                self.heights[col] = (y + 1) as u16;
            }
            if y + 1 > self.max_y {
                self.max_y = y + 1;
            }
        }
    }

    /// 该列地表高度（`y < height` 都是实心）
    #[inline]
    pub fn column_height(&self, x: usize, z: usize) -> usize {
        self.heights[z * CHUNK_SIZE_X + x] as usize
    }

    /// 该列最上面的方块
    #[inline]
    pub fn column_top_id(&self, x: usize, z: usize) -> BlockId {
        let h = self.column_height(x, z);
        if h == 0 {
            block::AIR
        } else {
            self.get(x, h - 1, z)
        }
    }

    /// 带边界检查的访问：超出区块范围或高度返回空气。
    /// mesher 用它查邻居，就不必到处写 if。
    #[inline]
    pub fn get_local(&self, x: i32, y: i32, z: i32) -> BlockId {
        if x < 0
            || y < 0
            || z < 0
            || x >= CHUNK_SIZE_X as i32
            || y >= CHUNK_SIZE_Y as i32
            || z >= CHUNK_SIZE_Z as i32
        {
            return block::AIR;
        }
        self.get(x as usize, y as usize, z as usize)
    }

    pub fn max_y(&self) -> usize {
        self.max_y
    }

    pub fn is_empty(&self) -> bool {
        self.max_y == 0
    }

    /// 实际占用的字节数（HUD 报内存用）
    pub fn byte_size(&self) -> usize {
        self.blocks.capacity() * std::mem::size_of::<BlockId>()
            + self.heights.capacity() * std::mem::size_of::<u16>()
    }
}

impl Default for Chunk {
    fn default() -> Self {
        Self::new()
    }
}
