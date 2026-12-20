//! 与渲染器、窗口和存档目录解耦的确定性地形基础层。
//!
//! 游戏与 `space-lab` 都只向下依赖这个 crate。这里不读取环境变量、不访问 GPU，
//! 相同 [`terrain::TerrainConfig`] 必得相同列数据；真正的写入、网格化与呈现留在上层。

pub mod binary;
pub mod block;
pub mod coords;
pub mod noise;
pub mod surface;
pub mod terrain;
pub mod units;
