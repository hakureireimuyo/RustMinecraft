//! 游戏区块把精确地表列、独立的体素段和方块实体装配在一起。

use crate::units::VOXEL_SECTION_HEIGHT;
use crate::world::block::{self, BlockId, StateId};
use crate::world::coords::{GENERATION_PAGE_X, GENERATION_PAGE_Z};
use crate::world::surface::SurfaceChunk;
use mc_voxel::{ChunkError, CubeBlocks, LayerState, SectionColumn};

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
        let mut sections =
            SectionColumn::new(GENERATION_PAGE_X, layers).expect("世界高度必须是 16 的正倍数");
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
        self.sections
            .set_variant(y / side, [x, y % side, z], state)
            .expect("场景变体必须对应已物化的同类方块");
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
                let y0 = u16::try_from(layer * VOXEL_SECTION_HEIGHT).map_err(|_| {
                    ChunkError::InvalidLayer {
                        layer,
                        layers: self.sections.layers(),
                    }
                })?;
                let y1 = y0.saturating_add(side as u16);
                let mut cube = CubeBlocks::Uniform(StateId::AIR);
                for z in 0..GENERATION_PAGE_Z.min(side) {
                    for x in 0..GENERATION_PAGE_X.min(side) {
                        for (wy, id) in
                            SurfaceChunk::clipped_solid_runs(self.surface.column(x, z), y0, y1)
                        {
                            let local_y = usize::from(wy) - usize::from(y0);
                            cube.set_state(
                                side,
                                [x, local_y, z],
                                StateId::default_for(id).expect("registered terrain block"),
                            )?;
                        }
                    }
                }
                for plant in self.surface.plants().unwrap_or_default() {
                    if (y0..y1).contains(&plant.y) {
                        let local = [
                            plant.x as usize,
                            usize::from(plant.y - y0),
                            plant.z as usize,
                        ];
                        debug_assert_eq!(cube.state(side, local)?, StateId::AIR);
                        cube.set_state(
                            side,
                            local,
                            StateId::default_for(plant.id).expect("registered plant"),
                        )?;
                    }
                }
                cube.compact();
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

    #[inline]
    pub fn is_opaque(&self, x: usize, y: usize, z: usize) -> bool {
        block::info(self.get(x, y, z)).is_opaque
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
