use super::{
    World,
    block::{Bounds, StateId},
};
use glam::Vec3;

const REACH: f32 = 6.;

fn intersects(bounds: Bounds, origin: Vec3, dir: Vec3) -> bool {
    let mut near = 0f32;
    let mut far = f32::INFINITY;
    for i in 0..3 {
        let lo = bounds.min[i] as f32 / 16.;
        let hi = bounds.max[i] as f32 / 16.;
        if dir[i] == 0. {
            if !(lo..hi).contains(&origin[i]) {
                return false;
            }
        } else {
            let a = (lo - origin[i]) / dir[i];
            let b = (hi - origin[i]) / dir[i];
            near = near.max(a.min(b));
            far = far.min(a.max(b));
        }
    }
    near < far && near <= REACH
}

impl World {
    /// Walk cells in ray order. Never select through an unknown section.
    pub(crate) fn pick(&self, origin: Vec3, direction: Vec3) -> Option<([i32; 3], StateId)> {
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
        loop {
            if (0..self.height() as i32).contains(&cell.y) {
                let state = self.state_at(cell.x, cell.y, cell.z)?;
                if state
                    .resolve()
                    .model
                    .selection
                    .boxes()
                    .iter()
                    .any(|&b| intersects(b, origin - cell.as_vec3(), dir))
                {
                    return Some((cell.to_array(), state));
                }
            }
            let t = next.min_element();
            if t > REACH {
                return None;
            }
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
