//! 完整区块：命名世界以体素段存档，精确列供网格和地表查询共享。
//!
//! `Uniform(StateId)` 不分配堆内存，空层只记录在已知/非空位图里；
//! `Dense(Box<[StateId]>)` 只用于真正需要物化的非均匀区段。

use crate::units::VOXEL_SECTION_HEIGHT;
use crate::world::block::{self, BlockId, StateId};
use crate::world::coords::{GENERATION_PAGE_X, GENERATION_PAGE_Z};
use crate::world::surface::SurfaceChunk;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChunkError {
    InvalidSide(usize),
    InvalidLayer { layer: usize, layers: usize },
    InvalidMaskWidth(usize),
    InvalidDenseLength { expected: usize, actual: usize },
    UnknownLayer(usize),
    EmptyLayer(usize),
    IndexOutOfRange,
}

impl std::fmt::Display for ChunkError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidSide(side) => write!(f, "非法立方块边长: {side}"),
            Self::InvalidLayer { layer, layers } => {
                write!(f, "层号 {layer} 超出范围（共 {layers} 层）")
            }
            Self::InvalidMaskWidth(bits) => write!(f, "非法位图宽度: {bits}"),
            Self::InvalidDenseLength { expected, actual } => {
                write!(f, "稠密立方块长度应为 {expected}，实际 {actual}")
            }
            Self::UnknownLayer(layer) => write!(f, "层 {layer} 未知，需要先精化精确页"),
            Self::EmptyLayer(layer) => write!(f, "层 {layer} 是已知空层，不应分配立方块"),
            Self::IndexOutOfRange => write!(f, "立方块局部坐标越界"),
        }
    }
}

impl std::error::Error for ChunkError {}

/// 固定宽度位图；位序为低位在前，低位 `count_ones` 用来定位紧凑数组下标。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BitMask {
    bits: usize,
    words: Vec<u64>,
}

impl BitMask {
    pub fn new(bits: usize) -> Result<Self, ChunkError> {
        if bits == 0 {
            return Err(ChunkError::InvalidMaskWidth(bits));
        }
        Ok(Self {
            bits,
            words: vec![0; bits.div_ceil(64)],
        })
    }

    pub fn bits(&self) -> usize {
        self.bits
    }

    fn word_index(layer: usize) -> usize {
        layer / 64
    }

    fn bit_index(layer: usize) -> u32 {
        (layer % 64) as u32
    }

    fn check(&self, layer: usize) -> Result<(), ChunkError> {
        if layer >= self.bits {
            Err(ChunkError::InvalidLayer {
                layer,
                layers: self.bits,
            })
        } else {
            Ok(())
        }
    }

    #[inline]
    pub fn get(&self, layer: usize) -> Result<bool, ChunkError> {
        if layer >= self.bits {
            return Err(ChunkError::InvalidLayer {
                layer,
                layers: self.bits,
            });
        }
        Ok((self.words[Self::word_index(layer)] >> Self::bit_index(layer)) & 1 != 0)
    }

    pub fn set(&mut self, layer: usize) -> Result<(), ChunkError> {
        self.check(layer)?;
        self.words[Self::word_index(layer)] |= 1u64 << Self::bit_index(layer);
        Ok(())
    }

    pub fn clear(&mut self, layer: usize) -> Result<(), ChunkError> {
        self.check(layer)?;
        self.words[Self::word_index(layer)] &= !(1u64 << Self::bit_index(layer));
        Ok(())
    }

    pub fn is_empty(&self) -> bool {
        self.words.iter().all(|&word| word == 0)
    }

    pub fn count_ones(&self) -> usize {
        self.words
            .iter()
            .map(|word| word.count_ones() as usize)
            .sum()
    }

    /// 统计严格低于 `layer` 的置位数；跨字时对低字完整计数，只掩码当前字。
    #[inline]
    pub fn count_below(&self, layer: usize) -> usize {
        let layer = layer.min(self.bits);
        let word = Self::word_index(layer);
        let mut count = 0usize;
        for &value in &self.words[..word] {
            count += value.count_ones() as usize;
        }
        let bit = Self::bit_index(layer);
        if bit > 0 && word < self.words.len() {
            count += (self.words[word] & ((1u64 << bit) - 1)).count_ones() as usize;
        }
        count
    }

