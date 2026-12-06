//! 区块网格生成器 —— **遮挡面剔除 + 贪心合并（greedy meshing）+ AO**。
//!
//! # 三个阶段
//!
//! 1. **面剔除**：邻居不透明 → 这个面看不见 → 不生成。
//! 2. **贪心合并**：同一层切片里，把「同贴图 + 同颜色 + 同 AO」的相邻面
//!    合并成大矩形，而不是每格出 4 个顶点。
//! 3. **AO**：逐角计算环境光遮蔽，写进顶点属性。
//!
//! # 贪心合并怎么做
//!
//! 对每个朝向（6 个），沿法线方向逐层切片；每层是一张二维「面具」：
//!
//! ```text
//!   ┌──┬──┬──┐        扫描：从左上角开始，先向右扩展宽 w，
//!   │A │A │B │        再向下扩展高 h；把 (u,v,w,h) 合成一个矩形，
//!   ├──┼──┼──┤        然后把这块从面具上抹掉，继续扫。
//!   │A │A │B │
//!   └──┴──┴──┘
//!        ↓
//!   2 个矩形（原来 6 个方块面 → 2 个 quad）
//! ```
//!
//! 合并条件必须包含：贴图层 layer、颜色 tint、**这个面的 4 个角 AO**。
//! 只要 AO 不同就不能合并，否则矩形的 AO 会被「拉平」，出现错误的明暗过渡。
//!
//! # UV 为什么改成世界坐标
//!
//! 合并后的矩形横向要跨 w 个方块，UV 必须从 0 涨到 w 才能平铺贴图。
//! 用「世界坐标」当 UV 天然满足这一点：
//!
//! ```text
//! uv = (world_x, world_z)   // 顶面
//! ```
//!
//! 配合采样器的 `AddressMode::Repeat`，纹理按方块对齐、跨区块也连续。
//! 这也顺带解决了「相邻矩形之间纹理错位」的问题。
//!
//! # 两个容易写错的地方
//!
//! 1. **绕序**：四角顺序必须从外面看是逆时针。合并只是沿两条切向轴
//!    缩放（正缩放），所以沿用原始四角顺序就不会破坏绕序。
//! 2. **切片坐标与方块坐标的映射**：每个朝向有自己的
//!    `(法线轴, 切向 u 轴, 切向 v 轴)`，写反了会得到「穿透」的三角形。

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
    /// 邻居方向（单位向量）
    dir: (i32, i32, i32),
    normal: [f32; 3],
    /// 四个角相对「方块最小角」的偏移（从外面看逆时针）
    corners: [[f32; 3]; 4],
    /// 法线所在的轴：0=x, 1=y, 2=z
    normal_axis: usize,
    /// 两个切向轴（u, v）
    axes: (usize, usize),
}

