//! A small, stationary snapshot. Reading a cell never generates or loads a section.

use super::course::Course;
use mc_content::block::{GRASS, STONE, StateId};
use mc_grid::coords::{ChunkPos, SectionPos, VOXEL_SECTION_SIZE as SIDE};
use mc_voxel::{ChunkError, CubeBlocks, SectionColumn};
use std::collections::{BTreeMap, HashMap};

pub(super) type Cell = [i32; 3];
pub(super) const TARGET: Cell = [0, 16, 0];
pub(super) const RADIUS: f32 = 3.0 / 16.0;
const LAYERS: usize = 2;

#[derive(Clone, Copy, Debug)]
pub(super) enum Gate {
    Stone,
    Open,
    Missing,
    Slab { upper: bool },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct VoxelPart {
    pub cell: Cell,
    pub state: StateId,
    pub index: usize,
}

pub(super) enum Fixture {
    Gate(Grid),
    Course(Course),
}

#[derive(Clone, Copy)]
pub(super) enum Trace {
    Gate {
        target: Option<StateId>,
        missing: Option<Cell>,
    },
    Course(Course),
}

pub(super) struct Grid {
    columns: HashMap<ChunkPos, SectionColumn>,
}

pub(super) fn section([x, y, z]: Cell) -> Option<SectionPos> {
    SectionPos::from_block(x, y, z, LAYERS * SIDE)
}

pub(super) fn cells() -> impl DoubleEndedIterator<Item = Cell> {
    (-5..=4).flat_map(|x| (15..=18).flat_map(move |y| (-2..=2).map(move |z| [x, y, z])))
}

impl Grid {
    pub fn fixture(gate: Gate) -> Result<Self, ChunkError> {
        let stone = StateId::default_for(STONE).expect("registered stone");
        let grass = StateId::default_for(GRASS).expect("registered grass");
        let mut grid = Self::from_cells(cells().filter_map(|cell| {
            let state = match cell {
                TARGET => match gate {
                    Gate::Stone | Gate::Missing => stone,
                    Gate::Open => StateId::AIR,
                    Gate::Slab { upper } => StateId::stone_slab(upper),
                },
                [_, 15, 0] | [0, 16..=17, -1..=1] => stone,
                [_, 15, _] | [-5..=-3 | 2..=4, 16, -2] => grass,
                [0, 18, -1..=1] | [0, 16, -2 | 2] => StateId::stone_slab(false),
                _ => return None,
            };
            Some((cell, state))
        }))?;
        if matches!(gate, Gate::Missing) {
            let [x, _, z] = TARGET;
            let column = grid.columns.get_mut(&ChunkPos::from_block(x, z)).unwrap();
            column.clear_known(section(TARGET).unwrap().y as usize)?;
        }
        Ok(grid)
    }

    pub(super) fn from_cells(
        blocks: impl Iterator<Item = (Cell, StateId)>,
    ) -> Result<Self, ChunkError> {
        let mut columns = HashMap::new();
        for x in -1..=0 {
            for z in -1..=0 {
                let mut column = SectionColumn::new(SIDE, LAYERS)?;
                for layer in 0..LAYERS {
                    column.set_known(layer, false)?;
                }
                columns.insert(ChunkPos::new(x, z), column);
            }
        }
        let mut cubes = BTreeMap::new();
        for (cell @ [x, y, z], state) in blocks {
            let pos = section(cell).ok_or(ChunkError::IndexOutOfRange)?;
            let cube = cubes
                .entry(pos)
                .or_insert(CubeBlocks::Uniform(StateId::AIR));
            cube.set_state(SIDE, SectionPos::local(x, y, z), state)?;
        }
        for (pos, mut cube) in cubes {
            cube.compact();
            if !cube.is_air() {
                let column = columns
                    .get_mut(&ChunkPos::new(pos.x, pos.z))
                    .ok_or(ChunkError::IndexOutOfRange)?;
                column.set_known(pos.y as usize, true)?;
                column.materialize(pos.y as usize, cube)?;
            }
        }
        Ok(Self { columns })
    }

    pub fn state(&self, cell @ [x, y, z]: Cell) -> Option<StateId> {
        self.columns
            .get(&ChunkPos::from_block(x, z))?
            .voxel_state(section(cell)?.y as usize, SectionPos::local(x, y, z))
    }

    // A force-free ball: cover its whole step, including both faces of integer boundaries.
    // This conservative box checks availability only. Rapier tests the actual shapes.
    pub fn missing_on_path(&self, start: [f32; 3], end: [f32; 3]) -> Option<Cell> {
        let range = |i: usize| {
            let low = (start[i].min(end[i]) - RADIUS).ceil() as i32 - 1;
            let high = (start[i].max(end[i]) + RADIUS).floor() as i32;
            low..=high
        };
        for x in range(0) {
            for y in range(1) {
                for z in range(2) {
                    let cell = [x, y, z];
                    if self.state(cell).is_none() {
                        return Some(cell);
                    }
                }
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn section_edges_preserve_terrain_and_do_not_infer_missing_air() {
        let mut grid = Grid::fixture(Gate::Missing).unwrap();
        let stone = StateId::default_for(STONE);
        assert_eq!(grid.state([-1, 15, 0]), stone);
        assert_eq!(grid.state([0, 15, 0]), stone);
        assert_eq!(grid.state([-1, 16, 0]), Some(StateId::AIR));
        assert_eq!(grid.state([0, 16, -1]), stone);
        assert_eq!(grid.state(TARGET), None);
        assert_eq!(grid.state([0, 17, 1]), None);
        assert_eq!(grid.state([16, 16, 0]), None);
        let column = grid.columns.get_mut(&ChunkPos::new(0, 0)).unwrap();
        column.set_known(1, true).unwrap();
        assert_eq!(grid.state(TARGET), None);
        grid.columns
            .get_mut(&ChunkPos::new(0, 0))
            .unwrap()
            .set_known(1, false)
            .unwrap();
        assert_eq!(grid.state(TARGET), Some(StateId::AIR));
    }

    #[test]
    fn readiness_covers_radius_endpoints_and_unknown_intermediate_sections() {
        let mut grid = Grid::fixture(Gate::Missing).unwrap();
        let at = |x| [x, 16.75, 0.5];
        assert_eq!(grid.missing_on_path(at(-2.0), at(-0.25)), None);
        assert_eq!(grid.missing_on_path(at(-2.0), at(-RADIUS)), Some(TARGET));
        grid.columns.insert(
            ChunkPos::new(1, 0),
            grid.columns[&ChunkPos::new(-1, 0)].clone(),
        );
        assert_eq!(grid.missing_on_path(at(-1.0), at(17.0)), Some(TARGET));
        assert_eq!(
            grid.missing_on_path(at(17.0), at(16.0 + RADIUS)),
            Some([15, 16, 0])
        );
    }
}
