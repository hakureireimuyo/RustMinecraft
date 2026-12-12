//! 逐列保存有序、不相交的实心区间；区间之间是洞穴或空岛下方的空气。
//! 近景从这些区间填充方块，远景直接合并区间，不扫描整列体素。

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

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum ColumnStep {
    Exact = 1,
    Two = 2,
    Four = 4,
    Eight = 8,
}

impl ColumnStep {
    pub(crate) fn step(self) -> u8 {
        self as u8
    }

    pub(crate) fn from_step(step: u8) -> Option<Self> {
        match step {
            1 => Some(Self::Exact),
            2 => Some(Self::Two),
            4 => Some(Self::Four),
            8 => Some(Self::Eight),
            _ => None,
        }
    }

    /// 只接受 1、2、4、8，避免写出无法复现的世界文件。
    pub(crate) fn named(name: &str) -> Option<Self> {
        name.parse::<u8>().ok().and_then(Self::from_step)
    }
}

pub struct SurfaceChunk {
    pub(super) step: ColumnStep,
    offsets: Vec<u32>,
    spans: Vec<SolidSpan>,
    max_y: usize,
}

impl SurfaceChunk {
    pub(super) fn new() -> Self {
        Self::at_step(ColumnStep::Exact)
    }

    pub(super) fn at_step(step: ColumnStep) -> Self {
        let columns = (CHUNK_SIZE_X / step as usize) * (CHUNK_SIZE_Z / step as usize);
        let mut offsets = Vec::with_capacity(columns + 1);
        offsets.push(0);
        Self {
            step,
            offsets,
            spans: Vec::with_capacity(columns),
            max_y: 0,
        }
    }

    /// 按 z、x 的顺序追加列；整区块的累计区间数可能超过 65535。
    pub(super) fn push_column(&mut self, spans: &[SolidSpan]) {
        self.spans.extend_from_slice(spans);
        self.offsets.push(self.spans.len() as u32);
        if let Some(top) = spans.last() {
            self.max_y = self.max_y.max(top.end as usize);
        }
    }

    #[inline]
    pub(super) fn column(&self, x: usize, z: usize) -> &[SolidSpan] {
        let step = self.step as usize;
        let i = (z / step) * (CHUNK_SIZE_X / step) + x / step;
        &self.spans[self.offsets[i] as usize..self.offsets[i + 1] as usize]
    }

    /// 遍历实际的采样列（步长 > 1 时每列代表 `step × step` 个方块）。
    ///
    /// 返回 `(局部 x, 局部 z, 列宽, 该列的实心区间)`，坐标都是区块内起点。
    pub(super) fn sampled_columns(
        &self,
    ) -> impl Iterator<Item = (usize, usize, usize, &[SolidSpan])> + '_ {
        let width = self.step as usize;
        let columns = CHUNK_SIZE_X / width;
        (0..columns).flat_map(move |z| {
            (0..columns).map(move |x| {
                let i = z * columns + x;
                let spans = &self.spans[self.offsets[i] as usize..self.offsets[i + 1] as usize];
                (x * width, z * width, width, spans)
            })
        })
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
        self.offsets.capacity() * size_of::<u32>() + self.spans.capacity() * size_of::<SolidSpan>()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alternating_layers_do_not_wrap_the_last_column_offset() {
        let spans: Vec<_> = (1..512).step_by(2).map(|y| SolidSpan {
            start: y, end: y + 1, base: block::STONE, grassy: false,
        }).collect();
        let mut surface = SurfaceChunk::new();
        for _ in 0..CHUNK_SIZE_X * CHUNK_SIZE_Z { surface.push_column(&spans); }
        assert_eq!(surface.column(15, 15), spans);
        assert_eq!(surface.get(15, 511, 15), block::STONE);
    }
}
