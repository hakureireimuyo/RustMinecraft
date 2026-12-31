//! One editable moving assembly alongside a stationary reference grid and a dock.
use crate::panel::Camera;
use crate::platform::{B_ORIGIN, WORLD, at, block, interact, platform, set};
use content::block::{self, StateId};
use glam::{DQuat, DVec3, IVec3};
use simulation::{Bag, Cell, FixedStep, Intent, Item, Object, Slot, Stack, Transfer};
use std::collections::BTreeSet;
use std::time::Duration;
use view::{Input, KeyCode, MouseButton, Panel};
use voxel_spaces_core::{Error, Pose, Region, SpaceHit, SpaceId, Spaces, VoxelSpace};

mod check;
mod display;
#[cfg(test)]
mod tests;

const CENTER: Cell = [-3, 0, 0];
const ANCHOR: Cell = [-4, 0, -1];
const CORNER: Cell = [-2, 2, 1];
const TOOLS: [block::BlockId; 5] = [
    block::GLOWSTONE,
    block::STONE,
    block::DOOR,
    block::FURNACE,
    block::STONE_SLAB,
];

fn local_bounds() -> Region {
    Region::new([-8; 3], [9; 3]).unwrap()
}

struct Selection {
    anchor: Cell,
    corner: Cell,
    cells: BTreeSet<Cell>,
}

impl Selection {
    fn between(world: &VoxelSpace, anchor: Cell, corner: Cell) -> Self {
        let a = IVec3::from_array(anchor);
        let b = IVec3::from_array(corner);
        let region = Region::new(a.min(b).to_array(), (a.max(b) + 1).to_array()).unwrap();
        let cells = world
            .occupied()
            .map(|(p, _)| p)
            .filter(|&p| region.contains(p))
            .collect();
        Self {
            anchor,
            corner,
            cells,
        }
    }

    // A partly selected object is completed first. A second toggle removes it as a unit.
    fn toggle(&mut self, object: Object) {
        let Object { root, state } = object;
        let parts =
            std::iter::once(root).chain(state.members().iter().map(|&(delta, _)| at(root, delta)));
        if parts.clone().all(|cell| self.cells.contains(&cell)) {
            for cell in parts {
                self.cells.remove(&cell);
            }
        } else {
            self.cells.extend(parts);
        }
    }

    fn validate(&self, spaces: &Spaces) -> Result<(), Error> {
        spaces.preview_assembly(self.anchor, local_bounds(), self.cells.iter().copied())?;
        Ok(())
    }
}

struct Flight {
    id: SpaceId,
    origin: DVec3,
    pivot: DVec3,
    elapsed: Duration,
}

impl Flight {
    fn pose(&self) -> Pose {
        // A prescribed test trajectory. Keep the pivot fixed in the grid across edits.
        let seconds = self.elapsed.as_secs_f64();
        let angle = std::f64::consts::TAU * (seconds % 16.) / 16.;
        let rise = (seconds / 2.).min(1.);
        let travel = DVec3::new(-rise, 2.5 * rise, 1.5 * angle.sin());
        let rotation = DQuat::from_rotation_y(angle) * DQuat::from_rotation_z(0.2 * angle.sin());
        let center = self.origin + self.pivot + travel;
        Pose::new(center - rotation * self.pivot, rotation).unwrap()
    }
}

enum Mode {
    Build,
    Select(Selection),
    Moving(Flight),
}

pub struct Live {
    spaces: Spaces,
    reference: SpaceId,
    mode: Mode,
    bag: Bag,
    clock: FixedStep,
    paused: bool,
    camera: Camera,
    cursor: Option<Cursor>,
    held: StateId,
    furnace: Option<(SpaceId, Cell)>,
    message: Result<&'static str, Error>,
}

impl Live {
    pub fn new() -> crate::Result<Self> {
        let mut spaces = Spaces::new(Region::new([-8; 3], [8; 3])?);
        platform(&mut spaces, CENTER)?;
        let control = platform(&mut spaces, B_ORIGIN)?;
        let reference = spaces.assemble(at(B_ORIGIN, [-1, 0, -1]), local_bounds(), control)?;
        for x in -1..=2 {
            set(&mut spaces, [x, 0, 0], block(block::STONE))?;
        }
        let selection = Selection::between(spaces.get(WORLD)?, ANCHOR, CORNER);
        let bag = Bag::default()
            .insert(Stack::new(Item::Sand, 8)?)?
            .insert(Stack::new(Item::JungleLog, 4)?)?;
        Ok(Self {
            spaces,
            reference,
            mode: Mode::Select(selection),
            bag,
            clock: FixedStep::default(),
            paused: false,
            camera: Camera::default(),
            cursor: None,
            held: block(TOOLS[0]),
            furnace: None,
            message: Ok("ENTER TO ASSEMBLE"),
        })
    }

