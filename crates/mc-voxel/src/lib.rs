//! 稀疏体素段与精确方块状态。调用方给出段边长、层数和局部坐标。
//! 未知和非空未物化都不能证明某格是空气；只有已知空层可以省去整段数据。

use mc_content::block::{BlockId, StateId};

pub mod light;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChunkError {
    InvalidSide(usize),
    InvalidLayer { layer: usize, layers: usize },
    InvalidMaskWidth(usize),
    InvalidDenseLength { expected: usize, actual: usize },
    UnknownLayer(usize),
    EmptyLayer(usize),
    UnmaterializedLayer(usize),
    BlockMismatch { expected: BlockId, actual: BlockId },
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
            Self::UnknownLayer(layer) => write!(f, "层 {layer} 未知，需要先确认占用状态"),
            Self::EmptyLayer(layer) => write!(f, "层 {layer} 是已知空层，不应分配立方块"),
            Self::UnmaterializedLayer(layer) => write!(f, "层 {layer} 尚未物化"),
            Self::BlockMismatch { expected, actual } => {
                write!(
                    f,
                    "状态变体不能更换方块类型：原为 {expected}，新为 {actual}"
                )
            }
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

    #[inline]
    fn word_index(layer: usize) -> usize {
        layer / 64
    }

    #[inline]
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
        if tail != 0
            && let Some(last) = self.words.last_mut()
        {
            *last &= (1u64 << tail) - 1;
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
        let cube = Self::Dense(blocks);
        cube.validate(side)?;
        Ok(cube)
    }

    pub fn from_fn(
        side: usize,
        mut sample: impl FnMut([usize; 3]) -> BlockId,
    ) -> Result<Self, ChunkError> {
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

    #[inline]
    pub fn validate(&self, side: usize) -> Result<(), ChunkError> {
        let expected = cube_volume(side)?;
        if let Self::Dense(blocks) = self
            && blocks.len() != expected
        {
            return Err(ChunkError::InvalidDenseLength {
                expected,
                actual: blocks.len(),
            });
        }
        Ok(())
    }

    #[inline]
    pub fn get(&self, side: usize, local: [usize; 3]) -> Result<BlockId, ChunkError> {
        self.state(side, local).map(StateId::block)
    }

    #[inline]
    pub fn state(&self, side: usize, local: [usize; 3]) -> Result<StateId, ChunkError> {
        self.validate(side)?;
        Ok(self.state_at(local_index(side, local)?))
    }

    #[inline]
    fn state_at(&self, index: usize) -> StateId {
        match self {
            Self::Uniform(state) => *state,
            Self::Dense(blocks) => blocks[index],
        }
    }

    /// 返回精确状态是否改变。同值写入不展开均匀段。
    #[inline]
    pub fn set_state(
        &mut self,
        side: usize,
        local: [usize; 3],
        state: StateId,
    ) -> Result<bool, ChunkError> {
        self.validate(side)?;
        let index = local_index(side, local)?;
        match self {
            Self::Uniform(old) => {
                if *old == state {
                    return Ok(false);
                }
                let mut blocks = vec![*old; cube_volume(side)?].into_boxed_slice();
                blocks[index] = state;
                *self = Self::Dense(blocks);
                Ok(true)
            }
            Self::Dense(blocks) => Ok(std::mem::replace(&mut blocks[index], state) != state),
        }
    }

    /// 只在一批写入结束后扫描，避免每写一格就检查整段。
    pub fn compact(&mut self) {
        if let Self::Dense(blocks) = self
            && let Some(&first) = blocks.first()
            && blocks.iter().all(|&state| state == first)
        {
            *self = Self::Uniform(first);
        }
    }

    pub fn byte_size(&self) -> usize {
        match self {
            Self::Uniform(_) => 0,
            Self::Dense(blocks) => blocks.len() * std::mem::size_of::<StateId>(),
        }
    }

    pub fn is_air(&self) -> bool {
        match self {
            Self::Uniform(state) => *state == StateId::AIR,
            Self::Dense(blocks) => blocks.iter().all(|&state| state == StateId::AIR),
        }
    }
}

#[inline]
fn cube_volume(side: usize) -> Result<usize, ChunkError> {
    if side == 0 {
        return Err(ChunkError::InvalidSide(side));
    }
    side.checked_mul(side)
        .and_then(|area| area.checked_mul(side))
        .ok_or(ChunkError::InvalidSide(side))
}

// 调用前已通过 cube_volume 校验边长。段内顺序与逐层遍历一致，X 最快。
#[inline]
fn local_index(side: usize, [x, y, z]: [usize; 3]) -> Result<usize, ChunkError> {
    if x >= side || y >= side || z >= side {
        return Err(ChunkError::IndexOutOfRange);
    }
    Ok((y * side + z) * side + x)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LayerState {
    Unknown,
    Empty,
    Occupied,
    Materialized,
}

/// 一个水平列的垂直区段索引。`materialized ⊆ occupied ⊆ known` 由方法维护。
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

    /// 只查询本列能确定的值，不推断缺失的格子。
    #[inline]
    pub fn get(&self, layer: usize, local: [usize; 3]) -> Option<BlockId> {
        self.voxel_state(layer, local).map(StateId::block)
    }

    /// 未知、非空未物化或越界返回 `None`。已知空层无需分配就能返回空气。
    #[inline]
    pub fn voxel_state(&self, layer: usize, local: [usize; 3]) -> Option<StateId> {
        let offset = local_index(self.side, local).ok()?;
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
        // materialize 已按列边长校验整段，热路径不必逐格再验长度。
        Some(self.cubes[index].state_at(offset))
    }

    /// 仅修改已物化格的同类变体，不改变列的占用关系。
    pub fn set_variant(
        &mut self,
        layer: usize,
        local: [usize; 3],
        state: StateId,
    ) -> Result<bool, ChunkError> {
        match self.state(layer)? {
            LayerState::Unknown => return Err(ChunkError::UnknownLayer(layer)),
            LayerState::Empty => return Err(ChunkError::EmptyLayer(layer)),
            LayerState::Occupied => return Err(ChunkError::UnmaterializedLayer(layer)),
            LayerState::Materialized => {}
        }
        let index = self.materialized.count_below(layer);
        let cube = &mut self.cubes[index];
        let expected = cube.get(self.side, local)?;
        if expected != state.block() {
            return Err(ChunkError::BlockMismatch {
                expected,
                actual: state.block(),
            });
        }
        cube.set_state(self.side, local, state)
    }

    pub fn materialize(&mut self, layer: usize, cube: CubeBlocks) -> Result<(), ChunkError> {
        self.check_layer(layer)?;
        if !self.known.get(layer)? {
            return Err(ChunkError::UnknownLayer(layer));
        }
        if !self.occupied.get(layer)? {
            return Err(ChunkError::EmptyLayer(layer));
        }
        cube.validate(self.side)?;
        if cube.is_air() {
            return Err(ChunkError::EmptyLayer(layer));
        }
        let index = self.materialized.count_below(layer);
        if self.materialized.get(layer)? {
            self.cubes[index] = cube;
        } else {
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

#[cfg(test)]
mod tests;
