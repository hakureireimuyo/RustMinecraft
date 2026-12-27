//! Gameplay rules. The host owns residency and commits the entire result of each operation.

use mc_content::block::{Facing, Mount, Properties, StateId};

pub type Cell = [i32; 3];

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
}

impl From<ReadError> for Rejected {
    fn from(value: ReadError) -> Self {
        Self::Read(value)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Hit {
    pub cell: Cell,
    pub state: StateId,
    pub normal: [i32; 3],
    pub local_y: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct Body {
    pub feet: [f32; 3],
    pub half_width: f32,
    pub height: f32,
}

impl Body {
    fn overlaps(self, cell: Cell, state: StateId) -> bool {
        let [x, y, z] = std::array::from_fn(|i| self.feet[i] - cell[i] as f32);
        let w = self.half_width;
        let lo = [x - w, y, z - w];
        let hi = [x + w, y + self.height, z + w];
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
        expected: StateId,
    },
    Place {
        hit: Hit,
        held: StateId,
        look_xz: [f32; 2],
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
        Properties::Facing(_) | Properties::Slab { .. } => {
            StateId::default_for(state.block()).unwrap()
        }
        Properties::Mounted { .. } => state.with_mount(Mount::Floor).unwrap(),
        _ => state,
    }
}

fn offset([x, y, z]: Cell, [dx, dy, dz]: Cell) -> Result<Cell, ReadError> {
    Ok([
        x.checked_add(dx).ok_or(ReadError::OutOfBounds)?,
        y.checked_add(dy).ok_or(ReadError::OutOfBounds)?,
        z.checked_add(dz).ok_or(ReadError::OutOfBounds)?,
    ])
}

const UP: Cell = [0, 1, 0];
const DOWN: Cell = [0, -1, 0];
const NEIGHBORS: [Cell; 6] = [UP, DOWN, [1, 0, 0], [-1, 0, 0], [0, 0, 1], [0, 0, -1]];

fn place(
    read: &impl Fn(Cell) -> Result<StateId, ReadError>,
    hit: Hit,
    held: StateId,
    [dx, dz]: [f32; 2],
    body: Body,
) -> Result<Change, Rejected> {
    if held == StateId::AIR
        || hit.state == StateId::AIR
        || !NEIGHBORS.contains(&hit.normal)
        || ![dx, dz, hit.local_y, body.half_width, body.height]
            .into_iter()
            .chain(body.feet)
            .all(f32::is_finite)
        || body.half_width <= 0.
        || body.height <= 0.
    {
        return Err(Rejected::InvalidInput);
    }
    if read(hit.cell)? != hit.state {
        return Err(Rejected::StaleHit);
    }
    // Only the inner horizontal face of the matching slab points into its empty half.
    let fill = held.block() == hit.state.block()
        && matches!(
            (hit.state.properties(), hit.normal),
            (Properties::Slab { upper: false, .. }, UP)
                | (Properties::Slab { upper: true, .. }, DOWN)
        );
    let replace = hit.state.definition().replaceable && hit.state != held;
    let (cell, before) = if fill || replace {
        (hit.cell, hit.state)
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
        Properties::Facing(_) => held.with_facing(Facing::toward(-dx, -dz)).unwrap(),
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
    Ok(Change {
        cell,
        before,
        after,
    })
}

/// All mandatory reads must succeed on the same snapshot. An empty plan is a no-op.
pub fn plan(
    intent: Intent,
    read: impl Fn(Cell) -> Result<StateId, ReadError>,
) -> Result<Vec<Change>, Rejected> {
    let primary = match intent {
        Intent::Set { cell, state } => Change {
            cell,
            before: read(cell)?,
            after: state,
        },
        Intent::Remove { cell, expected } => {
            if read(cell)? != expected {
                return Err(Rejected::StaleHit);
            }
            Change {
                cell,
                before: expected,
                after: StateId::AIR,
            }
        }
        Intent::Place {
            hit,
            held,
            look_xz,
            body,
        } => place(&read, hit, held, look_xz, body)?,
    };
    if primary.before == primary.after {
        return Ok(Vec::new());
    }
    let mut changes = vec![primary];
    if primary.before.definition().supports_attachment
        && !primary.after.definition().supports_attachment
    {
        for delta in NEIGHBORS {
            // Optional neighbors must never activate a sleeping chunk.
            let Ok(cell) = offset(primary.cell, delta) else {
                continue;
            };
            let Ok(before) = read(cell) else { continue };
            if before.support_offset() == Some(delta.map(|v| -v)) {
                changes.push(Change {
                    cell,
                    before,
                    after: StateId::AIR,
                });
            }
        }
    }
    Ok(changes)
}
