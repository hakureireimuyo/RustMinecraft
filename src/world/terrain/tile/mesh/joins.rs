use super::{
    AO_LEVEL, AREA, BOTTOM_FACE, GRID, NearMask, TOP_FACE, TileKey, TileMesh, TileSummary,
    find_leaf,
};
use crate::lod::{TILE_MAX_LEVEL, TILE_SAMPLE_CELLS};
use crate::units::RENDER_CLUSTER_BLOCKS;
use crate::vertex::Vertex;
use crate::world::World;
use crate::world::block;
use std::collections::{HashMap, HashSet};

#[derive(Debug, PartialEq, Eq)]
pub struct TerrainJoin {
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
    let top = summary
        .layers
        .first()
        .map_or(&summary.height_grid, |layer| &layer.top);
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
            let height = |i| {
                let (px, pz) = point(i);
                top[(pz / step) as usize * GRID + (px / step) as usize]
            };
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
                    let offset = i % step;
                    let a = height(i - offset);
                    let b = height(i - offset + step);
                    let ix = (nx + dx * i + dz) / step;
                    let iz = (nz + dz * i - dx) / step;
                    let index = iz as usize * GRID + ix as usize;
                    let has_ground = a != 0
                        && b != 0
                        && summary.layers.first().is_none_or(|g| g.bottom[index] == 0);
                    let interpolate = |t| {
                        ((i32::from(a) * (step - t) + i32::from(b) * t + step / 2) / step) as u16
                    };
                    let h0 = interpolate(offset);
                    let h1 = interpolate(offset + 1);
                    let column = world.column(ox + nx + dx * i, oz + nz + dz * i);
                    let (x0, z0) = point(i);
                    let (x1, z1) = point(i + 1);
                    let ground = if has_ground { [h0, h1] } else { [0, 0] };
                    let islands = spans(summary, index).filter(|&(lo, _)| lo > 0);
                    append_column(
                        &mut joins,
                        column,
                        face,
                        [x0, z0],
                        [x1, z1],
                        ground,
                        islands,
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
    [h0, h1]: [u16; 2],
    islands: impl Iterator<Item = (u16, u16)> + Clone,
) {
    let mut wall = |lo: u16, hi: u16, near_solid: bool| {
        if lo >= hi {
            return;
        }
        let edge = |h: u16| {
            let clipped = h.clamp(lo, hi);
            if near_solid {
                (hi, clipped)
            } else {
                (lo, clipped)
            }
        };
        let (u0, v0) = edge(h0);
        let (u1, v1) = edge(h1);
        if u0 == v0 && u1 == v1 {
            return;
        }
        let corners = [
            [x0 as u16, u0, z0 as u16],
            [x1 as u16, u1, z1 as u16],
            [x1 as u16, v1, z1 as u16],
            [x0 as u16, v0, z0 as u16],
        ];
        joins.push(TerrainJoin {
            corners,
            face: face ^ u32::from(near_solid),
        });
    };
    // 近景的空气区间露出远景侧壁，近景实体高于远景的部分朝反方向封边。
    let mut end = 0;
    for span in column {
        wall(end, span.start, false);
        if matches!(span.base, block::STONE | block::DIRT | block::GRASS) {
            exposed(span.start, span.end, islands.clone(), |a, b| {
                wall(a, b, true)
            });
        }
        end = span.end;
    }
    wall(end, h0.max(h1), false);
    for (lo, hi) in islands {
        exposed(lo, hi, column.iter().map(|s| (s.start, s.end)), |a, b| {
            joins.push(TerrainJoin {
                face,
                corners: [
                    [x0 as u16, a, z0 as u16],
                    [x1 as u16, a, z1 as u16],
                    [x1 as u16, b, z1 as u16],
                    [x0 as u16, b, z0 as u16],
                ],
            });
        });
    }
}

fn exposed(
    mut lo: u16,
    hi: u16,
    neighbors: impl Iterator<Item = (u16, u16)>,
    mut emit: impl FnMut(u16, u16),
) {
    for (start, end) in neighbors {
        if start >= hi {
            break;
        }
        if lo < start {
            emit(lo, start);
        }
        lo = lo.max(end);
        if lo >= hi {
            return;
        }
    }
    if lo < hi {
        emit(lo, hi);
    }
}

fn spans(summary: &TileSummary, index: usize) -> impl Iterator<Item = (u16, u16)> + Clone + '_ {
    summary.layers.iter().filter_map(move |layer| {
        let bottom = layer.bottom[index];
        let top = layer.top[index];
        (bottom < top).then_some((bottom, top))
    })
}

