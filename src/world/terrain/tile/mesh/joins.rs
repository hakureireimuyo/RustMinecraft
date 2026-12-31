use super::{
    AO_LEVEL, AREA, BOTTOM_FACE, EdgeNeighbor, GRID, NearMask, TOP_FACE, TileKey, TileMesh,
    TileSummary,
};
use crate::lod::{TILE_BASE_BLOCKS, TILE_SAMPLE_CELLS};
use crate::units::RENDER_CLUSTER_BLOCKS;
use crate::vertex::Vertex;
use crate::world::World;
use crate::world::block;
use mesh::exposed_side;
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TerrainJoin {
    material: block::BlockId,
    near_material: Option<block::BlockId>,
    corners: [[u16; 3]; 4],
    face: u32,
}

/// 在近景和远景之间补侧壁，并保留空岛下方的间隙。
pub fn terrain_joins(
    summary: &TileSummary,
    near: &HashSet<(i32, i32)>,
    mask: &NearMask,
    world: &World,
) -> Vec<TerrainJoin> {
    let mut joins = Vec::new();
    let [ox, oz] = summary.key.origin();
    let width = summary.key.width_blocks();
    let step = summary.key.sample_step();
    let size = RENDER_CLUSTER_BLOCKS as i32;
    // 沿边方向与向上向量的叉积指向近景。最后两个值为近景第一列的局部坐标。
    let depth_limit = if *mask == NearMask::default() {
        1
    } else {
        width
    };
    for depth in (0..depth_limit).step_by(size as usize) {
        for (face, x, z, dx, dz, nx, nz) in [
            (0, width, width, 0, -1, width, width - 1),
            (1, 0, 0, 0, 1, -1, 0),
            (4, 0, width, 1, 0, 0, width),
            (5, width, 0, -1, 0, width - 1, -1),
        ] {
            let shift_x = dz * depth;
            let shift_z = -dx * depth;
            let (x, z) = (x + shift_x, z + shift_z);
            let (nx, nz) = (nx + shift_x, nz + shift_z);
            let point = |i| (x + dx * i, z + dz * i);
            for start in (0..width).step_by(size as usize) {
                let inside_x = nx + dx * start + dz;
                let inside_z = nz + dz * start - dx;
                if mask.covered((inside_x / step) as usize, (inside_z / step) as usize) {
                    continue;
                }
                let wx = ox + nx + dx * start;
                let wz = oz + nz + dz * start;
                if !near.contains(&(wx.div_euclid(size), wz.div_euclid(size))) {
                    continue;
                }
                for i in start..(start + size).min(width) {
                    let ix = (nx + dx * i + dz) / step;
                    let iz = (nz + dz * i - dx) / step;
                    let index = iz as usize * GRID + ix as usize;
                    let column = world.column(ox + nx + dx * i, oz + nz + dz * i);
                    let (x0, z0) = point(i);
                    let (x1, z1) = point(i + 1);
                    append_column(
                        &mut joins,
                        column,
                        face,
                        [x0, z0],
                        [x1, z1],
                        spans(summary, index),
                    );
                }
            }
        }
    }
    joins
}

fn append_column(
    joins: &mut Vec<TerrainJoin>,
    column: &[crate::world::surface::SolidSpan],
    face: u32,
    [x0, z0]: [i32; 2],
    [x1, z1]: [i32; 2],
    far: impl Iterator<Item = (u16, u16, bool)> + Clone,
) {
    let mut wall = |lo, hi, near_material: Option<block::BlockId>, water: bool| {
        let reverse = near_material.is_some();
        let (a, b) = if reverse { (hi, lo) } else { (lo, hi) };
        joins.push(TerrainJoin {
            material: if water { block::WATER } else { block::STONE },
            near_material,
            face: face ^ u32::from(reverse),
            corners: [
                [x0 as u16, a, z0 as u16],
                [x1 as u16, a, z1 as u16],
                [x1 as u16, b, z1 as u16],
                [x0 as u16, b, z0 as u16],
            ],
        });
    };
    for span in column {
        if !matches!(span.base, block::JUNGLE_LOG | block::OAK_LEAVES) {
            let water = span.base == block::WATER;
            let neighbors = far
                .clone()
                .filter_map(|(lo, hi, wet)| (water || !wet).then_some((lo, hi)));
            exposed_side(span.start, span.end, Some(neighbors), |a, b| {
                wall(a, b, Some(span.base), water)
            });
        }
    }
    for (lo, hi, water) in far {
        let neighbors = column
            .iter()
            .filter_map(|s| (water || s.base != block::WATER).then_some((s.start, s.end)));
        exposed_side(lo, hi, Some(neighbors), |a, b| wall(a, b, None, water));
    }
}

