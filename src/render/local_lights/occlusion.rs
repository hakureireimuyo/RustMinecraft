use super::*;

// A nibble is air (0), bottom/top/both (1..3), or 3 + GlassTint (4..7).
// Eight vertical cells fit in one word. Keep each page contiguous for edits.
const HEIGHT: i32 = 8;
const WORDS: usize = (SIDE * SIDE * GRID * SIDE / HEIGHT) as usize;
pub(super) const BYTES: u64 = GRID as u64 * GRID as u64 * WORDS as u64 * 4;

#[derive(Default)]
pub(super) struct Occlusion {
    origin: Option<IVec3>,
    cursor: u64,
    pages: HashMap<ChunkPos, Vec<u32>>,
    dirty: u64,
}

impl Occlusion {
    pub(super) fn refresh(&mut self, world: &World, origin: IVec3) {
        let first = ChunkPos::from_block(origin.x, origin.z);
        let updates = world.published_since(&mut self.cursor);
        let mut pending = 0u64;
        if self.origin != Some(origin) || updates.is_none() {
            self.origin = Some(origin);
            self.pages.clear();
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
            let p = ChunkPos::new(first.x + index % GRID, first.z + index / GRID);
            let Some(slot @ ChunkSlot::Full(chunk)) = world.slot(p) else {
                self.pages.remove(&p);
                continue;
            };
            let words = self.pages.entry(p).or_insert_with(|| vec![0; WORDS]);
            words.fill(0);
            for z in 0..SIDE as usize {
                for x in 0..SIDE as usize {
                    let column = (z * SIDE as usize + x) * (GRID * SIDE / HEIGHT) as usize;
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
                        if model.geometry == block::Geometry::Cube {
                            // Repeat the material across all eight nibbles before clipping the run.
                            let run = code * 0x1111_1111;
                            for layer in from / HEIGHT..=(to - 1) / HEIGHT {
                                let lo = (from - layer * HEIGHT).max(0);
                                let hi = (to - layer * HEIGHT).min(HEIGHT);
                                words[column + layer as usize] |= run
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
                                words[column + (y / HEIGHT) as usize] |= mask << (4 * (y % HEIGHT));
                            }
                        }
                    }
                }
            }
        }
    }

    pub(super) fn upload(&mut self, queue: &wgpu::Queue, buffer: &wgpu::Buffer, offset: u64) {
        if self.dirty == 0 {
            return;
        }
        let origin = self.origin.unwrap();
        let first = ChunkPos::from_block(origin.x, origin.z);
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
