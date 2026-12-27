//! Creative items carry a state, with mounting chosen at placement time.
use crate::{
    player::Movement,
    world::{
        World,
        block::{self, StateId},
    },
};
use glam::{Vec3, Vec3Swizzles};
use mc_simulation::{Intent, item_for};

pub const SLOTS: usize = 9;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Panel {
    Closed,
    Creative,
    Furnace(mc_simulation::Cell),
}

pub struct Inventory {
    pub panel: Panel,
    pub selected: usize,
    pub slots: [StateId; SLOTS],
    pub catalog: Vec<StateId>,
}

impl Default for Inventory {
    fn default() -> Self {
        use block::*;
        Self {
            panel: Panel::Closed,
            selected: 0,
            slots: [
                STONE, DIRT, GRASS, GLASS, JUNGLE_LOG, OAK_LEAVES, GLOWSTONE, STONE_SLAB, TORCH,
            ]
            .map(|id| StateId::default_for(id).unwrap()),
            catalog: StateId::roster().filter(|&s| item_for(s) == s).collect(),
        }
    }
}

#[derive(Clone, Copy)]
pub enum Action {
    Remove,
    Place,
    Pick,
}

impl Inventory {
    pub fn open(&self) -> bool {
        self.panel != Panel::Closed
    }

    pub fn held(&self) -> StateId {
        self.slots[self.selected]
    }
    pub fn scroll(&mut self, steps: i32) {
        self.selected =
            (self.selected as i32 - steps % SLOTS as i32).rem_euclid(SLOTS as i32) as usize;
    }
    pub fn interact(
        &mut self,
        world: &mut World,
        player: &Movement,
        eye: Vec3,
        dir: Vec3,
        action: Action,
    ) -> Result<bool, Box<dyn std::error::Error>> {
        let held = self.held();
        let Some(hit) = world.target(eye, dir, held.block() == block::WATER) else {
            return Ok(false);
        };
        match action {
            Action::Remove => world.apply_edit(Intent::Remove {
                cell: hit.cell,
                expected: hit.object,
            }),
            Action::Pick => {
                let item = item_for(hit.object.state);
                if let Some(index) = self.slots.iter().position(|&s| s == item) {
                    self.selected = index;
                } else {
                    self.slots[self.selected] = item;
                }
                Ok(true)
            }
            Action::Place => world.apply_edit(Intent::Place {
                hit,
                held,
                look_xz: dir.xz(),
                body: player.body(world, eye),
            }),
        }
    }
}

#[cfg(test)]
mod tests;