    fn assemble(&mut self) -> Result<(), Error> {
        let Mode::Select(selection) = &self.mode else {
            return Ok(());
        };
        let id = self.spaces.assemble(
            selection.anchor,
            local_bounds(),
            selection.cells.iter().copied(),
        )?;
        let origin = IVec3::from_array(selection.anchor).as_dvec3();
        let corner = IVec3::from_array(selection.corner).as_dvec3();
        self.mode = Mode::Moving(Flight {
            id,
            origin,
            pivot: (corner - origin + 1.) * 0.5,
            elapsed: Duration::ZERO,
        });
        Ok(())
    }

    fn dock(&mut self) -> Result<(), Error> {
        let Mode::Moving(flight) = &self.mode else {
            return Ok(());
        };
        let id = flight.id;
        let pose = self.spaces.get(id)?.pose();
        self.spaces
            .set_pose(id, Pose::new(flight.origin, DQuat::IDENTITY)?)?;
        if let Err(error) = self.spaces.disassemble(id) {
            self.spaces.set_pose(id, pose)?;
            return Err(error);
        }
        self.furnace = None;
        self.mode = Mode::Build;
        Ok(())
    }

    fn advance(&mut self, elapsed: Duration) {
        if let Mode::Moving(flight) = &mut self.mode {
            flight.elapsed += elapsed;
            self.spaces
                .set_pose(flight.id, flight.pose())
                .expect("active flight");
        }
        self.spaces.advance(self.clock.advance(elapsed));
    }

    pub fn launch(&mut self, millis: u64) -> Result<(), Error> {
        self.assemble()?;
        self.advance(Duration::from_millis(millis));
        self.message = Ok("ASSEMBLED");
        Ok(())
    }

    fn aimed(&self) -> Option<(SpaceHit, DVec3, DVec3)> {
        let cursor = self.cursor?;
        let camera = self.camera.projection(cursor.width, cursor.height);
        let scale = cursor.width.min(cursor.height) as f32 / camera.span;
        let (right, up, eye) = camera.basis;
        let plane = camera.target
            + (cursor.x - cursor.width as f32 * 0.5) / scale * right
            + (cursor.height as f32 * 0.5 - cursor.y) / scale * up;
        // Cover the entire fixture along this orthographic sightline, including occluders.
        let dir = -eye.as_dvec3().normalize();
        let origin = plane.as_dvec3() - 48. * dir;
        let hit = self.spaces.pick_with_reach(origin, dir, false, 96.)?;
        Some((hit, origin, dir))
    }

