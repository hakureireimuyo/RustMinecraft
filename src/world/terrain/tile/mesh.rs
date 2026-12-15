//! S5 瓦片远景物网格：先把摘要高度网格转成可提交的 CPU 几何，再做接缝约束。
//!
//! 高度网格顶点是共享边采样的真值；相邻同级瓦片共用同一世界坐标高度。
//! 2∶1 边界由细侧在网格生成前把奇数顶点约束到粗侧线性插值，避免裂缝。

use std::collections::{HashMap, HashSet};

use crate::lod::{TILE_SAMPLE_CELLS, tile_width_blocks};
use crate::units::RENDER_CLUSTER_BLOCKS;
use crate::vertex::Vertex;
use crate::world::block::{self, BlockId};

use super::{TileKey, TileSelection, TileSummary};

mod joins;
pub use joins::{TerrainJoin, terrain_joins};

const GRID: usize = TILE_SAMPLE_CELLS + 1;
const TOP_FACE: u32 = 2;
const BOTTOM_FACE: u32 = 3;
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

/// 由摘要构建远景瓦片网格：各实体层顶面 + 悬空层底面。
/// 边界 2∶1 约束由调用方在共享边上预先处理高度网格。
pub fn build_tile_mesh(summary: &TileSummary) -> TileMesh {
    build_visible_tile_mesh(summary, &NearMask::default())
}

/// 每行一个位图。只有已提交的近景才能裁掉回退父瓦片的对应单元。
#[derive(Default, PartialEq, Eq)]
pub struct NearMask([u32; TILE_SAMPLE_CELLS]);

impl NearMask {
    pub fn new(key: TileKey, near: &HashSet<(i32, i32)>) -> Self {
        let mut mask = Self::default();
        let size = RENDER_CLUSTER_BLOCKS as i32;
        let width = key.width_blocks();
        let step = key.sample_step();
        if near.is_empty() || width <= size || step > size {
            return mask;
        }
        let [ox, oz] = key.origin();
        let cells = size / step;
        for z in 0..width / size {
            for x in 0..width / size {
                if near.contains(&(ox.div_euclid(size) + x, oz.div_euclid(size) + z)) {
                    let bits = ((1u32 << cells) - 1) << (x * cells);
                    let start = (z * cells) as usize;
                    mask.0[start..start + cells as usize].iter_mut().for_each(|row| *row |= bits);
                }
            }
        }
        mask
    }

    fn covered(&self, x: usize, z: usize) -> bool {
        self.0[z] & (1 << x) != 0
    }
}

pub fn build_visible_tile_mesh(summary: &TileSummary, mask: &NearMask) -> TileMesh {
    build_leaf_mesh(summary, mask, &HashSet::new(), &HashMap::new(), &HashSet::new())
}

pub(crate) fn has_islands(summary: &TileSummary) -> bool {
    summary.layers.len() > 1 || summary.min_solid > 0
        || summary.layers.first().is_some_and(|layer| layer.bottom.iter().any(|&y| y > 0))
}

