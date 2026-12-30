//! Build each fixture once. A part is one collider, not a render-only approximation.

use super::{
    HZ, Part,
    voxel::{self, Cell, Gate, Grid, RADIUS, VoxelPart},
};
use mc_content::block::{STONE, StateId};
use rapier3d::prelude::{ColliderBuilder, PhysicsWorld, RigidBodyBuilder, RigidBodyHandle, Vector};

#[derive(Clone, Copy)]
pub(super) enum Experiment {
    Impact(f32),
    Spin,
    Drop { restitution: f32 },
    Slide { friction: f32 },
    Tumble,
    Arch { offset: bool },
    Wall { ccd: bool },
    Voxel(Gate),
}

pub(super) const CASES: &[(&str, Experiment)] = &[
    ("center", Experiment::Impact(0.0)),
    ("upper", Experiment::Impact(0.5)),
    ("lower", Experiment::Impact(-0.5)),
    ("spin", Experiment::Spin),
    ("drop", Experiment::Drop { restitution: 0.0 }),
    ("bounce", Experiment::Drop { restitution: 0.8 }),
    ("ice", Experiment::Slide { friction: 0.0 }),
    ("slide", Experiment::Slide { friction: 0.6 }),
    ("tumble", Experiment::Tumble),
    ("arch", Experiment::Arch { offset: false }),
    ("leg", Experiment::Arch { offset: true }),
    ("ccd", Experiment::Wall { ccd: true }),
    ("discrete", Experiment::Wall { ccd: false }),
    ("voxel", Experiment::Voxel(Gate::Stone)),
    ("voxel-open", Experiment::Voxel(Gate::Open)),
    ("voxel-missing", Experiment::Voxel(Gate::Missing)),
    ("voxel-slab", Experiment::Voxel(Gate::Slab { upper: false })),
    ("voxel-upper", Experiment::Voxel(Gate::Slab { upper: true })),
];

pub(super) struct Scene {
    pub world: PhysicsWorld,
    pub bodies: Vec<(&'static str, RigidBodyHandle)>,
    pub parts: Vec<Part>,
    pub grid: Option<Grid>,
}

impl Scene {
    fn new() -> Self {
        let mut world = PhysicsWorld::new();
        world.integration_parameters.dt = 1.0 / HZ as f32;
        world.gravity = Vector::ZERO;
        Self {
            world,
            bodies: Vec::new(),
            parts: Vec::new(),
            grid: None,
        }
    }

    fn body(&mut self, name: &'static str, builder: RigidBodyBuilder) -> usize {
        self.bodies.push((name, self.world.insert_body(builder)));
        self.bodies.len() - 1
    }

    fn part(
        &mut self,
        body: Option<usize>,
        name: impl Into<String>,
        builder: ColliderBuilder,
    ) -> &mut Part {
        let parent = body.map(|i| self.bodies[i].1);
        let id = self
            .world
            .insert_collider(builder.user_data(self.parts.len() as u128), parent);
        let co = &self.world.colliders[id];
        self.parts.push(Part {
            name: name.into(),
            body,
            local: *co.position_wrt_parent().unwrap_or_else(|| co.position()),
            shape: co.shared_shape().clone(),
            friction: co.friction(),
            restitution: co.restitution(),
            voxel: None,
        });
        self.parts.last_mut().unwrap()
    }

    fn floor(&mut self, friction: f32, restitution: f32) {
        self.world.gravity = -9.81 * Vector::Y;
        self.part(
            None,
            "floor",
            ColliderBuilder::cuboid(8.0, 0.2, 3.0)
                .translation(-0.2 * Vector::Y)
                .friction(friction)
                .restitution(restitution),
        );
    }

    fn stone(&mut self, y: i32, z: i32) -> Result<(), String> {
        let state = StateId::default_for(STONE).ok_or("缺少石头方块状态")?;
        if state.collision().boxes().len() != 1 {
            return Err("石墙基准要求石头提供一个碰撞框".into());
        }
        self.block([0, y, z], state, 0.0)
    }

