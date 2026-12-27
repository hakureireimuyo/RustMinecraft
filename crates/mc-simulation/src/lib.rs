//! Gameplay rules. The host owns residency and commits the entire result of each operation.

use glam::{IVec3, Vec2, Vec3};
use mc_content::block::{Facing, Mount, Properties, StateId};
mod furnace;
pub use furnace::{Bag, COOK_STEPS, FUEL_STEPS, Furnace, Slot, Stack, Transfer};
pub use mc_content::item::Item;
mod occupancy;
pub use occupancy::{Object, object_at};

pub type Cell = [i32; 3];

/// Session-local substep remainder. No conversion through a floating point frame time.
#[derive(Default)]
pub struct FixedStep(std::time::Duration);

impl FixedStep {
    pub fn advance(&mut self, elapsed: std::time::Duration) -> u64 {
        const STEP_NS: u128 = 50_000_000;
        let ns = self.0.as_nanos() + elapsed.as_nanos();
        self.0 = std::time::Duration::from_nanos((ns % STEP_NS) as u64);
        (ns / STEP_NS).min(u128::from(u64::MAX)) as u64
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadError {
    Unavailable,
    OutOfBounds,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rejected {
    Read(ReadError),
    InvalidInput,
    StaleHit,
    Blocked,
    Unsupported,
    Overlap,
    InvalidStructure,
}

impl From<ReadError> for Rejected {
    fn from(value: ReadError) -> Self {
        Self::Read(value)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Hit {
    /// Adjacent placement uses the intersected cell, interaction uses the owner.
    pub cell: Cell,
    pub object: Object,
    pub normal: [i32; 3],
    pub local_y: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct Body {
    pub feet: Vec3,
    pub half_width: f32,
    pub height: f32,
}

impl Body {
    fn overlaps(self, cell: Cell, state: StateId) -> bool {
        let local = self.feet - IVec3::from_array(cell).as_vec3();
        let lo = local - Vec3::new(self.half_width, 0.0, self.half_width);
        let hi = local + Vec3::new(self.half_width, self.height, self.half_width);
        state.collision().boxes().iter().any(|b| b.overlaps(lo, hi))
    }
}

#[derive(Clone, Copy, Debug)]
pub enum Intent {
    /// Explicit world editing bypasses player placement constraints.
    Set {
        cell: Cell,
        state: StateId,
    },
    Remove {
        cell: Cell,
        expected: Object,
    },
    /// Both sides of a previously dormant attachment are active again.
    Recheck {
        cell: Cell,
    },
    Place {
        hit: Hit,
        held: StateId,
        look_xz: Vec2,
        body: Body,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Change {
    pub cell: Cell,
    pub before: StateId,
    pub after: StateId,
}

/// Item identity drops placement properties but preserves switches such as a torch's light.
pub fn item_for(state: StateId) -> StateId {
    match state.properties() {
        Properties::Facing(_)
        | Properties::Hinged { .. }
        | Properties::Member(_)
        | Properties::Slab { .. } => StateId::default_for(state.block()).unwrap(),
        Properties::Mounted { .. } => state.with_mount(Mount::Floor).unwrap(),
        _ => state,
    }
}

fn offset(cell: Cell, delta: Cell) -> Result<Cell, ReadError> {
    IVec3::from_array(cell)
        .checked_add(IVec3::from_array(delta))
        .map(|v| v.to_array())
        .ok_or(ReadError::OutOfBounds)
}

const UP: Cell = [0, 1, 0];
const DOWN: Cell = [0, -1, 0];
const NEIGHBORS: [Cell; 6] = [UP, DOWN, [1, 0, 0], [-1, 0, 0], [0, 0, 1], [0, 0, -1]];

fn place(
    read: &impl Fn(Cell) -> Result<StateId, ReadError>,
    hit: Hit,
    held: StateId,
    look_xz: Vec2,
    body: Body,
) -> Result<(Cell, StateId), Rejected> {
    if held == StateId::AIR
        || held.member_offset().is_some()
        || hit.object.state == StateId::AIR
        || !NEIGHBORS.contains(&hit.normal)
        || !look_xz.is_finite()
        || !body.feet.is_finite()
        || ![hit.local_y, body.half_width, body.height]
            .into_iter()
            .all(f32::is_finite)
        || body.half_width <= 0.
        || body.height <= 0.
    {
        return Err(Rejected::InvalidInput);
    }
    let target = object_at(hit.cell, read)?;
    if target != hit.object {
        return Err(Rejected::StaleHit);
    }
    if let Some(after) = target.state.toggled() {
        if body.overlaps(target.root, after) {
            return Err(Rejected::Overlap);
        }
        return Ok((target.root, after));
    }
    // Only the inner horizontal face of the matching slab points into its empty half.
    let fill = held.block() == target.state.block()
        && matches!(
            (target.state.properties(), hit.normal),
            (Properties::Slab { upper: false, .. }, UP)
                | (Properties::Slab { upper: true, .. }, DOWN)
        );
    let replace = target.state.definition().replaceable && target.state != held;
    let (cell, before) = if fill || replace {
        (hit.cell, target.state)
    } else {
        let cell = offset(hit.cell, hit.normal)?;
        (cell, read(cell)?)
    };
    let placed = match held.properties() {
        Properties::Slab { .. } => {
            let upper = if fill {
                hit.normal == UP
            } else {
                hit.normal == DOWN || (hit.normal[1] == 0 && hit.local_y >= 0.5)
            };
            held.with_half(upper).unwrap()
        }
        Properties::Facing(_) | Properties::Hinged { .. } => {
            item_for(held).with_facing(Facing::toward(-look_xz)).unwrap()
        }
        Properties::Mounted { .. } => {
            let mount = if replace || hit.normal == UP {
                Mount::Floor
            } else {
                let support = hit.normal.map(|v| -v);
                let side = Facing::ALL
                    .into_iter()
                    .find(|side| side.offset() == support)
                    .ok_or(Rejected::Unsupported)?;
                Mount::Wall(side)
            };
            held.with_mount(mount).unwrap()
        }
        _ => held,
    };
    let after = match placed.properties() {
        Properties::Slab { full, .. } if before.block() == placed.block() && before != placed => {
            StateId::default_for(full).unwrap()
        }
        _ if before.definition().replaceable => placed,
        _ => return Err(Rejected::Blocked),
    };
    if let Some(delta) = after.support_offset()
        && !read(offset(cell, delta)?)?.definition().supports_attachment
    {
        return Err(Rejected::Unsupported);
    }
    if body.overlaps(cell, after) {
        return Err(Rejected::Overlap);
    }
    Ok((cell, after))
}

/// All mandatory reads must succeed on the same snapshot. An empty plan is a no-op.
pub fn plan(
    intent: Intent,
    read: impl Fn(Cell) -> Result<StateId, ReadError>,
) -> Result<Vec<Change>, Rejected> {
    let (cell, after) = match intent {
        Intent::Set { cell, state } => (cell, state),
        Intent::Remove { cell, expected } => {
            if object_at(cell, &read)? != expected {
                return Err(Rejected::StaleHit);
            }
            (cell, StateId::AIR)
        }
        Intent::Recheck { cell } => {
            let Some(delta) = read(cell)?.support_offset() else {
                return Ok(Vec::new());
            };
            if read(offset(cell, delta)?)?.definition().supports_attachment {
                return Ok(Vec::new());
            }
            (cell, StateId::AIR)
        }
        Intent::Place {
            hit,
            held,
            look_xz,
            body,
        } => place(&read, hit, held, look_xz, body)?,
    };
    let mut changes = occupancy::replace(cell, after, &read)?;
    for i in 0..changes.len() {
        let primary = changes[i];
        if !primary.before.definition().supports_attachment
            || primary.after.definition().supports_attachment
        {
            continue;
        }
        for delta in NEIGHBORS {
            // Optional neighbors must never activate a sleeping chunk.
            let Ok(cell) = offset(primary.cell, delta) else {
                continue;
            };
            if changes.iter().any(|c| c.cell == cell) {
                continue;
            }
            let Ok(before) = read(cell) else { continue };
            if before.support_offset() == Some(delta.map(|v| -v)) {
                changes.extend(occupancy::replace(cell, StateId::AIR, &read)?);
            }
        }
    }
    Ok(changes)
}
