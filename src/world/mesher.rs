//! 区块网格生成器 —— **遮挡面剔除 + 环境光遮蔽（AO）**。
//!
//! # 为什么剔除要在 CPU 做
//!
//! GPU 不知道「方块」这个概念，它只看到三角形。深度测试能挡住被遮住的像素，
//! 但那时顶点着色器早就跑完了、三角形也装配好了。地下的内部面如果也提交上去，
//! 浪费的是**整条链路**：显存、顶点变换、三角形建立、光栅化。
//!
//! 所以在 CPU 侧生成网格时就把它们消灭掉：遍历每个方块的 6 个方向，
//! 查一次邻居，`is_opaque` 就直接跳过——那 4 个顶点根本不会被创建。
//!
//! # 环境光遮蔽（Ambient Occlusion）
//!
//! 现实里「墙角比平地暗」，因为周围能反射光线的表面更少。方块世界里这个效果尤其明显：
//! 一个凹进去的角落会明显变暗，正是 MC 画面体积感的主要来源。
//!
//! 做法（逐**顶点**，不是逐像素）：对面上每个角，看它周围 3 个方块是否实心
//!
//! ```text
//!        角周围的三块（都在面的外侧平面上）
//!        ┌─────────┬─────────┐
//!        │         │   s2    │
//!        ├─────────┼─────────┤
//!        │   s1    │  角(cr) │
//!        └─────────┴─────────┘
//! ```
//!
//! 遮挡数量 → 亮度：0 个 → 1.0，1 个 → 0.75，2 个 → 0.5，3 个 → 0.25；
//! 若 s1 和 s2 **同时**被挡（内凹角），直接给 0。
//!
//! AO 是顶点属性，光栅化时线性插值 → 柔和过渡，不需要逐像素计算。
//!
//! # 一个必须处理的细节：四边形对角线
//!
//! 一个四边形拆成两个三角形，插值路径取决于对角线走向。
//! 四个角的 AO 不对称时，选错对角线会出现「亮度被拉成 X 形」的伪影。
//! 规则：若 `ao[0] + ao[2] > ao[1] + ao[3]`，就用 0-2 对角线，否则用 1-3。
//!
//! # 三个容易写错的地方
//!
//! 1. **绕序**：四个角必须从外面看是逆时针。每个方向都验证过
//!    `(b-a) × (c-a) == 法线`，写错的方向会整片消失。
//! 2. **跨区块边界**：区块边缘的方块，邻居在隔壁区块里。
//!    必须通过 `World` 查询，而不是只看本区块（否则接缝处会多出一堵墙）。
//! 3. **坐标**：顶点直接烘焙成**世界坐标**，所以渲染时模型矩阵是单位矩阵。

use crate::gpu::buffer::Vertex;
use crate::texture::AtlasLayout;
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
    /// 四个角相对「方块最小角」的偏移
    corners: [[f32; 3]; 4],
    /// 面所在的两个切向轴（0=x, 1=y, 2=z），AO 计算用
    axes: (usize, usize),
}

/// 六个方向的绕序表。
///
/// 验证方法：取前三个角 a、b、c，计算 `(b-a) × (c-a)`，结果必须等于 `normal`。
/// 例如 +X 面：a=(1,0,1), b=(1,0,0), c=(1,1,0) → cross=(1,0,0) ✓
const FACES: [Face; 6] = [
    // +X：法线沿 x，切向 (y, z)
    Face {
        dir: (1, 0, 0),
        normal: [1.0, 0.0, 0.0],
        corners: [[1.0, 0.0, 1.0], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0], [1.0, 1.0, 1.0]],
        axes: (1, 2),
    },
    // -X
    Face {
        dir: (-1, 0, 0),
        normal: [-1.0, 0.0, 0.0],
        corners: [[0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, 1.0, 1.0], [0.0, 1.0, 0.0]],
        axes: (1, 2),
    },
    // +Y：切向 (x, z)
    Face {
        dir: (0, 1, 0),
        normal: [0.0, 1.0, 0.0],
        corners: [[0.0, 1.0, 1.0], [1.0, 1.0, 1.0], [1.0, 1.0, 0.0], [0.0, 1.0, 0.0]],
        axes: (0, 2),
    },
    // -Y
    Face {
        dir: (0, -1, 0),
        normal: [0.0, -1.0, 0.0],
        corners: [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 0.0, 1.0], [0.0, 0.0, 1.0]],
        axes: (0, 2),
    },
    // +Z：切向 (x, y)
    Face {
        dir: (0, 0, 1),
        normal: [0.0, 0.0, 1.0],
        corners: [[0.0, 0.0, 1.0], [1.0, 0.0, 1.0], [1.0, 1.0, 1.0], [0.0, 1.0, 1.0]],
        axes: (0, 1),
    },
    // -Z
    Face {
        dir: (0, 0, -1),
        normal: [0.0, 0.0, -1.0],
        corners: [[1.0, 0.0, 0.0], [0.0, 0.0, 0.0], [0.0, 1.0, 0.0], [1.0, 1.0, 0.0]],
        axes: (0, 1),
    },
];

