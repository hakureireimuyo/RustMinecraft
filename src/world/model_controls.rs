//! Transient instance overrides. Gameplay may sample an animation each frame without
//! changing a saved state, duplicating a mesh or invalidating the terrain mesh cache.
use super::{
    World,
    block::{self, Geometry, Placement, StateId},
};
use glam::{Mat3, Quat, Vec3};
use std::collections::BTreeMap;

pub(crate) const MAX_TARGETS: usize = 512;
pub(crate) type Target = ([i32; 3], StateId, u8);

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct NodePose {
    pub transform: Placement,
    pub emission: Option<f32>,
}

#[derive(Clone, Default, PartialEq)]
pub(crate) struct Controls {
    pub nodes: BTreeMap<Target, NodePose>,
    pub lights: BTreeMap<Target, f32>,
    pub powered: BTreeMap<[i32; 3], StateId>,
}

impl Controls {
    pub fn is_powered(&self, cell: [i32; 3], state: StateId) -> bool {
        state.resolve().model.powered || self.powered.get(&cell) == Some(&state)
    }

    /// Explicit animations take priority over automatic poses in the GPU table.
    pub fn poses(&self) -> BTreeMap<Target, NodePose> {
        let mut poses = self.nodes.clone();
        for (&cell, &state) in &self.powered {
            let model = state.resolve().model;
            if let Geometry::Mesh(nodes) = &model.geometry {
                for i in 0..nodes.len() {
                    if poses.len() >= MAX_TARGETS {
                        return poses;
                    }
                    poses.entry((cell, state, i as u8)).or_insert(NodePose {
                        transform: model.placement,
                        emission: None,
                    });
                }
            }
        }
        poses
    }

    pub fn light(&self, cell: [i32; 3], state: StateId, index: u8) -> Option<(Vec3, f32)> {
        let model = state.resolve().model;
        let lamp = &model.lights[index as usize];
        let intensity = self
            .lights
            .get(&(cell, state, index))
            .copied()
            .unwrap_or_else(|| {
                if self.is_powered(cell, state) {
                    lamp.intensity
                } else {
                    0.
                }
            });
        if intensity == 0. {
            return None;
        }
        let mut pos = Vec3::from_array(lamp.position);
        if let Some(node) = lamp.node
            && let Some(pose) = self.nodes.get(&(cell, state, node))
        {
            let local = block::info(state.block()).model.lights[index as usize].position;
            pos = Vec3::from_array(pose.transform.point(local));
        }
        Some((pos, intensity))
    }
}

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

    /// Absolute local pose relative to the Blender rest mesh. Call repeatedly for animation.
    /// Rotation is around the object's exported origin, then placement is applied.
    pub fn pose_node(
        &mut self,
        cell: [i32; 3],
        name: &str,
        rotation: Quat,
        translation: Vec3,
        emission: Option<f32>,
    ) -> Result<(), String> {
        let mc_simulation::Object { root: cell, state } =
            self.object_at(cell).ok_or("目标对象未完整加载")?;
        let model = state.resolve().model;
        let Geometry::Mesh(nodes) = &model.geometry else {
            return Err("仅网格模型支持节点动作".into());
        };
        let index = nodes
            .iter()
            .position(|n| n.name == name)
            .ok_or("找不到网格节点")?;
        let node = &nodes[index];
        let key = (cell, state, index as u8);
        if !rotation.is_normalized()
            || !translation.is_finite()
            || emission.is_some_and(|gain| !(0.0..=10000.).contains(&gain))
        {
            return Err("节点旋转、位移或自发光倍率无效".into());
        }
        let pivot = Vec3::from_array(node.pivot);
        let base = model.placement;
        let transform = Placement {
            axes: (Mat3::from_cols_array_2d(&base.axes) * Mat3::from_quat(rotation))
                .to_cols_array_2d(),
            offset: base.point((pivot - rotation * pivot + translation).to_array()),
        };
        // Culling uses the full rotated footprint, including cells in adjacent sections.
        let valid = |p| {
            transform
                .point(p)
                .iter()
                .zip(model.cells)
                .all(|(v, size)| (-1e-6..=f32::from(size) + 1e-6).contains(v))
        };
        let meshes = block::mesh_library();
        for i in node.triangles.clone() {
            if !meshes.triangles[i as usize]
                .corners
                .iter()
                .all(|&[a, b, c, ..]| valid([a, b, c]))
            {
                return Err("动作超出占格".into());
            }
        }
        for lamp in &block::info(state.block()).model.lights {
            if lamp.node == Some(key.2) && !valid(lamp.position) {
                return Err("动作使绑定点光源超出占格".into());
            }
        }
        if self.controls.nodes.len() >= MAX_TARGETS && !self.controls.nodes.contains_key(&key) {
            return Err("同时控制的网格节点已达上限".into());
        }
        self.controls.nodes.insert(
            key,
            NodePose {
                transform,
                emission,
            },
        );
        Ok(())
    }

    /// Absolute game intensity. Zero switches only the named light off, independent of the PBR mask.
    pub fn set_model_light(
        &mut self,
        cell: [i32; 3],
        name: &str,
        intensity: f32,
    ) -> Result<(), String> {
        let mc_simulation::Object { root: cell, state } =
            self.object_at(cell).ok_or("目标对象未完整加载")?;
        let index = state
            .resolve()
            .model
            .lights
            .iter()
            .position(|l| &*l.name == name)
            .ok_or("找不到绑定光源")?;
        let key = (cell, state, index as u8);
        if !(0.0..=10000.).contains(&intensity) {
            return Err("光源强度越界".into());
        }
        if self.controls.lights.len() >= MAX_TARGETS && !self.controls.lights.contains_key(&key) {
            return Err("同时控制的光源已达上限".into());
        }
        self.controls.lights.insert(key, intensity);
        Ok(())
    }

    pub fn clear_model_controls(&mut self, cell: [i32; 3]) {
        let cell = self.object_at(cell).map_or(cell, |object| object.root);
        self.controls.nodes.retain(|k, _| k.0 != cell);
        self.controls.lights.retain(|k, _| k.0 != cell);
    }
}
