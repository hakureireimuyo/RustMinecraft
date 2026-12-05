//! 区块网格生成器 —— **遮挡面剔除**（本项目最核心的 CPU 算法）。
//!
//! # 为什么要在这里做
//!
//! GPU 不知道「方块」这个概念，它只看到三角形。深度测试能挡住被遮住的像素，
//! 但那时顶点着色器早就跑完了、三角形也装配好了。地下的内部面如果也提交上去，
//! 浪费的是**整条链路**：显存、顶点变换、三角形建立、光栅化。
//!
//! 所以在 CPU 侧生成网格时就把它们消灭掉：遍历每个方块的 6 个方向，
//! 查一次邻居，`is_opaque` 就直接跳过——那 4 个顶点根本不会被创建。
//!
//! # 数据规模对比（25 个区块）
//!
//! ```text
//! 不剔除：所有方块 × 6 面
//! 剔除后：只有「暴露在空气中」的面
//! ```
//!
//! # 三个容易写错的地方
//!
//! 1. **绕序**：四个角必须从外面看是逆时针。每个方向都验证过
//!    `(b-a) × (c-a) == 法线`，写错的方向会整片消失。
//! 2. **跨区块边界**：区块边缘的方块，邻居在隔壁区块里。
//!    必须通过 `World` 查询，而不是只看本区块（否则区块接缝处会多出一堵墙）。
//! 3. **坐标**：顶点直接烘焙成**世界坐标**，所以渲染时模型矩阵是单位矩阵。
//!    大世界要注意 f32 精度（后面会改成「相机相对坐标」）。

use crate::gpu::buffer::Vertex;
use crate::world::World;
use crate::world::block;
use crate::world::coords::{CHUNK_SIZE_X, CHUNK_SIZE_Y, CHUNK_SIZE_Z, ChunkPos};

pub struct MeshData {
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u32>,
}

impl MeshData {
    pub fn is_empty(&self) -> bool {
        self.indices.is_empty()
    }

    pub fn triangle_count(&self) -> usize {
        self.indices.len() / 3
    }
}

struct Face {
    /// 邻居方向（单位向量，整数）
    dir: (i32, i32, i32),
    normal: [f32; 3],
    /// 四个角相对「方块最小角」的偏移，顺时针/逆时针见下方验证
    corners: [[f32; 3]; 4],
}

/// 六个方向的绕序表。
///
/// 验证方法：取前三步角 a、b、c，计算 `(b-a) × (c-a)`，结果必须等于 `normal`。
/// 例如 +X 面：a=(1,0,1), b=(1,0,0), c=(1,1,0) → cross=(1,0,0) ✓
const FACES: [Face; 6] = [
    // +X
    Face {
        dir: (1, 0, 0),
        normal: [1.0, 0.0, 0.0],
        corners: [[1.0, 0.0, 1.0], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0], [1.0, 1.0, 1.0]],
    },
    // -X
    Face {
        dir: (-1, 0, 0),
        normal: [-1.0, 0.0, 0.0],
        corners: [[0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, 1.0, 1.0], [0.0, 1.0, 0.0]],
    },
    // +Y
    Face {
        dir: (0, 1, 0),
        normal: [0.0, 1.0, 0.0],
        corners: [[0.0, 1.0, 1.0], [1.0, 1.0, 1.0], [1.0, 1.0, 0.0], [0.0, 1.0, 0.0]],
    },
    // -Y
    Face {
        dir: (0, -1, 0),
        normal: [0.0, -1.0, 0.0],
        corners: [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 0.0, 1.0], [0.0, 0.0, 1.0]],
    },
    // +Z
    Face {
        dir: (0, 0, 1),
        normal: [0.0, 0.0, 1.0],
        corners: [[0.0, 0.0, 1.0], [1.0, 0.0, 1.0], [1.0, 1.0, 1.0], [0.0, 1.0, 1.0]],
    },
    // -Z
    Face {
        dir: (0, 0, -1),
        normal: [0.0, 0.0, -1.0],
        corners: [[1.0, 0.0, 0.0], [0.0, 0.0, 0.0], [0.0, 1.0, 0.0], [1.0, 1.0, 0.0]],
    },
];

/// 生成一个区块的网格。
pub fn build_mesh(world: &World, pos: ChunkPos) -> MeshData {
    let mut vertices = Vec::new();
    let mut indices = Vec::new();

    let Some(chunk) = world.chunk(pos) else {
        return MeshData { vertices, indices };
    };

    let (origin_x, origin_z) = pos.origin();

    // 只遍历到最高非空气方块，上面的空气层完全跳过
    for y in 0..chunk.max_y() {
        for z in 0..CHUNK_SIZE_Z {
            for x in 0..CHUNK_SIZE_X {
                let id = chunk.get(x, y, z);
                if block::is_air(id) {
                    continue;
                }

                let info = block::info(id);
                let wx = origin_x + x as i32;
                let wy = y as i32;
                let wz = origin_z + z as i32;

                for face in FACES.iter() {
                    let (dx, dy, dz) = face.dir;

                    // 邻居查询分两条路径：
                    // - 仍在**本区块内**（约 98% 的情况）：直接数组索引，零哈希开销
                    // - 跨出区块边界：才走 World（HashMap + 坐标换算）
                    // 世界变大之后这个快路径能省掉绝大部分时间。
                    let (nx, ny, nz) = (x as i32 + dx, y as i32 + dy, z as i32 + dz);
                    let inside_chunk = nx >= 0
                        && ny >= 0
                        && nz >= 0
                        && (nx as usize) < CHUNK_SIZE_X
                        && (ny as usize) < CHUNK_SIZE_Y
                        && (nz as usize) < CHUNK_SIZE_Z;

                    let neighbor = if inside_chunk {
                        chunk.get(nx as usize, ny as usize, nz as usize)
                    } else {
                        world.block_at(wx + dx, wy + dy, wz + dz)
                    };

                    // ⭐ 这里就是遮挡面剔除：
                    // 邻居不透明 → 这个面永远看不到 → 一个顶点都不生成
                    if block::info(neighbor).is_opaque {
                        continue;
                    }

                    let base = vertices.len() as u32;
                    for corner in face.corners {
                        vertices.push(Vertex {
                            position: [
                                wx as f32 + corner[0],
                                wy as f32 + corner[1],
                                wz as f32 + corner[2],
                            ],
                            normal: face.normal,
                            color: info.color,
                        });
                    }
                    // 四边形拆成两个三角形，都是 CCW
                    indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
                }
            }
        }
    }

    MeshData { vertices, indices }
}
