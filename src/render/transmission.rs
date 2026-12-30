//! Camera-near glass only. A cell stores a three-bit optical material, not a light value.
use super::lighting_core::layout::SUN_LAYOUT;
use crate::world::{
    ChunkSlot, World,
    block::{GlassTint, Medium, info},
    coords::{ChunkPos, VOXEL_SECTION_SIZE},
};
use glam::{IVec3, Vec3};

const PAGE: i32 = VOXEL_SECTION_SIZE as i32;
const RADIUS: i32 = 2;
const SIDE: i32 = (2 * RADIUS + 1) * PAGE;
// Match transmission.wgsl. Keep each index inside a single storage word.
const PER_WORD: usize = 10;
const WORDS: usize = (SIDE.pow(3) as usize).div_ceil(PER_WORD);

pub(super) fn glass_absorption() -> [[f32; 4]; 5] {
    let mut absorption = [[0.; 4]; 5];
    for tint in GlassTint::ALL {
        absorption[tint as usize][..3].copy_from_slice(&tint.absorption());
    }
    absorption
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Header {
    origin: [i32; 4],
    lo: [i32; 4],
    hi: [i32; 4],
    absorption: [[f32; 4]; 5],
}

#[derive(Default)]
pub(super) struct Volume {
    origin: Option<IVec3>,
    cursor: u64,
    cells: Vec<u32>,
    occupied: Vec<ChunkPos>,
    pending: Option<Header>,
}

impl Volume {
    pub(super) const BYTES: u64 = (size_of::<Header>() + WORDS * 4) as u64;

    pub(super) fn refresh(&mut self, world: &World, eye: Vec3) {
        let section = eye.floor().as_ivec3().div_euclid(IVec3::splat(PAGE));
        let origin = (section - IVec3::splat(RADIUS)) * PAGE;
        let first = ChunkPos::from_block(origin.x, origin.z);
        let pages = world.published_since(&mut self.cursor);
        if self.origin == Some(origin)
            && pages.is_some_and(|mut pages| {
                !pages.any(|p| {
                    (0..=RADIUS * 2).contains(&(p.x - first.x))
                        && (0..=RADIUS * 2).contains(&(p.z - first.z))
                })
            })
            && self.occupied.iter().all(|&p| world.chunk(p).is_some())
        {
            return;
        }
        self.origin = Some(origin);
        let had_glass = !self.occupied.is_empty();
        self.occupied.clear();
        if had_glass {
            self.cells.fill(0);
        }
        let mut lo = IVec3::splat(SIDE);
        let mut hi = IVec3::ZERO;
        for dz in 0..=2 * RADIUS {
            for dx in 0..=2 * RADIUS {
                let p = ChunkPos::new(first.x + dx, first.z + dz);
                let Some(slot @ ChunkSlot::Full(_)) = world.slot(p) else {
                    continue;
                };
                let surface = slot.surface();
                let mut present = false;
                for z in 0..PAGE {
                    for x in 0..PAGE {
                        for span in surface.column(x as usize, z as usize) {
                            let Medium::Glass(tint) = info(span.base).model.medium else {
                                continue;
                            };
                            let bottom = (i32::from(span.start) - origin.y).max(0);
                            let top = (i32::from(span.end) - origin.y).min(SIDE);
                            if bottom >= top {
                                continue;
                            }
                            present = true;
                            let a = IVec3::new(dx * PAGE + x, bottom, dz * PAGE + z);
                            lo = lo.min(a);
                            hi = hi.max(IVec3::new(a.x + 1, top, a.z + 1));
                            if self.cells.is_empty() {
                                self.cells.resize(WORDS, 0);
                            }
                            for y in bottom..top {
                                let index =
                                    SUN_LAYOUT.sun_cell(a.x as usize, y as usize, a.z as usize);
                                self.cells[index / PER_WORD] |=
                                    (tint as u32) << (3 * (index % PER_WORD));
                            }
                        }
                    }
                }
                if present {
                    self.occupied.push(p);
                }
            }
        }
        if had_glass || !self.occupied.is_empty() {
            self.pending = Some(Header {
                origin: origin.extend(SIDE).to_array(),
                lo: lo.extend(0).to_array(),
                hi: hi.extend(0).to_array(),
                absorption: glass_absorption(),
            });
        }
    }

    pub(super) fn upload(&mut self, queue: &wgpu::Queue, buffer: &wgpu::Buffer) {
        if let Some(header) = self.pending.take() {
            queue.write_buffer(buffer, 0, bytemuck::bytes_of(&header));
            if !self.occupied.is_empty() {
                queue.write_buffer(
                    buffer,
                    size_of::<Header>() as u64,
                    bytemuck::cast_slice(&self.cells),
                );
            }
        }
    }

    pub(super) fn active(&self) -> bool {
        !self.occupied.is_empty()
    }
}

#[cfg(test)]
mod tests;