/// 六个方向的绕序表。
///
/// 验证方法：取前三个角 a、b、c，计算 `(b-a) × (c-a)`，结果必须等于 `normal`。
/// 例如 +X 面：a=(1,0,1), b=(1,0,0), c=(1,1,0) → cross=(1,0,0) ✓
const FACES: [Face; 6] = [
    // +X：法线沿 x，切片内 u=y, v=z
    Face {
        dir: (1, 0, 0),
        normal: [1.0, 0.0, 0.0],
        corners: [[1.0, 0.0, 1.0], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0], [1.0, 1.0, 1.0]],
        normal_axis: 0,
        axes: (1, 2),
    },
    // -X
    Face {
        dir: (-1, 0, 0),
        normal: [-1.0, 0.0, 0.0],
        corners: [[0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, 1.0, 1.0], [0.0, 1.0, 0.0]],
        normal_axis: 0,
        axes: (1, 2),
    },
    // +Y：法线沿 y，切片内 u=x, v=z
    Face {
        dir: (0, 1, 0),
        normal: [0.0, 1.0, 0.0],
        corners: [[0.0, 1.0, 1.0], [1.0, 1.0, 1.0], [1.0, 1.0, 0.0], [0.0, 1.0, 0.0]],
        normal_axis: 1,
        axes: (0, 2),
    },
    // -Y
    Face {
        dir: (0, -1, 0),
        normal: [0.0, -1.0, 0.0],
        corners: [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 0.0, 1.0], [0.0, 0.0, 1.0]],
        normal_axis: 1,
        axes: (0, 2),
    },
    // +Z：法线沿 z，切片内 u=x, v=y
    Face {
        dir: (0, 0, 1),
        normal: [0.0, 0.0, 1.0],
        corners: [[0.0, 0.0, 1.0], [1.0, 0.0, 1.0], [1.0, 1.0, 1.0], [0.0, 1.0, 1.0]],
        normal_axis: 2,
        axes: (0, 1),
    },
    // -Z
    Face {
        dir: (0, 0, -1),
        normal: [0.0, 0.0, -1.0],
        corners: [[1.0, 0.0, 0.0], [0.0, 0.0, 0.0], [0.0, 1.0, 0.0], [1.0, 1.0, 0.0]],
        normal_axis: 2,
        axes: (0, 1),
    },
];

/// 一个方块面的「合并键」：这四项相同才能合并。
#[derive(Clone, Copy, PartialEq, Eq)]
struct QuadKey {
    layer: u32,
    tint: [u8; 3],
    /// 四个角的 AO，量化成 0..=4 档（便于比较与去噪）
    ao: [u8; 4],
}

/// 由三个遮挡信息算出这一角的亮度。
fn vertex_ao(side1: bool, side2: bool, edge_corner: bool) -> f32 {
    if side1 && side2 {
        return 0.0;
    }
    let count = side1 as u8 + side2 as u8 + edge_corner as u8;
    1.0 - count as f32 * 0.25
}

/// 把 0..1 的 AO 量化成 0..=4
fn ao_level(ao: f32) -> u8 {
    (ao * 4.0).round().clamp(0.0, 4.0) as u8
}

/// 世界坐标 → 贴图 UV（按方块平铺，配合 `AddressMode::Repeat`）
fn world_uv(face_index: usize, wx: f32, wy: f32, wz: f32) -> (f32, f32) {
    match face_index {
        0 => (-wz, -wy), // +X
        1 => (wz, -wy),  // -X
        2 => (wx, wz),   // +Y
        3 => (wx, -wz),  // -Y
        4 => (wx, -wy),  // +Z
        _ => (-wx, -wy), // -Z
    }
}

fn axis_size(axis: usize, max_y: usize) -> usize {
    match axis {
        0 => CHUNK_SIZE_X,
        1 => max_y.max(1),
        _ => CHUNK_SIZE_Z,
    }
}

