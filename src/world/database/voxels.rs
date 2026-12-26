use super::{Definition, Header, Result};
use crate::world::{
    block::{self, BlockId, StateId},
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
        Ok(self.state(p)?.block())
    }
    pub(super) fn state(&self, p: [i32; 3]) -> Result<StateId> {
        let (sy, local) = self.local(p)?;
        Ok(match self.cubes.get(&sy) {
            Some(c) => c.state(SIDE, local)?,
            None => StateId::AIR,
        })
    }
    pub(super) fn set(&mut self, p: [i32; 3], id: BlockId) -> Result<bool> {
        self.set_state(p, StateId::default_for(id).ok_or("未知方块")?)
    }
    pub(super) fn set_state(&mut self, p: [i32; 3], id: StateId) -> Result<bool> {
        let (sy, [x, y, z]) = self.local(p)?;
        let previous = self.state(p)?;
        if previous == id {
            return Ok(false);
        }
        let cube = self
            .cubes
            .entry(sy)
            .or_insert(CubeBlocks::Uniform(StateId::AIR));
        if let CubeBlocks::Uniform(old) = cube {
            *cube = CubeBlocks::Dense(vec![*old; SIDE.pow(3)].into_boxed_slice());
        }
        if let CubeBlocks::Dense(data) = cube {
            data[(y * SIDE + z) * SIDE + x] = id;
        }
        self.dirty.insert(sy);
        // Removing support and its floor attachment is one edit, even across a section boundary.
        if previous.resolve().model.supports_attachment()
            && !id.resolve().model.supports_attachment()
            && (p[1] + 1) < (self.layers * SIDE) as i32
        {
            let above = [p[0], p[1] + 1, p[2]];
            if self.state(above)?.resolve().model.support_offset == Some([0, -1, 0]) {
                self.set(above, block::AIR)?;
            }
        }
        Ok(true)
    }
}

impl Voxels {
    // Bare spans preserve exact block IDs. A one-cell grass tag retains ground
    // queries without implicitly turning the four blocks underneath into dirt.
    pub(super) fn surface(
        &self,
        edited: Option<(&Chunk, &BTreeSet<(usize, usize)>)>,
    ) -> Result<crate::world::SurfaceChunk> {
        use crate::world::surface::{SolidSpan, Surface, SurfaceChunk};
        let mut surface = SurfaceChunk::new();
        let mut spans = Vec::<SolidSpan>::new();
        let mut plants = Vec::new();
        if let Some((old, columns)) = edited {
            plants.extend(
                old.surface()
                    .plants()
                    .unwrap_or_default()
                    .iter()
                    .copied()
                    .filter(|p| !columns.contains(&(p.x as usize, p.z as usize))),
            );
        }
        for z in 0..SIDE {
            for x in 0..SIDE {
                if let Some((old, columns)) = edited
                    && !columns.contains(&(x, z))
                {
                    surface.push_column(old.surface().column(x, z));
                    continue;
                }
                spans.clear();
                for (&sy, cube) in &self.cubes {
                    for ly in 0..SIDE {
                        let id = cube.get(SIDE, [x, ly, z])?;
                        if id == block::AIR {
                            continue;
                        }
                        let y = (sy * SIDE + ly) as u16;
                        if block::is_plant(id) {
                            plants.push(crate::world::surface::PlantVoxel {
                                x: x as u8,
                                z: z as u8,
                                y,
                                id,
                            });
                            continue;
                        }
                        if let Some(last) = spans.last_mut()
                            && last.end == y
                            && last.base == id
                            && last.surface == Surface::Bare
                        {
                            last.end += 1;
                            continue;
                        }
                        // Only exposed grass should act as a ground surface.
                        if let Some(last) = spans.last_mut()
                            && last.end == y
                        {
                            last.surface = Surface::Bare;
                        }
                        let tag = match id {
                            block::GRASS => Surface::Grass,
                            block::DRY_GRASS => Surface::DryGrass,
                            block::PRAIRIE_GRASS => Surface::PrairieGrass,
                            _ => Surface::Bare,
                        };
                        spans.push(SolidSpan {
                            start: y,
                            end: y + 1,
                            base: id,
                            surface: tag,
                        });
                    }
                }
                surface.push_column(&spans);
            }
        }
        surface.set_plants(plants);
        Ok(surface)
    }

    pub(super) fn into_chunk(
        self,
        edited: Option<(&Chunk, &BTreeSet<(usize, usize)>)>,
    ) -> Result<Chunk> {
        let surface = self.surface(edited)?;
        let mut sections = crate::world::chunk::SectionColumn::new(SIDE, self.layers)?;
        for sy in 0..self.layers {
            sections.set_known(sy, false)?;
        }
        for (sy, mut cube) in self.cubes {
            if self.dirty.contains(&sy)
                && let CubeBlocks::Dense(data) = &cube
                && data.iter().all(|&id| id == data[0])
            {
                cube = CubeBlocks::Uniform(data[0]);
            }
            if !cube.is_air() {
                sections.set_known(sy, true)?;
                sections.materialize(sy, cube)?;
            }
        }
        Ok(Chunk::from_voxels(surface, sections))
    }
}
