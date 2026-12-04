//! 区块：一个固定尺寸的方块数组。
//!
//! 存储布局选择（有取舍，第 7 步详谈）：
//! - `Vec<BlockId>` 一维平铺：`idx = (y * 16 + z) * 16 + x`，y 层连续 → 适合柱状访问
//! - `[[[BlockId; 16]; 16]; 256]`：类型安全但栈上太大，通常用 `Box`
//! - 「sections」分层（Y=16 一段）：MC 自己的做法，便于空段压缩与 LOD
//!
//! 还要考虑：
//! - `dirty` 标记：方块变了要重新生成网格，但不必每帧重建
//! - 高度缓存 `height_map`：加速「天空光」和「取最上面的方块」
//! - 邻居访问：mesher 需要四周邻居方块，跨区块边界要能问到 `World`
//!
//! TODO(第 7 步)：`Chunk::get/local_pos`、`Chunk::set`、`fill` 等。

pub struct Chunk {
    // blocks: Vec<BlockId>,
}