impl TileMesh {
    fn quad(&mut self, corners: [[u16; 3]; 4], face: u32, material: block::BlockId) {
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
            self.quad(join.corners, join.face, block::STONE);
        }
    }

    pub(super) fn append_islands(
        &mut self,
        summary: &TileSummary,
        mask: &NearMask,
        leaves: &HashSet<TileKey>,
        summaries: &HashMap<TileKey, TileSummary>,
        near: &HashSet<(i32, i32)>,
    ) {
        let step = self.key.sample_step();
        let width = self.key.width_blocks();
        let [ox, oz] = self.key.origin();
        let size = RENDER_CLUSTER_BLOCKS as i32;
        for layer in &summary.layers {
            for iz in 0..TILE_SAMPLE_CELLS {
                for ix in 0..TILE_SAMPLE_CELLS {
                    let i = iz * GRID + ix;
                    let lo = layer.bottom[i];
                    let hi = layer.top[i];
                    if lo == 0 || lo >= hi || mask.covered(ix, iz) {
                        continue;
                    }
                    let x = ix as i32 * step;
                    let z = iz as i32 * step;
                    let (x0, x1) = (x as u16, (x + step) as u16);
                    let (z0, z1) = (z as u16, (z + step) as u16);
                    let material = layer.material(i);
                    let rock = if material == block::GRASS {
                        block::STONE
                    } else {
                        material
                    };
                    self.quad(
                        [[x0, hi, z1], [x1, hi, z1], [x1, hi, z0], [x0, hi, z0]],
                        TOP_FACE,
                        material,
                    );
                    self.quad(
                        [[x0, lo, z0], [x1, lo, z0], [x1, lo, z1], [x0, lo, z1]],
                        BOTTOM_FACE,
                        rock,
                    );
                    for (face, sx, sz, dx, dz, nx, nz) in [
                        (0, x + step, z + step, 0, -1, x + step, z + step - 1),
                        (1, x, z, 0, 1, x - 1, z),
                        (4, x, z + step, 1, 0, x, z + step),
                        (5, x + step, z, -1, 0, x + step - 1, z - 1),
                    ] {
                        let point = |t, y| [(sx + dx * t) as u16, y, (sz + dz * t) as u16];
                        let mut t = 0;
                        while t < step {
                            let (px, pz) = (nx + dx * t, nz + dz * t);
                            let (wx, wz) = (ox + px, oz + pz);
                            let inside = (0..width).contains(&px) && (0..width).contains(&pz);
                            if inside && mask.covered((px / step) as usize, (pz / step) as usize) {
                                break;
                            }
                            if !inside && near.contains(&(wx.div_euclid(size), wz.div_euclid(size)))
                            {
                                t += size.min(step);
                                continue;
                            }
                            let neighbor = if inside {
                                Some(summary)
                            } else {
                                find_leaf(leaves, wx, wz, TILE_MAX_LEVEL)
                                    .and_then(|key| summaries.get(&key))
                            };
                            let stride = neighbor.map_or(size, |s| s.key.sample_step()).min(step);
                            let end = t + stride;
                            let adjacent = neighbor.into_iter().flat_map(|s| {
                                let [ax, az] = s.key.origin();
                                let scale = s.key.sample_step();
                                spans(
                                    s,
                                    ((wz - az) / scale) as usize * GRID
                                        + ((wx - ax) / scale) as usize,
                                )
                            });
                            exposed(lo, hi, adjacent, |a, b| {
                                self.quad(
                                    [point(t, a), point(end, a), point(end, b), point(t, b)],
                                    face,
                                    rock,
                                );
                            });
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
    use crate::world::surface::SolidSpan;

    #[test]
    fn island_joins_only_cover_exposed_parts_of_each_column() {
        let near = [SolidSpan {
            start: 23,
            end: 28,
            base: block::STONE,
            grassy: false,
        }];
        let mut joins = Vec::new();
        append_column(
            &mut joins,
            &near,
            4,
            [0, 32],
            [1, 32],
            [0, 0],
            [(25, 30)].into_iter(),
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
            grassy: false,
        };
        let column = [stone(0, 5), stone(8, 14)];
        let mut joins = Vec::new();
        append_column(
            &mut joins,
            &column,
            4,
            [0, 32],
            [1, 32],
            [10, 11],
            std::iter::empty(),
        );
        assert_eq!(joins.len(), 2);
        assert_eq!(joins[0].face, 4);
        assert_eq!(joins[0].corners.map(|p| p[1]), [5, 5, 8, 8]);
        assert_eq!(joins[1].face, 5);
        assert_eq!(joins[1].corners.map(|p| p[1]), [14, 14, 11, 10]);
        joins.clear();
        append_column(
            &mut joins,
            &column[..1],
            4,
            [0, 32],
            [1, 32],
            [5, 5],
            std::iter::empty(),
        );
        assert!(joins.is_empty());
    }
}
