//! S5 瓦片远景物网格：先把摘要高度网格转成可提交的 CPU 几何，再做接缝约束。
//!
//! 高度网格顶点是共享边采样的真值；相邻同级瓦片共用同一世界坐标高度。
//! 2∶1 边界由细侧在网格生成前把奇数顶点约束到粗侧线性插值，避免裂缝。

use std::collections::{HashMap, HashSet};

use crate::lod::{TILE_MAX_LEVEL, TILE_SAMPLE_CELLS, tile_width_blocks};
use crate::vertex::Vertex;
use crate::world::block::{self, BlockId};

use super::{TileKey, TileSelection, TileSummary};

const GRID: usize = TILE_SAMPLE_CELLS + 1;
const TOP_FACE: u32 = 2;
const AO_LEVEL: u8 = 4;
const AREA: u8 = 1;

#[derive(Clone, Debug)]
pub struct TileMesh {
    pub key: TileKey,
    /// 顶点局部坐标对应的世界整数原点（y 恒为 0）。
    pub origin: [i32; 3],
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u32>,
    pub min_local: [i32; 3],
    pub max_local: [i32; 3],
    pub quads: u32,
}

impl TileMesh {
    pub fn byte_size(&self) -> u64 {
        (self.vertices.capacity() * std::mem::size_of::<Vertex>()
            + self.indices.capacity() * std::mem::size_of::<u32>()) as u64
    }
}

/// 将细侧一条 33 点边约束到粗侧 17 点线性插值上。
/// 返回 `false` 表示两条边的点数不构成 2∶1 关系。
pub fn constrain_fine_edge_to_coarse(fine: &mut [u16], coarse: &[u16]) -> bool {
    if fine.len() != 2 * (coarse.len().saturating_sub(1)) + 1 || coarse.len() < 2 {
        return false;
    }
    for (i, value) in fine.iter_mut().enumerate() {
        *value = if i % 2 == 0 {
            coarse[i / 2]
        } else {
            let a = u32::from(coarse[i / 2]);
            let b = u32::from(coarse[i / 2 + 1]);
            u16::try_from((a + b + 1) / 2).unwrap_or(u16::MAX)
        };
    }
    true
}

fn dominant_material(summary: &TileSummary) -> BlockId {
    summary
        .material_weights
        .iter()
        .max_by(|(a_id, a), (b_id, b)| {
            a.total_cmp(b).then_with(|| b_id.cmp(a_id))
        })
        .map_or(block::GRASS, |(id, _)| *id)
}

/// 由单块摘要构建顶面高度场。边界 2∶1 约束由调用方在共享边上预先处理高度网格。
pub fn build_tile_mesh(summary: &TileSummary) -> TileMesh {
    let key = summary.key;
    let step = key.sample_step() as usize;
    let width = key.width_blocks();
    let [ox, oz] = key.origin();
    let material = dominant_material(summary);
    let mut vertices = Vec::with_capacity(TILE_SAMPLE_CELLS * TILE_SAMPLE_CELLS * 4);
    let mut indices = Vec::with_capacity(TILE_SAMPLE_CELLS * TILE_SAMPLE_CELLS * 6);
    let mut quads = 0u32;
    let mut min_y = u16::MAX;
    let mut max_y = 0u16;

    for iz in 0..TILE_SAMPLE_CELLS {
        for ix in 0..TILE_SAMPLE_CELLS {
            let h00 = summary.height_grid[iz * GRID + ix];
            let h10 = summary.height_grid[iz * GRID + ix + 1];
            let h01 = summary.height_grid[(iz + 1) * GRID + ix];
            let h11 = summary.height_grid[(iz + 1) * GRID + ix + 1];
            if h00 == 0 && h10 == 0 && h01 == 0 && h11 == 0 {
                continue;
            }
            let x0 = u16::try_from(ix * step).expect("瓦片边长超出 u16");
            let x1 = u16::try_from((ix + 1) * step).expect("瓦片边长超出 u16");
            let z0 = u16::try_from(iz * step).expect("瓦片边长超出 u16");
            let z1 = u16::try_from((iz + 1) * step).expect("瓦片边长超出 u16");
            // 顺序与 mesher 顶面 FACES[2] 一致：(0,1),(1,1),(1,0),(0,0)。
            let corners = [
                [x0, h01, z1],
                [x1, h11, z1],
                [x1, h10, z0],
                [x0, h00, z0],
            ];
            let base = vertices.len() as u32;
            for corner in corners {
                min_y = min_y.min(corner[1]);
                max_y = max_y.max(corner[1]);
                vertices.push(Vertex::new(corner, TOP_FACE, AO_LEVEL, material, AREA));
            }
            indices.extend([
                base + 1,
                base + 2,
                base + 3,
                base + 1,
                base + 3,
                base,
            ]);
            quads += 1;
        }
    }
    if min_y == u16::MAX {
        min_y = 0;
    }
    TileMesh {
        key,
        origin: [ox, 0, oz],
        vertices,
        indices,
        min_local: [0, i32::from(min_y), 0],
        max_local: [width, i32::from(max_y), width],
        quads,
    }
}

