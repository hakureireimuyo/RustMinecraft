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
    let lit = !item.resolve().model.lights.is_empty();
    StateId::from_key(&format!("torch[lit={lit},mount={mount}]"))
}

fn item_for(state: StateId) -> StateId {
    if state.block() == block::TORCH {
        mounted(state, IVec3::Y).unwrap()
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
        let complete_slab =
            held.block() == block::STONE_SLAB && hit.state == held && hit.normal == IVec3::Y;
        let replace = block::info(hit.state.block()).replaceable && hit.state != held;
        let cell = if complete_slab || replace {
            hit.cell
        } else {
            hit.cell + hit.normal
        };
        let Some(old) = world.state_at(cell.x, cell.y, cell.z) else {
            return Ok(false);
        };
        let mut state = if complete_slab {
            StateId::default_for(block::STONE).unwrap()
        } else if block::info(old.block()).replaceable {
            held
        } else {
            return Ok(false);
        };
        let full = |p: IVec3| {
            world
                .state_at(p.x, p.y, p.z)
                .is_some_and(|s| s.resolve().model.collision == block::Shape::FullCube)
        };
        if held.block() == block::TORCH {
            let normal = if replace { IVec3::Y } else { hit.normal };
            let Some(torch) = mounted(held, normal) else {
                return Ok(false);
            };
            if !full(cell - normal) {
                return Ok(false);
            }
            state = torch;
        } else if block::is_plant(held.block()) && !full(cell - IVec3::Y) {
            return Ok(false);
        }
        if player.overlaps(world, eye, cell, state.resolve().model.collision) {
            return Ok(false);
        }
        world.set_state(cell.to_array(), state)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::{MapKind, coords::ChunkPos, terrain::TerrainConfig};
    use std::time::{Duration, Instant};

    fn load(world: &mut World, x: i32) {
        world.stream(
            ChunkPos::from_block(x, 3),
            0,
            0,
            16,
            16,
            Instant::now() + Duration::from_secs(10),
        );
    }
    fn flat() -> World {
        let mut world = World::open_temporary(
            TerrainConfig::from_seed(42).with_height(512),
            MapKind::Superflat,
        )
        .unwrap();
        load(&mut world, -5);
        world
    }
    #[test]
    fn creative_place_pick_remove_and_revisit() {
        let mut world = flat();
        let mut inv = Inventory::default();
        let eye = Vec3::new(-4.5, 9.5, 3.5);
        let down = Vec3::NEG_Y;
        let act = |world: &mut World, inv: &mut Inventory, eye, dir, action| {
            inv.interact(world, &Movement::Free, eye, dir, action)
                .unwrap()
        };
        assert!(!act(
            &mut world,
            &mut inv,
            eye.with_y(7.62),
            down,
            Action::Place
        ));
        assert!(!act(
            &mut world,
            &mut inv,
            eye.with_y(13.),
            down,
            Action::Remove
        ));
        assert!(act(&mut world, &mut inv, eye, down, Action::Place));
        assert_eq!(world.block_at(-5, 6, 3), block::STONE);
        inv.scroll(1);
        assert_eq!(inv.held().block(), block::TORCH);
        let side = Vec3::new(-1.5, 6.5, 3.5);
        assert!(act(&mut world, &mut inv, side, Vec3::NEG_X, Action::Place));
        assert_eq!(
            world.state_at(-4, 6, 3).unwrap().resolve().key,
            "torch[lit=true,mount=west]"
        );
        inv.scroll(-1);
        assert!(act(&mut world, &mut inv, side, Vec3::NEG_X, Action::Pick));
        assert_eq!(inv.selected, 8);
        assert!(act(&mut world, &mut inv, side, Vec3::NEG_X, Action::Remove));
        load(&mut world, 512);
        assert!(world.state_at(-5, 6, 3).is_none());
        load(&mut world, -5);
        assert_eq!(world.block_at(-5, 6, 3), block::STONE);
        assert_eq!(world.block_at(-4, 6, 3), block::AIR);
        assert!(act(&mut world, &mut inv, eye, down, Action::Remove));
        assert_eq!(world.block_at(-5, 6, 3), block::AIR);
        assert!(inv.catalog.iter().all(|&s| s != StateId::AIR));
    }
    #[test]
    fn slab_top_replaces_one_cell_and_checks_the_completed_cube() {
        let mut world = flat();
        let mut inv = Inventory::default();
        inv.slots[0] = StateId::default_for(block::STONE_SLAB).unwrap();
        let eye = Vec3::new(-4.5, 9.5, 3.5);
        let mut place = |world: &mut World, eye, dir| {
            inv.interact(world, &Movement::Free, eye, dir, Action::Place)
                .unwrap()
        };
        assert!(place(&mut world, eye, Vec3::NEG_Y));
        assert!(!place(&mut world, eye.with_y(6.5 + 1.62), Vec3::NEG_Y));
        assert!(place(&mut world, Vec3::new(-1.5, 6.25, 3.5), Vec3::NEG_X));
        assert_eq!(world.block_at(-4, 6, 3), block::STONE_SLAB);
        assert_eq!(world.block_at(-5, 6, 3), block::STONE_SLAB);
        assert!(place(&mut world, eye, Vec3::NEG_Y));
        load(&mut world, 512);
        load(&mut world, -5);
        assert_eq!(world.block_at(-5, 6, 3), block::STONE);
        assert_eq!(world.block_at(-5, 7, 3), block::AIR);
    }

    #[test]
    fn creative_water_and_slab_selection() {
        let mut world = flat();
        let mut inv = Inventory::default();
        let eye = Vec3::new(-4.5, 9.5, 3.5);
        let mut act = |id, action| {
            inv.slots[0] = StateId::default_for(id).unwrap();
            inv.interact(&mut world, &Movement::Free, eye, Vec3::NEG_Y, action)
                .unwrap()
        };
        assert!(act(block::WATER, Action::Place));
        assert!(act(block::WATER, Action::Remove));
        assert!(act(block::SHORT_GRASS, Action::Place));
        assert!(act(block::STONE_SLAB, Action::Place));
        assert!(!act(block::TORCH, Action::Place));
        assert_eq!(world.block_at(-5, 6, 3), block::STONE_SLAB);
        assert_eq!(
            world.target(eye, Vec3::NEG_Y, false).unwrap().normal,
            IVec3::Y
        );
    }
}
