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
use crate::world::surface::SurfaceChunk;

/// 世界坐标处的地表高度（可放置方块的层数）。
///
/// 三层叠加（fBm 的最朴素形态）：
/// - **低频**（0.006）：大陆，决定哪里是高山、哪里是盆地
/// - **中频**（0.045）：丘陵，让地表有起伏
/// - **高频**（0.12）：细节，打破大块平面的单调
///
/// 基准高度 70、最大振幅约 100 → 峰值约 170，谷底接近 1，
/// 正好用满 256 层高度而又不至于把整列填满。
pub fn height_at(wx: i32, wz: i32, seed: u32) -> usize {
    let phase = seed as f32 * 0.0007;
    let (fx, fz) = (wx as f32, wz as f32);

    let continent = (fx * 0.006 + phase).sin() * 34.0 + (fz * 0.0055 - phase).cos() * 34.0;
    let hills = (fx * 0.045 + phase * 3.0).sin() * 14.0 + (fz * 0.04).cos() * 14.0;
    let detail = ((fx + fz) * 0.12).sin() * 3.0;

    let height = (70.0 + continent + hills + detail).round();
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

/// 只生成表面的轻量区块（远景 LOD 用）。
///
/// 跟 `generate_chunk` 算出完全一样的高度，只是不往下填方块，
/// 省掉 65536 次写入 —— 这是远景能拉远到几百格的前提。
pub fn generate_surface(pos: ChunkPos, seed: u32) -> SurfaceChunk {
    let mut chunk = SurfaceChunk::new();
    let (ox, oz) = pos.origin();

    for z in 0..CHUNK_SIZE_Z {
        for x in 0..CHUNK_SIZE_X {
            let height = height_at(ox + x as i32, oz + z as i32, seed);
            chunk.set_column(x, z, height, block::GRASS);
        }
    }

    chunk
}