pub struct TileFrame {
    pub leaves: Vec<TileKey>,
    pub meshes: Vec<TileMesh>,
    pub missing_children: usize,
}

fn find_leaf(
    leaves: &HashSet<TileKey>,
    world_x: i32,
    world_z: i32,
    max_level: u8,
) -> Option<TileKey> {
    for level in 0..=max_level {
        let width = tile_width_blocks(level);
        let key = TileKey::new(
            level,
            world_x.div_euclid(width),
            world_z.div_euclid(width),
        );
        if leaves.contains(&key) {
            return Some(key);
        }
    }
    None
}

fn edge_neighbor(key: TileKey, leaves: &HashSet<TileKey>, max_level: u8) -> Option<TileKey> {
    let [ox, oz] = key.origin();
    let width = key.width_blocks();
    let mid = width / 2;
    let points = [
        (ox - 1, oz + mid),
        (ox + width, oz + mid),
        (ox + mid, oz - 1),
        (ox + mid, oz + width),
    ];
    let mut coarsest: Option<TileKey> = None;
    for (x, z) in points {
        if let Some(neighbor) = find_leaf(leaves, x, z, max_level)
            && neighbor != key
            && coarsest.map_or(true, |current| neighbor.level > current.level)
        {
            coarsest = Some(neighbor);
        }
    }
    coarsest
}

/// 约束相邻可绘制叶节点的层差最多一级；需要拆分但子摘要缺失时计入缺失数。
pub fn enforce_2_to_1(
    leaves: impl IntoIterator<Item = TileKey>,
    summaries: &HashMap<TileKey, TileSummary>,
) -> (Vec<TileKey>, usize) {
    let mut set: HashSet<TileKey> = leaves.into_iter().collect();
    let max_level = set.iter().map(|key| key.level).max().unwrap_or(0);
    let mut missing_children = 0usize;
    loop {
        let mut split = None;
        for key in set.iter().copied() {
            if let Some(neighbor) = edge_neighbor(key, &set, max_level)
                && neighbor.level > key.level + 1
                && let Some(children) = neighbor.children()
            {
                if children.iter().all(|child| summaries.contains_key(child)) {
                    split = Some((neighbor, children));
                    break;
                }
                missing_children += 1;
            }
        }
        let Some((coarse, children)) = split else {
            break;
        };
        set.remove(&coarse);
        for child in children {
            set.insert(child);
        }
    }
    let mut out: Vec<TileKey> = set.into_iter().collect();
    out.sort_unstable();
    (out, missing_children)
}

