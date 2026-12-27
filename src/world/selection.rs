use super::{
    World,
    block::{Bounds, StateId},
};
use glam::{IVec3, Vec3};
use mc_simulation::Hit;

const REACH: f32 = 6.;

fn intersection(bounds: Bounds, origin: Vec3, dir: Vec3) -> Option<(f32, IVec3)> {
    let mut near = f32::NEG_INFINITY;
    let mut enter = IVec3::ZERO;
    let mut exit = IVec3::ZERO;
    let mut far = f32::INFINITY;
    for i in 0..3 {
        let lo = bounds.min[i] as f32 / 16.;
        let hi = bounds.max[i] as f32 / 16.;
        if dir[i] == 0. {
            if !(lo..hi).contains(&origin[i]) {
                return None;
            }
        } else {
            let a = (lo - origin[i]) / dir[i];
            let b = (hi - origin[i]) / dir[i];
            if a.min(b) > near {
                near = a.min(b);
                enter = IVec3::ZERO;
                enter[i] = -dir[i].signum() as i32;
            }
            if a.max(b) < far {
                far = a.max(b);
                exit = IVec3::ZERO;
                exit[i] = dir[i].signum() as i32;
            }
        }
    }
    (near.max(0.) < far && near <= REACH)
        .then_some((near.max(0.), if near < 0. { exit } else { enter }))
}

impl World {
    /// Walk cells in ray order. Never select through an unknown section.
    pub(crate) fn pick(&self, origin: Vec3, direction: Vec3) -> Option<([i32; 3], StateId)> {
        let hit = self.target(origin, direction, false)?;
        Some((hit.object.root, hit.object.state))
    }

    pub(crate) fn target(&self, origin: Vec3, direction: Vec3, include_water: bool) -> Option<Hit> {
        let dir = direction.try_normalize()?;
        if !origin.is_finite() {
            return None;
        }
        let mut cell = origin.floor().as_ivec3();
        let mut next = Vec3::splat(f32::INFINITY);
        let stride = dir.abs().recip();
        for i in 0..3 {
            if dir[i] != 0. {
                if dir[i] < 0. && cell[i] as f32 == origin[i] {
                    cell[i] = cell[i].checked_sub(1)?;
                }
                let edge = cell[i] as f32 + if dir[i] > 0. { 1. } else { 0. };
                next[i] = (edge - origin[i]) / dir[i];
            }
        }
        let mut entered = 0.;
        loop {
            let t = next.min_element();
            if (0..self.height() as i32).contains(&cell.y) {
                let object = self.object_at(cell.to_array())?;
                let mc_simulation::Object { root, state } = object;
                // Intersect authored boxes in bind space, including tilted wall placements.
                let pose = state.resolve().model.placement;
                let axes = glam::Mat3::from_cols_array_2d(&pose.axes);
                let inverse = axes.transpose();
                let local = inverse
                    * (origin - IVec3::from_array(root).as_vec3() - Vec3::from_array(pose.offset));
                let ray = inverse * dir;
                let shape = if include_water && state.block() == super::block::WATER {
                    &super::block::Shape::FullCube
                } else {
                    super::block::info(state.block()).model.selection()
                };
                if let Some((distance, normal)) = shape
                    .boxes()
                    .iter()
                    .filter_map(|&b| intersection(b, local, ray))
                    // A later part of a compound shape may be in a different occupied cell.
                    .filter(|(d, _)| *d >= entered - 1e-5 && *d <= t + 1e-5)
                    .min_by(|a, b| a.0.total_cmp(&b.0))
                {
                    let n = axes * normal.as_vec3();
                    let axis = n.abs().max_position();
                    let mut normal = IVec3::ZERO;
                    normal[axis] = n[axis].signum() as i32;
                    return Some(Hit {
                        cell: cell.to_array(),
                        object,
                        normal: normal.to_array(),
                        local_y: (origin.y - cell.y as f32) + distance * dir.y,
                    });
                }
            }
            if t > REACH {
                return None;
            }
            entered = t;
            // A corner crossing enters the diagonal cell directly.
            for i in 0..3 {
                if next[i] == t {
                    cell[i] = cell[i].checked_add(dir[i].signum() as i32)?;
                    next[i] += stride[i];
                }
            }
        }
    }
}
