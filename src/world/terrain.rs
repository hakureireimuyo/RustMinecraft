//! 地形生成。
//!
//! 路线（由简到繁）：
//! 1. 平地 —— 先把渲染/网格化跑通
//! 2. 高度图：`height = noise2d(x, z) * amplitude + base`，`y < height` 填石头/泥土/草
//! 3. 叠加多层噪声（fBm / octaves）：低频定大形状，高频定细节
//! 4. 3D 噪声洞穴、树木、水、生物群系
//!
//! 概念清单：
//! - Perlin vs Simplex vs Value noise；`seed` 决定可复现性（**生成必须是纯函数**）
//! - 边界一致性：相邻区块用同一个噪声函数采样，绝不能用「区块内随机」
//! - 并行生成：`rayon` 或自建线程池；生成与网格化可以流水线化
//! - 确定性哈希：`hash(chunk_pos, seed)` 用于树木等「点缀物」
//!
//! 依赖建议：`noise` crate（`FastNoiseLite`）或自己实现（想学原理就自己写）。
//!
//! TODO(第 7~8 步)：`generate_chunk(pos, seed) -> Chunk`。

pub struct TerrainGenerator {
    // seed: u64, noise layers...
}