fn spans(
    summary: &TileSummary,
    index: usize,
) -> impl Iterator<Item = (u16, u16, bool)> + Clone + '_ {
    let fallback = (summary.layers.is_empty() && summary.height_grid[index] > 0)
        .then(|| (0, summary.height_grid[index], false));
    fallback
        .into_iter()
        .chain(summary.layers.iter().filter_map(move |layer| {
            let bottom = layer.bottom[index];
            let top = layer.top[index];
            (bottom < top).then_some((bottom, top, layer.material(index) == block::WATER))
        }))
}

impl TileMesh {
    pub(super) fn append_forest(&mut self, summary: &TileSummary, mask: &NearMask) {
        let step = self.key.sample_step() as usize;
        let width = self.key.width_blocks() as u16;
        let cluster = RENDER_CLUSTER_BLOCKS as u16;
        for tree in &summary.forest.trees {
            let (x, z) = (tree.x, tree.z);
            if mask.covered(x as usize / step, z as usize / step) {
                continue;
            }
            let bottom = tree.top - 3;
            self.material_box([x, tree.base, z], [x + 1, bottom, z + 1], block::JUNGLE_LOG);
            let (x0, x1) = (x.saturating_sub(2), (x + 3).min(width));
            let (z0, z1) = (z.saturating_sub(2), (z + 3).min(width));
            // 树冠最多跨 2×2 个聚簇。仅实际碰到近景时才按边界切开。
            let covered = |x: u16, z: u16| mask.covered(x as usize / step, z as usize / step);
            let mut crown = |a, b, c, d| {
                self.material_box([a, bottom, c], [b, tree.top, d], block::OAK_LEAVES);
            };
            if ![x0, x1 - 1]
                .iter()
                .any(|&cx| covered(cx, z0) || covered(cx, z1 - 1))
            {
                crown(x0, x1, z0, z1);
                continue;
            }
            let split = |lo: u16, hi: u16| {
                let edge = ((lo / cluster + 1) * cluster).min(hi);
                [(lo, edge), (edge, hi)]
            };
            for (a, b) in split(x0, x1) {
                for (c, d) in split(z0, z1) {
                    if a < b && c < d && !covered(a, c) {
                        crown(a, b, c, d);
                    }
                }
            }
        }
    }

    pub(super) fn material_box(&mut self, lo: [u16; 3], hi: [u16; 3], material: block::BlockId) {
        for (face, corners) in crate::world::mesher::face_corners().enumerate() {
            if material == block::JUNGLE_LOG && matches!(face, 2 | 3) {
                continue;
            }
            let points = corners.map(|corner| {
                std::array::from_fn(|axis| {
                    if corner[axis] == 0 {
                        lo[axis]
                    } else {
                        hi[axis]
                    }
                })
            });
            self.quad(points, face as u32, material);
        }
    }

    // 沿扫描方向延长上一个侧壁。共边两端都重合时，合并不会跨过空列或高度台阶。
    fn extend_wall(
        &mut self,
        previous: &mut Option<usize>,
        corners: [[u16; 3]; 4],
        face: u32,
        material: block::BlockId,
    ) {
        if let Some(base) = *previous {
            let quad = &mut self.vertices[base..base + 4];
            let end = usize::from(matches!(face, 1 | 4));
            let start = 1 - end;
            if quad[0].packed == Vertex::new(corners[0], face, AO_LEVEL, material, AREA).packed
                && quad[end].pos[..3] == corners[start]
                && quad[3 - end].pos[..3] == corners[3 - start]
            {
                quad[end].pos[..3].copy_from_slice(&corners[end]);
                quad[3 - end].pos[..3].copy_from_slice(&corners[3 - end]);
                return;
            }
        }
        *previous = Some(self.vertices.len());
        self.quad(corners, face, material);
    }