    pub fn fill_all(&mut self) {
        self.words.fill(u64::MAX);
        let tail = self.bits % 64;
        if tail != 0 {
            if let Some(last) = self.words.last_mut() {
                *last &= (1u64 << tail) - 1;
            }
        }
    }
}

/// 一个立方块区段：均匀块不分配内存，稠密块长度必须等于边长³。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CubeBlocks {
    Uniform(StateId),
    Dense(Box<[StateId]>),
}

impl CubeBlocks {
    pub fn uniform(block: BlockId) -> Self {
        Self::Uniform(StateId::default_for(block).expect("registered block"))
    }

    pub fn dense(side: usize, blocks: Box<[StateId]>) -> Result<Self, ChunkError> {
        let expected = cube_volume(side)?;
        if blocks.len() != expected {
            return Err(ChunkError::InvalidDenseLength {
                expected,
                actual: blocks.len(),
            });
        }
        Ok(Self::Dense(blocks))
    }

    pub fn from_fn(side: usize, mut sample: impl FnMut([usize; 3]) -> BlockId) -> Result<Self, ChunkError> {
        let volume = cube_volume(side)?;
        let first = StateId::default_for(sample([0, 0, 0])).expect("registered block");
        let mut blocks = Vec::with_capacity(volume);
        blocks.push(first);
        let mut uniform = true;
        for y in 0..side {
            for z in 0..side {
                for x in 0..side {
                    if (x, y, z) == (0, 0, 0) {
                        continue;
                    }
                    let id = StateId::default_for(sample([x, y, z])).expect("registered block");
                    uniform &= id == first;
                    blocks.push(id);
                }
            }
        }
        if uniform {
            Ok(Self::Uniform(first))
        } else {
            Ok(Self::Dense(blocks.into_boxed_slice()))
        }
    }

    pub fn validate(&self, side: usize) -> Result<(), ChunkError> {
        let expected = cube_volume(side)?;
        if let Self::Dense(blocks) = self {
            if blocks.len() != expected {
                return Err(ChunkError::InvalidDenseLength {
                    expected,
                    actual: blocks.len(),
                });
            }
        }
        Ok(())
    }

    #[inline]
    pub fn get(&self, side: usize, local: [usize; 3]) -> Result<BlockId, ChunkError> {
        self.state(side, local).map(StateId::block)
    }

    pub fn state(&self, side: usize, local: [usize; 3]) -> Result<StateId, ChunkError> {
        if local[0] >= side || local[1] >= side || local[2] >= side {
            return Err(ChunkError::IndexOutOfRange);
        }
        match self {
            Self::Uniform(block) => Ok(*block),
            Self::Dense(blocks) => {
                let index = (local[1] * side + local[2]) * side + local[0];
                blocks.get(index).copied().ok_or(ChunkError::InvalidDenseLength {
                    expected: cube_volume(side)?,
                    actual: blocks.len(),
                })
            }
        }
    }

    pub fn byte_size(&self) -> usize {
        match self {
            Self::Uniform(_) => 0,
            Self::Dense(blocks) => blocks.len() * std::mem::size_of::<StateId>(),
        }
    }

    pub fn is_air(&self) -> bool {
        matches!(self, Self::Uniform(StateId::AIR))
    }
}

