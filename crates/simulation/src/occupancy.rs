//! A root and its references form a single object even when they span storage pages.
use super::{Cell, Change, ReadError, Rejected, StateId, offset};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Object {
    pub root: Cell,
    pub state: StateId,
}

/// Verify both directions. A reference can never point at another reference or
/// accidentally acquire a different object after an orientation change.
pub fn object_at(
    cell: Cell,
    read: impl Fn(Cell) -> Result<StateId, ReadError>,
) -> Result<Object, Rejected> {
    let raw = read(cell)?;
    let (root, state) = if let Some(delta) = raw.member_offset() {
        let root = offset(cell, delta.map(|v| -v))?;
        let owner = read(root)?;
        if !owner.members().contains(&(delta, raw)) {
            return Err(Rejected::InvalidStructure);
        }
        (root, owner)
    } else {
        (cell, raw)
    };
    for &(delta, member) in state.members() {
        if read(offset(root, delta)?)? != member {
            return Err(Rejected::InvalidStructure);
        }
    }
    Ok(Object { root, state })
}

pub(super) fn replace(
    cell: Cell,
    state: StateId,
    read: &impl Fn(Cell) -> Result<StateId, ReadError>,
) -> Result<Vec<Change>, Rejected> {
    if state.member_offset().is_some() {
        return Err(Rejected::InvalidInput);
    }
    let old = object_at(cell, read)?;
    if old.root == cell && old.state == state {
        return Ok(Vec::new());
    }
    // Only the explicitly addressed object may be overwritten. Its own cells
    // can be reused, including when changing the orientation of a wide model.
    let mut changes = vec![Change {
        cell: old.root,
        before: old.state,
        after: StateId::AIR,
    }];
    for &(delta, before) in old.state.members() {
        changes.push(Change {
            cell: offset(old.root, delta)?,
            before,
            after: StateId::AIR,
        });
    }
    let new = std::iter::once(([0; 3], state)).chain(state.members().iter().copied());
    for (delta, after) in new {
        let position = offset(cell, delta)?;
        if let Some(change) = changes.iter_mut().find(|c| c.cell == position) {
            change.after = after;
        } else {
            let before = read(position)?;
            if !before.definition().replaceable {
                return Err(Rejected::Blocked);
            }
            changes.push(Change {
                cell: position,
                before,
                after,
            });
        }
    }
    changes.retain(|c| c.before != c.after);
    Ok(changes)
}
