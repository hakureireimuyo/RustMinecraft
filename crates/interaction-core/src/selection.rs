use content::block::{self, Bounds};
use glam::{DVec3, IVec3, Vec3};
use simulation::{Cell, Hit, Object};
use std::ops::Range;

pub const REACH: f64 = 6.;

fn intersection(bounds: Bounds, origin: DVec3, dir: DVec3) -> Option<(f64, IVec3)> {
    let mut near = f64::NEG_INFINITY;
    let mut enter = IVec3::ZERO;
    let mut exit = IVec3::ZERO;
    let mut far = f64::INFINITY;
    let min = bounds.min_vec3().as_dvec3();
    let max = bounds.max_vec3().as_dvec3();
    for i in 0..3 {
        let lo = min[i];
        let hi = max[i];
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
    (near.max(0.) < far).then_some((near.max(0.), if near < 0. { exit } else { enter }))
}

/// Walk cells in ray order. Return None at an unavailable cell or incomplete object.
/// Loaded air is an object with an empty selection shape.
pub fn target(
    origin: Vec3,
    direction: Vec3,
    include_water: bool,
    height: usize,
    object_at: impl Fn(Cell) -> Option<Object>,
) -> Option<Hit> {
    target_in_grid(
        origin.as_dvec3(),
        direction.as_dvec3(),
        include_water,
        REACH,
        0..height as i32,
        object_at,
    )
    .map(|(hit, _)| hit)
}

/// In a signed grid, report the actual model intersection distance for comparing spaces.
/// Use the same precision for grid crossings and model intersections on long oblique rays.
pub fn target_in_grid(
    origin: DVec3,
    direction: DVec3,
    include_water: bool,
    reach: f64,
    vertical: Range<i32>,
    object_at: impl Fn(Cell) -> Option<Object>,
) -> Option<(Hit, f64)> {
    let dir = direction.try_normalize()?;
    if !origin.is_finite() || !reach.is_finite() || reach < 0. {
        return None;
    }
    let mut cell = origin.floor().as_ivec3();
    let mut next = DVec3::splat(f64::INFINITY);
    let stride = dir.abs().recip();
    for i in 0..3 {
        if dir[i] != 0. {
            if dir[i] < 0. && f64::from(cell[i]) == origin[i] {
                cell[i] = cell[i].checked_sub(1)?;
            }
            let edge = f64::from(cell[i]) + if dir[i] > 0. { 1. } else { 0. };
            next[i] = (edge - origin[i]) / dir[i];
        }
    }
    let mut entered = 0.;
    loop {
        let t = next.min_element();
        if vertical.contains(&cell.y) {
            let object = object_at(cell.to_array())?;
            let Object { root, state } = object;
            // Intersect authored boxes in bind space, including tilted wall placements.
            let pose = state.resolve().model.placement;
            let inverse = pose.axes.as_dmat3().transpose();
            let relative = origin - IVec3::from_array(root).as_dvec3();
            let local = inverse * (relative - pose.offset.as_dvec3());
            let ray = inverse * dir;
            let shape = if include_water && state.block() == block::WATER {
                &block::Shape::FullCube
            } else {
                block::info(state.block()).model.selection()
            };
            if let Some((distance, normal)) = shape
                .boxes()
                .iter()
                .filter_map(|&b| intersection(b, local, ray))
                // A later part of a compound shape may be in a different occupied cell.
                .filter(|(d, _)| *d <= reach && *d >= entered - 1e-5 && *d <= t + 1e-5)
                .min_by(|a, b| a.0.total_cmp(&b.0))
            {
                let n = pose.axes * normal.as_vec3();
                let axis = n.abs().max_position();
                let mut normal = IVec3::ZERO;
                normal[axis] = n[axis].signum() as i32;
                let hit = Hit {
                    cell: cell.to_array(),
                    object,
                    normal: normal.to_array(),
                    local_y: (origin.y - f64::from(cell.y) + distance * dir.y) as f32,
                };
                return Some((hit, distance));
            }
        }
        if t > reach {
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
