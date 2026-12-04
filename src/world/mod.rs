//! 世界层：纯 CPU 数据结构 + 几何生成，**不碰 GPU**。
//!
//! 分层意义：世界数据可以脱离显卡单独测试（`cargo test` 里跑生成器和 mesher），
//! 渲染层只是消费者的下游。
//!
//! 子模块分工：
//! - `coords`  : 世界坐标 / 区块坐标 / 区块内局部坐标的换算（坐标系是第一大坑）
//! - `block`   : 方块 ID 与属性表（是否透明、是否实心、贴图索引）
//! - `chunk`   : 一个 16×256×16（或 32³）的方块数组，以及索引方式
//! - `terrain` : 地形生成（噪声、高度图、生物群系）
//! - `mesher`  : 区块 → 顶点/索引数组（面剔除、greedy meshing、AO）
//!
//! TODO(第 7 步)：`World` 持有 `HashMap<ChunkPos, Chunk>`，提供
//! `get_block(world_pos)`（会跨区块查询）与 `neighbors(pos)`。

pub mod block;
pub mod chunk;
pub mod coords;
pub mod mesher;
pub mod terrain;

pub struct World {
    // chunks: HashMap<coords::ChunkPos, chunk::Chunk>,
}
