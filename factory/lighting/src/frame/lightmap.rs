//! Build the two vertex light levels and separate corner AO that an Iris host supplies.
//! One bounded solve includes a one-cell air border for all exposed faces and corners.

use glam::{IVec3, Vec3};
use mc_content::block;
use mc_voxel::light::{LightField, LightLevels};

use super::fixtures::Fixture;

pub(super) struct Lightmap<'a> {
    fixture: &'a Fixture,
    origin: IVec3,
    field: LightField,
}

impl<'a> Lightmap<'a> {
    pub fn new(fixture: &'a Fixture) -> Self {
        let mut lo = fixture.eye.floor().as_ivec3();
        let mut hi = lo;
        for &pos in fixture.blocks.keys() {
            let p = IVec3::from_array(pos);
            lo = lo.min(p);
            hi = hi.max(p);
        }
        let origin = lo - IVec3::ONE;
        let size = (hi - lo + 3).to_array().map(|n| n as usize);
        let mut field = LightField::new(size);
        field.solve(origin.to_array(), |p| {
            fixture.blocks.get(&p).copied().unwrap_or(block::AIR)
        });
        Self {
            fixture,
            origin,
            field,
        }
    }

    fn levels(&self, p: IVec3) -> LightLevels {
        self.field.get((p - self.origin).to_array())
    }

    fn opaque(&self, p: IVec3) -> bool {
        self.fixture
            .blocks
            .get(&p.to_array())
            .is_some_and(|&id| block::info(id).is_opaque)
    }

    // Levels are in [0,15] here. The vertex shader performs the lightmap remap and
    // nonlinear falloff before interpolation, as in the pack's terrain vertex pass.
    pub fn vertex(&self, cell: IVec3, point: Vec3, normal: Vec3, emitter: bool) -> [f32; 4] {
        let axis = normal.abs().max_position();
        let mut face = cell;
        face[axis] += normal[axis].signum() as i32;
        let center = self.levels(face);
        if emitter {
            let source = self.levels(cell);
            return [
                source.block as f32,
                center.sky.max(source.sky) as f32,
                1.,
                0.,
            ];
        }

        let side = |axis: usize| {
            let mut offset = IVec3::ZERO;
            offset[axis] = if point[axis] < 0.5 { -1 } else { 1 };
            face + offset
        };
        let a = side((axis + 1) % 3);
        let b = side((axis + 2) % 3);
        // Two closed sides hide the diagonal even if there is a lamp behind it.
        let corner = if self.opaque(a) && self.opaque(b) {
            a
        } else {
            a + (b - face)
        };
        let samples = [center, self.levels(a), self.levels(b), self.levels(corner)];
        let ao = [face, a, b, corner].map(|p| if self.opaque(p) { 0.2 } else { 1.0 });
        [
            corner_level(samples.map(|l| l.block)),
            corner_level(samples.map(|l| l.sky)),
            ao.iter().sum::<f32>() * 0.25,
            0.,
        ]
    }
}

fn corner_level(levels: [u8; 4]) -> f32 {
    // Zero neighbors are replaced independently per light channel with the
    // minimum nonzero level. A completely dark corner must remain dark.
    let floor = levels.into_iter().filter(|&v| v > 0).min().unwrap_or(0);
    levels.into_iter().map(|v| v.max(floor) as f32).sum::<f32>() * 0.25
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn corner_normalizes_zero_and_has_no_diagonal_light_leak() {
        assert_eq!(corner_level([0; 4]), 0.);
        assert_eq!(corner_level([0, 12, 13, 15]), 13.);
        let mut fixture = Fixture::new("courtyard");
        fixture.blocks.clear();
        fixture.blocks.insert([0, 0, 0], block::STONE);
        fixture.blocks.insert([1, 1, 0], block::STONE);
        fixture.blocks.insert([0, 1, 1], block::STONE);
        fixture.blocks.insert([1, 1, 1], block::GLOWSTONE);
        let map = Lightmap::new(&fixture);
        let sample = map.vertex(IVec3::ZERO, Vec3::ONE, Vec3::Y, false);
        assert_eq!(sample[0], map.levels(IVec3::Y).block as f32);
        assert_eq!(sample[1], 15.);
        assert!((sample[2] - 0.4).abs() < 1e-6);
    }

    #[test]
    fn cave_uses_negative_world_coordinates_and_torches_supply_light() {
        let cave = Fixture::new("cave");
        let map = Lightmap::new(&cave);
        assert!(map.origin.z < 0);
        assert!(map.field.stats().block_cells > 0);
        let walls = Fixture::new("walls");
        let map = Lightmap::new(&walls);
        let lamp = map.vertex(IVec3::new(24, 6, 24), Vec3::ZERO, Vec3::Y, true);
        assert!(lamp[0] > 0.);
        assert_eq!(lamp[1..3], [15., 1.]);
    }

    #[test]
    fn four_outer_corners_miss_the_torch_inside_a_mergeable_floor() {
        let mut fixture = Fixture::new("courtyard");
        fixture.blocks.clear();
        for z in 0..16 {
            for x in 0..16 {
                fixture.blocks.insert([x, 0, z], block::STONE);
            }
        }
        fixture.blocks.insert([8, 1, 8], block::TORCH);
        let map = Lightmap::new(&fixture);
        let sample = |x: i32, z: i32| {
            let cell = IVec3::new(x.min(15), 0, z.min(15));
            let corner = IVec3::new(x, 1, z) - cell;
            map.vertex(cell, corner.as_vec3(), Vec3::Y, false)
        };
        let center = sample(8, 8);
        assert!(center[0] > 0.);
        for (x, z) in [(0, 0), (16, 0), (0, 16), (16, 16)] {
            let edge = sample(x, z);
            assert_eq!(edge[0], 0.);
            assert_eq!(edge[1..3], center[1..3]);
        }
    }
}
