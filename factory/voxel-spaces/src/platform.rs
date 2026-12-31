//! Same input, poses and assertions for the text report and the replay.
use super::Result;
use content::block::{self, Facing, StateId};
use glam::{DQuat, DVec3, IVec3, Vec3, Vec3Swizzles};
use simulation::{Bag, Body, COOK_STEPS, Cell, Furnace, Intent, Item, Slot, Stack, Transfer};
use std::f64::consts::FRAC_PI_2;
use voxel_spaces_core::{Error, Pose, Region, SpaceHit, SpaceId, Spaces};

pub const WORLD: SpaceId = SpaceId::WORLD;
const A_ORIGIN: Cell = [-4, 0, 0];
pub const B_ORIGIN: Cell = [4, 0, 0];
const DOOR: Cell = [0, 1, 0];
const TOP: Cell = [0, 2, 0];
const OVEN: Cell = [-1, 1, 0];
const NEW_BLOCK: Cell = [1, 1, -1];
const DOCK_OVEN: Cell = [-3, 1, 4];
pub const OBSTRUCTION: Cell = [-2, 1, 3];

pub struct Frame {
    pub name: &'static str,
    pub spaces: Spaces,
    pub probe: Option<(DVec3, SpaceHit)>,
    pub furnace: Furnace,
}

pub struct Replay {
    pub a: SpaceId,
    pub b: SpaceId,
    pub frames: Vec<Frame>,
}

impl Frame {
    fn record(name: &'static str, spaces: &Spaces, oven: (SpaceId, Cell)) -> Result<Self> {
        let furnace = spaces.get(oven.0)?.furnace(oven.1).ok_or("熔炉丢失")?;
        Ok(Self {
            name,
            spaces: spaces.clone(),
            probe: None,
            furnace,
        })
    }

    pub fn output(&self) -> u8 {
        self.furnace.stack(Slot::Output).map_or(0, Stack::count)
    }

    pub fn blocked(&self) -> bool {
        self.spaces.get(WORLD).unwrap().state(OBSTRUCTION) == Ok(block(block::BASALT))
    }
}

pub fn block(id: block::BlockId) -> StateId {
    StateId::default_for(id).expect("registered fixture block")
}

pub fn at(origin: Cell, cell: Cell) -> Cell {
    (IVec3::from_array(origin) + IVec3::from_array(cell)).to_array()
}

pub fn set(spaces: &mut Spaces, cell: Cell, state: StateId) -> Result<()> {
    spaces.edit(WORLD, Intent::Set { cell, state }, &mut Bag::default())?;
    Ok(())
}

pub fn platform(spaces: &mut Spaces, origin: Cell) -> Result<Vec<Cell>> {
    let mut cells = Vec::new();
    for x in -1..=1 {
        for z in -1..=1 {
            let cell = at(origin, [x, 0, z]);
            set(spaces, cell, block(block::STONE))?;
            cells.push(cell);
        }
    }
    for (cell, id) in [
        (DOOR, block::DOOR),
        (OVEN, block::FURNACE),
        ([0, 1, 1], block::BENCH),
    ] {
        let root = at(origin, cell);
        let state = block(id);
        set(spaces, root, state)?;
        cells.push(root);
        cells.extend(state.members().iter().map(|&(delta, _)| at(root, delta)));
    }
    Ok(cells)
}

fn load_furnace(spaces: &mut Spaces, cell: Cell) -> Result<Furnace> {
    let mut bag = Bag::default();
    for item in [Item::Sand, Item::JungleLog] {
        bag = bag.insert(Stack::new(item, 1)?)?;
        spaces.transfer(
            WORLD,
            cell,
            &mut bag,
            Transfer::Deposit { index: 0, count: 1 },
        )?;
    }
    let reference = spaces.get(WORLD)?.furnace(cell).ok_or("投料后找不到原炉")?;
    spaces.advance(u64::from(COOK_STEPS - 1));
    Ok(reference.advance(u64::from(COOK_STEPS)))
}