    fn select_corner(&mut self, cell: Cell, first: bool) -> Result<&'static str, Error> {
        let anchor = match &self.mode {
            Mode::Moving(_) => return Ok("D DOCK BEFORE SELECTING"),
            Mode::Select(selection) if !first => selection.anchor,
            _ => cell,
        };
        let world = self.spaces.get(WORLD)?;
        self.mode = Mode::Select(Selection::between(world, anchor, cell));
        self.furnace = None;
        Ok("ENTER TO ASSEMBLE")
    }

    fn click(&mut self, button: MouseButton) -> Result<&'static str, Error> {
        let Some((hit, origin, dir)) = self.aimed() else {
            return Ok("AIM AT A BLOCK");
        };
        let object = hit.local.object;
        if let Mode::Select(selection) = &mut self.mode {
            if hit.space != WORLD {
                return Ok("SELECT WORLD CELLS ONLY");
            }
            if button == MouseButton::Left {
                return self.select_corner(hit.local.cell, false);
            }
            selection.toggle(object);
            return Ok("SELECTION UPDATED");
        }
        if button == MouseButton::Left {
            let remove = Intent::Remove {
                cell: hit.local.cell,
                expected: object,
            };
            self.spaces.edit(hit.space, remove, &mut self.bag)?;
            if self.furnace == Some((hit.space, object.root)) {
                self.furnace = None;
            }
            return Ok("REMOVED");
        }
        if object.state.block() == block::FURNACE {
            self.furnace = Some((hit.space, object.root));
            return Ok("FURNACE LINKED");
        }
        interact(&mut self.spaces, origin, dir, hit, self.held, &mut self.bag)?;
        Ok(if object.state.toggled().is_some() {
            "DOOR TOGGLED"
        } else {
            "PLACED"
        })
    }

    fn transfer(&mut self, slot: Slot) -> Result<&'static str, Error> {
        let Some((space, cell)) = self.furnace else {
            return Ok("RIGHT CLICK A FURNACE");
        };
        let action = if slot == Slot::Output {
            Transfer::Withdraw { slot, count: 1 }
        } else {
            let index = self
                .bag
                .slots()
                .iter()
                .position(|s| s.is_some_and(|stack| stack.item() == slot.item()))
                .ok_or(Error::Inventory("OUT OF ITEMS"))?;
            Transfer::Deposit { index, count: 1 }
        };
        self.spaces.transfer(space, cell, &mut self.bag, action)?;
        Ok("TRANSFERRED")
    }

    fn key(&mut self, key: KeyCode) -> Result<&'static str, Error> {
        use KeyCode::*;
        match key {
            KeyA => {
                let Some((hit, _, _)) = self.aimed().filter(|(h, _, _)| h.space == WORLD) else {
                    return Ok("AIM AT A WORLD BLOCK");
                };
                self.select_corner(hit.local.cell, true)
            }
            ArrowUp | ArrowDown if let Mode::Select(selection) = &self.mode => {
                let mut corner = selection.corner;
                corner[1] = (corner[1] + if key == ArrowUp { 1 } else { -1 }).clamp(-8, 7);
                self.select_corner(corner, false)
            }
            Enter if matches!(self.mode, Mode::Select(_)) => {
                self.assemble()?;
                Ok("ASSEMBLED")
            }
            KeyC => {
                if matches!(self.mode, Mode::Select(_)) {
                    self.mode = Mode::Build;
                }
                self.furnace = None;
                Ok("BUILD MODE")
            }
            KeyD if matches!(self.mode, Mode::Moving(_)) => {
                self.dock()?;
                Ok("DOCKED")
            }
            KeyF => self.transfer(Slot::Input),
            KeyG => self.transfer(Slot::Fuel),
            KeyH => self.transfer(Slot::Output),
            _ => self.message,
        }
    }
}

#[derive(Clone, Copy)]
struct Cursor {
    width: usize,
    height: usize,
    x: f32,
    y: f32,
}

impl Panel for Live {
    const TITLE: &'static str = "Voxel spaces | Live assembly | Middle drag to orbit";
    const DRAG_BUTTON: MouseButton = MouseButton::Middle;

    fn draw(&self, width: u32, height: u32) -> Vec<u8> {
        self.render(width.max(640) as usize, height.max(420) as usize)
    }

    fn input(&mut self, event: Input) -> Result<bool, String> {
        use crate::panel::{FOOT, TOP, scene_width};
        use KeyCode::*;
        match event {
            Input::Cursor {
                width,
                height,
                x,
                y,
                ..
            } => {
                let width = scene_width(width.max(640) as usize);
                let height = height.max(420) as usize - TOP - FOOT;
                let y = y - TOP as f32;
                self.cursor = ((0.0..width as f32).contains(&x)
                    && (0.0..height as f32).contains(&y))
                .then_some(Cursor {
                    width,
                    height,
                    x,
                    y,
                });
                self.camera.input(event);
            }
            Input::Key(Space, _) => self.paused = !self.paused,
            Input::Key(ArrowRight, _) if self.paused => self.advance(Duration::from_millis(50)),
            Input::Key(key @ (Digit1 | Digit2 | Digit3 | Digit4 | Digit5), _) => {
                let i = [Digit1, Digit2, Digit3, Digit4, Digit5]
                    .iter()
                    .position(|&k| k == key)
                    .unwrap();
                self.held = block(TOOLS[i]);
            }
            Input::Key(key, _) if key != KeyR => self.message = self.key(key),
            _ => return Ok(self.camera.input(event)),
        }
        Ok(true)
    }

    fn clear_cursor(&mut self) -> bool {
        self.cursor.take().is_some()
    }

    fn press(&mut self, button: MouseButton) -> bool {
        if self.cursor.is_none() || !matches!(button, MouseButton::Left | MouseButton::Right) {
            return false;
        }
        self.message = self.click(button);
        true
    }

    fn tick(&mut self, dt: f32) -> bool {
        if self.paused {
            return false;
        }
        self.advance(Duration::from_secs_f32(dt));
        true
    }
}
