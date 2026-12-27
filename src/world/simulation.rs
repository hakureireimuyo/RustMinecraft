//! Only live machines with pending work participate in the fixed step.
use super::{
    Chunk, ChunkPos, ChunkSlot, World,
    block::{EntityKind, StateId},
    database::Changes,
    model_controls::Controls,
};
use mc_simulation::{Bag, Cell, FixedStep, Furnace, Stack, Transfer};
use std::{
    collections::{BTreeSet, HashSet},
    time::Duration,
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

#[derive(Default)]
pub(super) struct Simulation {
    pub(super) bag: Bag,
    clock: FixedStep,
    working: BTreeSet<Cell>,
    pub(super) active: HashSet<ChunkPos>,
}

impl Simulation {
    pub(super) fn update_region(
        &mut self,
        center: ChunkPos,
        full: &HashSet<ChunkPos>,
        pinned: &HashSet<ChunkPos>,
    ) {
        // A larger detail radius may keep more full pages resident. It must not
        // extend gameplay time to the additional pages.
        const RADIUS: i64 = 4;
        self.active.clear();
        self.active.extend(full.iter().copied().filter(|p| {
            let x = i64::from(p.x) - i64::from(center.x);
            let z = i64::from(p.z) - i64::from(center.z);
            pinned.contains(p) || x * x + z * z <= RADIUS * RADIUS
        }));
    }

    fn index(&mut self, controls: &mut Controls, cell: Cell, state: StateId, f: Furnace) {
        if f.working() {
            self.working.insert(cell);
        } else {
            self.working.remove(&cell);
        }
        if f.burn() > 0 {
            controls.powered.insert(cell, state);
        } else {
            controls.powered.remove(&cell);
        }
    }

    pub(super) fn attach(&mut self, controls: &mut Controls, chunk: &Chunk) {
        let sections = chunk.sections();
        let side = sections.side();
        for (&cell @ [x, y, z], &f) in &chunk.entities {
            let y = y as usize;
            let state = sections
                .voxel_state(
                    y / side,
                    [ChunkPos::local_x(x), y % side, ChunkPos::local_z(z)],
                )
                .expect("entity root validated at load");
            self.index(controls, cell, state, f);
        }
    }

    pub(super) fn detach(&mut self, controls: &mut Controls, chunk: &Chunk) {
        for cell in chunk.entities.keys() {
            self.working.remove(cell);
            controls.powered.remove(cell);
        }
    }
}

impl World {
    pub(crate) fn bag(&self) -> Bag {
        self.simulation.bag
    }

    pub(crate) fn give(&mut self, stack: Stack) -> Result<()> {
        self.save_bag(self.bag().insert(stack)?)
    }

    pub(crate) fn discard(&mut self, index: usize, count: u8) -> Result<()> {
        self.save_bag(self.bag().discard(index, count)?)
    }

    fn save_bag(&mut self, bag: Bag) -> Result<()> {
        self.database
            .as_ref()
            .ok_or("NO PLAY SESSION")?
            .save_gameplay(bag, &Changes::new())?;
        self.simulation.bag = bag;
        Ok(())
    }

    pub(crate) fn furnace(&self, cell @ [x, y, z]: Cell) -> Result<Furnace> {
        let pos = ChunkPos::from_block(x, z);
        if !self.simulation.active.contains(&pos) {
            return Err("CHUNK NOT ACTIVE".into());
        }
        let state = self.state_at(x, y, z).ok_or("CHUNK NOT READY")?;
        if state.definition().entity != Some(EntityKind::Furnace) || state.member_offset().is_some()
        {
            return Err("NO FURNACE".into());
        }
        Ok(self
            .chunk(pos)
            .unwrap()
            .entities
            .get(&cell)
            .copied()
            .unwrap_or_default())
    }

    pub(crate) fn transfer(&mut self, cell: Cell, action: Transfer) -> Result<()> {
        let old = self.furnace(cell)?;
        let (next, bag) = old.transfer(self.bag(), action)?;
        self.publish_machines(bag, Changes::from([(cell, (old, next))]))
    }

    pub(crate) fn advance_simulation(&mut self, elapsed: Duration) -> Result<()> {
        let steps = self.simulation.clock.advance(elapsed);
        if steps == 0 || self.simulation.working.is_empty() {
            return Ok(());
        }
        let mut changes = Changes::new();
        for &cell @ [x, _, z] in &self.simulation.working {
            let pos = ChunkPos::from_block(x, z);
            if self.simulation.active.contains(&pos) {
                let old = self.chunk(pos).expect("indexed full page").entities[&cell];
                changes.insert(cell, (old, old.advance(steps)));
            }
        }
        if !changes.is_empty() {
            self.publish_machines(self.bag(), changes)?;
        }
        Ok(())
    }

    fn publish_machines(&mut self, bag: Bag, changes: Changes) -> Result<()> {
        let db = self.database.as_ref().ok_or("NO PLAY SESSION")?;
        if bag != self.bag() || changes.values().any(|&(old, next)| old.needs_commit(next)) {
            db.save_gameplay(bag, &changes)?;
        } else {
            db.record_timers(&changes)?;
        }
        self.simulation.bag = bag;
        for (cell @ [x, y, z], (old, next)) in changes {
            let pos = ChunkPos::from_block(x, z);
            if old.working() != next.working() || (old.burn() > 0) != (next.burn() > 0) {
                let state = self.state_at(x, y, z).expect("indexed entity root");
                self.simulation.index(&mut self.controls, cell, state, next);
            }
            let Some(ChunkSlot::Full(chunk)) = self.chunks.get_mut(&pos) else {
                unreachable!("only resident roots can change")
            };
            if next == Furnace::default() {
                chunk.entities.remove(&cell);
            } else {
                chunk.entities.insert(cell, next);
            }
        }
        Ok(())
    }
}
