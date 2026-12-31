//! Hierarchical depth rejection and bounded reuse after small eye movements.
use crate::Camera;
use glam::{Mat4, Vec2, Vec3};
use std::collections::HashMap;

pub type Id = [[i32; 3]; 2];
pub const TILE: u32 = 8;
const CONE_HALF_ANGLE_DEGREES: f32 = 3.0;

#[derive(Clone, Copy)]
struct SightCone {
    focal_px: f32,
    tan_half_angle: f32,
    znear: f32,
    zfar: f32,
}

impl SightCone {
    pub fn new(camera: &Camera, height: u32) -> Self {
        Self {
            focal_px: height as f32 * 0.5 / (camera.fov_y * 0.5).tan(),
            tan_half_angle: CONE_HALF_ANGLE_DEGREES.to_radians().tan(),
            znear: camera.znear,
            zfar: camera.zfar,
        }
    }

    fn blocker_distance(self, depth: f32) -> f32 {
        self.znear / (1.0 - depth * (1.0 - self.znear / self.zfar))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct CameraBinding {
    viewport: (u32, u32),
    fov_y: u32,
    znear: u32,
    zfar: u32,
}

impl CameraBinding {
    pub fn new(camera: &Camera, viewport: (u32, u32)) -> Self {
        Self {
            viewport,
            fov_y: camera.fov_y.to_bits(),
            znear: camera.znear.to_bits(),
            zfar: camera.zfar.to_bits(),
        }
    }
}

#[derive(Default)]
pub struct Snapshot {
    eye: Vec3,
    radii_squared: HashMap<Id, f32>,
    camera: Option<CameraBinding>,
    geometry_generation: u64,
}

impl Snapshot {
    pub fn hidden_count(&self) -> usize {
        self.radii_squared.len()
    }

    pub fn displacement_squared(&self, eye: Vec3) -> f32 {
        self.eye.distance_squared(eye)
    }

    pub fn matches(&self, camera: &Camera, viewport: (u32, u32), geometry_generation: u64) -> bool {
        self.camera == Some(CameraBinding::new(camera, viewport))
            && self.geometry_generation == geometry_generation
    }

    pub fn hides(&self, id: &Id, displacement_squared: f32) -> bool {
        self.radii_squared
            .get(id)
            .is_some_and(|&r2| displacement_squared <= r2)
    }
}

/// Keep the jittered or anchor-relative matrix and the camera that generated the tiles together.
pub struct Capture {
    binding: CameraBinding,
    cone: SightCone,
    vp: Mat4,
    eye: Vec3,
    geometry_generation: u64,
}

impl Capture {
    pub fn new(
        camera: &Camera,
        viewport: (u32, u32),
        vp: Mat4,
        eye: Vec3,
        geometry_generation: u64,
    ) -> Self {
        Self {
            binding: CameraBinding::new(camera, viewport),
            cone: SightCone::new(camera, viewport.1),
            vp,
            eye,
            geometry_generation,
        }
    }

    /// One [near, far] pair per 8×8 tile in row-major order. Boxes use the matrix's coordinate space.
    pub fn classify(
        self,
        tiles: Vec<[f32; 2]>,
        candidates: impl IntoIterator<Item = (Id, Vec3, Vec3)>,
    ) -> Result<Snapshot, String> {
        let (w, h) = self.binding.viewport;
        let (tw, th) = (w.div_ceil(TILE), h.div_ceil(TILE));
        if w == 0 || h == 0 || u64::from(tw) * u64::from(th) != tiles.len() as u64 {
            return Err(format!(
                "Hi-Z {w}×{h} 需要 {tw}×{th} 个深度区间，收到 {}",
                tiles.len()
            ));
        }
        let levels = pyramid(tw, th, tiles);
        let radii_squared = candidates
            .into_iter()
            .filter_map(|(id, min, max)| {
                hidden_radius_squared(&levels, (w, h), self.vp, min, max, self.cone)
                    .map(|r2| (id, r2))
            })
            .collect();
        Ok(Snapshot {
            eye: self.eye,
            radii_squared,
            camera: Some(self.binding),
            geometry_generation: self.geometry_generation,
        })
    }
}

type Level = (u32, Vec<[f32; 2]>);

fn pyramid(mut w: u32, mut h: u32, tiles: Vec<[f32; 2]>) -> Vec<Level> {
    let mut levels = vec![(w, tiles)];
    while w > 1 || h > 1 {
        let (nw, nh) = (w.div_ceil(2), h.div_ceil(2));
        let prev = &levels.last().unwrap().1;
        let mut next = vec![[1.0_f32, 0.0_f32]; (nw * nh) as usize];
        for y in 0..h {
            for x in 0..w {
                let v = &mut next[(y / 2 * nw + x / 2) as usize];
                let [near, far] = prev[(y * w + x) as usize];
                v[0] = v[0].min(near);
                v[1] = v[1].max(far);
            }
        }
        levels.push((nw, next));
        (w, h) = (nw, nh);
    }
    levels
}

fn hidden_radius_squared(
    levels: &[Level],
    (w, h): (u32, u32),
    vp: Mat4,
    min: Vec3,
    max: Vec3,
    cone: SightCone,
) -> Option<f32> {
    let mut lo = Vec2::splat(f32::INFINITY);
    let mut hi = -lo;
    let mut near = 1.0_f32;
    for x in [min.x, max.x] {
        for y in [min.y, max.y] {
            for z in [min.z, max.z] {
                let clip = vp * Vec3::new(x, y, z).extend(1.0);
                if !clip.is_finite() || clip.w <= 0.0 || clip.z <= 0.0 {
                    return None;
                }
                let ndc = clip.truncate() / clip.w;
                let pixel =
                    Vec2::new(ndc.x + 1.0, 1.0 - ndc.y) * Vec2::new(w as f32, h as f32) * 0.5;
                lo = lo.min(pixel);
                hi = hi.max(pixel);
                near = near.min(ndc.z);
            }
        }
    }
    lo -= Vec2::ONE;
    hi += Vec2::ONE;
    let center = Vec2::new(w as f32, h as f32) * 0.5;
    let slope = (lo - center).abs().max((hi - center).abs()) / cone.focal_px;
    // In unit-depth view space a cone ray is (sx, sy, 1) + delta,
    // |delta| <= length(ray) * tan(angle). Bound its perspective divide on both axes.
    let k = (1.0 + slope.length_squared()).sqrt() * cone.tan_half_angle;
    // The section itself must fit in the capture; never clamp unobserved geometry.
    if lo.min_element() < 0.0 || hi.x >= w as f32 || hi.y >= h as f32 {
        return None;
    }
    let scale = (Vec2::ONE + slope) * cone.focal_px;
    let edge = lo.min(Vec2::new((w - 1) as f32, (h - 1) as f32) - hi);
    let edge_spread = (edge / scale).min_element().max(0.0);
    let spread = if k < 1.0 {
        (k / (1.0 - k)).min(edge_spread)
    } else {
        edge_spread
    };

    // A hole in the cone margin limits reuse, not visibility at the capture eye.
    // Test the footprint first so actually visible sections only cost one query.
    let exact = blocker_depth(levels, (w, h), lo, hi, near)?;
    let mut best = 0.0_f32;
    for s in [spread, spread * 0.5] {
        if s == 0.0 {
            break;
        }
        let pad = scale * s;
        if let Some(nearest) = blocker_depth(levels, (w, h), lo - pad, hi + pad, near) {
            let d = cone.blocker_distance(nearest);
            best = (s * d).min(d - cone.znear).max(0.0);
            break;
        }
    }
    // Even the exact query includes the whole outermost tiles. Credit only the
    // padding actually sampled, never extending it past the capture viewport.
    let tile = TILE as f32;
    let slack = (lo - (lo / tile).floor() * tile)
        .min(((hi / tile).floor() + Vec2::ONE) * tile - hi - Vec2::ONE);
    let s = (slack / scale).min_element().clamp(0.0, spread);
    let d = cone.blocker_distance(exact);
    let radius = best.max((s * d).min(d - cone.znear));
    Some(radius * radius)
}

fn blocker_depth(
    levels: &[Level],
    (w, h): (u32, u32),
    lo: Vec2,
    hi: Vec2,
    target: f32,
) -> Option<f32> {
    let tile = |p: Vec2| {
        [
            (p.x as u32).min(w - 1) / TILE,
            (p.y as u32).min(h - 1) / TILE,
        ]
    };
    let [x0, y0] = tile(lo);
    let [x1, y1] = tile(hi);
    let mip = (x1 - x0 + 1).max(y1 - y0 + 1).ilog2() as usize;
    // A far sample outside the query (e.g. through a cave opening) is not evidence
    // of visibility. Descend only ambiguous boundary nodes, down to the captured tiles.
    fn visit(
        levels: &[Level],
        mip: usize,
        x: u32,
        y: u32,
        rect: [u32; 4],
        target: f32,
    ) -> Option<f32> {
        let [x0, y0, x1, y1] = rect;
        let (stride, depth) = &levels[mip];
        let [near, far] = depth[(y * stride + x) as usize];
        if far + 1e-6 < target {
            return Some(near);
        }
        if mip == 0
            || ((x << mip) >= x0
                && (y << mip) >= y0
                && (((x + 1) << mip) - 1) <= x1
                && (((y + 1) << mip) - 1) <= y1)
        {
            return None;
        }
        let child = mip - 1;
        let mut nearest = 1.0_f32;
        for cy in (y * 2).max(y0 >> child)..=(y * 2 + 1).min(y1 >> child) {
            for cx in (x * 2).max(x0 >> child)..=(x * 2 + 1).min(x1 >> child) {
                nearest = nearest.min(visit(levels, child, cx, cy, rect, target)?);
            }
        }
        Some(nearest)
    }
    let mut nearest = 1.0_f32;
    for y in y0 >> mip..=y1 >> mip {
        for x in x0 >> mip..=x1 >> mip {
            nearest = nearest.min(visit(levels, mip, x, y, [x0, y0, x1, y1], target)?);
        }
    }
    Some(nearest)
}

#[cfg(test)]
mod tests;