pub fn interact(
    spaces: &mut Spaces,
    eye: DVec3,
    dir: DVec3,
    hit: SpaceHit,
    held: StateId,
    bag: &mut Bag,
) -> std::result::Result<(), Error> {
    let pose = spaces.get(hit.space)?.pose();
    let intent = Intent::Place {
        hit: hit.local,
        held,
        look_xz: pose.vector_to_local(dir).as_vec3().xz(),
        // The fixture supplies a local upright actor, independent of passenger physics.
        body: Body {
            feet: pose.point_to_local(eye).as_vec3() - Vec3::Y * 1.6,
            height: 1.8,
            half_width: 0.3,
        },
    };
    spaces.edit(hit.space, intent, bag)
}

pub fn run() -> Result<Replay> {
    let local = Region::new([-4; 3], [5; 3])?;
    let mut spaces = Spaces::new(Region::new([-16; 3], [16; 3])?);
    let cells_a = platform(&mut spaces, A_ORIGIN)?;
    let cells_b = platform(&mut spaces, B_ORIGIN)?;
    let door = block(block::DOOR);
    set(&mut spaces, [0; 3], block(block::STONE))?;
    set(&mut spaces, DOOR, door)?;
    let source = at(A_ORIGIN, OVEN);
    let reference = load_furnace(&mut spaces, source)?;
    let initial = Frame::record("STATIC", &spaces, (WORLD, source))?;
    let a = spaces.assemble(A_ORIGIN, local, cells_a.iter().copied())?;
    let b = spaces.assemble(B_ORIGIN, local, cells_b.iter().copied())?;
    let world = spaces.get(WORLD)?;
    if cells_a
        .iter()
        .chain(&cells_b)
        .any(|&p| world.state(p) != Ok(StateId::AIR))
        || world.furnace(source).is_some()
        || spaces.get(a)?.furnace(OVEN) != Some(initial.furnace)
        || initial.furnace.cook() != COOK_STEPS - 1
    {
        return Err("组装改变了炉进度或原址仍有占格".into());
    }
    let frames = vec![initial, Frame::record("ASSEMBLED", &spaces, (a, OVEN))?];
    let mut replay = Replay { a, b, frames };
    replay.move_and_edit(&mut spaces, reference)?;
    replay.dock(&mut spaces, reference)?;
    Ok(replay)
}

impl Replay {
    fn move_and_edit(&mut self, spaces: &mut Spaces, reference: Furnace) -> Result<()> {
        let (a, b) = (self.a, self.b);
        let tilt = Pose::new(
            DVec3::new(-4.25, 1.5, -1.25),
            DQuat::from_rotation_y(0.6) * DQuat::from_rotation_z(0.3),
        )?;
        spaces.set_pose(a, tilt)?;
        let tilted = Frame::record("IN TRANSIT", spaces, (a, OVEN))?;
        if spaces.disassemble(a) != Err(Error::Misaligned) || tilted.spaces != *spaces {
            return Err("斜姿态解组应整批拒绝".into());
        }
        self.frames.push(tilted);

        // Local (x,y,z) becomes (z-3,y+3,-x-1). Check a hand-derived world ray.
        let turn = DQuat::from_rotation_y(FRAC_PI_2);
        spaces.set_pose(a, Pose::new(DVec3::new(-3., 3., -1.), turn)?)?;
        let eye = DVec3::new(-5., 5.5, -1.5);
        let hit = spaces
            .pick(eye, DVec3::X, false)
            .ok_or("射线未命中 A 的门")?;
        if hit.space != a
            || hit.local.cell != TOP
            || hit.local.object.root != DOOR
            || hit.local.normal != [0, 0, -1]
            || hit.world_normal != DVec3::NEG_X
            || hit.distance != 2.0
            || hit.world_point != DVec3::new(-3., 5.5, -1.5)
        {
            return Err(format!("期望在两格处命中 A 的门上半格，实际 {hit:?}").into());
        }
        let mut picked = Frame::record("PICK DOOR", spaces, (a, OVEN))?;
        picked.probe = Some((eye, hit));
        self.frames.push(picked);
        let mut bag = Bag::default();
        interact(spaces, eye, DVec3::X, hit, block(block::STONE), &mut bag)?;
        let eye = DVec3::new(-3.5, 7., -2.5);
        let deck = spaces
            .pick(eye, DVec3::NEG_Y, false)
            .ok_or("射线未命中 A 的甲板")?;
        if deck.space != a || deck.local.cell != [1, 0, -1] {
            return Err(format!("命中错误的甲板 {deck:?}").into());
        }
        interact(
            spaces,
            eye,
            DVec3::NEG_Y,
            deck,
            block(block::GLOWSTONE),
            &mut bag,
        )?;
        spaces.advance(1);
        let door = block(block::DOOR);
        for (id, grid) in spaces.iter() {
            let state = grid.object(TOP).map_err(Error::from)?.state;
            let (expected, added) = if id == a {
                (door.toggled().unwrap(), block(block::GLOWSTONE))
            } else {
                (door, StateId::AIR)
            };
            if state != expected || grid.state(NEW_BLOCK) != Ok(added) {
                return Err(format!("{id:?} 内的门或新增方块归属错误").into());
            }
        }
        if spaces.iter().count() != 3
            || spaces.get(a)?.furnace(OVEN) != Some(reference)
            || spaces.get(b)?.furnace(OVEN) != Some(Furnace::default())
        {
            return Err("实例数量、炉槽或加工进度偏离静态对照".into());
        }
        self.frames
            .push(Frame::record("EDIT AND SMELT", spaces, (a, OVEN))?);
        Ok(())
    }

