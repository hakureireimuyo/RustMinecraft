//! Creative items carry a state, with mounting chosen at placement time.
use crate::{
    player::Movement,
    world::{
        World,
        block::{self, StateId},
    },
};
use glam::{IVec3, Vec3};

pub const SLOTS: usize = 9;
pub struct Inventory {
    pub open: bool,
    pub selected: usize,
    pub slots: [StateId; SLOTS],
    pub catalog: Vec<StateId>,
}

fn mounted(item: StateId, normal: IVec3) -> Option<StateId> {
    let mount = match normal {
        IVec3::Y => "floor",
        IVec3::X => "west",
        IVec3::NEG_X => "east",
        IVec3::Z => "north",
        IVec3::NEG_Z => "south",
        _ => return None,
    };
    let lit = item.is_lit();
    StateId::from_key(&format!("torch[lit={lit},mount={mount}]"))
}

fn item_for(state: StateId) -> StateId {
    if let Some(item) = state.with_facing(block::Facing::North) {
        item
    } else if state.block() == block::TORCH {
        mounted(state, IVec3::Y).unwrap()
    } else if state.block() == block::STONE_SLAB {
        StateId::stone_slab(false)
    } else {
        state
    }
}

impl Default for Inventory {
    fn default() -> Self {
        use block::*;
        Self {
            open: false,
            selected: 0,
            slots: [
                STONE, DIRT, GRASS, GLASS, JUNGLE_LOG, OAK_LEAVES, GLOWSTONE, STONE_SLAB, TORCH,
            ]
            .map(|id| StateId::default_for(id).unwrap()),
            catalog: StateId::all()
                .filter(|&s| s != StateId::AIR && item_for(s) == s)
                .collect(),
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
            Action::Remove => return world.set_state(hit.cell.to_array(), StateId::AIR),
            Action::Pick => {
                let item = item_for(hit.state);
                if let Some(index) = self.slots.iter().position(|&s| s == item) {
                    self.selected = index;
                } else {
                    self.slots[self.selected] = item;
                }
                return Ok(true);
            }
            Action::Place => {}
        }
        // Only the horizontal face inside the cell points into the missing half.
        let slab = held.block() == block::STONE_SLAB;
        let fill_hit = slab
            && hit.state.block() == block::STONE_SLAB
            && ((hit.normal == IVec3::Y && hit.state == StateId::stone_slab(false))
                || (hit.normal == IVec3::NEG_Y && hit.state == StateId::stone_slab(true)));
        let replace = block::info(hit.state.block()).replaceable && hit.state != held;
        let cell = if fill_hit || replace {
            hit.cell
        } else {
            hit.cell + hit.normal
        };
        let Some(old) = world.state_at(cell.x, cell.y, cell.z) else {
            return Ok(false);
        };
        let placed = if slab {
            let upper = if fill_hit {
                hit.normal == IVec3::Y
            } else {
                hit.normal == IVec3::NEG_Y || (hit.normal.y == 0 && hit.local_y >= 0.5)
            };
            StateId::stone_slab(upper)
        } else if let Some(oriented) = held.with_facing(block::Facing::toward(-dir.x, -dir.z)) {
            oriented
        } else {
            held
        };
        let mut state = if slab && old.block() == block::STONE_SLAB && old != placed {
            StateId::default_for(block::STONE).unwrap()
        } else if block::info(old.block()).replaceable {
            placed
        } else {
            return Ok(false);
        };
        let full = |p: IVec3| {
            world
                .state_at(p.x, p.y, p.z)
                .is_some_and(|s| s.resolve().model.supports_attachment())
        };
        if held.block() == block::TORCH {
            let normal = if replace { IVec3::Y } else { hit.normal };
            let Some(torch) = mounted(held, normal) else {
                return Ok(false);
            };
            state = torch;
        }
        if let Some(offset) = state.resolve().model.support_offset
            && !full(cell + IVec3::from_array(offset))
        {
            return Ok(false);
        }
        if player.overlaps(world, eye, cell, &state.resolve().model.collision) {
            return Ok(false);
        }
        world.set_state(cell.to_array(), state)
    }
}

#[cfg(test)]
mod tests;