fn constrain_edges(
    summary: &mut TileSummary,
    leaves: &HashSet<TileKey>,
    summaries: &HashMap<TileKey, TileSummary>,
) {
    let key = summary.key;
    let [ox, oz] = key.origin();
    let width = key.width_blocks();
    let step = key.sample_step();
    let mid = width / 2;
    let directions = [
        (ox - 1, oz + mid),
        (ox + width, oz + mid),
        (ox + mid, oz - 1),
        (ox + mid, oz + width),
    ];
    for (dir, (wx, wz)) in directions.into_iter().enumerate() {
        let Some(neighbor_key) = find_leaf(leaves, wx, wz, TILE_MAX_LEVEL) else {
            continue;
        };
        if neighbor_key.level != key.level + 1 {
            continue;
        }
        let Some(coarse) = summaries.get(&neighbor_key) else {
            continue;
        };
        let coarse_step = coarse.key.sample_step();
        let coarse_width = coarse.key.width_blocks();
        if coarse_width != width * 2 || coarse_step != step * 2 {
            continue;
        }
        let [cox, coz] = coarse.key.origin();
        let along_z = dir < 2;
        let (coarse_fixed, fine_fixed) = match dir {
            0 => (GRID - 1, 0),
            1 => (0, GRID - 1),
            2 => (GRID - 1, 0),
            _ => (0, GRID - 1),
        };
        let offset = if along_z {
            (oz - coz) / coarse_step
        } else {
            (ox - cox) / coarse_step
        };
        if offset < 0 || offset as usize + GRID / 2 + 1 > GRID {
            continue;
        }
        let offset = offset as usize;
        let mut coarse_edge = Vec::with_capacity(GRID / 2 + 1);
        for i in 0..=GRID / 2 {
            let position = offset + i;
            let index = if along_z {
                position * GRID + coarse_fixed
            } else {
                coarse_fixed * GRID + position
            };
            coarse_edge.push(coarse.height_grid[index]);
        }
        let mut fine_edge = Vec::with_capacity(GRID);
        for i in 0..GRID {
            let index = if along_z {
                i * GRID + fine_fixed
            } else {
                fine_fixed * GRID + i
            };
            fine_edge.push(summary.height_grid[index]);
        }
        if constrain_fine_edge_to_coarse(&mut fine_edge, &coarse_edge) {
            for (i, value) in fine_edge.into_iter().enumerate() {
                let index = if along_z {
                    i * GRID + fine_fixed
                } else {
                    fine_fixed * GRID + i
                };
                summary.height_grid[index] = value;
            }
        }
    }
}

/// 计算一棵选择树的最终叶瓦片摘要（含 2∶1 邻接约束后的边界高度）。
pub fn adjusted_tile_summaries(
    selection: &TileSelection,
    summaries: &HashMap<TileKey, TileSummary>,
) -> (Vec<TileKey>, Vec<TileSummary>, usize) {
    let (leaves, missing_children) = enforce_2_to_1(selection.leaves.iter().copied(), summaries);
    let leaf_set: HashSet<TileKey> = leaves.iter().copied().collect();
    let mut adjusted_summaries = Vec::with_capacity(leaves.len());
    for key in &leaves {
        let Some(base) = summaries.get(key) else {
            continue;
        };
        let mut adjusted = base.clone();
        constrain_edges(&mut adjusted, &leaf_set, summaries);
        adjusted_summaries.push(adjusted);
    }
    (leaves, adjusted_summaries, missing_children)
}

/// 只与网格内容有关的摘要指纹：高度网格 + 主导材质。
pub fn summary_mesh_fingerprint(summary: &TileSummary) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    let mix = |hash: &mut u64, byte: u8| {
        *hash ^= u64::from(byte);
        *hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    };
    for height in &summary.height_grid {
        for byte in height.to_le_bytes() {
            mix(&mut hash, byte);
        }
    }
    for byte in dominant_material(summary).to_le_bytes() {
        mix(&mut hash, byte);
    }
    hash
}

/// 在帧边界生成完整叶瓦片几何：先满足 2∶1 邻接约束，再对粗邻边做细侧约束。
pub fn build_tile_frame(
    selection: &TileSelection,
    summaries: &HashMap<TileKey, TileSummary>,
) -> TileFrame {
    let (leaves, adjusted_summaries, missing_children) =
        adjusted_tile_summaries(selection, summaries);
    let meshes = adjusted_summaries
        .iter()
        .map(build_tile_mesh)
        .collect();
    TileFrame {
        leaves,
        meshes,
        missing_children,
    }
}

#[cfg(test)]
mod tests;