    fn dock(&mut self, spaces: &mut Spaces, reference: Furnace) -> Result<()> {
        let (a, b) = (self.a, self.b);
        let turn = DQuat::from_rotation_y(FRAC_PI_2);
        // A member of the rotated bench collides with a static block at the destination.
        spaces.set_pose(a, Pose::new(DVec3::new(-3., 0., 4.), turn)?)?;
        set(spaces, OBSTRUCTION, block(block::BASALT))?;
        let blocked = Frame::record("DOCK BLOCKED", spaces, (a, OVEN))?;
        if spaces.disassemble(a) != Err(Error::Occupied(OBSTRUCTION)) || *spaces != blocked.spaces {
            return Err("目标占用时未整批拒绝或修改了原件".into());
        }
        self.frames.push(blocked);
        set(spaces, OBSTRUCTION, StateId::AIR)?;
        spaces.disassemble(a)?;
        let world = spaces.get(WORLD)?;
        let bench = world.object(OBSTRUCTION).map_err(Error::from)?;
        let open = block(block::DOOR)
            .toggled()
            .unwrap()
            .with_facing(Facing::West)
            .unwrap();
        if spaces.get(a) != Err(Error::MissingSpace(a))
            || spaces.iter().count() != 2
            || world.furnace(DOCK_OVEN) != Some(reference)
            || world.state(DOCK_OVEN)
                != Ok(block(block::FURNACE).with_facing(Facing::West).unwrap())
            || world.object([-3, 2, 3]).map_err(Error::from)?.state != open
            || world.state([-4, 1, 2]) != Ok(block(block::GLOWSTONE))
            || bench.root != [-2, 1, 2]
            || bench.state.facing() != Some(Facing::West)
            || spaces.get(b)? != self.frames[1].spaces.get(b)?
        {
            return Err("回写后的占格、朝向或炉状态不符".into());
        }
        self.frames
            .push(Frame::record("DOCKED", spaces, (WORLD, DOCK_OVEN))?);
        Ok(())
    }

    pub fn inspect(&self) {
        println!("world={WORLD:?} A={:?} B={:?}", self.a, self.b);
        for (i, frame) in self.frames.iter().enumerate() {
            let origin = frame
                .spaces
                .get(self.a)
                .ok()
                .map(|s| s.pose().point_to_world(DVec3::ZERO));
            println!(
                "{i} {} grids={} A={origin:?} cook={} burn={} glass={}",
                frame.name,
                frame.spaces.iter().count(),
                frame.furnace.cook(),
                frame.furnace.burn(),
                frame.output()
            );
            if let Some((eye, hit)) = frame.probe {
                println!("  eye={eye:?} hit={hit:?}");
            }
        }
    }
}
