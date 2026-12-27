//! Translate active world data into simulation inputs, then commit the whole operation.

use super::{ChunkPos, World, block};
use mc_simulation::{Cell, Intent, ReadError, Rejected};
use std::collections::{BTreeSet, HashSet};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

impl World {
    fn active_state(
        &self,
        active: &HashSet<ChunkPos>,
        [x, y, z]: Cell,
    ) -> std::result::Result<block::StateId, ReadError> {
        if !(0..self.height() as i32).contains(&y) {
            return Err(ReadError::OutOfBounds);
        }
        if !active.contains(&ChunkPos::from_block(x, z)) {
            return Err(ReadError::Unavailable);
        }
        self.state_at(x, y, z).ok_or(ReadError::Unavailable)
    }

    /// Resolve a selection or collision against exact voxels, including all other members.
    pub(crate) fn object_at(&self, cell: Cell) -> Option<mc_simulation::Object> {
        mc_simulation::object_at(cell, |[x, y, z]| {
            self.state_at(x, y, z).ok_or(ReadError::Unavailable)
        })
        .ok()
    }

    pub(crate) fn set_block(&mut self, cell: Cell, id: block::BlockId) -> Result<bool> {
        self.set_state(cell, block::StateId::default_for(id).ok_or("未知方块")?)
    }

    pub(crate) fn set_state(&mut self, cell: Cell, state: block::StateId) -> Result<bool> {
        self.apply_edit(Intent::Set { cell, state })
    }

    pub(crate) fn apply_edit(&mut self, intent: Intent) -> Result<bool> {
        let _timer = crate::runtime_log::EDIT.start();
        let db = self.database.as_ref().ok_or("TEMPORARY WORLD")?;
        let plan =
            db.with_active(|active| mc_simulation::plan(intent, |p| self.active_state(active, p)))?;
        let changes = match plan {
            Ok(changes) => changes,
            Err(Rejected::Read(error)) if matches!(intent, Intent::Set { .. }) => {
                return Err(match error {
                    ReadError::Unavailable => "CHUNK NOT ACTIVE",
                    ReadError::OutOfBounds => "体素坐标越界",
                }
                .into());
            }
            Err(Rejected::InvalidStructure) => {
                return Err("多格对象的根与成员不匹配，请检查存档".into());
            }
            Err(Rejected::Blocked) if matches!(intent, Intent::Set { .. }) => {
                return Err("OCCUPIED CELLS".into());
            }
            Err(_) => return Ok(false),
        };
        let Some(first) = changes.first() else {
            return Ok(false);
        };
        self.commit_changes(&changes)?;
        log::info!(target: "runtime", "block committed point={:?} state={} changes={}", first.cell, first.after.key(), changes.len());
        Ok(true)
    }

    pub(super) fn recheck_boundaries(&mut self, pos: ChunkPos) {
        if let Err(error) = self.check_attachments(pos) {
            self.storage_error = Some(format!("活动区交界 {pos:?} 附着复查失败: {error}"));
        }
    }

    fn check_attachments(&mut self, pos: ChunkPos) -> Result<()> {
        let Some(db) = &self.database else {
            return Ok(());
        };
        let changes = db.with_active(|active| {
            let mut candidates = BTreeSet::new();
            if active.contains(&pos) {
                for side in block::Facing::ALL {
                    let [dx, _, dz] = side.offset();
                    let other = ChunkPos::new(pos.x + dx, pos.z + dz);
                    if active.contains(&other) && self.chunk(other).is_some() {
                        self.edge_attachments(pos, [dx, 0, dz], &mut candidates);
                        self.edge_attachments(other, [-dx, 0, -dz], &mut candidates);
                    }
                }
            }
            let mut changes = Vec::new();
            for cell in candidates {
                let plan =
                    mc_simulation::plan(Intent::Recheck { cell }, |p| self.active_state(active, p))
                        .map_err(|e| format!("{cell:?} {e:?}"))?;
                changes.extend(plan);
            }
            Ok::<_, String>(changes)
        })??;
        if !changes.is_empty() {
            self.commit_changes(&changes)?;
        }
        Ok(())
    }

    // Exact spans let us skip terrain and empty space without scanning the whole page.
    fn edge_attachments(&self, pos: ChunkPos, direction: Cell, out: &mut BTreeSet<Cell>) {
        use super::coords::VOXEL_SECTION_SIZE as SIDE;
        let Some(chunk) = self.chunk(pos) else { return };
        let (ox, oz) = pos.origin();
        for i in 0..SIDE {
            let edge = |d| match d {
                -1 => 0,
                1 => SIDE - 1,
                _ => i,
            };
            let (x, z) = (edge(direction[0]), edge(direction[2]));
            for span in chunk.surface().column(x, z) {
                if !block::INFO[span.base as usize].can_attach_to_wall() {
                    continue;
                }
                for y in usize::from(span.start)..usize::from(span.end) {
                    if chunk
                        .sections()
                        .voxel_state(y / SIDE, [x, y % SIDE, z])
                        .and_then(block::StateId::support_offset)
                        == Some(direction)
                    {
                        out.insert([ox + x as i32, y as i32, oz + z as i32]);
                    }
                }
            }
        }
    }
}
