//! Caller supplies stable iteration order for equally distant lamps.
use glam::{IVec3, Vec3};
use mc_terrain::coords::VOXEL_SECTION_SIZE;

pub const SIDE: i32 = VOXEL_SECTION_SIZE as i32;
pub const RADIUS: i32 = 2;
// One extra receiver section on each side covers the current 14/15-block ranges.
pub const GRID: i32 = 2 * RADIUS + 3;
pub const BINS: usize = GRID.pow(3) as usize;
pub const LIMIT: usize = 64;

#[repr(C)]
#[derive(Clone, Copy, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Light {
    pub position_range: [f32; 4],
    pub energy_radius: [f32; 4],
}

pub fn pack<'a>(lights: impl IntoIterator<Item = &'a Light>) -> (Vec<[u32; 2]>, Vec<Light>, usize) {
    let mut bins = vec![Vec::new(); BINS];
    let side = SIDE as f32;
    let cell = |v: Vec3| {
        (v / side)
            .floor()
            .as_ivec3()
            .clamp(IVec3::ZERO, IVec3::splat(GRID - 1))
    };
    let mut dropped = 0;
    for light in lights {
        let pos = Vec3::from_slice(&light.position_range);
        let range = light.position_range[3].abs();
        let lo = cell(pos - range);
        let hi = cell(pos + range);
        for y in lo.y..=hi.y {
            for z in lo.z..=hi.z {
                for x in lo.x..=hi.x {
                    let corner = IVec3::new(x, y, z).as_vec3() * side;
                    if pos.distance_squared(pos.clamp(corner, corner + side)) >= range * range {
                        continue;
                    }
                    let bin = &mut bins[((y * GRID + z) * GRID + x) as usize];
                    let distance = pos.distance_squared(corner + side * 0.5);
                    dropped += usize::from(bin.len() == LIMIT);
                    let at = bin.partition_point(|&(d, _)| d <= distance);
                    if at < LIMIT {
                        if bin.len() == LIMIT {
                            bin.pop();
                        }
                        bin.insert(at, (distance, light));
                    }
                }
            }
        }
    }
    let mut packed = Vec::new();
    let mut spans = Vec::with_capacity(BINS + 1);
    for bin in bins {
        spans.push([packed.len() as u32, bin.len() as u32]);
        packed.extend(bin.into_iter().map(|(_, light)| *light));
    }
    spans.push([0; 2]); // WGSL array<Light> starts on a 16-byte boundary.
    (spans, packed, dropped)
}
