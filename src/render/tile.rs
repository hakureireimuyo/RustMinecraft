//! S5 远景水平瓦片的 GPU 提交：按帧快照替换叶瓦片，避免父子重复绘制。

use std::collections::HashMap;
use std::time::Instant;

use bytemuck::{Pod, Zeroable};
use glam::Vec3;
use wgpu::util::DeviceExt;

use crate::gpu::GpuContext;
use crate::render::mesh::GpuMesh;
use crate::vertex::Vertex;
use crate::world::terrain::tile::TileKey;
use crate::world::terrain::tile::mesh::{TileMesh, build_tile_frame};
use crate::world::terrain::tile::scheduler::TileScheduler;

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct TileOrigin {
    origin: [i32; 4],
}

pub(super) struct TileRenderMesh {
    pub(super) mesh: GpuMesh,
    pub(super) bind_group: wgpu::BindGroup,
    pub(super) origin: [i32; 3],
    pub(super) min_local: Vec3,
    pub(super) max_local: Vec3,
    pub(super) fingerprint: u64,
}

impl TileRenderMesh {
    pub(super) fn relative_offset(&self, anchor: [i32; 3]) -> Vec3 {
        Vec3::new(
            (i64::from(self.origin[0]) - i64::from(anchor[0])) as f32,
            (i64::from(self.origin[1]) - i64::from(anchor[1])) as f32,
            (i64::from(self.origin[2]) - i64::from(anchor[2])) as f32,
        )
    }
}

fn mesh_fingerprint(mesh: &TileMesh) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    let mix = |hash: &mut u64, byte: u8| {
        *hash ^= u64::from(byte);
        *hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    };
    for byte in bytemuck::cast_slice::<Vertex, u8>(&mesh.vertices) {
        mix(&mut hash, *byte);
    }
    for byte in bytemuck::cast_slice::<u32, u8>(&mesh.indices) {
        mix(&mut hash, *byte);
    }
    hash
}

impl TileRenderMesh {
    fn upload(
        gpu: &GpuContext,
        layout: &wgpu::BindGroupLayout,
        mesh: TileMesh,
    ) -> (Self, u64) {
        let fingerprint = mesh_fingerprint(&mesh);
        let label = format!("tile-{}-{}-{}", mesh.key.level, mesh.key.x, mesh.key.z);
        let gpu_mesh = GpuMesh::from_vertices_indices(
            &gpu.device,
            &label,
            &mesh.vertices,
            &mesh.indices,
        );
        let uniform = TileOrigin {
            origin: [mesh.origin[0], mesh.origin[1], mesh.origin[2], 0],
        };
        let buffer_label = format!("{label}-origin");
        let origin_buffer = gpu
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some(&buffer_label),
                contents: bytemuck::bytes_of(&uniform),
                usage: wgpu::BufferUsages::UNIFORM,
            });
        let bind_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some(&buffer_label),
            layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: origin_buffer.as_entire_binding(),
            }],
        });
        let bytes = mesh.vertices.len() * std::mem::size_of::<Vertex>()
            + mesh.indices.len() * std::mem::size_of::<u32>()
            + std::mem::size_of::<TileOrigin>();
        (
            Self {
                mesh: gpu_mesh,
                bind_group,
                origin: mesh.origin,
                min_local: Vec3::new(
                    mesh.min_local[0] as f32,
                    mesh.min_local[1] as f32,
                    mesh.min_local[2] as f32,
                ),
                max_local: Vec3::new(
                    mesh.max_local[0] as f32,
                    mesh.max_local[1] as f32,
                    mesh.max_local[2] as f32,
                ),
                fingerprint,
            },
            bytes as u64,
        )
    }
}

impl super::Renderer {
    /// 帧边界提交：只上传新增或几何发生变化的叶瓦片，旧父子在同一帧被替换。
    pub fn update_tiles(
        &mut self,
        gpu: &GpuContext,
        scheduler: &TileScheduler,
        near_radius_blocks: f32,
        far_radius_blocks: f32,
    ) {
        self.tile_near_radius = near_radius_blocks;
        self.tile_far_radius = far_radius_blocks;
        let selection = scheduler.visible_selection();
        if selection.leaves == self.tile_keys && scheduler.revision() == self.tile_revision {
            return;
        }
        self.tile_keys = selection.leaves.clone();
        self.tile_revision = scheduler.revision();
        let frame = build_tile_frame(&selection, scheduler.summaries());
        let layout = &self.pipelines.cluster_layout;
        let start = Instant::now();
        let mut next = HashMap::with_capacity(frame.meshes.len());
        for mesh in frame.meshes {
            let key = mesh.key;
            let fingerprint = mesh_fingerprint(&mesh);
            if let Some(existing) = self.tile_meshes.remove(&key)
                && existing.fingerprint == fingerprint
            {
                next.insert(key, existing);
                continue;
            }
            let (uploaded, bytes) = TileRenderMesh::upload(gpu, layout, mesh);
            self.upload_bytes += bytes as usize;
            next.insert(key, uploaded);
        }
        self.tile_meshes = next;
        self.upload_ms += start.elapsed().as_secs_f32() * 1000.0;
    }

    pub(super) fn tile_keys(&self) -> Vec<TileKey> {
        self.tile_keys.clone()
    }
}
