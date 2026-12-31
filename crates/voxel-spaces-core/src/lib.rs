//! Independent resident voxel grids sharing a world frame and a gameplay clock.

mod migration;
mod pose;
mod space;
#[cfg(test)]
mod tests;

pub use pose::Pose;
pub use space::{Region, VoxelSpace};

use content::block::StateId;
use glam::{DVec3, IVec3};
use simulation::{Bag, Cell, Hit, Intent, Object, Rejected, Transfer};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct SpaceId(u64);

impl SpaceId {
    pub const WORLD: Self = Self(0);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    InvalidBounds,
    InvalidPose,
    FixedWorld,
    MissingSpace(SpaceId),
    Rule(Rejected),
    Inventory(&'static str),
    NoFurnace(Cell),
    EmptySelection,
    Outside(Cell),
    PartialObject(Cell),
    BrokenSupport(Cell),
    Misaligned,
    Unrepresentable(Cell),
    Occupied(Cell),
}

impl From<Rejected> for Error {
    fn from(value: Rejected) -> Self {
        Self::Rule(value)
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidBounds => write!(f, "体素空间各轴长度必须为正"),
            Self::InvalidPose => write!(f, "位移或旋转四元数无效"),
            Self::FixedWorld => write!(f, "主世界固定在世界原点"),
            Self::MissingSpace(id) => write!(f, "找不到空间 {id:?}"),
            Self::Rule(reason) => write!(f, "格网操作被拒绝 {reason:?}"),
            Self::Inventory(reason) => write!(f, "物品交接失败 {reason}"),
            Self::NoFurnace(cell) => write!(f, "{cell:?} 没有熔炉"),
            Self::EmptySelection => write!(f, "选区内没有方块"),
            Self::Outside(cell) => write!(f, "{cell:?} 超出格网范围"),
            Self::PartialObject(root) => write!(f, "选区只包含了 {root:?} 的部分占格"),
            Self::BrokenSupport(cell) => write!(f, "迁移会使 {cell:?} 失去支撑"),
            Self::Misaligned => write!(f, "局部格网与主世界未对齐"),
            Self::Unrepresentable(cell) => write!(f, "无法表达 {cell:?} 旋转后的方块姿态"),
            Self::Occupied(cell) => write!(f, "目标格 {cell:?} 已占用"),
        }
    }
}

impl std::error::Error for Error {}

#[derive(Clone, Copy, Debug)]
pub struct SpaceHit {
    pub space: SpaceId,
    pub local: Hit,
    pub distance: f64,
    pub world_point: DVec3,
    pub world_normal: DVec3,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Spaces {
    grids: BTreeMap<SpaceId, VoxelSpace>,
    next_id: u64,
}

impl Spaces {
    pub fn new(world_bounds: Region) -> Self {
        let world = VoxelSpace::new(world_bounds, Pose::IDENTITY);
        Self {
            grids: BTreeMap::from([(SpaceId::WORLD, world)]),
            next_id: 1,
        }
    }

    pub fn iter(&self) -> impl Iterator<Item = (SpaceId, &VoxelSpace)> {
        self.grids.iter().map(|(&id, space)| (id, space))
    }

    pub fn get(&self, id: SpaceId) -> Result<&VoxelSpace, Error> {
        self.grids.get(&id).ok_or(Error::MissingSpace(id))
    }

    fn get_mut(&mut self, id: SpaceId) -> Result<&mut VoxelSpace, Error> {
        self.grids.get_mut(&id).ok_or(Error::MissingSpace(id))
    }

    pub fn add_local(&mut self, bounds: Region, pose: Pose) -> SpaceId {
        self.insert(VoxelSpace::new(bounds, pose))
    }

    fn insert(&mut self, grid: VoxelSpace) -> SpaceId {
        let id = SpaceId(self.next_id);
        self.next_id = self.next_id.checked_add(1).expect("space id exhausted");
        self.grids.insert(id, grid);
        id
    }

    pub fn set_pose(&mut self, id: SpaceId, pose: Pose) -> Result<(), Error> {
        if id == SpaceId::WORLD {
            return Err(Error::FixedWorld);
        }
        self.get_mut(id)?.pose = pose;
        Ok(())
    }

    /// Hit, look and body in a placement intent are expressed in the addressed grid.
    pub fn edit(&mut self, id: SpaceId, intent: Intent, bag: &mut Bag) -> Result<(), Error> {
        self.get_mut(id)?.edit(intent, bag)
    }

    pub fn transfer(
        &mut self,
        id: SpaceId,
        cell: Cell,
        bag: &mut Bag,
        action: Transfer,
    ) -> Result<(), Error> {
        self.get_mut(id)?.transfer(cell, bag, action)
    }

    pub fn advance(&mut self, steps: u64) {
        for grid in self.grids.values_mut() {
            for furnace in grid.furnaces.values_mut() {
                *furnace = furnace.advance(steps);
            }
        }
    }

    /// Rigid transforms preserve ray distances. Equal distances prefer the older grid.
    pub fn pick(&self, origin: DVec3, direction: DVec3, include_water: bool) -> Option<SpaceHit> {
        self.pick_with_reach(origin, direction, include_water, interaction_core::REACH)
    }

    /// A workstation camera can cover a longer segment than the player's reach.
    pub fn pick_with_reach(
        &self,
        origin: DVec3,
        direction: DVec3,
        include_water: bool,
        reach: f64,
    ) -> Option<SpaceHit> {
        let direction = direction.try_normalize()?;
        if !origin.is_finite() || !reach.is_finite() || reach < 0. {
            return None;
        }
        self.iter()
            .filter_map(|(space, grid)| {
                let pose = grid.pose;
                let eye = pose.point_to_local(origin);
                if grid.bounds.distance(eye) > reach {
                    return None;
                }
                let (local, distance) = interaction_core::target_in_grid(
                    eye,
                    pose.vector_to_local(direction),
                    include_water,
                    reach,
                    grid.bounds.min.y..grid.bounds.max.y,
                    |cell| {
                        if grid.bounds.contains(cell) {
                            grid.object(cell).ok()
                        } else {
                            // The ray can start outside the finite platform.
                            Some(Object {
                                root: cell,
                                state: StateId::AIR,
                            })
                        }
                    },
                )?;
                Some(SpaceHit {
                    space,
                    local,
                    distance,
                    world_point: origin + direction * distance,
                    world_normal: pose.vector_to_world(IVec3::from_array(local.normal).as_dvec3()),
                })
            })
            .min_by(|a, b| {
                a.distance
                    .total_cmp(&b.distance)
                    .then(a.space.cmp(&b.space))
            })
    }
}