/// 由三个遮挡信息算出这一角的亮度。
fn vertex_ao(side1: bool, side2: bool, edge_corner: bool) -> f32 {
    // 两侧都被挡 = 内凹角，几乎收不到环境光
    if side1 && side2 {
        return 0.0;
    }
    let count = side1 as u8 + side2 as u8 + edge_corner as u8;
    1.0 - count as f32 * 0.25
}

/// 面内局部 UV（0..1）。
///
/// 目标：贴图的「上」对准世界的「上」（+Y），并且每个面从外面看都不镜像、不旋转 90°。
/// `corner` 是相对方块最小角的坐标（每个分量 0 或 1）。
/// 返回的 v 已经翻转——图像 y 轴向下，世界 y 轴向上。
///
/// 顺序与 `FACES` 一致：+X, -X, +Y, -Y, +Z, -Z。
fn local_uv(face_index: usize, corner: &[f32; 3]) -> (f32, f32) {
    let (x, y, z) = (corner[0], corner[1], corner[2]);
    match face_index {
        0 => (1.0 - z, 1.0 - y), // +X
        1 => (z, 1.0 - y),       // -X
        2 => (x, z),             // +Y（俯视）
        3 => (x, 1.0 - z),       // -Y（仰视）
        4 => (x, 1.0 - y),       // +Z
        _ => (1.0 - x, 1.0 - y), // -Z
    }
}

/// 生成一个区块的网格。
///
/// `atlas` 只用来把「图集格子索引」换算成 UV 矩形，不涉及 GPU。
pub fn build_mesh(world: &World, pos: ChunkPos, atlas: &AtlasLayout) -> MeshData {
    let mut vertices = Vec::new();
    let mut indices = Vec::new();

    let Some(chunk) = world.chunk(pos) else {
        return MeshData { vertices, indices };
    };

    let (origin_x, origin_z) = pos.origin();

    // 采样邻居方块：优先区块内直接索引，只有跨边界才进 World（HashMap + 坐标换算）
    let sample = |wx: i32, wy: i32, wz: i32| -> block::BlockId {
        let lx = wx - origin_x;
        let lz = wz - origin_z;
        if lx >= 0
            && lz >= 0
            && wy >= 0
            && (lx as usize) < CHUNK_SIZE_X
            && (lz as usize) < CHUNK_SIZE_Z
            && (wy as usize) < CHUNK_SIZE_Y
        {
            chunk.get(lx as usize, wy as usize, lz as usize)
        } else {
            world.block_at(wx, wy, wz)
        }
    };

    let is_opaque = |wx: i32, wy: i32, wz: i32| -> bool {
        block::info(sample(wx, wy, wz)).is_opaque
    };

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

                for (face_index, face) in FACES.iter().enumerate() {
                    let (dx, dy, dz) = face.dir;

                    // ⭐ 遮挡面剔除：邻居不透明 → 这个面永远看不到 → 不生成任何顶点
                    if is_opaque(wx + dx, wy + dy, wz + dz) {
                        continue;
                    }

                    let (au, av) = face.axes;
                    let (bx, by, bz) = (wx + dx, wy + dy, wz + dz);

                    // ---- 逐角计算 AO ----
                    let mut ao = [1.0f32; 4];
                    for (i, corner) in face.corners.iter().enumerate() {
                        // 这个角在两条切向轴上分别偏向 +1 还是 -1
                        let du = if corner[au] > 0.5 { 1 } else { -1 };
                        let dv = if corner[av] > 0.5 { 1 } else { -1 };

                        let mut s1 = [bx, by, bz];
                        s1[au] += du;
                        let mut s2 = [bx, by, bz];
                        s2[av] += dv;
                        let mut cr = [bx, by, bz];
                        cr[au] += du;
                        cr[av] += dv;

                        ao[i] = vertex_ao(
                            is_opaque(s1[0], s1[1], s1[2]),
                            is_opaque(s2[0], s2[1], s2[2]),
                            is_opaque(cr[0], cr[1], cr[2]),
                        );
                    }

                    // ---- 顶点 ----
                    // 这个面用图集的哪一格（草方块顶面和侧面不同）
                    let (uv0, uv1) = atlas.tile_rect(info.tiles[face_index]);

                    let base = vertices.len() as u32;
                    for (i, corner) in face.corners.iter().enumerate() {
                        // 面内的 (0..1, 0..1) 局部坐标 → 图集 UV
                        let (u, v) = local_uv(face_index, corner);
                        let uv = [
                            uv0[0] + (uv1[0] - uv0[0]) * u,
                            uv0[1] + (uv1[1] - uv0[1]) * v,
                        ];

                        vertices.push(Vertex {
                            position: [
                                wx as f32 + corner[0],
                                wy as f32 + corner[1],
                                wz as f32 + corner[2],
                            ],
                            normal: face.normal,
                            uv,
                            ao: ao[i],
                        });
                    }

                    // ---- 索引：按 AO 选对角线，避免亮度被拉成 X 形 ----
                    if ao[0] + ao[2] > ao[1] + ao[3] {
                        indices.extend_from_slice(&[
                            base,
                            base + 1,
                            base + 2,
                            base,
                            base + 2,
                            base + 3,
                        ]);
                    } else {
                        indices.extend_from_slice(&[
                            base + 1,
                            base + 2,
                            base + 3,
                            base + 1,
                            base + 3,
                            base,
                        ]);
                    }
                }
            }
        }
    }

    MeshData { vertices, indices }
}
