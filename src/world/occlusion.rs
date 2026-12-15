use super::{World, block, coords::ChunkPos};

impl World {
    /// 为保守的区块遮挡剔除采样地表与洞穴边界。
    pub(crate) fn occlusion_points(&self, pos: ChunkPos) -> Vec<glam::Vec3> {
        const GRID: [i32; 3] = [2, 8, 14];
        const MAX_POINTS: usize = 32;

        let (ox, oz) = pos.origin();
        let mut points = Vec::with_capacity(MAX_POINTS);
        let mut columns = Vec::with_capacity(GRID.len() * GRID.len());
        for z in GRID {
            for x in GRID {
                let column = self.column(ox + x, oz + z);
                columns.push((x, z, column));
                if let Some(top) = column.last() {
                    points.push(glam::Vec3::new(
                        (ox + x) as f32 + 0.5,
                        top.end as f32 - 0.02,
                        (oz + z) as f32 + 0.5,
                    ));
                }
            }
        }

        for (x, z, column) in columns {
            for pair in column.windows(2) {
                if pair[1].start - pair[0].end < 1 {
                    continue;
                }
                if points.len() + 2 > MAX_POINTS {
                    return points;
                }
                points.push(glam::Vec3::new(
                    (ox + x) as f32 + 0.5,
                    pair[0].end as f32 - 0.02,
                    (oz + z) as f32 + 0.5,
                ));
                points.push(glam::Vec3::new(
                    (ox + x) as f32 + 0.5,
                    pair[1].start as f32 + 0.02,
                    (oz + z) as f32 + 0.5,
                ));
            }
        }
        points
    }

    /// 沿 XZ 列追踪，并检查射线高度区间是否与实心段相交。
    /// 未加载列和树叶按可通视处理，避免错误剔除。
    pub(crate) fn ray_occluded(&self, from: [f32; 3], to: glam::Vec3) -> bool {
        const END_MARGIN: f32 = 1.0;
        const MAX_COLUMNS: usize = 4096;

        let delta = [to.x - from[0], to.y - from[1], to.z - from[2]];
        let length = (delta[0] * delta[0] + delta[1] * delta[1] + delta[2] * delta[2]).sqrt();
        if !length.is_finite() || length <= END_MARGIN {
            return false;
        }
        let end_t = 1.0 - END_MARGIN / length;

        let step_x = if delta[0] > 0.0 {
            1
        } else if delta[0] < 0.0 {
            -1
        } else {
            0
        };
        let step_z = if delta[2] > 0.0 {
            1
        } else if delta[2] < 0.0 {
            -1
        } else {
            0
        };
        let mut cell_x = from[0].floor() as i32;
        let mut cell_z = from[2].floor() as i32;
        if step_x < 0 && from[0] == cell_x as f32 {
            cell_x -= 1;
        }
        if step_z < 0 && from[2] == cell_z as f32 {
            cell_z -= 1;
        }

        let (delta_x, mut next_x) = if step_x == 0 {
            (f32::INFINITY, f32::INFINITY)
        } else {
            let boundary = if step_x > 0 { cell_x + 1 } else { cell_x };
            (1.0 / delta[0].abs(), (boundary as f32 - from[0]) / delta[0])
        };
        let (delta_z, mut next_z) = if step_z == 0 {
            (f32::INFINITY, f32::INFINITY)
        } else {
            let boundary = if step_z > 0 { cell_z + 1 } else { cell_z };
            (1.0 / delta[2].abs(), (boundary as f32 - from[2]) / delta[2])
        };

        let mut t = 0.0;
        for _ in 0..MAX_COLUMNS {
            let next_t = next_x.min(next_z).min(end_t);
            let y0 = from[1] + delta[1] * t;
            let y1 = from[1] + delta[1] * next_t;
            let ray_min_y = y0.min(y1);
            let ray_max_y = y0.max(y1);

            for span in self.column(cell_x, cell_z) {
                if !block::info(span.base).blocks_sight && span.is_bare() {
                    continue;
                }
                let span_min_y = span.start as f32;
                let span_max_y = span.end as f32;
                let intersects = if (ray_max_y - ray_min_y).abs() < f32::EPSILON {
                    ray_min_y >= span_min_y && ray_min_y < span_max_y
                } else {
                    ray_max_y > span_min_y && ray_min_y < span_max_y
                };
                if intersects {
                    return true;
                }
            }

            if next_t >= end_t {
                return false;
            }
            if next_x < next_z {
                cell_x += step_x;
                t = next_x;
                next_x += delta_x;
            } else if next_z < next_x {
                cell_z += step_z;
                t = next_z;
                next_z += delta_z;
            } else {
                cell_x += step_x;
                cell_z += step_z;
                t = next_x;
                next_x += delta_x;
                next_z += delta_z;
            }
        }

        false
    }
}
