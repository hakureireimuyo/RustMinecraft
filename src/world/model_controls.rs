//! Attach controls to the current root and discard overrides for replaced or unloaded cells.
use super::World;
use glam::{Quat, Vec3};
use interaction_core::Target;
pub(crate) use interaction_core::{Controls, MAX_TARGETS};

impl World {
    // Replacing a page can also detach a supported neighbour. Preserve animations
    // belonging to unmodified cells, and release the slots of unloaded instances.
    pub(super) fn prune_model_controls(&mut self) {
        if self.controls.nodes.is_empty() && self.controls.lights.is_empty() {
            return;
        }
        let mut controls = std::mem::take(&mut self.controls);
        let current = |&([x, y, z], state, _): &Target| self.state_at(x, y, z) == Some(state);
        controls.nodes.retain(|key, _| current(key));
        controls.lights.retain(|key, _| current(key));
        self.controls = controls;
    }

    pub fn pose_node(
        &mut self,
        cell: [i32; 3],
        name: &str,
        rotation: Quat,
        translation: Vec3,
        emission: Option<f32>,
    ) -> Result<(), String> {
        let object = self.object_at(cell).ok_or("目标对象未完整加载")?;
        self.controls
            .pose_node(object, name, rotation, translation, emission)
    }

    pub fn set_model_light(
        &mut self,
        cell: [i32; 3],
        name: &str,
        intensity: f32,
    ) -> Result<(), String> {
        let object = self.object_at(cell).ok_or("目标对象未完整加载")?;
        self.controls.set_model_light(object, name, intensity)
    }

    pub fn clear_model_controls(&mut self, cell: [i32; 3]) {
        let cell = self.object_at(cell).map_or(cell, |object| object.root);
        self.controls.clear_model_controls(cell);
    }
}