pub(crate) fn build_leaf_mesh(
    summary: &TileSummary,
    mask: &NearMask,
    leaves: &HashSet<TileKey>,
    summaries: &HashMap<TileKey, TileSummary>,
    near: &HashSet<(i32, i32)>,
) -> TileMesh {
    let key = summary.key;
    let step = key.sample_step() as usize;
    let width = key.width_blocks();
    let [ox, oz] = key.origin();
    let material = dominant_material(summary);
    let cell_count = TILE_SAMPLE_CELLS * TILE_SAMPLE_CELLS;
    let mut vertices = Vec::with_capacity(cell_count * 4);
    let mut indices = Vec::with_capacity(cell_count * 6);
    let mut quads = 0u32;
    let mut min_y = u16::MAX;
    let mut max_y = 0u16;

    let ground = summary.layers.first();
    let top = ground.map_or(&summary.height_grid, |layer| &layer.top);
    for iz in 0..TILE_SAMPLE_CELLS {
        for ix in 0..TILE_SAMPLE_CELLS {
            if mask.covered(ix, iz) {
                continue;
            }
            let i = iz * GRID + ix;
            let corners = [i + GRID, i + GRID + 1, i + 1, i];
            if corners.iter().any(|&j| top[j] == 0 || ground.is_some_and(|g| g.bottom[j] > 0)) {
                continue;
            }
            let material = ground.map_or(material, |layer| layer.material(i));
            let base = vertices.len() as u32;
            for j in corners {
                let pos = [((j % GRID) * step) as u16, top[j], ((j / GRID) * step) as u16];
                min_y = min_y.min(top[j]);
                max_y = max_y.max(top[j]);
                vertices.push(Vertex::new(pos, TOP_FACE, AO_LEVEL, material, AREA));
            }
            indices.extend([base + 1, base + 2, base + 3, base + 1, base + 3, base]);
            quads += 1;
        }
    }
    if min_y == u16::MAX {
        min_y = 0;
    }
    let mut mesh = TileMesh {
        key,
        origin: [ox, 0, oz],
        vertices,
        indices,
        min_local: [0, i32::from(min_y), 0],
        max_local: [width, i32::from(max_y), width],
        quads,
    };
    if has_islands(summary) {
        mesh.append_islands(summary, mask, leaves, summaries, near);
    }
    mesh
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

fn constrain_grid_edge(
    fine: &mut [u16],
    coarse: &[u16],
    offset: usize,
    along_z: bool,
    coarse_fixed: usize,
    fine_fixed: usize,
) {
    let mut coarse_edge = Vec::with_capacity(GRID / 2 + 1);
    for i in 0..=GRID / 2 {
        let position = offset + i;
        let index = if along_z {
            position * GRID + coarse_fixed
        } else {
            coarse_fixed * GRID + position
        };
        coarse_edge.push(coarse[index]);
    }
    let mut fine_edge = Vec::with_capacity(GRID);
    for i in 0..GRID {
        let index = if along_z {
            i * GRID + fine_fixed
        } else {
            fine_fixed * GRID + i
        };
        fine_edge.push(fine[index]);
    }
    if constrain_fine_edge_to_coarse(&mut fine_edge, &coarse_edge) {
        for (i, value) in fine_edge.into_iter().enumerate() {
            let index = if along_z {
                i * GRID + fine_fixed
            } else {
                fine_fixed * GRID + i
            };
            fine[index] = value;
        }
    }
}

pub(crate) fn coarse_neighbors(key: TileKey, leaves: &HashSet<TileKey>) -> [Option<TileKey>; 4] {
    [(-1, 0), (1, 0), (0, -1), (0, 1)].map(|(dx, dz)| {
        let adjacent = TileKey::new(key.level, key.x + dx, key.z + dz);
        adjacent.parent().filter(|parent| leaves.contains(parent))
    })
}

pub(crate) fn constrain_edges(
    summary: &mut TileSummary,
    neighbors: [Option<TileKey>; 4],
    summaries: &HashMap<TileKey, TileSummary>,
) {
    let key = summary.key;
    let [ox, oz] = key.origin();
    let width = key.width_blocks();
    let step = key.sample_step();
    for (dir, neighbor) in neighbors.into_iter().enumerate() {
        let Some(neighbor_key) = neighbor else { continue };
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
        if summary.layers.is_empty() {
            constrain_grid_edge(
                &mut summary.height_grid,
                &coarse.height_grid,
                offset,
                along_z,
                coarse_fixed,
                fine_fixed,
            );
        } else {
            let ground = &mut summary.layers[0];
            if ground.bottom.iter().all(|&y| y == 0) {
                let coarse_top = coarse.layers.first().map_or(&coarse.height_grid, |g| &g.top);
                constrain_grid_edge(
                    &mut ground.top, coarse_top, offset, along_z, coarse_fixed, fine_fixed,
                );
            }
        }
    }
    if !summary.layers.is_empty() {
        let mut merged = vec![0u16; GRID * GRID];
        for layer in &summary.layers {
            for (height, top) in merged.iter_mut().zip(&layer.top) {
                *height = (*height).max(*top);
            }
        }
        summary.height_grid = merged;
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
        constrain_edges(&mut adjusted, coarse_neighbors(*key, &leaf_set), summaries);
        adjusted_summaries.push(adjusted);
    }
    (leaves, adjusted_summaries, missing_children)
}

/// 在帧边界生成完整叶瓦片几何：先满足 2∶1 邻接约束，再对粗邻边做细侧约束。
pub fn build_tile_frame(
    selection: &TileSelection,
    summaries: &HashMap<TileKey, TileSummary>,
) -> TileFrame {
    let (leaves, adjusted_summaries, missing_children) =
        adjusted_tile_summaries(selection, summaries);
    let leaf_set = leaves.iter().copied().collect();
    let near = HashSet::new();
    let meshes = adjusted_summaries
        .iter()
        .map(|s| build_leaf_mesh(s, &NearMask::default(), &leaf_set, summaries, &near))
        .collect();
    TileFrame {
        leaves,
        meshes,
        missing_children,
    }
}

#[cfg(test)]
mod tests;
