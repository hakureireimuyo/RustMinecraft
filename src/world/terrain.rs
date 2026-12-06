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

use std::sync::OnceLock;

use crate::world::block::{self, BlockId};
use crate::world::chunk::Chunk;
use crate::world::coords::{ChunkPos, CHUNK_SIZE_X, CHUNK_SIZE_Y, CHUNK_SIZE_Z};
use crate::world::noise::Perlin;
use crate::world::surface::SurfaceChunk;

/// 全局噪声实例。
///
/// `Perlin::new()` 要洗一遍 256 项的置换表，如果每列方块都重建一次，
/// 一个区块就是 256 次，完全无法接受。这里用 `OnceLock` 缓存住：
/// 地形是纯函数，同一个种子建一次就够。
static NOISE: OnceLock<Perlin> = OnceLock::new();

fn noise(seed: u32) -> &'static Perlin {
    NOISE.get_or_init(|| Perlin::new(seed))
}

/// 世界坐标处的地表高度（可放置方块的层数）。
///
/// 三层 Perlin 叠加，只把「正弦」换成了「梯度噪声」。
///
/// - **低频** 0.0035：大陆，决定哪里是高山、哪里是盆地
/// - **中频** 0.020 ：丘陵
/// - **高频** 0.080 ：细节
///
/// 两个必须的修正：
///
/// 1. **振幅要放大**。虽然 `Perlin::get` 归一化到 `[-1, 1]`，
///    但那是理论极值 —— 四个角点的梯度同时指向采样点才会取到。
///    实际分布集中在 `±0.4` 附近（实测标准差只有正弦的 45%），
///    所以这里乘了约 1.9 倍把起伏找回来。
///    第 2 步的 fBm 会用「按八度归一化」来根治这件事。
///
/// 2. **每层加非整数偏移**。Perlin 在整数格点上的值恒为 0，
///    不加偏移就会看到规则的「等高线网格」（格点零点）。
pub fn height_at(wx: i32, wz: i32, seed: u32) -> usize {
    let p = noise(seed);
    let (fx, fz) = (wx as f32, wz as f32);

    let continent = p.get(fx * 0.0035, fz * 0.0035) * 65.0;
    let hills = p.get(fx * 0.020 + 31.7, fz * 0.020 - 17.3) * 27.0;
    let detail = p.get(fx * 0.080 - 8.9, fz * 0.080 + 5.5) * 6.0;

    let height = (85.0 + continent + hills + detail).round();
    (height.max(1.0) as usize).min(CHUNK_SIZE_Y - 1)
}

/// 采样一片区域的高度统计（调试用）：`(最小值, 最大值, 均值, 标准差)`。
///
/// 标准差能直接反映「地形起伏程度」：
/// 正弦叠加大约 24，Perlin 三层叠加会明显更大（低频贡献被释放出来了）。
pub fn height_stats(seed: u32, radius: i32, step: i32) -> (usize, usize, f32, f32) {
    let mut min = usize::MAX;
    let mut max = 0usize;
    let mut sum = 0f64;
    let mut sum2 = 0f64;
    let mut n = 0u64;

    let mut x = -radius;
    while x <= radius {
        let mut z = -radius;
        while z <= radius {
            let h = height_at(x, z, seed);
            min = min.min(h);
            max = max.max(h);
            sum += h as f64;
            sum2 += (h * h) as f64;
            n += 1;
            z += step;
        }
        x += step;
    }

    let avg = sum / n as f64;
    let var = (sum2 / n as f64 - avg * avg).max(0.0);
    (min, max, avg as f32, var.sqrt() as f32)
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
