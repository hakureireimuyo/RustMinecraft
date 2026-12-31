//! 只读地表与体素段 → 压缩网格。宿主负责选择已就绪的页、执行任务和提交设备命令。
pub use grid::cluster;
pub mod layout;
mod mesher;
pub mod pack;
pub mod pool;
pub mod shadow;
mod side;
pub mod update;
mod vertex;

pub use grid::units::VOXEL_SECTION_HEIGHT as SECTION_HEIGHT;
pub use mesher::{
    MeshData, MeshInput, MeshSnapshot, YRange, build_mesh_input, build_snapshot, face_corners,
    snapshot, snapshot_bytes,
};
pub use side::exposed_side;
pub use vertex::Vertex;

#[cfg(feature = "reference")]
pub mod reference {
    pub use crate::mesher::{FACES, MeshBuilder, QuadKey, isolated_mesh, mesh_full};
}
