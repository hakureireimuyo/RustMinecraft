//! 游戏侧地形门面。
//!
//! 纯生成算法位于 `mc-terrain`；这里只继续挂载依赖游戏渲染/缓存层的瓦片摘要。

pub use mc_terrain::terrain::*;
pub(crate) use tile::TerrainTileExt;

pub mod tile;

#[cfg(test)]
mod tests;
