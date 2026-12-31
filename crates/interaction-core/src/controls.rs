//! Transient instance overrides. Gameplay may sample an animation each frame without
//! changing a saved state, duplicating a mesh or invalidating the terrain mesh cache.
use content::block::{self, Geometry, Placement, StateId};
use glam::{Quat, Vec3};
use simulation::Object;
use std::collections::BTreeMap;

pub const MAX_TARGETS: usize = 512;
pub type Target = ([i32; 3], StateId, u8);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NodePose {
    pub transform: Placement,
    pub emission: Option<f32>,
}

#[derive(Clone, Default, PartialEq)]
pub struct Controls {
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
        let lamp = model.lights.get(index as usize)?;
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
        let mut pos = lamp.position;
        if let Some(node) = lamp.node
            && let Some(pose) = self.nodes.get(&(cell, state, node))
        {
            let local = block::info(state.block()).model.lights[index as usize].position;
            pos = pose.transform.point(local);
        }
        Some((pos, intensity))
    }

    /// Absolute local pose relative to the Blender rest mesh. Call repeatedly for animation.
    /// Rotation is around the object's exported origin, then placement is applied.
    pub fn pose_node(
        &mut self,
        object: Object,
        name: &str,
        rotation: Quat,
        translation: Vec3,
        emission: Option<f32>,
    ) -> Result<(), String> {
        let Object { root: cell, state } = object;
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
        let transform = model
            .placement
            .around_pivot(node.pivot, rotation, translation);
        // Culling uses the full rotated footprint, including cells in adjacent sections.
        let max = Vec3::from_array(model.cells.map(f32::from));
        let valid = |p: Vec3| {
            let moved = transform.point(p);
            moved.cmpge(Vec3::splat(-1e-6)).all() && moved.cmple(max + 1e-6).all()
        };
        let meshes = block::mesh_library();
        for i in node.triangles.clone() {
            if !meshes.triangles[i as usize]
                .corners
                .iter()
                .all(|&[a, b, c, ..]| valid(Vec3::new(a, b, c)))
            {
                return Err("动作超出占格".into());
            }
        }
        for lamp in &block::info(state.block()).model.lights {
            if lamp.node == Some(key.2) && !valid(lamp.position) {
                return Err("动作使绑定点光源超出占格".into());
            }
        }
        if self.nodes.len() >= MAX_TARGETS && !self.nodes.contains_key(&key) {
            return Err("同时控制的网格节点已达上限".into());
        }
        self.nodes.insert(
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
        object: Object,
        name: &str,
        intensity: f32,
    ) -> Result<(), String> {
        let Object { root: cell, state } = object;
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
        if self.lights.len() >= MAX_TARGETS && !self.lights.contains_key(&key) {
            return Err("同时控制的光源已达上限".into());
        }
        self.lights.insert(key, intensity);
        Ok(())
    }

    pub fn clear_model_controls(&mut self, cell: [i32; 3]) {
        self.nodes.retain(|k, _| k.0 != cell);
        self.lights.retain(|k, _| k.0 != cell);
    }
}
