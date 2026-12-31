//! 顶点的水平局部坐标系，LOD 边界和聚簇内页序共用同一尺寸。
use crate::coords::{ChunkPos, GENERATION_PAGE_X, GENERATION_PAGE_Z};

/// 一个渲染聚簇包含多少个生成页。
pub const RENDER_CLUSTER_CHUNKS: usize = 4;
/// 一个渲染聚簇的水平边长（方块）。
pub const RENDER_CLUSTER_BLOCKS: usize = RENDER_CLUSTER_CHUNKS * GENERATION_PAGE_X;

const CLUSTER_CHUNKS: i32 = RENDER_CLUSTER_CHUNKS as i32;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Ord, PartialOrd)]
pub struct ClusterPos {
    pub x: i32,
    pub z: i32,
}

impl ClusterPos {
    pub fn coords(self) -> (i32, i32) {
        (self.x, self.z)
    }

    pub fn from_chunk(pos: ChunkPos) -> Self {
        Self {
            x: pos.x.div_euclid(CLUSTER_CHUNKS),
            z: pos.z.div_euclid(CLUSTER_CHUNKS),
        }
    }

    pub fn first_chunk(self) -> ChunkPos {
        ChunkPos::new(self.x * CLUSTER_CHUNKS, self.z * CLUSTER_CHUNKS)
    }

    pub fn chunk_at(self, index: usize) -> ChunkPos {
        let first = self.first_chunk();
        ChunkPos::new(
            first.x + index as i32 % CLUSTER_CHUNKS,
            first.z + index as i32 / CLUSTER_CHUNKS,
        )
    }

    /// 聚簇原点（世界方块坐标）。
    pub fn origin(self) -> [i32; 3] {
        [
            self.x * CLUSTER_CHUNKS * GENERATION_PAGE_X as i32,
            0,
            self.z * CLUSTER_CHUNKS * GENERATION_PAGE_Z as i32,
        ]
    }
}
