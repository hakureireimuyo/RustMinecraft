//! 方块世界的尺寸常量（方块数）。
//!
//! 世界、LOD 分层和渲染聚簇都必须用同一组数字，所以放在中性模块里：
//! `world` 和 `lod` 都依赖它，彼此不再互相 import。

/// 区块水平边长（方块）。
pub const CHUNK_SIZE_X: usize = 16;
/// 区块垂直高度（方块）。
pub const CHUNK_SIZE_Y: usize = 512;
/// 区块水平进深（方块）。
pub const CHUNK_SIZE_Z: usize = 16;
