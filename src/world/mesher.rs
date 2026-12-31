//! 游戏世界适配器。游戏负责检查邻居就绪，共享核心只读取已发布的地表和体素段。
use crate::world::{
    World,
    block::{self, BlockId},
    chunk::Chunk,
    coords::ChunkPos,
    surface::{SolidSpan, SurfaceChunk},
};
pub use mesh::{MeshData, SECTION_HEIGHT, YRange};
use mesh::{MeshInput, build_mesh_input};
pub(crate) use mesh::{MeshSnapshot, build_snapshot, face_corners, snapshot};
use voxel::SectionColumn;

/// 游戏沿用原有任务预算，完整区块为中心地表预留的空间也计入上限。
pub(crate) fn snapshot_reservation(world: &World, pos: ChunkPos, snapshot: &MeshSnapshot) -> usize {
    mesh::snapshot_bytes(snapshot)
        + world
            .chunk(pos)
            .map_or(0, |chunk| chunk.surface().byte_size())
}

/// 缺少邻居时暂不生成网格，避免边界误判和 AO 接缝。
pub fn build_mesh(
    world: &World,
    pos: ChunkPos,
    greedy: bool,
    origin: [i32; 3],
    step: i32,
) -> Option<MeshData> {
    build_mesh_range(
        world,
        pos,
        greedy,
        origin,
        step,
        YRange::full(world.height()),
    )
}

pub fn build_mesh_range(
    world: &World,
    pos: ChunkPos,
    greedy: bool,
    origin: [i32; 3],
    step: i32,
    range: YRange,
) -> Option<MeshData> {
    if !world.has_neighbors(pos) {
        return None;
    }
    build_loaded_mesh_range(world, pos, greedy, origin, step, range)
}

pub(crate) fn build_loaded_mesh_range(
    world: &World,
    pos: ChunkPos,
    greedy: bool,
    origin: [i32; 3],
    step: i32,
    range: YRange,
) -> Option<MeshData> {
    build_mesh_input(world, pos, greedy, origin, step, range)
}

impl MeshInput for World {
    fn height(&self) -> usize {
        self.height()
    }

    fn surface(&self, pos: ChunkPos) -> Option<&SurfaceChunk> {
        self.slot(pos).map(|slot| slot.surface())
    }

    fn sections(&self, pos: ChunkPos) -> Option<&SectionColumn> {
        World::chunk(self, pos).map(Chunk::sections)
    }

    fn column(&self, wx: i32, wz: i32) -> &[SolidSpan] {
        World::column(self, wx, wz)
    }

    fn block_at_local(&self, pos: ChunkPos, x: usize, y: usize, z: usize) -> BlockId {
        self.slot(pos).map_or(block::AIR, |slot| slot.get(x, y, z))
    }
}

#[cfg(test)]
pub(super) fn isolated_mesh(chunk: &Chunk, height: usize) -> MeshData {
    mesh::reference::isolated_mesh(chunk.surface(), chunk.sections(), height)
}

#[cfg(test)]
pub(crate) mod local_update;
#[cfg(test)]
mod tests;
#[cfg(test)]
pub(in crate::world) use tests::progressive;
