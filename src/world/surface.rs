//! 逐列保存有序、不相交的实心区间；区间之间是洞穴或空岛下方的空气。
//! 近景从这些区间填充方块，远景直接合并区间，不扫描 256 层体素。

use std::mem::size_of;

use crate::world::block::{self, BlockId};
use crate::world::coords::{CHUNK_SIZE_X, CHUNK_SIZE_Z};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct SolidSpan {
    pub start: u16,
    pub end: u16,
    pub base: BlockId,
    pub grassy: bool,
}

impl SolidSpan {
    pub fn material(self, y: u16) -> BlockId {
        if self.grassy && y + 1 == self.end {
            block::GRASS
        } else if self.grassy && y + 4 >= self.end {
            block::DIRT
        } else {
            self.base
        }
    }
}

pub struct SurfaceChunk {
    offsets: Vec<u16>,
    spans: Vec<SolidSpan>,
    max_y: usize,
}

impl SurfaceChunk {
    pub(super) fn new() -> Self {
        let columns = CHUNK_SIZE_X * CHUNK_SIZE_Z;
        let mut offsets = Vec::with_capacity(columns + 1);
        offsets.push(0);
        Self {
            offsets,
            spans: Vec::with_capacity(columns),
            max_y: 0,
        }
    }

    /// 按 z、x 的顺序追加列；最多 256 × 128 个区间，偏移可用 u16 保存。
    pub(super) fn push_column(&mut self, spans: &[SolidSpan]) {
        self.spans.extend_from_slice(spans);
        self.offsets.push(self.spans.len() as u16);
        if let Some(top) = spans.last() {
            self.max_y = self.max_y.max(top.end as usize);
        }
    }

    #[inline]
    pub(super) fn column(&self, x: usize, z: usize) -> &[SolidSpan] {
        let i = z * CHUNK_SIZE_X + x;
        &self.spans[self.offsets[i] as usize..self.offsets[i + 1] as usize]
    }

    pub fn get(&self, x: usize, y: usize, z: usize) -> BlockId {
        self.column(x, z)
            .iter()
            .find(|span| (span.start as usize..span.end as usize).contains(&y))
            .map_or(block::AIR, |span| span.material(y as u16))
    }

    pub fn max_y(&self) -> usize {
        self.max_y
    }

    pub fn byte_size(&self) -> usize {
        self.offsets.capacity() * size_of::<u16>() + self.spans.capacity() * size_of::<SolidSpan>()
    }
}
