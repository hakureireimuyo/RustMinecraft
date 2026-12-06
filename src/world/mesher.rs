//! 网格生成器 —— **遮挡面剔除 + 跨区块贪心合并 + AO**。
//!
//! # 一次生成「一个区域」，而不是「一个区块」
//!
//! 贪心合并最大的敌人是**边界**：区块是 16×16，合并只能在同一区块内进行，
//! 于是平坦地形被切成一条条 16 格长的短矩形。
//!
//! 现在 mesher 直接吃「一个区域的方块访问器」——渲染层传进来的是一个聚簇
//! （4×4 个区块 = 64×64 方块），合并就能横跨区块边界：
//!
//! ```text
//! 单区块合并：  |----16----|----16----|----16----|
//! 区域合并：    |---------------- 48 ----------------|
//! ```
//!
//! 输出仍然只是一对顶点/索引 buffer，接口没变。
//!
//! # 算法三阶段
//!
//! 1. **面剔除**：邻居不透明 → 跳过
//! 2. **逐层切片 + 贪心合并**：同 layer / tint / AO 的相邻面合成大矩形
//! 3. **AO**：逐角采样 3 个邻居
//!
//! # 两个性能细节
//!
//! - **移位代替除法**：区块边长 16 = `1 << 4`，所以
//!   `wx.div_euclid(16)` 可以写成 `wx >> 4`，`wx.rem_euclid(16)` 写成 `wx & 15`。
//!   算术右移对负数也是向下取整，和 `div_euclid` 完全等价。
//!   区块查找是 mesher 里最热的操作，这一步能省掉可观的除法开销。
//! - **mask 复用**：每个面方向只分配一次 mask 数组，逐层 `fill(None)`，
//!   避免上百万次小分配。

use crate::gpu::buffer::Vertex;
use crate::world::World;
use crate::world::block;
use crate::world::chunk::Chunk;
use crate::world::coords::{CHUNK_SIZE_X, CHUNK_SIZE_Y, CHUNK_SIZE_Z, ChunkPos};

/// 16 = 1 << 4（用于移位代替除法）
const CHUNK_SHIFT: i32 = 4;
const CHUNK_MASK_X: i32 = CHUNK_SIZE_X as i32 - 1;
const CHUNK_MASK_Z: i32 = CHUNK_SIZE_Z as i32 - 1;

pub struct MeshData {
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u32>,
    /// 输出的四边形数量
    pub quads: u32,
    /// 这些四边形一共覆盖了多少个「单位面」（方块×面）
    pub faces: u32,
}

impl MeshData {
    pub fn is_empty(&self) -> bool {
        self.indices.is_empty()
    }

    pub fn triangle_count(&self) -> usize {
        self.indices.len() / 3
    }

    /// 平均每个四边形覆盖多少单位面（1.0 = 完全没合并上）
    pub fn average_quad_area(&self) -> f32 {
        if self.quads == 0 {
            0.0
        } else {
            self.faces as f32 / self.quads as f32
        }
    }
}

struct Face {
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
    // +Y：切片内 u=x, v=z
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
    // +Z：切片内 u=x, v=y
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
    /// 四个角的 AO，量化成 0..=4 档
    ao: [u8; 4],
}

fn vertex_ao(side1: bool, side2: bool, edge_corner: bool) -> f32 {
    if side1 && side2 {
        return 0.0;
    }
    let count = side1 as u8 + side2 as u8 + edge_corner as u8;
    1.0 - count as f32 * 0.25
}

fn ao_level(ao: f32) -> u8 {
    (ao * 4.0).round().clamp(0.0, 4.0) as u8
}

/// 世界坐标 → 贴图 UV（按方块平铺，配合 `AddressMode::Repeat`）
fn world_uv(face_index: usize, wx: f32, wy: f32, wz: f32) -> (f32, f32) {
    match face_index {
        0 => (-wz, -wy),
        1 => (wz, -wy),
        2 => (wx, wz),
        3 => (wx, -wz),
        4 => (wx, -wy),
        _ => (-wx, -wy),
    }
}

