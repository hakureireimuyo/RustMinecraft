use super::{AO_LEVEL, AREA, GRID, NearMask, TileMesh, TileSummary};
use crate::units::RENDER_CLUSTER_BLOCKS;
use crate::vertex::Vertex;
use crate::world::World;
use crate::world::block;
use std::collections::HashSet;

#[derive(Debug, PartialEq, Eq)]
pub struct TerrainJoin {
    corners: [[u16; 3]; 4],
    face: u32,
}

/// 在近景阶梯面和远景斜面之间补侧壁。只连接基础地表，跳过空列。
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
    let depth_limit = if *mask == NearMask::default() { 1 } else { width };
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
                    if a == 0 || b == 0 {
                        continue;
                    }
                    let interpolate =
                        |t| ((i32::from(a) * (step - t) + i32::from(b) * t + step / 2) / step) as u16;
                    let h0 = interpolate(offset);
                    let h1 = interpolate(offset + 1);
                    let column = world.column(ox + nx + dx * i, oz + nz + dz * i);
                    if column.is_empty() {
                        continue;
                    }
                    if summary.layers.first().is_some_and(|layer| {
                        let (px, pz) = point(i - offset);
                        layer.bottom[(pz / step) as usize * GRID + (px / step) as usize] != 0
                    }) {
                        continue;
                    }
                    let (x0, z0) = point(i);
                    let (x1, z1) = point(i + 1);
                    append_column(&mut joins, column, face, [x0, z0], [x1, z1], [h0, h1]);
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
            wall(span.start, span.end, true);
        }
        end = span.end;
    }
    wall(end, h0.max(h1), false);
}

impl TileMesh {
    pub fn append_joins(&mut self, joins: &[TerrainJoin]) {
        for join in joins {
            let base = self.vertices.len() as u32;
            for [x, y, z] in join.corners {
                self.min_local[1] = self.min_local[1].min(i32::from(y));
                self.max_local[1] = self.max_local[1].max(i32::from(y));
                self.vertices.push(Vertex::new(
                    [x, y, z],
                    join.face,
                    AO_LEVEL,
                    block::STONE,
                    AREA,
                ));
            }
            self.indices
                .extend([base, base + 1, base + 2, base, base + 2, base + 3]);
            self.quads += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::surface::SolidSpan;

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
        append_column(&mut joins, &column, 4, [0, 32], [1, 32], [10, 11]);
        assert_eq!(joins.len(), 2);
        assert_eq!(joins[0].face, 4);
        assert_eq!(joins[0].corners.map(|p| p[1]), [5, 5, 8, 8]);
        assert_eq!(joins[1].face, 5);
        assert_eq!(joins[1].corners.map(|p| p[1]), [14, 14, 11, 10]);
        joins.clear();
        append_column(&mut joins, &column[..1], 4, [0, 32], [1, 32], [5, 5]);
        assert!(joins.is_empty());
    }
}
