//! Assembly and docking are transfers. All fallible work precedes the first source write.
use crate::{Error, Pose, Region, SpaceId, Spaces, VoxelSpace};
use content::block::{Facing, Mount, Properties, StateId};
use glam::{DQuat, DVec3, IVec3};
use simulation::Cell;
use std::collections::{BTreeMap, BTreeSet};

fn offset(cell: Cell, delta: Cell) -> Option<Cell> {
    IVec3::from_array(cell)
        .checked_add(IVec3::from_array(delta))
        .map(|v| v.to_array())
}

fn check_selection(grid: &VoxelSpace, selected: &BTreeSet<Cell>) -> Result<(), Error> {
    for &cell in selected {
        let object = grid.object(cell)?;
        let root = object.root;
        if !selected.contains(&root)
            || object.state.members().iter().any(|&(delta, _)| {
                offset(root, delta).is_none_or(|member| !selected.contains(&member))
            })
        {
            return Err(Error::PartialObject(root));
        }
        if let Some(delta) = object.state.support_offset() {
            let support = offset(root, delta).ok_or(Error::BrokenSupport(root))?;
            if !selected.contains(&support)
                || !grid
                    .state(support)
                    .is_ok_and(|s| s.definition().supports_attachment)
            {
                return Err(Error::BrokenSupport(root));
            }
        }
        // A stationary attachment must not lose its support when the platform leaves.
        if object.state.definition().supports_attachment {
            for axis in IVec3::AXES {
                for delta in [axis, -axis] {
                    if let Some(neighbor) = offset(cell, delta.to_array())
                        && !selected.contains(&neighbor)
                        && let Ok(state) = grid.state(neighbor)
                        && state.support_offset() == Some((-delta).to_array())
                    {
                        return Err(Error::BrokenSupport(neighbor));
                    }
                }
            }
        }
    }
    Ok(())
}

impl Spaces {
    /// Check the exact source footprint without allocating a grid or consuming an ID.
    pub fn preview_assembly(
        &self,
        origin: Cell,
        bounds: Region,
        cells: impl IntoIterator<Item = Cell>,
    ) -> Result<BTreeSet<Cell>, Error> {
        let world = self.get(SpaceId::WORLD)?;
        let anchor = IVec3::from_array(origin);
        let mut selected = BTreeSet::new();
        for cell in cells {
            let state = world.state(cell).map_err(|_| Error::Outside(cell))?;
            if state == StateId::AIR || !selected.insert(cell) {
                continue;
            }
            let dest = IVec3::from_array(cell)
                .checked_sub(anchor)
                .ok_or(Error::Outside(cell))?
                .to_array();
            if !bounds.contains(dest) {
                return Err(Error::Outside(dest));
            }
        }
        if selected.is_empty() {
            return Err(Error::EmptySelection);
        }
        check_selection(world, &selected)?;
        Ok(selected)
    }

    /// Revalidate on the commit snapshot. A preview never reserves its source cells.
    pub fn assemble(
        &mut self,
        origin: Cell,
        bounds: Region,
        cells: impl IntoIterator<Item = Cell>,
    ) -> Result<SpaceId, Error> {
        let selected = self.preview_assembly(origin, bounds, cells)?;
        let world = self.get(SpaceId::WORLD)?;
        let anchor = IVec3::from_array(origin);
        let pose = Pose::new(anchor.as_dvec3(), DQuat::IDENTITY)?;
        let mut local = VoxelSpace::new(bounds, pose);
        for &cell in &selected {
            let dest = (IVec3::from_array(cell) - anchor).to_array();
            local.write(dest, world.state(cell).map_err(|_| Error::Outside(cell))?);
            if let Some(&furnace) = world.furnaces.get(&cell) {
                local.furnaces.insert(dest, furnace);
            }
        }
        let world = self.get_mut(SpaceId::WORLD)?;
        world.commit(selected.into_iter().map(|cell| (cell, StateId::AIR)));
        Ok(self.insert(local))
    }

