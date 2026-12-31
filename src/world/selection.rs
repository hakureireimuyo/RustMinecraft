use super::{World, block::StateId};
use glam::Vec3;
use simulation::Hit;

impl World {
    /// Walk cells in ray order. Never select through an unknown section.
    pub(crate) fn pick(&self, origin: Vec3, direction: Vec3) -> Option<([i32; 3], StateId)> {
        let hit = self.target(origin, direction, false)?;
        Some((hit.object.root, hit.object.state))
    }

    pub(crate) fn target(&self, origin: Vec3, direction: Vec3, include_water: bool) -> Option<Hit> {
        interaction_core::target(origin, direction, include_water, self.height(), |cell| {
            self.object_at(cell)
        })
    }
}
