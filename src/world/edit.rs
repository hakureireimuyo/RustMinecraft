//! Translate active world data into simulation inputs, then commit the whole operation.

use super::{ChunkPos, World, block};
use mc_simulation::{Cell, Intent, ReadError, Rejected};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

impl World {
    pub(crate) fn set_block(&mut self, cell: Cell, id: block::BlockId) -> Result<bool> {
        self.set_state(cell, block::StateId::default_for(id).ok_or("未知方块")?)
    }

    pub(crate) fn set_state(&mut self, cell: Cell, state: block::StateId) -> Result<bool> {
        self.apply_edit(Intent::Set { cell, state })
    }

    pub(crate) fn apply_edit(&mut self, intent: Intent) -> Result<bool> {
        let _timer = crate::runtime_log::EDIT.start();
        let db = self.database.as_ref().ok_or("TEMPORARY WORLD")?;
        let plan = db.with_active(|active| {
            mc_simulation::plan(intent, |[x, y, z]| {
                if !(0..self.height() as i32).contains(&y) {
                    return Err(ReadError::OutOfBounds);
                }
                if !active.contains(&ChunkPos::from_block(x, z)) {
                    return Err(ReadError::Unavailable);
                }
                self.state_at(x, y, z).ok_or(ReadError::Unavailable)
            })
        })?;
        let changes = match plan {
            Ok(changes) => changes,
            Err(Rejected::Read(error)) if matches!(intent, Intent::Set { .. }) => {
                return Err(match error {
                    ReadError::Unavailable => "CHUNK NOT ACTIVE",
                    ReadError::OutOfBounds => "体素坐标越界",
                }
                .into());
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
}