/// 生成一个区块的网格（贪心合并）。
pub fn build_mesh(world: &World, pos: ChunkPos) -> MeshData {
    let mut vertices = Vec::new();
    let mut indices = Vec::new();

    let Some(chunk) = world.chunk(pos) else {
        return MeshData { vertices, indices };
    };

    let (origin_x, origin_z) = pos.origin();
    let max_y = chunk.max_y();

    // 采样邻居方块：优先区块内直接索引，只有跨边界才进 World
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

    for (face_index, face) in FACES.iter().enumerate() {
        let an = face.normal_axis;
        let (au, av) = face.axes;
        let (dx, dy, dz) = face.dir;

        let extent_n = axis_size(an, max_y);
        let extent_u = axis_size(au, max_y);
        let extent_v = axis_size(av, max_y);

        // 逐层切片
        for n in 0..extent_n {
            // ---- 建立这一层的面具 ----
            let mut mask: Vec<Option<QuadKey>> = vec![None; extent_u * extent_v];

            for v in 0..extent_v {
                for u in 0..extent_u {
                    // 切片坐标 → 方块局部坐标
                    let mut p = [0i32; 3];
                    p[an] = n as i32;
                    p[au] = u as i32;
                    p[av] = v as i32;

                    let id = chunk.get(p[0] as usize, p[1] as usize, p[2] as usize);
                    if block::is_air(id) {
                        continue;
                    }

                    let wx = origin_x + p[0];
                    let wy = p[1];
                    let wz = origin_z + p[2];

                    // 遮挡面剔除
                    if is_opaque(wx + dx, wy + dy, wz + dz) {
                        continue;
                    }

                    // ---- 四个角的 AO ----
                    let (bx, by, bz) = (wx + dx, wy + dy, wz + dz);
                    let mut ao = [0u8; 4];
                    for (i, corner) in face.corners.iter().enumerate() {
                        let du = if corner[au] > 0.5 { 1 } else { -1 };
                        let dv = if corner[av] > 0.5 { 1 } else { -1 };

                        let mut s1 = [bx, by, bz];
                        s1[au] += du;
                        let mut s2 = [bx, by, bz];
                        s2[av] += dv;
                        let mut cr = [bx, by, bz];
                        cr[au] += du;
                        cr[av] += dv;

                        ao[i] = ao_level(vertex_ao(
                            is_opaque(s1[0], s1[1], s1[2]),
                            is_opaque(s2[0], s2[1], s2[2]),
                            is_opaque(cr[0], cr[1], cr[2]),
                        ));
                    }

                    mask[v * extent_u + u] = Some(QuadKey {
                        layer: block::info(id).layers[face_index] as u32,
                        tint: block::info(id).tints[face_index],
                        ao,
                    });
                }
            }

            // ---- 贪心扫描 ----
            let mut v = 0;
            while v < extent_v {
                let mut u = 0;
                while u < extent_u {
                    let Some(key) = mask[v * extent_u + u] else {
                        u += 1;
                        continue;
                    };

                    // 向右扩展宽度
                    let mut du = 1;
                    while u + du < extent_u && mask[v * extent_u + u + du] == Some(key) {
                        du += 1;
                    }

                    // 向下扩展高度（整行都要匹配）
                    let mut dv = 1;
                    'grow: while v + dv < extent_v {
                        for k in 0..du {
                            if mask[(v + dv) * extent_u + u + k] != Some(key) {
                                break 'grow;
                            }
                        }
                        dv += 1;
                    }

                    // 抹掉已合并的区域
                    for k in 0..dv {
                        for j in 0..du {
                            mask[(v + k) * extent_u + u + j] = None;
                        }
                    }

                    // ---- 生成矩形 ----
                    let base = vertices.len() as u32;
                    for (i, corner) in face.corners.iter().enumerate() {
                        let mut lp = [0.0f32; 3];
                        lp[an] = n as f32 + corner[an];
                        lp[au] = u as f32 + corner[au] * du as f32;
                        lp[av] = v as f32 + corner[av] * dv as f32;

                        let wx = origin_x as f32 + lp[0];
                        let wy = lp[1];
                        let wz = origin_z as f32 + lp[2];

                        let (tu, tv) = world_uv(face_index, wx, wy, wz);

                        vertices.push(Vertex {
                            position: [wx, wy, wz],
                            normal: face.normal,
                            uv: [tu, tv],
                            ao: key.ao[i] as f32 * 0.25,
                            layer: key.layer,
                            // a 通道复用为「四边形面积（方块数）」，
                            // 只给 QuadArea 调试模式用，正常渲染忽略
                            tint: [
                                key.tint[0],
                                key.tint[1],
                                key.tint[2],
                                (du * dv).min(255) as u8,
                            ],
                        });
                    }

                    // 按 AO 选对角线，避免明暗被拉成 X 形
                    if key.ao[0] as u16 + key.ao[2] as u16
                        > key.ao[1] as u16 + key.ao[3] as u16
                    {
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

                    u += du;
                }
                v += 1;
            }
        }
    }

    MeshData { vertices, indices }
}