    fn block(
        &mut self,
        cell @ [x, y, z]: Cell,
        state: StateId,
        restitution: f32,
    ) -> Result<(), String> {
        if state.member_offset().is_some() || !state.members().is_empty() {
            return Err(format!("尚不支持多格对象 {} at {cell:?}", state.key()));
        }
        let origin = Vector::from_array(cell.map(|v| v as f32));
        for (index, bounds) in state.collision().boxes().iter().enumerate() {
            let lo = Vector::from_array(bounds.min_vec3().to_array());
            let hi = Vector::from_array(bounds.max_vec3().to_array());
            let half = (hi - lo) / 2.0;
            let center = origin + (lo + hi) / 2.0;
            self.part(
                None,
                format!("{}[{x},{y},{z}]", state.key()),
                ColliderBuilder::cuboid(half.x, half.y, half.z)
                    .translation(center)
                    .friction(0.0)
                    .restitution(restitution),
            )
            .voxel = Some(VoxelPart { cell, state, index });
        }
        Ok(())
    }

    fn voxel_shot(&mut self, grid: Grid, cells: impl Iterator<Item = Cell>) -> Result<(), String> {
        for cell in cells {
            if let Some(state) = grid.state(cell) {
                self.block(cell, state, 0.8)?;
            }
        }
        self.grid = Some(grid);
        let ball = self.body(
            "ball",
            RigidBodyBuilder::dynamic()
                .translation(Vector::new(-3.9375, 16.75, 0.5))
                .linvel(3.75 * Vector::X),
        );
        self.part(
            Some(ball),
            "ball",
            ColliderBuilder::ball(RADIUS)
                .mass(1.0)
                .friction(0.0)
                .restitution(0.8),
        );
        Ok(())
    }

    fn arch(&mut self, offset: bool) -> Result<(), String> {
        self.stone(0, 0)?;
        let z = if offset { 1.5 } else { 0.5 };
        let arch = self.body(
            "arch",
            RigidBodyBuilder::dynamic()
                .translation(Vector::new(-2.0, 0.0, z))
                .linvel(5.0 * Vector::X),
        );
        // The local origin lies in the opening. Rapier derives one COM and inertia from all three parts.
        for (name, z) in [("leg-z", -1.0), ("leg+z", 1.0)] {
            self.part(
                Some(arch),
                name,
                ColliderBuilder::cuboid(0.25, 0.75, 0.2)
                    .translation(Vector::new(0.0, 0.75, z))
                    .friction(0.0),
            );
        }
        self.part(
            Some(arch),
            "beam",
            ColliderBuilder::cuboid(0.25, 0.2, 1.2)
                .translation(1.7 * Vector::Y)
                .friction(0.0),
        );
        Ok(())
    }

    fn wall(&mut self, ccd: bool) -> Result<(), String> {
        // Rapier 0.36 sweeps fast bodies against fixed targets automatically. The body flag
        // only extends the sweep to moving targets; the world switch controls this experiment.
        self.world.integration_parameters.max_ccd_substeps = usize::from(ccd);
        for y in 0..3 {
            for z in -1..=1 {
                self.stone(y, z)?;
            }
        }
        let ball = self.body(
            "ball",
            RigidBodyBuilder::dynamic()
                .translation(Vector::new(-2.0, 1.5, 0.5))
                .linvel(240.0 * Vector::X),
        );
        self.part(
            Some(ball),
            "ball",
            ColliderBuilder::ball(0.125).mass(1.0).friction(0.0),
        );
        Ok(())
    }
}

impl Experiment {
    pub fn steps(self) -> usize {
        match self {
            Self::Impact(_) | Self::Spin | Self::Arch { .. } => HZ,
            Self::Drop { .. } => 3 * HZ,
            Self::Slide { .. } | Self::Voxel(_) => 2 * HZ,
            Self::Tumble => 4 * HZ,
            Self::Wall { ccd: true } => HZ,
            Self::Wall { ccd: false } => 2,
        }
    }

