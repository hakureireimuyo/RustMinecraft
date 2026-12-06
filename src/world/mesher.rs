//! 区块网格生成器 —— **遮挡面剔除 + 区块内贪心合并 + AO**。
//!
//! # 为什么回到「逐区块」
//!
//! 之前试过把一整个 4×4 区块的区域一起 mesher，让贪心矩形跨过区块边界。
//! 实测三角形只减少 **1.5%**（平均合并面积本来就只有 2 格），
//! 却带来了一个真实的代价：**任何一个方块改动都要重建 64×64 的区域**。
//! 收益远小于耦合成本，所以回退成逐区块构建。
//!
//! 现在每个区块独立构建，聚簇只负责把 16 个区块的网格拼进同一对 buffer
//! （减少 draw call，不改变几何）。
//!
//! # 顶点是压缩格式
//!
//! 顶点只存「相对聚簇原点的局部整数坐标 + 打包字段」，共 12 字节。
//! 法线/UV 由着色器根据面序号推导，见 `gpu::buffer::Vertex`。
//!
//! # 三个性能细节
//!
//! - **移位代替除法**：区块边长 16 = `1 << 4`，`div_euclid(16)` → `>> 4`，
//!   `rem_euclid(16)` → `& 15`（算术右移对负数也是向下取整，语义等价）。
//! - **mask 复用**：每个面方向只分配一次 mask，逐层 `fill(None)`。
//! - **只遍历到 max_y**：地形上方的空气层直接跳过。

use crate::gpu::buffer::Vertex;
use crate::world::World;
use crate::world::block;
use crate::world::coords::{CHUNK_SIZE_X, CHUNK_SIZE_Y, CHUNK_SIZE_Z, ChunkPos};

/// 16 = 1 << 4
const CHUNK_SHIFT: i32 = 4;
const CHUNK_MASK_X: i32 = CHUNK_SIZE_X as i32 - 1;
const CHUNK_MASK_Z: i32 = CHUNK_SIZE_Z as i32 - 1;

pub struct MeshData {
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u32>,
    /// 输出的四边形数量
    pub quads: u32,
    /// 这些四边形一共覆盖了多少个「单位面」
    pub faces: u32,
    /// 自检：有地表但没有顶面覆盖的粗列数。正常必须为 0。
    /// > 0 说明该位置从上方看是透空的 —— 也就是「空洞」。
    pub holes: u32,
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
    dir: (i32, i32, i32),
    /// 四个角相对「方块最小角」的偏移（从外面看逆时针）
    corners: [[f32; 3]; 4],
    normal_axis: usize,
    axes: (usize, usize),
}

/// 六个方向的绕序表（顺序必须和着色器里的 `face_normal` / `face_uv` 一致）。
///
/// 验证方法：取前三个角 a、b、c，计算 `(b-a) × (c-a)`，必须等于该面的法线。
const FACES: [Face; 6] = [
    Face {
        dir: (1, 0, 0),
        corners: [[1.0, 0.0, 1.0], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0], [1.0, 1.0, 1.0]],
        normal_axis: 0,
        axes: (1, 2),
    },
    Face {
        dir: (-1, 0, 0),
        corners: [[0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, 1.0, 1.0], [0.0, 1.0, 0.0]],
        normal_axis: 0,
        axes: (1, 2),
    },
    Face {
        dir: (0, 1, 0),
        corners: [[0.0, 1.0, 1.0], [1.0, 1.0, 1.0], [1.0, 1.0, 0.0], [0.0, 1.0, 0.0]],
        normal_axis: 1,
        axes: (0, 2),
    },
    Face {
        dir: (0, -1, 0),
        corners: [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 0.0, 1.0], [0.0, 0.0, 1.0]],
        normal_axis: 1,
        axes: (0, 2),
    },
    Face {
        dir: (0, 0, 1),
        corners: [[0.0, 0.0, 1.0], [1.0, 0.0, 1.0], [1.0, 1.0, 1.0], [0.0, 1.0, 1.0]],
        normal_axis: 2,
        axes: (0, 1),
    },
    Face {
        dir: (0, 0, -1),
        corners: [[1.0, 0.0, 0.0], [0.0, 0.0, 0.0], [0.0, 1.0, 0.0], [1.0, 1.0, 0.0]],
        normal_axis: 2,
        axes: (0, 1),
    },
];

