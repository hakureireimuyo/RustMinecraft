//! Shared placements followed by a sorted, sparse table of per-instance overrides.
use crate::world::{
    World,
    block::{Placement, StateId},
    model_controls::MAX_TARGETS,
};
use bytemuck::{Pod, Zeroable};
use glam::{Mat3, Quat, Vec3};

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Pod, Zeroable)]
struct Pose {
    key: [i32; 4],
    rotation: [f32; 4],
    offset_emission: [f32; 4],
}

impl Pose {
    fn new(key: [i32; 4], transform: Placement, gain: f32) -> Self {
        Self {
            key,
            rotation: Quat::from_mat3(&Mat3::from_cols_array_2d(&transform.axes)).to_array(),
            offset_emission: Vec3::from_array(transform.offset).extend(gain).to_array(),
        }
    }
}

pub(super) struct ModelPoses {
    pub buffer: wgpu::Buffer,
    data: Vec<Pose>,
    dirty: bool,
}

impl ModelPoses {
    const BASE: usize = StateId::COUNT + 1;
    pub fn new(device: &wgpu::Device) -> Self {
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("model-poses"),
            size: ((Self::BASE + MAX_TARGETS) * size_of::<Pose>()) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut data = vec![Pose::zeroed()];
        data[0].key[0] = Self::BASE as i32;
        data.extend(StateId::all().map(|state| {
            let m = state.resolve().model;
            Pose::new([0; 4], m.placement, if m.powered { 1. } else { 0. })
        }));
        Self {
            buffer,
            data,
            dirty: true,
        }
    }

    pub fn refresh(&mut self, world: &World) -> bool {
        let nodes = &world.controls.nodes;
        let mut changed = self.data.len() != Self::BASE + nodes.len();
        self.data.resize(Self::BASE + nodes.len(), Pose::zeroed());
        self.data[0].key[1] = nodes.len() as i32;
        for (slot, (&([x, y, z], state, node), pose)) in
            self.data[Self::BASE..].iter_mut().zip(nodes)
        {
            let target = (state.slot() << 8) as i32 | i32::from(node);
            let next = Pose::new([x, y, z, target], pose.transform, pose.emission);
            changed |= *slot != next;
            *slot = next;
        }
        self.dirty |= changed;
        changed
    }

    pub fn upload(&mut self, queue: &wgpu::Queue) {
        if std::mem::take(&mut self.dirty) {
            queue.write_buffer(&self.buffer, 0, bytemuck::cast_slice(&self.data));
        }
    }
}