    pub fn build(self) -> Result<Scene, String> {
        let mut scene = Scene::new();
        match self {
            Self::Arch { offset } => scene.arch(offset)?,
            Self::Wall { ccd } => scene.wall(ccd)?,
            Self::Voxel(gate) => scene.voxel_shot(
                Grid::fixture(gate).map_err(|e| format!("体素场景: {e}"))?,
                voxel::cells(),
            )?,
            Self::Impact(height) => {
                let ball = scene.body(
                    "ball",
                    RigidBodyBuilder::dynamic()
                        .translation(Vector::new(-1.75, height, 0.0))
                        .linvel(2.0 * Vector::X),
                );
                scene.part(
                    Some(ball),
                    "ball",
                    ColliderBuilder::ball(0.25)
                        .mass(1.0)
                        .friction(0.0)
                        .restitution(1.0),
                );
                let block = scene.body("box", RigidBodyBuilder::dynamic());
                scene.part(
                    Some(block),
                    "box",
                    ColliderBuilder::cuboid(0.5, 1.0, 0.5)
                        .mass(2.0)
                        .friction(0.0)
                        .restitution(1.0),
                );
            }
            Self::Spin => {
                let block = scene.body(
                    "box",
                    RigidBodyBuilder::dynamic().angvel(Vector::new(1.0, 2.0, 3.0)),
                );
                scene.part(
                    Some(block),
                    "box",
                    ColliderBuilder::cuboid(0.5, 1.0, 1.5).mass(1.0),
                );
            }
            Self::Drop { restitution } => {
                scene.floor(0.0, restitution);
                let ball = scene.body(
                    "ball",
                    RigidBodyBuilder::dynamic().translation(2.25 * Vector::Y),
                );
                scene.part(
                    Some(ball),
                    "ball",
                    ColliderBuilder::ball(0.25)
                        .mass(1.0)
                        .friction(0.0)
                        .restitution(restitution),
                );
            }
            Self::Slide { friction } => {
                scene.floor(friction, 0.0);
                let block = scene.body(
                    "box",
                    RigidBodyBuilder::dynamic()
                        .translation(Vector::new(-1.5, 0.25, 0.0))
                        .linvel(3.0 * Vector::X),
                );
                scene.part(
                    Some(block),
                    "box",
                    ColliderBuilder::cuboid(0.55, 0.25, 0.5)
                        .mass(1.0)
                        .friction(friction),
                );
            }
            Self::Tumble => {
                scene.floor(0.75, 0.0);
                let block = scene.body(
                    "box",
                    RigidBodyBuilder::dynamic()
                        .translation(2.5 * Vector::Y)
                        .rotation(0.62 * Vector::Z),
                );
                scene.part(
                    Some(block),
                    "box",
                    ColliderBuilder::cuboid(0.45, 0.9, 0.5)
                        .mass(1.0)
                        .friction(0.75),
                );
            }
        }
        Ok(scene)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rigid::Record;
    use mc_content::block::DOOR;

    #[test]
    fn nearer_voxel_wins_in_both_collider_orders() {
        let stone = StateId::default_for(STONE).unwrap();
        let run = |order: Vec<Cell>| {
            let grid = Grid::from_cells(order.iter().map(|&c| (c, stone))).unwrap();
            let mut scene = Scene::new();
            scene.voxel_shot(grid, order.into_iter()).unwrap();
            let record = Record::simulate(scene, HZ * 2).unwrap();
            let step = record.first_impulse().unwrap();
            let contact = &record.frames[step].contacts[0];
            let part = record.parts[contact.from].voxel.unwrap();
            assert_eq!(part.cell, [0, 16, 0]);
            (
                step,
                part,
                contact.normal,
                contact.impulse,
                record.last().states[0].com,
            )
        };
        assert_eq!(
            run(vec![[0, 16, 0], [2, 16, 0]]),
            run(vec![[2, 16, 0], [0, 16, 0]])
        );
    }

    #[test]
    fn unsupported_objects_are_not_treated_as_independent_cubes() {
        let mut scene = Scene::new();
        let door = StateId::default_for(DOOR).unwrap();
        assert!(scene.block([0, 16, 0], door, 0.0).is_err());
        assert!(scene.block([0, 17, 0], door.members()[0].1, 0.0).is_err());
        assert!(scene.parts.is_empty());
    }
}
