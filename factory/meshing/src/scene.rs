//! 固定地形和编辑轨迹的输入。只有地表与段列，编辑在采样计时之外完成。
use content::block::{self, BlockId, StateId};
use grid::coords::{ChunkPos, SectionPos, VOXEL_SECTION_SIZE as SIDE};
use mesh::MeshInput;
use std::collections::HashMap;
use terrain::{
    surface::{SolidSpan, Surface, SurfaceChunk},
    terrain::{Terrain, TerrainConfig},
};
use voxel::{CubeBlocks, SectionColumn};

pub const HEIGHT: usize = 2048;
pub type Cell = [i32; 3];

#[derive(Clone)]
struct Page {
    surface: SurfaceChunk,
    sections: SectionColumn,
}

impl Page {
    fn new(surface: SurfaceChunk) -> Self {
        let mut sections = SectionColumn::new(SIDE, HEIGHT / SIDE).unwrap();
        for layer in 0..sections.layers() {
            sections.set_known(layer, false).unwrap();
            if layer * SIDE >= surface.max_y() {
                continue;
            }
            let cube =
                CubeBlocks::from_fn(SIDE, |[x, y, z]| surface.get(x, layer * SIDE + y, z)).unwrap();
            if !cube.is_air() {
                sections.set_known(layer, true).unwrap();
                sections.materialize(layer, cube).unwrap();
            }
        }
        Self { surface, sections }
    }

    fn set(&mut self, [x, y, z]: Cell, id: BlockId) {
        let local = SectionPos::local(x, y, z);
        let layer = y as usize / SIDE;
        let mut cube = self
            .sections
            .cube(layer)
            .cloned()
            .unwrap_or(CubeBlocks::Uniform(StateId::AIR));
        let changed = cube
            .set_state(SIDE, local, StateId::default_for(id).unwrap())
            .unwrap();
        assert!(changed, "重复编辑 {x},{y},{z} -> {id}");
        cube.compact();
        let occupied = !cube.is_air();
        self.sections.set_known(layer, occupied).unwrap();
        if occupied {
            self.sections.materialize(layer, cube).unwrap();
        }
        // 仅替换编辑过的柱。按精确材质归并，避免重新应用天然地表的覆盖层规则。
        let [cx, _, cz] = local;
        let mut column: Vec<SolidSpan> = Vec::new();
        for y in 0..HEIGHT {
            let block = self.sections.get(y / SIDE, [cx, y % SIDE, cz]).unwrap();
            if block == block::AIR {
                continue;
            }
            let y = y as u16;
            if let Some(last) = column.last_mut()
                && last.end == y
                && last.base == block
            {
                last.end += 1;
            } else {
                column.push(SolidSpan {
                    start: y,
                    end: y + 1,
                    base: block,
                    surface: Surface::Bare,
                });
            }
        }
        let mut updated = SurfaceChunk::new();
        for z in 0..SIDE {
            for x in 0..SIDE {
                updated.push_column(if (x, z) == (cx, cz) {
                    &column
                } else {
                    self.surface.column(x, z)
                });
            }
        }
        self.surface = updated;
    }
}

#[derive(Clone)]
pub struct Scene {
    pages: HashMap<ChunkPos, Page>,
}

impl Scene {
    pub fn natural(seed: u32) -> Self {
        let terrain = Terrain::new(TerrainConfig::from_seed(seed).with_height(HEIGHT));
        // 两行两列聚簇，四周各补一页供快照使用。
        Self::generate(-1..=8, |pos| terrain.generate_surface(pos))
    }

    pub fn flat() -> Self {
        Self::generate(-2..=4, |_| {
            let mut surface = SurfaceChunk::new();
            for _ in 0..SIDE * SIDE {
                surface.push_column(&[SolidSpan {
                    start: 0,
                    end: 6,
                    base: block::STONE,
                    surface: Surface::Grass,
                }]);
            }
            surface
        })
    }

    fn generate(
        range: std::ops::RangeInclusive<i32>,
        mut surface: impl FnMut(ChunkPos) -> SurfaceChunk,
    ) -> Self {
        let mut pages = HashMap::new();
        for z in range.clone() {
            for x in range.clone() {
                let pos = ChunkPos::new(x, z);
                pages.insert(pos, Page::new(surface(pos)));
            }
        }
        Self { pages }
    }

    pub fn get(&self, [x, y, z]: Cell) -> BlockId {
        let page = &self.pages[&ChunkPos::from_block(x, z)];
        page.sections
            .get(y as usize / SIDE, SectionPos::local(x, y, z))
            .unwrap()
    }

    pub fn surface_y(&self, x: i32, z: i32) -> i32 {
        self.column(x, z)
            .last()
            .map_or(0, |span| i32::from(span.end))
    }

    pub fn edit(&mut self, cells: &[Cell], id: BlockId) {
        for &cell @ [x, _, z] in cells {
            self.pages
                .get_mut(&ChunkPos::from_block(x, z))
                .unwrap()
                .set(cell, id);
        }
    }
}

impl MeshInput for Scene {
    fn height(&self) -> usize {
        HEIGHT
    }
    fn surface(&self, pos: ChunkPos) -> Option<&SurfaceChunk> {
        Some(&self.pages.get(&pos)?.surface)
    }
    fn sections(&self, pos: ChunkPos) -> Option<&SectionColumn> {
        Some(&self.pages.get(&pos)?.sections)
    }
}
