use super::super::lighting_core::{
    layout::LOCAL_LAYOUT,
    visibility::{Cache, Column},
};
use super::*;

// A nibble is air (0), bottom/top/both (1..3), or 3 + GlassTint (4..7).
// Eight vertical cells fit in one word. Keep each page contiguous for edits.
const HEIGHT: i32 = 8;
const WORDS: usize = (SIDE * SIDE * GRID * SIDE / HEIGHT) as usize;
const ROWS: usize = (SIDE * GRID) as usize;
const PAGES: usize = (GRID * GRID) as usize;
pub(super) const SUMMARY_BYTES: u64 = (PAGES * ROWS * 8) as u64;
pub(super) const BYTES: u64 = GRID as u64 * GRID as u64 * WORDS as u64 * 4;

#[derive(Default)]
pub(super) struct Occlusion {
    origin: Option<IVec3>,
    cursor: u64,
    pages: HashMap<ChunkPos, Vec<u32>>,
    dirty: u64,
    occupied: HashMap<ChunkPos, Vec<[u32; 2]>>,
    pub(super) visibility: Cache,
}

impl Occlusion {
    pub(super) fn refresh(&mut self, world: &World, origin: IVec3) {
        let first = ChunkPos::from_block(origin.x, origin.z);
        let updates = world.published_since(&mut self.cursor);
        let mut pending = 0u64;
        if self.origin != Some(origin) || updates.is_none() {
            self.origin = Some(origin);
            self.pages.clear();
            self.occupied.clear();
            pending = (1 << (GRID * GRID)) - 1;
        } else if let Some(updates) = updates {
            for p in updates {
                let (x, z) = (p.x - first.x, p.z - first.z);
                if (0..GRID).contains(&x) && (0..GRID).contains(&z) {
                    pending |= 1 << (z * GRID + x);
                }
            }
            for p in self.pages.keys() {
                if world.chunk(*p).is_none() {
                    pending |= 1 << ((p.z - first.z) * GRID + p.x - first.x);
                }
            }
        }
        self.dirty |= pending;
        while pending != 0 {
            let index = pending.trailing_zeros() as i32;
            pending &= pending - 1;
            let (px, pz) = (index % GRID, index / GRID);
            let p = ChunkPos::new(first.x + px, first.z + pz);
            let mut columns = [Column::default(); 256];
            let Some(slot @ ChunkSlot::Full(chunk)) = world.slot(p) else {
                self.pages.remove(&p);
                self.occupied.remove(&p);
                self.visibility
                    .replace_page(px as usize, pz as usize, &columns);
                continue;
            };
            let words = self.pages.entry(p).or_insert_with(|| vec![0; WORDS]);
            words.fill(0);
            let occupied = self.occupied.entry(p).or_insert_with(|| vec![[0; 2]; ROWS]);
            occupied.fill([0; 2]);
            for z in 0..SIDE as usize {
                for x in 0..SIDE as usize {
                    for span in slot.surface().column(x, z) {
                        let model = block::info(span.base).model;
                        let code = match model.medium {
                            block::Medium::Glass(tint) => 3 + tint as u32,
                            block::Medium::Solid => 3,
                            _ => continue,
                        };
                        let from = (i32::from(span.start) - origin.y).max(0);
                        let to = (i32::from(span.end) - origin.y).min(GRID * SIDE);
                        if from >= to {
                            continue;
                        }
                        // Opposite neighbour pages share bits. Aliases can only cause extra traces.
                        for row in &mut occupied[from as usize..to as usize] {
                            row[0] |= 1 << (((index % GRID) * SIDE + x as i32) & 31);
                            row[1] |= 1 << (((index / GRID) * SIDE + z as i32) & 31);
                        }
                        if model.geometry == block::Geometry::Cube {
                            columns[z * SIDE as usize + x].include(
                                from as usize,
                                to as usize,
                                code,
                            );
                            // Repeat the material across all eight nibbles before clipping the run.
                            let run = code * 0x1111_1111;
                            for layer in from / HEIGHT..=(to - 1) / HEIGHT {
                                let lo = (from - layer * HEIGHT).max(0);
                                let hi = (to - layer * HEIGHT).min(HEIGHT);
                                let (word, _) =
                                    LOCAL_LAYOUT.address([x, (layer * HEIGHT) as usize, z]);
                                words[word] |= run
                                    & (u32::MAX << (4 * lo))
                                    & (u32::MAX >> (4 * (HEIGHT - hi)));
                            }
                        } else {
                            for y in from..to {
                                let wy = (origin.y + y) as usize;
                                let state = chunk
                                    .sections()
                                    .voxel_state(wy / SIDE as usize, [x, wy % SIDE as usize, z]);
                                let resolved = state.map_or(model, |s| s.resolve().model);
                                let mask =
                                    u32::from(resolved.covers_face(1, false, block::Bounds::FULL))
                                        | (u32::from(resolved.covers_face(
                                            1,
                                            true,
                                            block::Bounds::FULL,
                                        )) << 1);
                                columns[z * SIDE as usize + x].include(
                                    y as usize,
                                    y as usize + 1,
                                    mask,
                                );
                                let (word, shift) = LOCAL_LAYOUT.address([x, y as usize, z]);
                                words[word] |= mask << shift;
                            }
                        }
                    }
                }
            }
            self.visibility
                .replace_page(px as usize, pz as usize, &columns);
        }
    }

