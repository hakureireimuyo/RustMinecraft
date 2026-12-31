//! Only the main ridge reaches the east tile boundary.
use glam::{IVec3, Vec3};
use lod_core::tile::{TileKey, TileMetrics, TileSelectionConfig, select_subtree};
use mesh::{exposed_side, face_corners};
use std::collections::HashMap;
use terrain::units::MAX_WORLD_HEIGHT;
use visibility_core::Camera;

pub(super) const FLOOR: u16 = 64;
pub(super) const EYE: Vec3 = Vec3::new(0., 72., 48.);
pub(super) const VIEW_RADIUS: f32 = 4096.;
pub(super) const RIDGE: TileKey = TileKey {
    level: 4,
    x: 7,
    z: 0,
};
pub(super) const PLAIN: TileKey = TileKey {
    level: 4,
    x: 8,
    z: 0,
};

fn height(x: i32, z: i32) -> u16 {
    // The two shoulders end inside the tile so their walls survive a missing neighbor.
    let end = if (200..312).contains(&z) { 4096 } else { 4040 };
    if !(3840..end).contains(&x) || !(88..424).contains(&z) {
        return FLOOR;
    }
    let crest = 110 - (z - 256).abs() / 6;
    FLOOR + crest.min(x - 3840) as u16
}

fn neighbor_column(leaves: &[TileKey], x: i32, z: i32) -> Option<u16> {
    let key = leaves.iter().find(|key| {
        let width = key.width_blocks();
        x.div_euclid(width) == key.x && z.div_euclid(width) == key.z
    })?;
    let step = key.sample_step();
    Some(height(x.div_euclid(step) * step, z.div_euclid(step) * step))
}

// The 1080p selection view and the ground measurement grid are independent.
pub(super) fn select(camera: &Camera, ready: usize) -> Vec<TileKey> {
    let config = TileSelectionConfig::for_view(
        camera.position.to_array(),
        1080.,
        camera.fov_y,
        VIEW_RADIUS,
        MAX_WORLD_HEIGHT,
        4,
    );
    let mut summaries = HashMap::new();
    for key in std::iter::once(RIDGE).chain(RIDGE.children().unwrap().into_iter().take(ready)) {
        let step = key.sample_step();
        let [ox, oz] = key.origin();
        let mut metrics = TileMetrics::default();
        for z in (oz..oz + key.width_blocks()).step_by(step as usize) {
            for x in (ox..ox + key.width_blocks()).step_by(step as usize) {
                let y = height(x, z);
                metrics.max_solid = metrics.max_solid.max(y);
                metrics.max_height_delta = metrics
                    .max_height_delta
                    .max(y.abs_diff(height(x + step, z)))
                    .max(y.abs_diff(height(x, z + step)));
            }
        }
        summaries.insert(key, metrics);
    }
    let focal = lod_core::focal_px(config.viewport_height_px, config.vertical_fov_rad);
    select_subtree(RIDGE, &config, focal, &summaries).leaves
}

pub(super) struct Tile {
    pub vertices: Vec<[f32; 3]>,
    pub min: Vec3,
    pub max: Vec3,
    pub seam_area: u32,
}

impl Tile {
    fn empty() -> Self {
        Self {
            vertices: Vec::new(),
            min: Vec3::splat(f32::INFINITY),
            max: Vec3::splat(f32::NEG_INFINITY),
            seam_area: 0,
        }
    }

    fn quad(&mut self, world: [IVec3; 4]) {
        if world[0].z > world[1].z && world.iter().all(|p| p.x == PLAIN.origin()[0]) {
            self.seam_area += ((world[0].z - world[1].z) * (world[2].y - world[1].y)) as u32;
        }
        let points = world.map(|v| {
            let p = v.as_vec3() - EYE.floor();
            self.min = self.min.min(p);
            self.max = self.max.max(p);
            p.to_array()
        });
        self.vertices.extend([0, 1, 2, 0, 2, 3].map(|i| points[i]));
    }

    pub fn build(key: TileKey, leaves: &[TileKey]) -> Self {
        let mut tile = Self::empty();
        let [ox, oz] = key.origin();
        let step = key.sample_step();
        let faces: Vec<_> = face_corners().collect();
        for z in (oz..oz + key.width_blocks()).step_by(step as usize) {
            for x in (ox..ox + key.width_blocks()).step_by(step as usize) {
                let top = height(x, z);
                let mut quad = |face: usize, lo: u16, hi: u16| {
                    let origin = IVec3::new(x, lo.into(), z);
                    let scale = IVec3::new(step, (hi - lo).into(), step);
                    tile.quad(faces[face].map(|v| origin + IVec3::from(v) * scale));
                };
                quad(2, top, top);
                for (face, nx, nz) in [
                    (0, x + step, z),
                    (1, x - 1, z),
                    (4, x, z + step),
                    (5, x, z - 1),
                ] {
                    let neighbor = neighbor_column(leaves, nx, nz).map(|h| std::iter::once((0, h)));
                    exposed_side(0, top, neighbor, |a, b| quad(face, a, b));
                }
            }
        }
        tile
    }
}

#[cfg(test)]
#[test]
fn only_seven_east_faces_change_when_the_plain_arrives() {
    let camera = Camera::new(EYE, std::f32::consts::FRAC_PI_2, 0.);
    for ready in 0..4 {
        assert_eq!(select(&camera, ready), [RIDGE]);
    }
    assert_eq!(select(&camera, 4), RIDGE.children().unwrap());

    let open = Tile::build(RIDGE, &[RIDGE]);
    let joined = Tile::build(RIDGE, &[RIDGE, PLAIN]);
    assert_eq!(open.seam_area, 0);
    // L4 samples z = 208, 224, ..., 304. The neighboring ground is at FLOOR.
    assert_eq!(
        joined.seam_area,
        16 * (102 + 105 + 108 + 110 + 108 + 105 + 102)
    );
    let seam = PLAIN.origin()[0] as f32 - EYE.x;
    assert_eq!(joined.vertices.len(), open.vertices.len() + 7 * 6);
    let without_wall = joined
        .vertices
        .as_chunks::<6>()
        .0
        .iter()
        .filter(|quad| quad.iter().any(|p| p[0] != seam))
        .flatten();
    assert!(without_wall.eq(&open.vertices));
}
