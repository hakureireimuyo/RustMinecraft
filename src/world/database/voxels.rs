use super::{Definition, Header, Result};
use crate::world::{
    block::{self, BlockId},
    chunk::{Chunk, CubeBlocks},
    coords::{ChunkPos, VOXEL_SECTION_SIZE as SIDE},
};
use std::collections::{BTreeMap, BTreeSet};

impl Definition {
    pub(super) fn layers(&self) -> usize {
        match self {
            Self::Terrain { height, .. } | Self::Scene { height, .. } => {
                usize::from(*height) / SIDE
            }
        }
    }
}

#[derive(Clone)]
pub(super) struct Voxels {
    pub(super) pos: ChunkPos,
    pub(super) origin: ([u8; 16], i64),
    pub(super) revision: Option<i64>,
    pub(super) cubes: BTreeMap<usize, CubeBlocks>,
    pub(super) dirty: BTreeSet<usize>,
    layers: usize,
}
impl Voxels {
    pub(super) fn empty(h: &Header, pos: ChunkPos) -> Result<Self> {
        pos.checked_origin().ok_or("区块坐标越界")?;
        Ok(Self {
            pos,
            origin: (h.id, h.epoch),
            revision: None,
            cubes: BTreeMap::new(),
            dirty: BTreeSet::new(),
            layers: h.definition.layers(),
        })
    }
    pub(super) fn generated(h: &Header, pos: ChunkPos, chunk: &Chunk) -> Result<Self> {
        let mut result = Self::empty(h, pos)?;
        let col = chunk.sections();
        if col.layers() != result.layers
            || col.known_count() != result.layers
            || col.materialized_count() != col.occupied_count()
        {
            return Err("完整区块尚未就绪或高度不匹配".into());
        }
        for y in 0..result.layers {
            if let Some(cube) = col.cube(y) {
                result.cubes.insert(y, cube.clone());
                result.dirty.insert(y);
            }
        }
        Ok(result)
    }
    fn local(&self, [x, y, z]: [i32; 3]) -> Result<(usize, [usize; 3])> {
        let y = usize::try_from(y)?;
        if ChunkPos::from_block(x, z) != self.pos || y / SIDE >= self.layers {
            return Err("体素坐标越界".into());
        }
        Ok((
            y / SIDE,
            [ChunkPos::local_x(x), y % SIDE, ChunkPos::local_z(z)],
        ))
    }
    pub(super) fn get(&self, p: [i32; 3]) -> Result<BlockId> {
        let (sy, local) = self.local(p)?;
        Ok(match self.cubes.get(&sy) {
            Some(c) => c.get(SIDE, local)?,
            None => block::AIR,
        })
    }
    pub(super) fn set(&mut self, p: [i32; 3], id: BlockId) -> Result<bool> {
        if block::id_named(block::info(id).name) != Some(id) {
            return Err("未知方块".into());
        }
        let (sy, [x, y, z]) = self.local(p)?;
        if self.get(p)? == id {
            return Ok(false);
        }
        let cube = self
            .cubes
            .entry(sy)
            .or_insert(CubeBlocks::Uniform(block::AIR));
        if let CubeBlocks::Uniform(old) = cube {
            *cube = CubeBlocks::Dense(vec![*old; SIDE.pow(3)].into_boxed_slice());
        }
        if let CubeBlocks::Dense(data) = cube {
            data[(y * SIDE + z) * SIDE + x] = id;
        }
        self.dirty.insert(sy);
        Ok(true)
    }
}