/// 一个方块面的「合并键」
#[derive(Clone, Copy, PartialEq, Eq)]
struct QuadKey {
    layer: u8,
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

/// 生成一个区块的网格。
///
/// - `greedy = false`：每个单位面各出一个四边形（用于测量合并收益）
/// - `origin`：聚簇原点（世界坐标）。顶点存的是相对它的小整数坐标
///
/// 返回 `None` 表示 8 个邻居还没全部加载（边缘的面剔除与 AO 会算错）。
pub fn build_mesh(
    world: &World,
    pos: ChunkPos,
    greedy: bool,
    origin: [i32; 3],
    step: i32,
) -> Option<MeshData> {
    let chunk = world.chunk(pos)?;
    if !world.has_neighbors(pos) {
        return None;
    }

    // step > 1 → 走高度场 LOD 路径
    let step = step.max(1);
    if step > 1 {
        return build_heightmap_mesh(world, pos, greedy, origin, step);
    }

    let (chunk_x, chunk_z) = pos.origin();
    let max_y = chunk.max_y().max(1) as i32;

    // 区块内快速采样（邻居可能跨到隔壁区块 → 走 World）
    let sample = |wx: i32, wy: i32, wz: i32| -> block::BlockId {
        let lx = wx - chunk_x;
        let lz = wz - chunk_z;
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

    // 顶点坐标 = 世界坐标 - 聚簇原点
    let base = [chunk_x - origin[0], -origin[1], chunk_z - origin[2]];

    // ------------------------------------------------------------------
    // LOD 粗体素占用表
    // ------------------------------------------------------------------
    //
    // 为什么不能「点采样」：
    //
    // 直接把 `world.block_at(x*step, y*step, z*step)` 当作整个 step³ 粗体素的
    // 内容，等价于**丢弃**了其余 (step³-1) 个方块。地形在陡坡处一列里可能
    // 有 step 格高差，采样点恰好落在空气上，那一整根粗列就被判成空的 →
    // 远处山体出现一个个透空的窟窿（截图上的「空洞」）。
    //
    // 正确做法是**膨胀采样**（上包络）：一个粗体素只要它覆盖的 step³ 区域里
    // 有任意一个实心方块，就算实心。这样 LOD 只会让地形「变胖/变高」，
    // 永远不会穿孔。
    //
    // 实现上不做 step³ 次穷举（s=4 时是 64 次）—— 而是按粗列 (cx, cz) 先求出
    // 该 step×step 方块列里**最高的实心 y**，然后从下往上填：
    //     cy 实心  <=>  cy * step <= top
    // 这一步把 O(step³) 降到 O(step² + 列高)，比原来的逐格遍历还快。
    let s = step;
    let ex = CHUNK_SIZE_X as i32 / s;
    let ez = CHUNK_SIZE_Z as i32 / s;
    let ey = ((max_y + s - 1) / s).max(1);

    let occ_index = |x: i32, y: i32, z: i32| -> usize { ((y * ez + z) * ex + x) as usize };
    let mut occ: Vec<u8> = vec![0; (ex * ey * ez) as usize];

    // ---- 空洞自检 ----
    // surface[c]：这个粗列有地表（有实心方块）
    // covered[c]：这个粗列被某个朝上顶面盖住了
    // holes = surface - covered ，应该恒为 0
    let mut surface = vec![false; (ex * ez) as usize];
    let mut covered = vec![false; (ex * ez) as usize];

    for cz in 0..ez {
        for cx in 0..ex {
            let wx0 = chunk_x + cx * s;
            let wz0 = chunk_z + cz * s;

            // 从高往低扫，直到 step×step 每一列都找到自己的 top
            let mut found = [false; 16];
            let mut remaining = s * s;
            let mut top = -1i32;
            let mut top_id: block::BlockId = block::AIR;
            let mut y = max_y - 1;
            while remaining > 0 && y >= 0 {
                for dz in 0..s {
                    for dx in 0..s {
                        let i = (dz * s + dx) as usize;
                        if found[i] {
                            continue;
                        }
                        let id = sample(wx0 + dx, y, wz0 + dz);
                        if !block::is_air(id) {
                            found[i] = true;
                            remaining -= 1;
                            if y > top {
                                top = y;
                                top_id = id;
                            }
                        }
                    }
                }
                y -= 1;
            }

            let ci = (cz * ex + cx) as usize;
            let _ = ci;

            if top < 0 {
                continue;
            }
            surface[ci] = true;
            // 自下而上填充：粗体素底面 cy*step 一旦高于 top 就停止
            for cy in 0..ey {
                if cy * s > top {
                    break;
                }
                // 贴图 id 用该粗体素底部的真实方块；底部若是洞穴空气则退回 top_id
                let bottom = sample(wx0, cy * s, wz0);
                let id = if block::is_air(bottom) { top_id } else { bottom };
                occ[occ_index(cx, cy, cz)] = id.min(255) as u8;
            }
        }
    }

    // 粗体素访问器：表内直接查（膨胀后的 LOD 几何自洽）；
    // 表外（跨区块）退回**精确**世界采样。
    let block_at_coarse = |x: i32, y: i32, z: i32| -> block::BlockId {
        if x >= 0 && y >= 0 && z >= 0 && x < ex && y < ey && z < ez {
            occ[occ_index(x, y, z)] as block::BlockId
        } else {
            sample(chunk_x + x * s, y * s, chunk_z + z * s)
        }
    };

    // 遮挡判定：
    //
    // 表内 —— 查膨胀后的粗体素，LOD 几何自洽。
    //
    // 跨区块 —— 必须**保守**：只有当邻居在 [y*step, y*step+step) 这 step 个方块
    // 上**全部**不透明时才算遮挡。因为邻居 cluster 的 LOD 可能比我们细（step 更小），
    // 它的真实表面可能落在我们粗体素的中部，下半段实心上半段是空气。
    // 若只看一层（点采样）就会错误剔除侧面 → 两个 LOD 交接处露出一条缝。
    // 保守判定宁可多生成一面墙，把缝盖住。
    let coarse_opaque = |x: i32, y: i32, z: i32| -> bool {
        if x >= 0 && y >= 0 && z >= 0 && x < ex && y < ey && z < ez {
            block::info(occ[occ_index(x, y, z)] as block::BlockId).is_opaque
        } else {
            let wx = chunk_x + x * s;
            let wz = chunk_z + z * s;
            for k in 0..s {
                if !block::info(sample(wx, y * s + k, wz)).is_opaque {
                    return false;
                }
            }
            true
        }
    };

    let extents = [ex, ey, ez];

    let mut vertices = Vec::new();
    let mut indices = Vec::new();
    let mut quads = 0u32;
    let mut faces = 0u32;

    for (face_index, face) in FACES.iter().enumerate() {
        let an = face.normal_axis;
        let (au, av) = face.axes;
        let (dx, dy, dz) = face.dir;

        let (extent_n, extent_u, extent_v) = (extents[an], extents[au], extents[av]);
        let stride = extent_u as usize;
        let mi = |v: i32, u: i32| v as usize * stride + u as usize;
        let mut mask: Vec<Option<QuadKey>> = vec![None; (extent_u * extent_v) as usize];

        for n in 0..extent_n {
            mask.fill(None);

            for v in 0..extent_v {
                for u in 0..extent_u {
                    let mut p = [0i32; 3];
                    p[an] = n;
                    p[au] = u;
                    p[av] = v;

                    let id = block_at_coarse(p[0], p[1], p[2]);
                    if block::is_air(id) {
                        continue;
                    }

                    // 遮挡面剔除（同样在粗体素空间里做，索引差是 ±1 而不是 ±step）
                    if coarse_opaque(p[0] + dx, p[1] + dy, p[2] + dz) {
                        continue;
                    }

                    // 四角 AO：只在全细节网格上算。
                    //
                    // 粗网格算 AO 会把 greedy 合并彻底打碎（相邻粗体素的 AO 不同），
                    // 实测三角形从 320k 涨到 425k（+33%），不划算。
                    // 于是改为在着色器里按距离把 AO **平滑淡出**：
                    // 近处仍然有完整 AO，远处强度逐渐归零，看不到「明暗分界线」。
                    let mut ao = [4u8; 4];
                    if s == 1 {
                        let b = [p[0] + dx, p[1] + dy, p[2] + dz];
                        for (i, corner) in face.corners.iter().enumerate() {
                            let du = if corner[au] > 0.5 { 1 } else { -1 };
                            let dv = if corner[av] > 0.5 { 1 } else { -1 };

                            let mut s1 = b;
                            s1[au] += du;
                            let mut s2 = b;
                            s2[av] += dv;
                            let mut cr = b;
                            cr[au] += du;
                            cr[av] += dv;

                            ao[i] = ao_level(vertex_ao(
                                coarse_opaque(s1[0], s1[1], s1[2]),
                                coarse_opaque(s2[0], s2[1], s2[2]),
                                coarse_opaque(cr[0], cr[1], cr[2]),
                            ));
                        }
                    }

                    mask[mi(v, u)] = Some(QuadKey {
                        layer: block::info(id).layers[face_index] as u8,
                        ao,
                    });
                }
            }

            // ---- 贪心扫描 ----
            let mut v = 0;
            while v < extent_v {
                let mut u = 0;
                while u < extent_u {
                    let Some(key) = mask[mi(v, u)] else {
                        u += 1;
                        continue;
                    };

                    let mut du = 1;
                    if greedy {
                        while u + du < extent_u && mask[mi(v, u + du)] == Some(key) {
                            du += 1;
                        }
                    }

                    let mut dv = 1;
                    if greedy {
                        'grow: while v + dv < extent_v {
                            for k in 0..du {
                                if mask[mi(v + dv, u + k)] != Some(key) {
                                    break 'grow;
                                }
                            }
                            dv += 1;
                        }
                    }

                    for k in 0..dv {
                        for j in 0..du {
                            mask[mi(v + k, u + j)] = None;
                        }
                    }

                    // ---- 生成矩形 ----
                    quads += 1;
                    faces += (du * dv) as u32;
                    let area = (du * dv).min(255) as u8;

                    // 自检：朝上的顶面盖住了哪些粗列
                    if dy == 1 {
                        for k in 0..dv {
                            for j in 0..du {
                                covered[mi(v + k, u + j)] = true;
                            }
                        }
                    }

                    let base_index = vertices.len() as u32;
                    for (i, corner) in face.corners.iter().enumerate() {
                        let mut lp = [0i32; 3];
                        lp[an] = (n + corner[an] as i32) * step;
                        lp[au] = (u + corner[au] as i32 * du) * step;
                        lp[av] = (v + corner[av] as i32 * dv) * step;

                        // 相对聚簇原点的局部坐标
                        let local = [
                            (base[0] + lp[0]) as u16,
                            (base[1] + lp[1]) as u16,
                            (base[2] + lp[2]) as u16,
                        ];

                        vertices.push(Vertex::new(
                            local,
                            face_index as u32,
                            key.ao[i],
                            key.layer,
                            area,
                        ));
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

    let holes = surface
        .iter()
        .zip(covered.iter())
        .filter(|(surf, cov)| **surf && !**cov)
        .count() as u32;

    Some(MeshData {
        vertices,
        indices,
        quads,
        faces,
        holes,
    })
}

/// 把一个面推入网格（corner 表来自 `FACES`，从外面看逆时针）。
///
/// `min` / `size` 是这个面所在盒子的最小角与尺寸（世界坐标，方块单位）。
/// 顶点只存整数值，所以调用方必须保证 `min + corner * size` 是精确整数。
fn push_quad(
    vertices: &mut Vec<Vertex>,
    indices: &mut Vec<u32>,
    base: [i32; 3],
    min: [f32; 3],
    size: [f32; 3],
    face_index: usize,
    layer: u8,
    area: u8,
) {
    let bi = vertices.len() as u32;
    for corner in FACES[face_index].corners {
        let lp = [
            (min[0] + corner[0] * size[0]) as i32,
            (min[1] + corner[1] * size[1]) as i32,
            (min[2] + corner[2] * size[2]) as i32,
        ];
        vertices.push(Vertex::new(
            [
                (base[0] + lp[0]) as u16,
                (base[1] + lp[1]) as u16,
                (base[2] + lp[2]) as u16,
            ],
            face_index as u32,
            4,
            layer,
            area,
        ));
    }
    indices.extend_from_slice(&[bi, bi + 1, bi + 2, bi, bi + 2, bi + 3]);
}

/// LOD 粗网格（step > 1）：**高度场网格**。
///
/// # 为什么不能把粗体素当成一个立方体
///
/// 之前粗体素的顶面高度被量化到 step 的倍数（`ceil(top / step) * step`），
/// 导致粗网格整体比真实地形高出 0..step-1 格。这在 LOD 交界处就是一条
/// 看得见的「台阶断层」—— 地形忽然抬高了一截。
///
/// # 换个思路：只在 XZ 上抽稀，Y 用真实高度
///
/// 远处的地形本质上是高度场（没有洞穴、没有悬空平台），所以：
///
/// ```text
/// 粗格 (cx, cz) 的高度 = 它覆盖的 step×step 个方块列里的最高实心 y
/// ```
///
/// 顶面画在 `y = top + 1`，相邻粗格高度不同就补一段垂直墙面。
/// 这样粗网格的最高点和全细节网格完全一致，交界处严丝合缝。
///
/// 代价：粗格用「范围内的最大值」，所以陡坡处会略微向外鼓一点点；
/// 但那是真实地形高差，不是量化误差，量级只有原来的 1/step。
fn build_heightmap_mesh(
    world: &World,
    pos: ChunkPos,
    greedy: bool,
    origin: [i32; 3],
    s: i32,
) -> Option<MeshData> {
    let chunk = world.chunk(pos)?;
    let (chunk_x, chunk_z) = pos.origin();
    let max_y = chunk.max_y().max(1) as i32;

    let ex = CHUNK_SIZE_X as i32 / s;
    let ez = CHUNK_SIZE_Z as i32 / s;

    let sample = |wx: i32, wy: i32, wz: i32| -> block::BlockId {
        let lx = wx - chunk_x;
        let lz = wz - chunk_z;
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

    // 一根 step×step 方块柱里最高的实心方块（`best == -1` 表示全空）
    let column_top = |wx0: i32, wz0: i32, upper: i32| -> (i32, block::BlockId) {
        let mut best = -1;
        let mut best_id = block::AIR;
        for dz in 0..s {
            for dx in 0..s {
                let mut y = upper;
                while y > best {
                    let id = sample(wx0 + dx, y, wz0 + dz);
                    if !block::is_air(id) {
                        best = y;
                        best_id = id;
                        break;
                    }
                    y -= 1;
                }
            }
        }
        (best, best_id)
    };

    let mut tops = vec![-1i32; (ex * ez) as usize];
    let mut ids = vec![block::AIR; (ex * ez) as usize];
    for cz in 0..ez {
        for cx in 0..ex {
            let (t, id) = column_top(chunk_x + cx * s, chunk_z + cz * s, max_y - 1);
            let i = (cz * ex + cx) as usize;
            tops[i] = t;
            ids[i] = id;
        }
    }

    // ---- 墙的下沿怎么取 ----
    //
    // 同区块内：邻居粗格的高度本身就够（同 LOD，两边顶面必然对齐）。
    //
    // 跨区块：必须用邻居那 s×s 范围里**最低的那一列**的 top，不能用最高值。
    //   因为全细节网格（step=1）在交界处是逐列精确高度，而我们的粗格只有一个
    //   「s×s 最高值」。如果按最高值判断「邻居已经挡住我了」，邻居在交界处的
    //   低洼列就会露出一条缝 —— 这就是和全细节区块衔接处的主要空洞来源。
    //   用最低列做下沿，墙一定把缝盖满；多出来的部分被邻居的实体挡住，看不见。
    const MAX_SKIRT: i32 = 48;

    let neighbor_upper = |wx: i32, wz: i32| -> i32 {
        world
            .chunk(ChunkPos::from_block(wx, wz))
            .map(|c| (c.max_y().max(1) as i32) - 1)
            .unwrap_or(CHUNK_SIZE_Y as i32 - 1)
    };

    // 该 s×s 范围里「各列 top」的最小值（全空返回 -1）。
    // `upper` 是已知最大高度，用它收窄扫描范围。
    let column_min_top = |wx0: i32, wz0: i32, upper: i32| -> i32 {
        let mut lowest = i32::MAX;
        for dz in 0..s {
            for dx in 0..s {
                let mut y = upper;
                let mut found = -1;
                while y >= 0 {
                    if !block::is_air(sample(wx0 + dx, y, wz0 + dz)) {
                        found = y;
                        break;
                    }
                    y -= 1;
                }
                lowest = lowest.min(found);
            }
        }
        if lowest == i32::MAX { -1 } else { lowest }
    };

    let wall_lo = |cx: i32, cz: i32, dx: i32, dz: i32, t: i32| -> i32 {
        let (cx2, cz2) = (cx + dx, cz + dz);
        if cx2 >= 0 && cz2 >= 0 && cx2 < ex && cz2 < ez {
            tops[(cz2 * ex + cx2) as usize]
        } else {
            let wx = chunk_x + cx2 * s;
            let wz = chunk_z + cz2 * s;
            let hi = column_top(wx, wz, neighbor_upper(wx, wz)).0;
            column_min_top(wx, wz, hi).max(t - MAX_SKIRT)
        }
    };

    let base = [chunk_x - origin[0], -origin[1], chunk_z - origin[2]];

    let mut vertices: Vec<Vertex> = Vec::new();
    let mut indices: Vec<u32> = Vec::new();
    let mut quads = 0u32;
    let mut faces = 0u32;
    let mut covered = vec![false; (ex * ez) as usize];

    // ---- 顶面：在 (cx, cz) 平面上做 2D 贪心合并 ----
    let mut mask: Vec<Option<(i32, u8)>> = vec![None; (ex * ez) as usize];
    for i in 0..(ex * ez) as usize {
        if tops[i] >= 0 {
            mask[i] = Some((tops[i], block::info(ids[i]).layers[2] as u8));
        }
    }

    for cz in 0..ez {
        for cx in 0..ex {
            let Some(key) = mask[(cz * ex + cx) as usize] else {
                continue;
            };

            let mut du = 1;
            if greedy {
                while cx + du < ex && mask[(cz * ex + cx + du) as usize] == Some(key) {
                    du += 1;
                }
            }

            let mut dv = 1;
            if greedy {
                'grow: while cz + dv < ez {
                    for k in 0..du {
                        if mask[((cz + dv) * ex + cx + k) as usize] != Some(key) {
                            break 'grow;
                        }
                    }
                    dv += 1;
                }
            }

            for k in 0..dv {
                for j in 0..du {
                    let idx = ((cz + k) * ex + cx + j) as usize;
                    mask[idx] = None;
                    covered[idx] = true;
                }
            }

            push_quad(
                &mut vertices,
                &mut indices,
                base,
                [(cx * s) as f32, (key.0 + 1) as f32, (cz * s) as f32],
                [(du * s) as f32, 0.0, (dv * s) as f32],
                2,
                key.1,
                (du * dv).min(255) as u8,
            );
            quads += 1;
            faces += (du * dv) as u32;
        }
    }

    // ---- 侧面：和 4 邻居比高度，多出来的部分补一堵墙 ----
    //
    // 这里也做贪心：同一方向上相邻粗格的「落差高度 + 贴图」一样时，
    // 可以拼成一堵长墙。山坡上连续高差相同的情况非常多，
    // 这一步能把墙面四边形数量砍掉一大截（不影响外观）。
    const SIDES: [(usize, i32, i32); 4] = [(0, 1, 0), (1, -1, 0), (4, 0, 1), (5, 0, -1)];
    let mut used = vec![false; (ex * ez) as usize];
    // 自检：每格每个方向的墙实际覆盖的 y 区间 [lo, hi)
    let mut wall: Vec<[Option<(i32, i32)>; 4]> = vec![[None; 4]; (ex * ez) as usize];
    for (slot, (face_index, dx, dz)) in SIDES.iter().copied().enumerate() {
        used.fill(false);
        // ±X 的面沿 z 延伸，±Z 的面沿 x 延伸
        let (ax, az) = if dx != 0 { (0, 1) } else { (1, 0) };

        for cz in 0..ez {
            for cx in 0..ex {
                let i = (cz * ex + cx) as usize;
                if used[i] {
                    continue;
                }
                let t = tops[i];
                if t < 0 {
                    continue;
                }
                let (cx2, cz2) = (cx + dx, cz + dz);
                let in_chunk = cx2 >= 0 && cz2 >= 0 && cx2 < ex && cz2 < ez;

                let lo = wall_lo(cx, cz, dx, dz, t);
                if t <= lo {
                    continue;
                }
                let height = t - lo;
                let layer = block::info(ids[i]).layers[face_index] as u8;

                // 只合并「邻居也在本区块内」的墙 —— 跳区块的墙下沿靠扫描得出，
                // 每格都可能不同，合并会错位（这正是之前出现洞的原因）。
                let mut len = 1;
                if greedy && in_chunk {
                    loop {
                        let (nx, nz) = (cx + ax * len, cz + az * len);
                        if nx >= ex || nz >= ez {
                            break;
                        }
                        let ni = (nz * ex + nx) as usize;
                        if used[ni] || tops[ni] != t {
                            break;
                        }
                        if wall_lo(nx, nz, dx, dz, t) != lo {
                            break;
                        }
                        if block::info(ids[ni]).layers[face_index] as u8 != layer {
                            break;
                        }
                        len += 1;
                    }
                }

                for k in 0..len {
                    let (nx, nz) = (cx + ax * k, cz + az * k);
                    let ni = (nz * ex + nx) as usize;
                    used[ni] = true;
                    wall[ni][slot] = Some((lo + 1, t + 1));
                }

                let size_x = if ax != 0 { (len * s) as f32 } else { s as f32 };
                let size_z = if az != 0 { (len * s) as f32 } else { s as f32 };

                push_quad(
                    &mut vertices,
                    &mut indices,
                    base,
                    [(cx * s) as f32, (lo + 1) as f32, (cz * s) as f32],
                    [size_x, height as f32, size_z],
                    face_index,
                    layer,
                    (height * len).min(255) as u8,
                );
                quads += 1;
                faces += (height * len) as u32;
            }
        }
    }

    let mut holes = (0..(ex * ez) as usize)
        .filter(|&i| tops[i] >= 0 && !covered[i])
        .count() as u32;

    // ---- 严格自检：交界处逐层检查是否露空 ----
    //
    // 之前那套自检是「拿生成时的规则再去验一遍生成结果」，自己和自己对照，
    // 永远相等 —— 真正的洞（跳 LOD 衔接处）根本检测不到。
    //
    // 现在改成完全独立的判据：对区块边界的每一格、每一层 y：
    //   本侧柱体实心（y <= top），且邻居那一层确实是空气  →  这一层必须有墙面。
    // 墙面没盖住就 +1。与生成逻辑无关，能真实反映漏面。
    for (slot, (_, dx, dz)) in SIDES.iter().copied().enumerate() {
        for cz in 0..ez {
            for cx in 0..ex {
                let i = (cz * ex + cx) as usize;
                let t = tops[i];
                if t < 0 {
                    continue;
                }
                let (cx2, cz2) = (cx + dx, cz + dz);
                if cx2 >= 0 && cz2 >= 0 && cx2 < ex && cz2 < ez {
                    continue;
                }
                let (lo, hi) = wall[i][slot].unwrap_or((0, 0));
                let wx = chunk_x + cx2 * s;
                let wz = chunk_z + cz2 * s;
                for y in 0..=t {
                    // 层 y（对应 [y, y+1]）被墙面 [lo, hi) 盖住的条件
                    if y >= lo && y < hi {
                        continue;
                    }
                    for dz2 in 0..s {
                        for dx2 in 0..s {
                            if !block::info(sample(wx + dx2, y, wz + dz2)).is_opaque {
                                holes += 1;
                            }
                        }
                    }
                }
            }
        }
    }

    Some(MeshData {
        vertices,
        indices,
        quads,
        faces,
        holes,
    })
}