    // A light within 16 blocks can only reach this page and its eight neighbours.
    fn neighbourhoods(&self, first: ChunkPos) -> Vec<[u32; 2]> {
        let mut summary = vec![[0u32; 2]; PAGES * ROWS];
        for (p, rows) in &self.occupied {
            let (x, z) = (p.x - first.x, p.z - first.z);
            for nz in (z - 1).max(0)..=(z + 1).min(GRID - 1) {
                for nx in (x - 1).max(0)..=(x + 1).min(GRID - 1) {
                    let start = (nz * GRID + nx) as usize * ROWS;
                    for (out, row) in summary[start..].iter_mut().zip(rows) {
                        out[0] |= row[0];
                        out[1] |= row[1];
                    }
                }
            }
        }
        summary
    }

    pub(super) fn upload(&mut self, queue: &wgpu::Queue, buffer: &wgpu::Buffer, offset: u64) {
        if self.dirty == 0 {
            return;
        }
        let origin = self.origin.unwrap();
        let first = ChunkPos::from_block(origin.x, origin.z);
        let layers = self.neighbourhoods(first);
        queue.write_buffer(buffer, offset + BYTES, bytemuck::cast_slice(&layers));
        while self.dirty != 0 {
            let index = self.dirty.trailing_zeros() as i32;
            self.dirty &= self.dirty - 1;
            let p = ChunkPos::new(first.x + index % GRID, first.z + index / GRID);
            let words = self.pages.get(&p).map_or(&[0u32; WORDS][..], Vec::as_slice);
            queue.write_buffer(
                buffer,
                offset + index as u64 * WORDS as u64 * 4,
                bytemuck::cast_slice(words),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::{MapKind, terrain::TerrainConfig};
    use std::time::{Duration, Instant};

    #[test]
    fn visibility_tracks_a_neighbour_wall_without_republishing_the_lamp() {
        let mut world = World::open_temporary(
            TerrainConfig::from_seed(42).with_height(512),
            MapKind::Superflat,
        )
        .unwrap();
        let center = ChunkPos::new(0, 0);
        world.stream(
            center,
            16,
            16,
            32,
            32,
            Instant::now() + Duration::from_secs(10),
        );
        world.set_block([0, 6, 0], block::TORCH).unwrap();
        let mut grid = LocalLights::default();
        let eye = Vec3::new(0.5, 7., 0.5);
        grid.refresh(&world, eye);
        let (_, lights) = grid.pack();
        assert!(!lights.is_empty());
        grid.occlusion.visibility.reindex(&lights);
        grid.dirty = false;
        // The receiver is two cells west of the lamp, across the negative X page edge.
        let read = |grid: &mut LocalLights| {
            let mut result = None;
            grid.occlusion.visibility.flush(1, |offset, words| {
                if offset != 0 {
                    let row = 2 * (15 * 32 + 13);
                    result = Some([(words[row] >> 15) & 1, (words[row + 1] >> 15) & 1]);
                }
            });
            result
        };
        assert_eq!(read(&mut grid), Some([1, 0]));
        grid.refresh(&world, eye + Vec3::Z);
        assert_eq!(read(&mut grid), None);
        for (id, expected) in [
            (block::STONE, [0, 1]),
            (block::STONE_SLAB, [0, 0]),
            (block::AIR, [1, 0]),
            (block::GLASS, [0, 0]),
            (block::STONE, [0, 1]),
        ] {
            world.set_block([-1, 6, 0], id).unwrap();
            grid.refresh(&world, eye);
            assert!(!grid.dirty);
            assert_eq!(read(&mut grid), Some(expected));
        }
        world.unload_outside(center, 0);
        grid.refresh(&world, eye);
        assert!(!grid.dirty);
        assert_eq!(read(&mut grid), Some([1, 0]));
    }

    #[test]
    fn neighbour_masks_track_negative_coordinates_edits_and_unload() {
        let mut world = World::open_temporary(
            TerrainConfig::from_seed(42).with_height(512),
            MapKind::Superflat,
        )
        .unwrap();
        world.stream(
            ChunkPos::new(-1, 0),
            0,
            0,
            16,
            16,
            Instant::now() + Duration::from_secs(10),
        );
        let mut cache = Occlusion::default();
        let origin = IVec3::splat(-48);
        let first = ChunkPos::new(-3, -3);
        let row = |cache: &Occlusion, x: usize| {
            cache.neighbourhoods(first)[(3 * GRID as usize + x) * ROWS + 56]
        };
        for id in [block::STONE, block::STONE_SLAB, block::BLUE_STAINED_GLASS] {
            world.set_block([-1, 8, 0], id).unwrap();
            cache.refresh(&world, origin);
            assert_eq!(row(&cache, 3), [1 << 15, 1 << 16]);
            assert_eq!(row(&cache, 4), [0, 0]);
        }
        world.set_block([-1, 8, 0], block::AIR).unwrap();
        cache.refresh(&world, origin);
        assert_eq!(row(&cache, 3), [0, 0]);
        world.set_block([-1, 8, 0], block::STONE).unwrap();
        cache.refresh(&world, origin);
        world.unload_outside(ChunkPos::new(20, 20), 16);
        cache.refresh(&world, origin);
        assert_eq!(row(&cache, 3), [0, 0]);
    }
}
