//! 地形生成。
//!
//! 现在的版本：正弦叠加出来的「丘陵」。它看起来不像真地形，但具备最重要的性质：
//! **是纯函数**。`height_at(wx, wz)` 只依赖世界坐标和种子，
//! 因此相邻区块在边界处必然连续，不需要任何「对接」逻辑。
//!
//! 这正是 MC 区块生成的第一原则：任何两个相邻区块都必须独立算出完全一致的边界结果。
//! 所以绝不能用「区块内随机数」来决定高度，只能用来点缀（比如树的位置）。
//!
//! 第 9 步会把它换成真正的 Perlin / Simplex 噪声（多个八度叠加，fBm），
//! 但调用结构完全一样 —— 换掉的只有 `height_at` 里那三行。

use crate::world::block::{self, BlockId};
use crate::world::chunk::Chunk;
use crate::world::coords::{ChunkPos, CHUNK_SIZE_X, CHUNK_SIZE_Y, CHUNK_SIZE_Z};

/// 世界坐标处的地表高度（可放置方块的层数）。
pub fn height_at(wx: i32, wz: i32, seed: u32) -> usize {
    let phase = seed as f32 * 0.0007;
    let (fx, fz) = (wx as f32, wz as f32);

    let h = (fx * 0.08 + phase).sin() * 3.0
        + (fz * 0.07 - phase).cos() * 3.0
        + ((fx + fz) * 0.05).sin() * 2.0;

    let height = (10.0 + h).round();
    (height.max(1.0) as usize).min(CHUNK_SIZE_Y - 1)
}

/// 生成一个区块。
pub fn generate_chunk(pos: ChunkPos, seed: u32) -> Chunk {
    let mut chunk = Chunk::new();
    let (ox, oz) = pos.origin();

    for z in 0..CHUNK_SIZE_Z {
        for x in 0..CHUNK_SIZE_X {
            let height = height_at(ox + x as i32, oz + z as i32, seed);

            for y in 0..height {
                let id: BlockId = if y + 1 == height {
                    block::GRASS // 最上面一层
                } else if y + 4 >= height {
                    block::DIRT // 往下 3 层泥土
                } else {
                    block::STONE
                };
                chunk.set(x, y, z, id);
            }
        }
    }

    chunk
}
