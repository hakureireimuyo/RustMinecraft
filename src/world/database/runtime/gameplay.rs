//! Timer-only changes outlive evicted chunks. The storage lock serializes all
//! snapshots, but the simulation never holds the timer lock over disk I/O.
use super::*;
use mc_simulation::Bag;

impl Storage {
    pub(super) fn load_live(&self, pos: ChunkPos) -> Result<Option<Voxels>> {
        let Some(mut page) = self.session.load(pos)? else {
            return Ok(None);
        };
        if !page.entities.is_empty() {
            let pending = self.timers.lock().map_err(|_| "计时器锁损坏")?;
            for (cell, value) in &mut page.entities {
                if let Some(&(before, now)) = pending.get(cell) {
                    if *value != before {
                        return Err(format!("方块实体 {cell:?} 与检查点不符").into());
                    }
                    *value = now;
                }
            }
        }
        Ok(Some(page))
    }

    pub(super) fn checkpoint(
        &mut self,
        progress: WorldState,
        chunks: &mut [Voxels],
        bag: Bag,
        changes: &Changes,
    ) -> Result<()> {
        let mut snapshot = self.timers.lock().map_err(|_| "计时器锁损坏")?.clone();
        for (&cell, &(before, after)) in changes {
            let pair = snapshot.entry(cell).or_insert((before, before));
            if pair.1 != before {
                return Err(format!("方块实体 {cell:?} 在提交前已变化").into());
            }
            pair.1 = after;
        }
        self.session.save_batch(progress, chunks, bag, &snapshot)?;
        let mut pending = self.timers.lock().map_err(|_| "计时器锁损坏")?;
        for (cell, (_, saved)) in snapshot {
            // The asynchronous writer may have been overtaken by timer-only steps.
            if let Some(pair) = pending.get_mut(&cell) {
                if changes.contains_key(&cell) || pair.1 == saved {
                    pending.remove(&cell);
                } else {
                    pair.0 = saved;
                }
            }
        }
        Ok(())
    }
}

impl Runtime {
    pub(in crate::world) fn record_timers(&self, changes: &Changes) -> Result<()> {
        let mut pending = self.timers.lock().map_err(|_| "计时器锁损坏")?;
        for (&cell, &(before, after)) in changes {
            debug_assert!(!before.needs_commit(after));
            pending.entry(cell).or_insert((before, before)).1 = after;
        }
        Ok(())
    }

    pub(in crate::world) fn retiring_timers(&self, active: &HashSet<ChunkPos>) -> bool {
        self.timers
            .lock()
            .expect("计时器锁损坏")
            .keys()
            .any(|&[x, _, z]| !active.contains(&ChunkPos::from_block(x, z)))
    }

    pub(in crate::world) fn save_gameplay(&self, bag: Bag, changes: &Changes) -> Result<()> {
        let mut db = self.storage.lock().map_err(|_| "世界会话锁损坏")?;
        let progress = db.session.header.progress;
        db.checkpoint(progress, &mut [], bag, changes)
    }
}

impl CommitHandle {
    pub(in crate::world) fn save_timers(&self) -> Result<()> {
        let mut db = self.0.lock().map_err(|_| "世界会话锁损坏")?;
        if db.timers.lock().map_err(|_| "计时器锁损坏")?.is_empty() {
            return Ok(());
        }
        let header = &db.session.header;
        let (progress, bag) = (header.progress, header.bag);
        db.checkpoint(progress, &mut [], bag, &Changes::new())
    }
}
