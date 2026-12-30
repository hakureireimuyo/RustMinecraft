//! Index model lights from published full pages. Never request terrain or rebuild meshes.
use crate::world::{ChunkSlot, World, block, coords::ChunkPos};
use glam::{IVec3, Vec3};
use std::collections::HashMap;

mod occlusion;

use super::lighting_core::bins::{self, BINS, GRID, LIMIT, Light, RADIUS, SIDE};
use super::lighting_core::visibility;

// At most 64 KiB of new shadow rows per frame. Unfinished lights use exact traversal.
const BAKE_BUDGET: usize = 8;

#[derive(Default)]
pub(super) struct LocalLights {
    cursor: u64,
    controls: crate::world::model_controls::Controls,
    origin: Option<IVec3>,
    pages: HashMap<ChunkPos, Vec<Light>>,
    dirty: bool,
    occlusion: occlusion::Occlusion,
}

impl LocalLights {
    const ABSORPTION_OFFSET: u64 = (16 + BINS * 8 + 8) as u64;
    const MASK_OFFSET: u64 = Self::ABSORPTION_OFFSET + 5 * 16;
    const LIGHT_OFFSET: u64 = Self::MASK_OFFSET + occlusion::BYTES + occlusion::SUMMARY_BYTES;
    pub(super) const BYTES: u64 = Self::LIGHT_OFFSET + (BINS * LIMIT * size_of::<Light>()) as u64;
    pub(super) const VISIBILITY_BYTES: u64 = visibility::BYTES as u64;

    pub(super) fn refresh(&mut self, world: &World, eye: Vec3) {
        let center = eye.floor().as_ivec3().div_euclid(IVec3::splat(SIDE));
        let origin = (center - IVec3::splat(RADIUS + 1)) * SIDE;
        let updates = world.published_since(&mut self.cursor);
        if self.origin != Some(origin) || updates.is_none() {
            self.origin = Some(origin);
            self.dirty |= !self.pages.is_empty();
            self.pages.clear();
            for z in -RADIUS..=RADIUS {
                for x in -RADIUS..=RADIUS {
                    self.update_page(world, ChunkPos::new(center.x + x, center.z + z), origin);
                }
            }
        } else if let Some(updates) = updates {
            for p in updates {
                if (p.x - center.x).abs() <= RADIUS && (p.z - center.z).abs() <= RADIUS {
                    self.update_page(world, p, origin);
                }
            }
            let old = self.pages.len();
            self.pages.retain(|&p, _| world.chunk(p).is_some());
            self.dirty |= self.pages.len() != old;
        }
        if self.controls != world.controls {
            let pages: std::collections::BTreeSet<_> = [&self.controls, &world.controls]
                .into_iter()
                .flat_map(|c| {
                    c.nodes
                        .keys()
                        .chain(c.lights.keys())
                        .map(|key| &key.0)
                        .chain(c.powered.keys())
                })
                .map(|p| (p[0].div_euclid(SIDE), p[2].div_euclid(SIDE)))
                .collect();
            for (x, z) in pages {
                if (x - center.x).abs() <= RADIUS && (z - center.z).abs() <= RADIUS {
                    self.update_page(world, ChunkPos::new(x, z), origin);
                }
            }
            self.controls.clone_from(&world.controls);
        }
        if self.pages.is_empty() {
            self.occlusion = Default::default();
        } else {
            self.occlusion.refresh(world, origin);
        }
    }

