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

/// fBm 的粗糙度（`persistence`）。可用 `MC_PERSISTENCE` 覆盖，方便对比。
///
/// - 0.3 → 平缓圆润
/// - 0.5 → 经典分形（默认）
/// - 0.7 → 崎岖多锯齿
static PERSISTENCE: OnceLock<f32> = OnceLock::new();

fn persistence() -> f32 {
    *PERSISTENCE.get_or_init(|| {
        std::env::var("MC_PERSISTENCE")
            .ok()
            .and_then(|s| s.parse::<f32>().ok())
            .unwrap_or(0.5)
            .clamp(0.1, 0.9)
    })
}

/// 世界坐标处的地表高度（可放置方块的层数）。
///
/// 一次 fBm 调用代替原来手写的三层叠加：
///
/// ```text
/// 频率 0.0025  →  特征尺度约 400 格（大陆）
/// 每层 ×2，共 5 层
/// 最细 0.040   →  特征尺度约 25 格（丘陵细节）
/// ```
///
/// **八度数不能随便加**。试过 7 个八度（最细 0.16，波长 6 格），结果：
/// 相邻方块高差变得很大，网格里多出大量碎侧面，
/// 三角形从 55 万涨到更高、帧时间反而 **翻倍**（4.3 ms → 9.5 ms）。
/// 而且方块尺度的细节本来就该由块本身提供，不该塞进高度场。
///
/// 振幅 140：fBm 归一化后标准差约 0.15，`140 × 0.15 ≈ 21`。
/// 更大的话谷底会撞到 `y = 1` 的硬下限，变成一片死平的山谷。
pub fn height_at(wx: i32, wz: i32, seed: u32) -> usize {
    let p = noise(seed);
    let (fx, fz) = (wx as f32, wz as f32);

    let base = p.fbm(fx * 0.0025, fz * 0.0025, 5, 2.0, persistence());

    let height = (85.0 + base * 140.0).round();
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
