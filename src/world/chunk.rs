//! 完整区块：按 y、z、x 存放体素，用于近景遮挡与 AO。

use crate::world::block::{self, BlockId};
use crate::world::coords::{GENERATION_PAGE_X, WORLD_HEIGHT, GENERATION_PAGE_Z};
use crate::world::surface::SurfaceChunk;

pub struct Chunk {
    blocks: Vec<BlockId>,
    surface: SurfaceChunk,
}

impl Chunk {
    pub(super) fn from_surface(surface: SurfaceChunk) -> Self {
        let mut blocks = vec![block::AIR; GENERATION_PAGE_X * WORLD_HEIGHT * GENERATION_PAGE_Z];
        for z in 0..GENERATION_PAGE_Z {
            for x in 0..GENERATION_PAGE_X {
                for &span in surface.column(x, z) {
                    for y in span.start..span.end {
                        blocks[Self::index(x, y as usize, z)] = span.material(y);
                    }
                }
            }
        }
        Self { blocks, surface }
    }

    #[inline]
    fn index(x: usize, y: usize, z: usize) -> usize {
        (y * GENERATION_PAGE_Z + z) * GENERATION_PAGE_X + x
    }

    #[inline]
    pub fn get(&self, x: usize, y: usize, z: usize) -> BlockId {
        self.blocks[Self::index(x, y, z)]
    }

    pub(super) fn surface(&self) -> &SurfaceChunk {
        &self.surface
    }

    pub fn max_y(&self) -> usize {
        self.surface.max_y()
    }

    pub fn byte_size(&self) -> usize {
        self.blocks.capacity() * std::mem::size_of::<BlockId>() + self.surface.byte_size()
    }
}