    fn update_page(&mut self, world: &World, p: ChunkPos, origin: IVec3) {
        let Some(slot @ ChunkSlot::Full(chunk)) = world.slot(p) else {
            return;
        };
        let mut lights = Vec::new();
        let surface = slot.surface();
        let emitting = emitting_blocks();
        for z in 0..SIDE as usize {
            for x in 0..SIDE as usize {
                for span in surface.column(x, z) {
                    // The default model may be dark while another state emits light.
                    if !emitting[span.base as usize] {
                        continue;
                    }
                    let bottom = i32::from(span.start).max(origin.y + SIDE);
                    let top = i32::from(span.end).min(origin.y + (GRID - 1) * SIDE);
                    for y in bottom..top {
                        let state = chunk.sections().voxel_state(
                            y as usize / SIDE as usize,
                            [x, y as usize % SIDE as usize, z],
                        );
                        let state = state
                            .unwrap_or_else(|| block::StateId::default_for(span.base).unwrap());
                        let model = state.resolve().model;
                        let base =
                            IVec3::new(p.x * SIDE + x as i32, y, p.z * SIDE + z as i32) - origin;
                        for (index, light) in model.lights.iter().enumerate() {
                            let Some((position, intensity)) = world.controls.light(
                                (base + origin).to_array(),
                                state,
                                index as u8,
                            ) else {
                                continue;
                            };
                            let position = base.as_vec3() + position;
                            let energy = light.linear_rgb * intensity;
                            lights.push(Light {
                                // A negative range opts out of shadow tracing without growing the GPU record.
                                position_range: position
                                    .extend(if light.casts_shadows {
                                        light.range
                                    } else {
                                        -light.range
                                    })
                                    .to_array(),
                                energy_radius: energy.extend(light.source_radius).to_array(),
                            });
                        }
                    }
                }
            }
        }
        if lights.is_empty() {
            self.dirty |= self.pages.remove(&p).is_some();
        } else if self.pages.get(&p) != Some(&lights) {
            self.pages.insert(p, lights);
            self.dirty = true;
        }
    }

    fn pack(&self) -> (Vec<[u32; 2]>, Vec<Light>) {
        let mut pages: Vec<_> = self.pages.iter().collect();
        pages.sort_unstable_by_key(|(p, _)| (p.z, p.x));
        let (spans, lights, _) = bins::pack(pages.into_iter().flat_map(|(_, lights)| lights));
        (spans, lights)
    }

    pub(super) fn upload(
        &mut self,
        queue: &wgpu::Queue,
        buffer: &wgpu::Buffer,
        visibility: &wgpu::Buffer,
    ) {
        self.occlusion.upload(queue, buffer, Self::MASK_OFFSET);
        if std::mem::take(&mut self.dirty) {
            self.upload_lights(queue, buffer);
        }
        // A wall can change without changing any lamp. Publish invalidations before drawing.
        self.occlusion
            .visibility
            .flush(BAKE_BUDGET, |offset, words| {
                queue.write_buffer(visibility, offset as u64 * 4, bytemuck::cast_slice(words));
            });
    }

    fn upload_lights(&mut self, queue: &wgpu::Queue, buffer: &wgpu::Buffer) {
        let header = self
            .origin
            .unwrap()
            .extend(if self.pages.is_empty() { 0 } else { GRID })
            .to_array();
        queue.write_buffer(buffer, 0, bytemuck::bytes_of(&header));
        if self.pages.is_empty() {
            return;
        }
        queue.write_buffer(
            buffer,
            Self::ABSORPTION_OFFSET,
            bytemuck::bytes_of(&super::transmission::glass_absorption()),
        );
        let (spans, lights) = self.pack();
        self.occlusion.visibility.reindex(&lights);
        queue.write_buffer(buffer, 16, bytemuck::cast_slice(&spans));
        queue.write_buffer(buffer, Self::LIGHT_OFFSET, bytemuck::cast_slice(&lights));
    }
}

fn emitting_blocks() -> &'static [bool] {
    static TABLE: std::sync::OnceLock<Vec<bool>> = std::sync::OnceLock::new();
    TABLE.get_or_init(|| {
        let mut table = vec![false; block::names().count()];
        for state in block::StateId::all() {
            let s = state.resolve();
            table[s.block as usize] |= !s.model.lights.is_empty();
        }
        table
    })
}

#[cfg(test)]
mod tests;