    pub(super) fn quad(&mut self, corners: [[u16; 3]; 4], face: u32, material: block::BlockId) {
        let base = self.vertices.len() as u32;
        if base == 0 {
            self.min_local[1] = i32::from(corners[0][1]);
        }
        for [x, y, z] in corners {
            self.min_local[1] = self.min_local[1].min(i32::from(y));
            self.max_local[1] = self.max_local[1].max(i32::from(y));
            self.vertices
                .push(Vertex::new([x, y, z], face, AO_LEVEL, material, AREA));
        }
        self.indices
            .extend([base, base + 1, base + 2, base, base + 2, base + 3]);
        self.quads += 1;
    }

    pub fn append_joins(&mut self, joins: &[TerrainJoin]) {
        for join in joins {
            self.quad(join.corners, join.face, join.material);
        }
    }

    pub(super) fn append_near_shadow_joins(&mut self, joins: &[TerrainJoin]) {
        // 远景一侧已由投影列自行封口。近景使用真实材质，避免把玻璃补成石墙。
        for join in joins {
            if let Some(material) = join
                .near_material
                .and_then(|id| block::info(id).distant_material)
                && material != block::WATER
                && !block::is_glass(material)
            {
                self.quad(join.corners, join.face, material);
            }
        }
    }

    fn append_patches(&mut self, summary: &TileSummary, mask: &NearMask) -> NearMask {
        let mut drawn = NearMask::default();
        let step = self.key.sample_step() as u16;
        for &patch in &summary.patches {
            let (lo, hi, top, bottom) = patch.planes();
            let bits = ((1u32 << (patch.end_x - patch.x)) - 1) << patch.x;
            let mut z = patch.z;
            while z < patch.end_z {
                let visible = bits & !mask.0[z as usize];
                let mut end = z + 1;
                while end < patch.end_z && bits & !mask.0[end as usize] == visible {
                    end += 1;
                }
                for row in z..end {
                    drawn.0[row as usize] |= visible;
                }
                let (z0, z1) = (u16::from(z) * step, u16::from(end) * step);
                let mut remaining = visible;
                while remaining != 0 {
                    let start = remaining.trailing_zeros();
                    let len = (remaining >> start).trailing_ones();
                    remaining &= !(((1u32 << len) - 1) << start);
                    let (x0, x1) = (start as u16 * step, (start + len) as u16 * step);
                    self.quad(
                        [[x0, hi, z1], [x1, hi, z1], [x1, hi, z0], [x0, hi, z0]],
                        TOP_FACE,
                        top,
                    );
                    if lo > 0 && bottom != block::WATER {
                        self.quad(
                            [[x0, lo, z0], [x1, lo, z0], [x1, lo, z1], [x0, lo, z1]],
                            BOTTOM_FACE,
                            bottom,
                        );
                    }
                }
                z = end;
            }
        }
        drawn
    }

