use crate::{Error, Pose};
use content::block::{EntityKind, StateId};
use glam::{DVec3, IVec3};
use grid::coords::{SectionPos, VOXEL_SECTION_SIZE as SIDE};
use simulation::{Bag, Cell, Furnace, Intent, Object, ReadError, Rejected, Transfer};
use std::collections::{BTreeMap, BTreeSet};
use voxel::CubeBlocks;

/// Signed, half-open cell bounds. Every in-bounds cell is resident, including air.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Region {
    pub(crate) min: IVec3,
    pub(crate) max: IVec3,
}

impl Region {
    pub fn new(min: Cell, max: Cell) -> Result<Self, Error> {
        let min = IVec3::from_array(min);
        let max = IVec3::from_array(max);
        if !min.cmplt(max).all() {
            return Err(Error::InvalidBounds);
        }
        Ok(Self { min, max })
    }

    pub fn contains(self, cell: Cell) -> bool {
        let p = IVec3::from_array(cell);
        p.cmpge(self.min).all() && p.cmplt(self.max).all()
    }

    pub(crate) fn distance(self, p: DVec3) -> f64 {
        p.distance(p.clamp(self.min.as_dvec3(), self.max.as_dvec3()))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct VoxelSpace {
    pub(crate) pose: Pose,
    pub(crate) bounds: Region,
    sections: BTreeMap<SectionPos, CubeBlocks>,
    pub(crate) furnaces: BTreeMap<Cell, Furnace>,
}

// The game has a non-negative Y column. An independent grid can straddle all three axes.
fn section([x, y, z]: Cell) -> SectionPos {
    let [sx, sy, sz] = [x, y, z].map(|v| v.div_euclid(SectionPos::SIZE));
    SectionPos::new(sx, sy, sz)
}

impl VoxelSpace {
    pub(crate) fn new(bounds: Region, pose: Pose) -> Self {
        Self {
            pose,
            bounds,
            sections: BTreeMap::new(),
            furnaces: BTreeMap::new(),
        }
    }

    pub fn pose(&self) -> Pose {
        self.pose
    }

    /// A position can lie inside several overlapping spaces. Query each one independently.
    pub fn cell_at(&self, world: DVec3) -> Option<Cell> {
        let p = self.pose.point_to_local(world);
        (p.cmpge(self.bounds.min.as_dvec3()).all() && p.cmplt(self.bounds.max.as_dvec3()).all())
            .then(|| p.floor().as_ivec3().to_array())
    }

    pub fn state(&self, cell @ [x, y, z]: Cell) -> Result<StateId, ReadError> {
        if !self.bounds.contains(cell) {
            return Err(ReadError::OutOfBounds);
        }
        let Some(cube) = self.sections.get(&section(cell)) else {
            return Ok(StateId::AIR);
        };
        Ok(cube
            .state(SIDE, SectionPos::local(x, y, z))
            .expect("valid section address"))
    }

    pub fn object(&self, cell: Cell) -> Result<Object, Rejected> {
        simulation::object_at(cell, |p| self.state(p))
    }

    /// Includes member cells. Renderers draw only roots, transfers verify the whole footprint.
    pub fn occupied(&self) -> impl Iterator<Item = (Cell, StateId)> + '_ {
        self.sections.iter().flat_map(|(&pos, cube)| {
            let [ox, oy, oz] = pos.origin();
            (0..SIDE.pow(3)).filter_map(move |index| {
                let [x, y, z] = [index % SIDE, index / (SIDE * SIDE), index / SIDE % SIDE];
                let state = cube.state(SIDE, [x, y, z]).expect("valid section address");
                let cell = [ox + x as i32, oy + y as i32, oz + z as i32];
                (state != StateId::AIR).then_some((cell, state))
            })
        })
    }

    /// Private commit primitive. Planning has checked bounds, occupancy and attachments.
    pub(crate) fn write(&mut self, cell @ [x, y, z]: Cell, state: StateId) {
        debug_assert!(self.bounds.contains(cell));
        let pos = section(cell);
        let cube = self
            .sections
            .entry(pos)
            .or_insert(CubeBlocks::Uniform(StateId::AIR));
        cube.set_state(SIDE, SectionPos::local(x, y, z), state)
            .expect("valid section address");
    }

    pub(crate) fn commit(&mut self, writes: impl IntoIterator<Item = (Cell, StateId)>) {
        let mut cleared = BTreeSet::new();
        for (cell, state) in writes {
            if state.definition().entity != Some(EntityKind::Furnace) {
                self.furnaces.remove(&cell);
            }
            self.write(cell, state);
            if state == StateId::AIR {
                cleared.insert(section(cell));
            }
        }
        // A whole platform may leave in one operation. Scan each touched section at most once.
        for pos in cleared {
            if self.sections[&pos].is_air() {
                self.sections.remove(&pos);
            }
        }
    }

    pub(crate) fn edit(&mut self, intent: Intent, bag: &mut Bag) -> Result<(), Error> {
        let changes = simulation::plan(intent, |p| self.state(p))?;
        let mut next_bag = *bag;
        for change in &changes {
            if change.before.definition().entity != change.after.definition().entity
                && let Some(furnace) = self.furnaces.get(&change.cell)
            {
                next_bag = furnace.recover(next_bag).map_err(Error::Inventory)?;
            }
        }
        self.commit(changes.into_iter().map(|c| (c.cell, c.after)));
        *bag = next_bag;
        Ok(())
    }

    pub fn furnace(&self, cell: Cell) -> Option<Furnace> {
        let kind = self.state(cell).ok()?.definition().entity?;
        match kind {
            EntityKind::Furnace => Some(self.furnaces.get(&cell).copied().unwrap_or_default()),
        }
    }

    pub(crate) fn transfer(
        &mut self,
        cell: Cell,
        bag: &mut Bag,
        action: Transfer,
    ) -> Result<(), Error> {
        let furnace = self.furnace(cell).ok_or(Error::NoFurnace(cell))?;
        let (next, next_bag) = furnace.transfer(*bag, action).map_err(Error::Inventory)?;
        if next == Furnace::default() {
            self.furnaces.remove(&cell);
        } else {
            self.furnaces.insert(cell, next);
        }
        *bag = next_bag;
        Ok(())
    }
}
