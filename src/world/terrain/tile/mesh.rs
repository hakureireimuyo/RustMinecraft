//! 远景网格按采样列生成方块表面，粗细交界按较小的步长裁剪侧壁。

use std::collections::{HashMap, HashSet};

use crate::lod::{TILE_BASE_BLOCKS, TILE_SAMPLE_CELLS, tile_width_blocks};
use crate::units::RENDER_CLUSTER_BLOCKS;
use crate::vertex::Vertex;
use crate::world::block::{self, BlockId};

use super::{TileKey, TileSelection, TileSummary};

mod joins;
mod shadow;
mod topology;
pub use joins::{TerrainJoin, terrain_joins};
pub(crate) use shadow::build_shadow_mesh;
pub(crate) use topology::{Topology, adjacent};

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

fn dominant_material(summary: &TileSummary) -> BlockId {
    summary
        .material_weights
        .iter()
        .max_by(|(a_id, a), (b_id, b)| a.total_cmp(b).then_with(|| b_id.cmp(a_id)))
        .map_or(block::GRASS, |(id, _)| *id)
}

pub fn build_tile_mesh(summary: &TileSummary) -> TileMesh {
    build_visible_tile_mesh(summary, &NearMask::default())
}

/// 每行一个位图。只有已提交的近景才能裁掉回退父瓦片的对应单元。
#[derive(Clone, Copy, Default, PartialEq, Eq)]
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
                    mask.0[start..start + cells as usize]
                        .iter_mut()
                        .for_each(|row| *row |= bits);
                }
            }
        }
        mask
    }

    fn covered(&self, x: usize, z: usize) -> bool {
        self.0[z] & (1 << x) != 0
    }

    /// max_solid 还统计边界顶点与细分探针。它们可能落在实体上，而本档的所有
    /// 实际采样单元都为空或已被近景接管。
    pub(crate) fn empty_at_level(&self, summary: &TileSummary) -> bool {
        let step = summary.key.sample_step() as usize;
        let has_tree = summary
            .forest
            .trees
            .iter()
            .any(|tree| !self.covered(tree.x as usize / step, tree.z as usize / step));
        !has_tree
            && (0..TILE_SAMPLE_CELLS).all(|z| {
                (0..TILE_SAMPLE_CELLS)
                    .all(|x| self.covered(x, z) || summary.height_grid[z * GRID + x] == 0)
            })
    }
}

pub fn build_visible_tile_mesh(summary: &TileSummary, mask: &NearMask) -> TileMesh {
    build_leaf_mesh(summary, mask, &[], &HashMap::new())
}

pub(crate) fn build_leaf_mesh(
    summary: &TileSummary,
    mask: &NearMask,
    edges: &[EdgeNeighbor],
    summaries: &HashMap<TileKey, TileSummary>,
) -> TileMesh {
    let mut mesh = TileMesh::empty(summary.key);
    mesh.append_columns(summary, mask, edges, summaries);
    mesh.append_forest(summary, mask);
    mesh
}

impl TileMesh {
    fn empty(key: TileKey) -> Self {
        let [ox, oz] = key.origin();
        let cells = TILE_SAMPLE_CELLS * TILE_SAMPLE_CELLS;
        Self {
            key,
            origin: [ox, 0, oz],
            vertices: Vec::with_capacity(cells * 4),
            indices: Vec::with_capacity(cells * 6),
            min_local: [0; 3],
            max_local: [key.width_blocks(), 0, key.width_blocks()],
            quads: 0,
        }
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
        let key = TileKey::new(level, world_x.div_euclid(width), world_z.div_euclid(width));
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

/// 每段边界记录实际邻居。跨级回退时一侧可能同时接触多个较细的叶瓦片。
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum EdgeNeighbor {
    Tile(TileKey),
    Near,
    Outside,
}

pub(crate) fn edge_neighbors(
    key: TileKey,
    leaves: &HashSet<TileKey>,
    near: &HashSet<(i32, i32)>,
) -> Vec<EdgeNeighbor> {
    let [ox, oz] = key.origin();
    let width = key.width_blocks();
    let size = RENDER_CLUSTER_BLOCKS as i32;
    let slots = (width / TILE_BASE_BLOCKS) as usize;
    let mut neighbors = Vec::with_capacity(4 * slots);
    // 每条边按 +X、-X、+Z、-Z 排列，沿坐标递增方向每 32 格一个槽。
    for (x, z, dx, dz) in [
        (ox + width, oz, 0, 1),
        (ox - 1, oz, 0, 1),
        (ox, oz + width, 1, 0),
        (ox, oz - 1, 1, 0),
    ] {
        let mut offset = 0;
        while offset < width {
            let (wx, wz) = (x + dx * offset, z + dz * offset);
            let adjacent = find_leaf(leaves, wx, wz, crate::lod::TILE_MAX_LEVEL);
            let length = adjacent
                .map_or(TILE_BASE_BLOCKS, |tile| tile.width_blocks())
                .min(width - offset);
            let edge = adjacent.map_or(EdgeNeighbor::Outside, EdgeNeighbor::Tile);
            for t in (offset..offset + length).step_by(TILE_BASE_BLOCKS as usize) {
                let cluster = ((x + dx * t).div_euclid(size), (z + dz * t).div_euclid(size));
                neighbors.push(if near.contains(&cluster) {
                    EdgeNeighbor::Near
                } else {
                    edge
                });
            }
            offset += length;
        }
    }
    neighbors
}

pub fn build_tile_frame(
    selection: &TileSelection,
    summaries: &HashMap<TileKey, TileSummary>,
) -> TileFrame {
    let (leaves, missing_children) = enforce_2_to_1(selection.leaves.iter().copied(), summaries);
    let leaf_set = leaves.iter().copied().collect();
    let near = HashSet::new();
    let meshes = leaves
        .iter()
        .filter_map(|key| summaries.get(key))
        .map(|s| {
            let edges = edge_neighbors(s.key, &leaf_set, &near);
            build_leaf_mesh(s, &NearMask::default(), &edges, summaries)
        })
        .collect();
    TileFrame {
        leaves,
        meshes,
        missing_children,
    }
}

#[cfg(test)]
mod tests;