    pub(super) fn append_columns(
        &mut self,
        summary: &TileSummary,
        mask: &NearMask,
        edges: &[EdgeNeighbor],
        summaries: &HashMap<TileKey, TileSummary>,
    ) {
        let step = self.key.sample_step();
        let width = self.key.width_blocks();
        let [ox, oz] = self.key.origin();
        let slots = width / TILE_BASE_BLOCKS;
        let drawn = self.append_patches(summary, mask);
        let fallback = super::dominant_material(summary);
        for level in 0..summary.layers.len().max(1) {
            // 各方向按所在行或列保存候选面，分别跟踪悬空实体上下露出的部分。
            let mut walls = [[[None; 2]; TILE_SAMPLE_CELLS]; 4];
            let layer = summary.layers.get(level);
            let column = |i: usize| {
                let (lo, hi, material) = match layer {
                    Some(layer) => (layer.bottom[i], layer.top[i], layer.material(i)),
                    None => (0, summary.height_grid[i], fallback),
                };
                let coverage = if block::is_grass(material) && hi == summary.height_grid[i] {
                    summary.forest.coverage.get(i).copied().unwrap_or(0)
                } else {
                    0
                };
                (lo, hi, material, coverage)
            };
            for iz in 0..TILE_SAMPLE_CELLS {
                let mut run_end = 0;
                for ix in 0..TILE_SAMPLE_CELLS {
                    let i = iz * GRID + ix;
                    let (lo, hi, material, coverage) = column(i);
                    if lo >= hi || mask.covered(ix, iz) {
                        continue;
                    }
                    let x = ix as i32 * step;
                    let z = iz as i32 * step;

                    let (z0, z1) = (z as u16, (z + step) as u16);

                    let rock = if block::is_grass(material) {
                        block::STONE
                    } else {
                        material
                    };
                    // 只合并同材质、同高度的水平面。侧壁仍逐列比较相邻实体。
                    if ix >= run_end && !drawn.covered(ix, iz) {
                        run_end = ix + 1;
                        while run_end < TILE_SAMPLE_CELLS
                            && !mask.covered(run_end, iz)
                            && !drawn.covered(run_end, iz)
                            && column(iz * GRID + run_end) == (lo, hi, material, coverage)
                        {
                            run_end += 1;
                        }
                        let (x0, x1) = (x as u16, (run_end as i32 * step) as u16);
                        let first = self.vertices.len();
                        self.quad(
                            [[x0, hi, z1], [x1, hi, z1], [x1, hi, z0], [x0, hi, z0]],
                            TOP_FACE,
                            material,
                        );
                        for vertex in &mut self.vertices[first..] {
                            vertex.pos[3] = u16::from(coverage);
                        }
                        if lo > 0 && material != block::WATER {
                            self.quad(
                                [[x0, lo, z0], [x1, lo, z0], [x1, lo, z1], [x0, lo, z1]],
                                BOTTOM_FACE,
                                rock,
                            );
                        }
                    }
                    for (side, (face, sx, sz, dx, dz, nx, nz)) in [
                        (0, x + step, z + step, 0, -1, x + step, z + step - 1),
                        (1, x, z, 0, 1, x - 1, z),
                        (4, x, z + step, 1, 0, x, z + step),
                        (5, x + step, z, -1, 0, x + step - 1, z - 1),
                    ]
                    .into_iter()
                    .enumerate()
                    {
                        let point = |t, y| [(sx + dx * t) as u16, y, (sz + dz * t) as u16];
                        let mut wall = |start, end, a, b| {
                            let side_material = if b == hi && b - a == 1 {
                                material
                            } else {
                                rock
                            };
                            let line = if side < 2 { ix } else { iz };
                            self.extend_wall(
                                &mut walls[side][line][usize::from(b == hi)],
                                [
                                    point(start, a),
                                    point(end, a),
                                    point(end, b),
                                    point(start, b),
                                ],
                                face,
                                side_material,
                            );
                        };
                        let occluder = |(a, b, wet): (u16, u16, bool)| {
                            (material == block::WATER || !wet).then_some((a, b))
                        };
                        if (0..width).contains(&nx) && (0..width).contains(&nz) {
                            let (cx, cz) = ((nx / step) as usize, (nz / step) as usize);
                            if !mask.covered(cx, cz) {
                                exposed_side(
                                    lo,
                                    hi,
                                    Some(spans(summary, cz * GRID + cx).filter_map(occluder)),
                                    |a, b| wall(0, step, a, b),
                                );
                            }
                            continue;
                        }
                        // 细邻居将一格拆为多段时，按世界坐标递增顺序处理，绕序仍朝外。
                        let reverse = dx < 0 || dz < 0;
                        let mut t = 0;
                        while t < step {
                            let sample = if reverse { step - 1 - t } else { t };
                            let (px, pz) = (nx + dx * sample, nz + dz * sample);
                            let (wx, wz) = (ox + px, oz + pz);
                            let along = if side < 2 { pz } else { px };
                            let slot = side * slots as usize + (along / TILE_BASE_BLOCKS) as usize;
                            let edge = edges.get(slot).copied().unwrap_or(EdgeNeighbor::Outside);
                            let neighbor = match edge {
                                EdgeNeighbor::Near => {
                                    t += TILE_BASE_BLOCKS.min(step);
                                    continue;
                                }
                                EdgeNeighbor::Tile(key) => summaries.get(&key),
                                EdgeNeighbor::Outside => None,
                            };
                            // 外圈地表在视距处结束，悬空层仍需封口。
                            let stride = neighbor
                                .map_or(TILE_BASE_BLOCKS, |s| s.key.sample_step())
                                .min(step)
                                .min(RENDER_CLUSTER_BLOCKS as i32);
                            let end = t + stride;
                            let adjacent = neighbor.map(|s| {
                                let [ax, az] = s.key.origin();
                                let scale = s.key.sample_step();
                                spans(
                                    s,
                                    ((wz - az) / scale) as usize * GRID
                                        + ((wx - ax) / scale) as usize,
                                )
                                .filter_map(occluder)
                            });
                            let (from, to) = if reverse {
                                (step - end, step - t)
                            } else {
                                (t, end)
                            };
                            exposed_side(lo, hi, adjacent, |a, b| wall(from, to, a, b));
                            t = end;
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::surface::{SolidSpan, Surface};

    #[test]
    fn sun_joins_only_add_the_casting_near_side() {
        let mut joins = Vec::new();
        for (i, base) in [block::STONE, block::GLASS, block::WATER]
            .into_iter()
            .enumerate()
        {
            let near = [SolidSpan {
                start: 0,
                end: 4,
                base,
                surface: Surface::Bare,
            }];
            let x = i as i32;
            append_column(
                &mut joins,
                &near,
                4,
                [x, 32],
                [x + 1, 32],
                [(8, 10, false)].into_iter(),
            );
        }
        let mut shadow = TileMesh::empty(TileKey::new(0, 0, 0));
        shadow.append_near_shadow_joins(&joins);
        assert_eq!(shadow.quads, 1);
        assert_eq!(shadow.max_local[1], 4);
    }

    #[test]
    fn island_joins_only_cover_exposed_parts_of_each_column() {
        let near = [SolidSpan {
            start: 23,
            end: 28,
            base: block::STONE,
            surface: Surface::Bare,
        }];
        let mut joins = Vec::new();
        append_column(
            &mut joins,
            &near,
            4,
            [0, 32],
            [1, 32],
            [(25, 30, false)].into_iter(),
        );
        assert_eq!(joins.len(), 2);
        assert_eq!(joins[0].face, 5);
        assert_eq!(joins[0].corners.map(|p| p[1]), [25, 25, 23, 23]);
        assert_eq!(joins[1].face, 4);
        assert_eq!(joins[1].corners.map(|p| p[1]), [28, 28, 30, 30]);
    }

    #[test]
    fn exposed_wall_sections_face_the_air_and_preserve_overhangs() {
        let stone = |start, end| SolidSpan {
            start,
            end,
            base: block::STONE,
            surface: Surface::Bare,
        };
        let column = [stone(0, 5), stone(8, 14)];
        let mut joins = Vec::new();
        append_column(
            &mut joins,
            &column,
            4,
            [0, 32],
            [1, 32],
            [(0, 10, false)].into_iter(),
        );
        assert_eq!(joins.len(), 2);
        assert_eq!(joins[1].face, 4);
        assert_eq!(joins[1].corners.map(|p| p[1]), [5, 5, 8, 8]);
        assert_eq!(joins[0].face, 5);
        assert_eq!(joins[0].corners.map(|p| p[1]), [14, 14, 10, 10]);
        joins.clear();
        append_column(
            &mut joins,
            &column[..1],
            4,
            [0, 32],
            [1, 32],
            [(0, 5, false)].into_iter(),
        );
        assert!(joins.is_empty());
    }
}