fn cube_volume(side: usize) -> Result<usize, ChunkError> {
    if side == 0 {
        return Err(ChunkError::InvalidSide(side));
    }
    side.checked_mul(side)
        .and_then(|area| area.checked_mul(side))
        .ok_or(ChunkError::InvalidSide(side))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LayerState {
    Unknown,
    Empty,
    Occupied,
    Materialized,
}

/// 一个水平列的垂直区段索引。`occupied ⊆ known` 由方法维护。
#[derive(Clone, Debug)]
pub struct SectionColumn {
    side: usize,
    known: BitMask,
    occupied: BitMask,
    materialized: BitMask,
    /// 仅保存已物化层，按层号升序排列。
    cubes: Vec<CubeBlocks>,
}

impl SectionColumn {
    pub fn new(side: usize, layers: usize) -> Result<Self, ChunkError> {
        cube_volume(side)?;
        Ok(Self {
            side,
            known: BitMask::new(layers)?,
            occupied: BitMask::new(layers)?,
            materialized: BitMask::new(layers)?,
            cubes: Vec::new(),
        })
    }

    pub fn side(&self) -> usize {
        self.side
    }

    pub fn layers(&self) -> usize {
        self.known.bits()
    }

    fn check_layer(&self, layer: usize) -> Result<(), ChunkError> {
        if layer >= self.layers() {
            Err(ChunkError::InvalidLayer {
                layer,
                layers: self.layers(),
            })
        } else {
            Ok(())
        }
    }

    /// 标记某一层已获得精确页信息；`occupied` 为假时同时清除非空与物化状态。
    pub fn set_known(&mut self, layer: usize, occupied: bool) -> Result<(), ChunkError> {
        self.check_layer(layer)?;
        self.known.set(layer)?;
        if occupied {
            self.occupied.set(layer)?;
        } else {
            self.occupied.clear(layer)?;
            self.remove_materialized(layer)?;
        }
        Ok(())
    }

    pub fn clear_known(&mut self, layer: usize) -> Result<(), ChunkError> {
        self.check_layer(layer)?;
        self.known.clear(layer)?;
        self.occupied.clear(layer)?;
        self.remove_materialized(layer)?;
        Ok(())
    }

    fn remove_materialized(&mut self, layer: usize) -> Result<(), ChunkError> {
        if !self.materialized.get(layer)? {
            return Ok(());
        }
        let index = self.materialized.count_below(layer);
        if index < self.cubes.len() {
            self.cubes.remove(index);
        }
        self.materialized.clear(layer)?;
        Ok(())
    }

    pub fn state(&self, layer: usize) -> Result<LayerState, ChunkError> {
        self.check_layer(layer)?;
        if !self.known.get(layer)? {
            Ok(LayerState::Unknown)
        } else if !self.occupied.get(layer)? {
            Ok(LayerState::Empty)
        } else if self.materialized.get(layer)? {
            Ok(LayerState::Materialized)
        } else {
            Ok(LayerState::Occupied)
        }
    }

    /// 查询已物化值；未知或非空未物化返回 `None`，由调用方回查精确列。
    #[inline]
    pub fn get(&self, layer: usize, local: [usize; 3]) -> Option<BlockId> {
        self.voxel_state(layer, local).map(StateId::block)
    }

    pub fn voxel_state(&self, layer: usize, local: [usize; 3]) -> Option<StateId> {
        let word = BitMask::word_index(layer);
        let bit = 1u64 << BitMask::bit_index(layer);
        if word >= self.known.words.len() || self.known.words[word] & bit == 0 {
            return None;
        }
        if self.occupied.words[word] & bit == 0 {
            return Some(StateId::AIR);
        }
        if self.materialized.words[word] & bit == 0 {
            return None;
        }
        let index = self.materialized.count_below(layer);
        let cube = self.cubes.get(index)?;
        cube.state(self.side, local).ok()
    }

    pub fn materialize(&mut self, layer: usize, cube: CubeBlocks) -> Result<(), ChunkError> {
        self.check_layer(layer)?;
        if !self.known.get(layer)? {
            return Err(ChunkError::UnknownLayer(layer));
        }
        if !self.occupied.get(layer)? {
            return Err(ChunkError::EmptyLayer(layer));
        }
        if cube.is_air() {
            return Err(ChunkError::EmptyLayer(layer));
        }
        cube.validate(self.side)?;
        if self.materialized.get(layer)? {
            let index = self.materialized.count_below(layer);
            self.cubes[index] = cube;
        } else {
            let index = self.materialized.count_below(layer);
            self.cubes.insert(index, cube);
            self.materialized.set(layer)?;
        }
        Ok(())
    }

    pub fn cube(&self, layer: usize) -> Option<&CubeBlocks> {
        if !self.materialized.get(layer).ok()? {
            return None;
        }
        let index = self.materialized.count_below(layer);
        self.cubes.get(index)
    }

    pub fn known_count(&self) -> usize {
        self.known.count_ones()
    }

    pub fn occupied_count(&self) -> usize {
        self.occupied.count_ones()
    }

    pub fn materialized_count(&self) -> usize {
        self.materialized.count_ones()
    }

    pub fn cube_bytes(&self) -> usize {
        self.cubes.iter().map(CubeBlocks::byte_size).sum()
    }

    pub fn byte_size(&self) -> usize {
        self.cube_bytes()
            + (self.known.words.len() + self.occupied.words.len() + self.materialized.words.len())
                * std::mem::size_of::<u64>()
    }
}

#[derive(Clone)]
pub struct Chunk {
    surface: std::sync::Arc<SurfaceChunk>,
    sections: SectionColumn,
    pub(super) entities: std::collections::BTreeMap<mc_simulation::Cell, mc_simulation::Furnace>,
}

impl Chunk {
    pub(super) fn from_voxels(surface: SurfaceChunk, sections: SectionColumn) -> Self {
        Self {
            surface: surface.into(),
            sections,
            entities: Default::default(),
        }
    }

    pub(super) fn from_surface(surface: SurfaceChunk, height: usize) -> Self {
        let layers = height.div_ceil(VOXEL_SECTION_HEIGHT);
        let mut sections = SectionColumn::new(GENERATION_PAGE_X, layers)
            .expect("世界高度必须是 16 的正倍数");
        for z in 0..GENERATION_PAGE_Z {
            for x in 0..GENERATION_PAGE_X {
                for &span in surface.column(x, z) {
                    let first = usize::from(span.start) / VOXEL_SECTION_HEIGHT;
                    let last = (usize::from(span.end) - 1) / VOXEL_SECTION_HEIGHT;
                    for layer in first..=last {
                        sections
                            .set_known(layer, true)
                            .expect("有效层号来自世界高度");
                    }
                }
            }
        }
        for plant in surface.plants().unwrap_or_default() {
            sections
                .set_known(usize::from(plant.y) / VOXEL_SECTION_HEIGHT, true)
                .expect("plant inside world bounds");
        }
        // 没有实心区间或植株的层是已知空层，不分配稠密存储。
        for layer in 0..layers {
            if sections.state(layer).expect("层号有效") == LayerState::Unknown {
                sections.set_known(layer, false).expect("层号有效");
            }
        }
        Self {
            surface: surface.into(),
            sections,
            entities: Default::default(),
        }
    }

    /// 近景工作集使用的完整区块：已知非空层立即物化，空层与均匀层仍不分配稠密数组。
    pub(crate) fn from_surface_ready(surface: SurfaceChunk, height: usize) -> Self {
        let mut chunk = Self::from_surface(surface, height);
        chunk
            .materialize_all_occupied()
            .expect("精确区块的所有已知非空层都可物化");
        chunk
    }

    /// Only used while constructing a fixed scene, before publishing the chunk.
    pub(super) fn apply_scene_state(&mut self, x: usize, y: usize, z: usize, state: StateId) {
        let side = self.sections.side();
        let layer = y / side;
        let index = self.sections.materialized.count_below(layer);
        let cube = &mut self.sections.cubes[index];
        if let CubeBlocks::Uniform(old) = cube {
            *cube = CubeBlocks::Dense(vec![*old; side.pow(3)].into_boxed_slice());
        }
        if let CubeBlocks::Dense(data) = cube {
            let offset = (y % side * side + z) * side + x;
            debug_assert_eq!(data[offset].block(), state.block());
            data[offset] = state;
        }
    }

    /// 把某一垂直区段物化为 `Uniform` 或 `Dense` 立方块；空层返回 `Ok(false)`。
    pub fn materialize_section(&mut self, layer: usize) -> Result<bool, ChunkError> {
        match self.sections.state(layer)? {
            LayerState::Empty => Ok(false),
            LayerState::Materialized => Ok(true),
            LayerState::Unknown => Err(ChunkError::UnknownLayer(layer)),
            LayerState::Occupied => {
                let side = self.sections.side();
                debug_assert_eq!(side, GENERATION_PAGE_X);
                let y0 = u16::try_from(layer * VOXEL_SECTION_HEIGHT)
                    .map_err(|_| ChunkError::InvalidLayer { layer, layers: self.sections.layers() })?;
                let y1 = y0.saturating_add(side as u16);
                let mut blocks = vec![StateId::AIR; side * side * side];
                for z in 0..GENERATION_PAGE_Z.min(side) {
                    for x in 0..GENERATION_PAGE_X.min(side) {
                        for (wy, id) in
                            SurfaceChunk::clipped_solid_runs(self.surface.column(x, z), y0, y1)
                        {
                            let local_y = usize::from(wy) - usize::from(y0);
                            blocks[(local_y * side + z) * side + x] =
                                StateId::default_for(id).expect("registered terrain block");
                        }
                    }
                }
                for plant in self.surface.plants().unwrap_or_default() {
                    if (y0..y1).contains(&plant.y) {
                        let i = (usize::from(plant.y - y0) * side + plant.z as usize) * side
                            + plant.x as usize;
                        debug_assert_eq!(blocks[i], StateId::AIR);
                        blocks[i] = StateId::default_for(plant.id).expect("registered plant");
                    }
                }
                let first = blocks[0];
                let cube = if blocks.iter().all(|&id| id == first) {
                    CubeBlocks::Uniform(first)
                } else {
                    CubeBlocks::Dense(blocks.into_boxed_slice())
                };
                self.sections.materialize(layer, cube)?;
                Ok(true)
            }
        }
    }

    /// 物化所有已知非空层，返回实际物化的层数。
    pub fn materialize_all_occupied(&mut self) -> Result<usize, ChunkError> {
        let mut built = 0;
        for layer in 0..self.sections.layers() {
            if self.sections.state(layer)? == LayerState::Occupied {
                self.materialize_section(layer)?;
                built += 1;
            }
        }
        Ok(built)
    }

    #[inline]
    pub fn get(&self, x: usize, y: usize, z: usize) -> BlockId {
        let layer = y / VOXEL_SECTION_HEIGHT;
        let local_y = y % VOXEL_SECTION_HEIGHT;
        if let Some(id) = self.sections.get(layer, [x, local_y, z]) {
            return id;
        }
        self.surface.get(x, y, z)
    }

    /// 邻接遮挡判定热路径：直接读取已物化层，避免重复校验和 `Result` 包装。
    #[inline]
    pub fn is_opaque(&self, x: usize, y: usize, z: usize) -> bool {
        let layer = y / VOXEL_SECTION_HEIGHT;
        let local_y = y % VOXEL_SECTION_HEIGHT;
        let word = layer / 64;
        let bit = 1u64 << (layer % 64);
        if word < self.sections.known.words.len() && self.sections.known.words[word] & bit != 0 {
            if self.sections.occupied.words[word] & bit == 0 {
                return false;
            }
            if self.sections.materialized.words[word] & bit != 0 {
                let index = self.sections.materialized.count_below(layer);
                if let Some(cube) = self.sections.cubes.get(index) {
                    let side = self.sections.side;
                    let id = match cube {
                        CubeBlocks::Uniform(block) => *block,
                        CubeBlocks::Dense(blocks) => {
                            blocks[(local_y * side + z) * side + x]
                        }
                    };
                    return block::info(id.block()).is_opaque;
                }
            }
        }
        block::info(self.surface.get(x, y, z)).is_opaque
    }

    pub fn sections(&self) -> &SectionColumn {
        &self.sections
    }

    pub(super) fn weak_surface(&self) -> std::sync::Weak<SurfaceChunk> {
        std::sync::Arc::downgrade(&self.surface)
    }

    pub(super) fn surface(&self) -> &SurfaceChunk {
        &self.surface
    }

    pub fn max_y(&self) -> usize {
        self.surface.max_y()
    }

    pub fn byte_size(&self) -> usize {
        self.sections.byte_size() + self.surface.byte_size()
    }
}

#[cfg(test)]
mod tests;