/// 生成一个**区域**的网格：`span` × `span` 个区块（每块 16 格）。
///
/// `greedy = false` 时每个单位面（方块×面）各出一个四边形，
/// 用来测量贪心合并到底省了多少。
///
/// 返回 `None` 表示依赖没准备好（区域外一圈邻居区块必须存在）。
pub fn build_region_mesh(
    world: &World,
    first: ChunkPos,
    span: i32,
    greedy: bool,
) -> Option<MeshData> {
    // 含一圈邻居
    let side = span + 2;
    let base = ChunkPos::new(first.x - 1, first.z - 1);

    // 一次性取齐所有区块引用，后续查询是纯数组索引
    let mut chunks: Vec<&Chunk> = Vec::with_capacity((side * side) as usize);
    let mut max_y = 0usize;

    for dz in 0..side {
        for dx in 0..side {
            let pos = ChunkPos::new(base.x + dx, base.z + dz);
            let chunk = world.chunk(pos)?;

            // 只统计区域内部的区块高度
            if dx >= 1 && dz >= 1 && dx <= span && dz <= span {
                max_y = max_y.max(chunk.max_y());
            }
            chunks.push(chunk);
        }
    }
    let max_y = max_y.max(1);

    // 方块采样：区块内快速定位（移位代替除法）
    let sample = |wx: i32, wy: i32, wz: i32| -> block::BlockId {
        if wy < 0 || wy >= CHUNK_SIZE_Y as i32 {
            return block::AIR;
        }
        let cx = (wx >> CHUNK_SHIFT) - base.x;
        let cz = (wz >> CHUNK_SHIFT) - base.z;
        if cx < 0 || cz < 0 || cx >= side || cz >= side {
            return block::AIR;
        }
        chunks[(cz * side + cx) as usize].get_local(
            (wx & CHUNK_MASK_X) as i32,
            wy,
            (wz & CHUNK_MASK_Z) as i32,
        )
    };

    let is_opaque = |wx: i32, wy: i32, wz: i32| -> bool {
        block::info(sample(wx, wy, wz)).is_opaque
    };

    let origin = [
        first.x * CHUNK_SIZE_X as i32,
        0,
        first.z * CHUNK_SIZE_Z as i32,
    ];
    let extents = [
        (span as usize) * CHUNK_SIZE_X,
        max_y,
        (span as usize) * CHUNK_SIZE_Z,
    ];

    let mut vertices = Vec::new();
    let mut indices = Vec::new();
    let mut quads = 0u32;
    let mut faces = 0u32;

    for (face_index, face) in FACES.iter().enumerate() {
        let an = face.normal_axis;
        let (au, av) = face.axes;
        let (dx, dy, dz) = face.dir;

        let extent_n = extents[an];
        let extent_u = extents[au];
        let extent_v = extents[av];

        // 这个面的 mask 只分配一次，逐层复用
        let mut mask: Vec<Option<QuadKey>> = vec![None; extent_u * extent_v];

        for n in 0..extent_n {
            mask.fill(None);

            // ---- 建立这一层的面具 ----
            for v in 0..extent_v {
                for u in 0..extent_u {
                    let mut p = [0i32; 3];
                    p[an] = n as i32;
                    p[au] = u as i32;
                    p[av] = v as i32;

                    let wx = origin[0] + p[0];
                    let wy = origin[1] + p[1];
                    let wz = origin[2] + p[2];

                    let id = sample(wx, wy, wz);
                    if block::is_air(id) {
                        continue;
                    }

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

                    let info = block::info(id);
                    mask[v * extent_u + u] = Some(QuadKey {
                        layer: info.layers[face_index] as u32,
                        tint: info.tints[face_index],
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

                    // 向右扩宽
                    let mut du = 1;
                    if greedy {
                        while u + du < extent_u && mask[v * extent_u + u + du] == Some(key) {
                            du += 1;
                        }
                    }

                    // 向下扩高（整行都要匹配）
                    let mut dv = 1;
                    if greedy {
                        'grow: while v + dv < extent_v {
                            for k in 0..du {
                                if mask[(v + dv) * extent_u + u + k] != Some(key) {
                                    break 'grow;
                                }
                            }
                            dv += 1;
                        }
                    }

                    for k in 0..dv {
                        for j in 0..du {
                            mask[(v + k) * extent_u + u + j] = None;
                        }
                    }

                    // ---- 生成矩形 ----
                    quads += 1;
                    faces += (du * dv) as u32;
                    let base_index = vertices.len() as u32;
                    for (i, corner) in face.corners.iter().enumerate() {
                        let mut lp = [0.0f32; 3];
                        lp[an] = n as f32 + corner[an];
                        lp[au] = u as f32 + corner[au] * du as f32;
                        lp[av] = v as f32 + corner[av] * dv as f32;

                        let wx = origin[0] as f32 + lp[0];
                        let wy = origin[1] as f32 + lp[1];
                        let wz = origin[2] as f32 + lp[2];

                        let (tu, tv) = world_uv(face_index, wx, wy, wz);

                        vertices.push(Vertex {
                            position: [wx, wy, wz],
                            normal: face.normal,
                            uv: [tu, tv],
                            ao: key.ao[i] as f32 * 0.25,
                            layer: key.layer,
                            // a 通道：四边形面积（方块数），给 QuadArea 调试模式用
                            tint: [
                                key.tint[0],
                                key.tint[1],
                                key.tint[2],
                                (du * dv).min(255) as u8,
                            ],
                        });
                    }

                    if key.ao[0] as u16 + key.ao[2] as u16
                        > key.ao[1] as u16 + key.ao[3] as u16
                    {
                        indices.extend_from_slice(&[
                            base_index,
                            base_index + 1,
                            base_index + 2,
                            base_index,
                            base_index + 2,
                            base_index + 3,
                        ]);
                    } else {
                        indices.extend_from_slice(&[
                            base_index + 1,
                            base_index + 2,
                            base_index + 3,
                            base_index + 1,
                            base_index + 3,
                            base_index,
                        ]);
                    }

                    u += du;
                }
                v += 1;
            }
        }
    }

    Some(MeshData {
        vertices,
        indices,
        quads,
        faces,
    })
}