    /// Commit the current layout, including edits made since assembly. Air never erases terrain.
    pub fn disassemble(&mut self, id: SpaceId) -> Result<(), Error> {
        if id == SpaceId::WORLD {
            return Err(Error::FixedWorld);
        }
        let local = self.get(id)?;
        let world = self.get(SpaceId::WORLD)?;
        let lattice = Lattice::new(local.pose)?;
        let mut writes = BTreeMap::new();
        let mut furnaces = BTreeMap::new();
        for (cell, state) in local.occupied() {
            let object = local.object(cell)?;
            if cell != object.root {
                continue;
            }
            let mut root = lattice.cell(cell, world.bounds)?;
            // The new minimum corner can be an old member (e.g. a bench turned 180°).
            for &(delta, _) in state.members() {
                let member = offset(cell, delta).ok_or(Error::Outside(cell))?;
                root = root.min(lattice.cell(member, world.bounds)?);
            }
            let root = root.to_array();
            let rotated = lattice.state(state).ok_or(Error::Unrepresentable(cell))?;
            let parts = std::iter::once(([0; 3], rotated)).chain(rotated.members().iter().copied());
            for (delta, part) in parts {
                let dest = offset(root, delta).ok_or(Error::Outside(root))?;
                if world.state(dest).map_err(|_| Error::Outside(dest))? != StateId::AIR
                    || writes.insert(dest, part).is_some()
                {
                    return Err(Error::Occupied(dest));
                }
            }
            if let Some(&furnace) = local.furnaces.get(&cell) {
                furnaces.insert(root, furnace);
            }
        }
        for (&cell, state) in &writes {
            if let Some(delta) = state.support_offset() {
                let support = offset(cell, delta).ok_or(Error::BrokenSupport(cell))?;
                let after = writes
                    .get(&support)
                    .copied()
                    .or_else(|| world.state(support).ok());
                if !after.is_some_and(|s| s.definition().supports_attachment) {
                    return Err(Error::BrokenSupport(cell));
                }
            }
        }
        let world = self.get_mut(SpaceId::WORLD)?;
        world.commit(writes);
        world.furnaces.extend(furnaces);
        self.grids.remove(&id);
        Ok(())
    }
}

/// Each basis vector must map to a signed grid axis. Also check actual centers so
/// a tiny angular error cannot accumulate into a cell shift far from the origin.
struct Lattice(Pose);

const ALIGN_EPSILON: f64 = 1e-9;

impl Lattice {
    fn new(pose: Pose) -> Result<Self, Error> {
        let origin = pose.point_to_world(DVec3::ZERO);
        if !origin.abs_diff_eq(origin.round(), ALIGN_EPSILON) {
            return Err(Error::Misaligned);
        }
        for axis in DVec3::AXES {
            let direction = pose.vector_to_world(axis);
            if !direction.abs_diff_eq(direction.round(), ALIGN_EPSILON) {
                return Err(Error::Misaligned);
            }
        }
        Ok(Self(pose))
    }

    fn cell(&self, cell: Cell, bounds: Region) -> Result<IVec3, Error> {
        let corner = self.0.cell_center(cell) - 0.5;
        let rounded = corner.round();
        if !corner.abs_diff_eq(rounded, ALIGN_EPSILON) {
            return Err(Error::Misaligned);
        }
        if !rounded.cmpge(bounds.min.as_dvec3()).all()
            || !rounded.cmplt(bounds.max.as_dvec3()).all()
        {
            return Err(Error::Outside(cell));
        }
        Ok(rounded.as_ivec3())
    }

    fn facing(&self, facing: Facing) -> Option<Facing> {
        let local = IVec3::from_array(facing.offset()).as_dvec3();
        let direction = self.0.vector_to_world(local).round().as_ivec3().to_array();
        Facing::ALL
            .into_iter()
            .find(|side| side.offset() == direction)
    }

    fn state(&self, state: StateId) -> Option<StateId> {
        let up = self.0.vector_to_world(DVec3::Y).round();
        match state.properties() {
            Properties::Plain | Properties::Lit(_) => Some(state),
            Properties::Slab { upper, .. } if up == DVec3::NEG_Y => state.with_half(!upper),
            _ if up != DVec3::Y => None,
            Properties::Facing(side) | Properties::Hinged { facing: side, .. } => {
                state.with_facing(self.facing(side)?)
            }
            Properties::Mounted {
                mount: Mount::Wall(side),
                ..
            } => state.with_mount(Mount::Wall(self.facing(side)?)),
            Properties::Member(_) => None,
            _ => Some(state),
        }
    }
}
