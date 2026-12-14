//! S5 远景水平瓦片的 GPU 提交：按帧快照替换叶瓦片，避免父子重复绘制。

use std::collections::HashMap;
use std::time::Instant;

use bytemuck::{Pod, Zeroable};
use glam::Vec3;
use wgpu::util::DeviceExt;

use crate::gpu::GpuContext;
use crate::render::mesh::{SharedMesh, SharedMeshPool};
use crate::world::terrain::tile::TileKey;
use crate::world::terrain::tile::mesh;
use crate::world::terrain::tile::scheduler::TileScheduler;

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct TileOrigin {
    origin: [i32; 4],
}

pub(super) struct TileRenderMesh {
    pub(super) mesh: SharedMesh,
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

impl TileRenderMesh {
    fn upload(
        gpu: &GpuContext,
        layout: &wgpu::BindGroupLayout,
        pool: &mut SharedMeshPool,
        mesh: mesh::TileMesh,
        fingerprint: u64,
    ) -> Option<(Self, u64)> {
        let label = format!("tile-{}-{}-{}", mesh.key.level, mesh.key.x, mesh.key.z);
        let shared = pool.allocate_mesh(
            &gpu.device,
            &gpu.queue,
            &mesh.vertices,
            &mesh.indices,
        )?;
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
        let bytes = shared.byte_size + std::mem::size_of::<TileOrigin>() as u64;
        Some((
            Self {
                mesh: shared,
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
            bytes,
        ))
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
        self.tile_frame = self.tile_frame.wrapping_add(1);
        self.tile_pool.reclaim(self.tile_frame);
        let selection = scheduler.visible_selection();
        if selection.leaves == self.tile_keys && scheduler.revision() == self.tile_revision {
            return;
        }
        self.tile_keys = selection.leaves.clone();
        self.tile_revision = scheduler.revision();
        let (_, adjusted, _) =
            mesh::adjusted_tile_summaries(&selection, scheduler.summaries());
        let layout = &self.pipelines.cluster_layout;
        let start = Instant::now();
        let mut next = HashMap::with_capacity(adjusted.len());
        let mut built = 0usize;
        for summary in adjusted {
            let key = summary.key;
            let fingerprint = mesh::summary_mesh_fingerprint(&summary);
            if let Some(existing) = self.tile_meshes.remove(&key) {
                if existing.fingerprint == fingerprint {
                    next.insert(key, existing);
                    continue;
                }
                self.tile_pool.retire_mesh(existing.mesh, self.tile_frame);
            }
            let tile = mesh::build_tile_mesh(&summary);
            let Some((uploaded, bytes)) =
                TileRenderMesh::upload(gpu, layout, &mut self.tile_pool, tile, fingerprint)
            else {
                log::warn!("远景瓦片超出共享页大小，跳过: {key:?}");
                continue;
            };
            self.upload_bytes += bytes as usize;
            built += 1;
            next.insert(key, uploaded);
        }
        let obsolete = std::mem::replace(&mut self.tile_meshes, next);
        for (_, mesh) in obsolete {
            self.tile_pool.retire_mesh(mesh.mesh, self.tile_frame);
        }
        if built > 0 {
            log::debug!("远景瓦片上传: 新建/替换 {built} 块，当前 {}", self.tile_meshes.len());
        }
        self.upload_ms += start.elapsed().as_secs_f32() * 1000.0;
    }

    pub(super) fn tile_keys(&self) -> Vec<TileKey> {
        self.tile_keys.clone()
    }
}
