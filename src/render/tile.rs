//! S5 远景水平瓦片的 GPU 提交：按帧快照替换叶瓦片，避免父子重复绘制。

use std::collections::HashMap;
use std::time::Instant;

use glam::Vec3;

use crate::gpu::GpuContext;
use crate::render::OriginSlots;
use crate::render::mesh::{SharedMesh, SharedMeshPool};
use crate::world::terrain::tile::TileKey;
use crate::world::terrain::tile::mesh;
use crate::world::terrain::tile::scheduler::TileScheduler;

pub(super) struct TileRenderMesh {
    pub(super) mesh: SharedMesh,
    pub(super) origin_slot: u32,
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
        pool: &mut SharedMeshPool,
        origin_slots: &mut OriginSlots,
        mesh: mesh::TileMesh,
        fingerprint: u64,
    ) -> Option<(Self, u64)> {
        let shared = pool.allocate_mesh(
            &gpu.device,
            &gpu.queue,
            &mesh.vertices,
            &mesh.indices,
        )?;
        let origin_slot = origin_slots.alloc(mesh.origin);
        let bytes = shared.byte_size;
        Some((
            Self {
                mesh: shared,
                origin_slot,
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
        let revision = scheduler.revision();
        if selection.leaves == self.tile_keys && revision == self.tile_revision {
            return;
        }
        let (_, adjusted, _) =
            mesh::adjusted_tile_summaries(&selection, scheduler.summaries());
        let start = Instant::now();
        let mut previous = std::mem::take(&mut self.tile_meshes);
        let mut next = HashMap::with_capacity(adjusted.len());
        let mut fresh_keys = Vec::new();
        let mut replaced = Vec::new();
        let mut built = 0usize;
        let mut failed = false;
        for summary in adjusted {
            let key = summary.key;
            let fingerprint = mesh::summary_mesh_fingerprint(&summary);
            if let Some(existing) = previous.remove(&key) {
                if existing.fingerprint == fingerprint {
                    next.insert(key, existing);
                    continue;
                }
                let tile = mesh::build_tile_mesh(&summary);
                let Some((uploaded, bytes)) = TileRenderMesh::upload(
                    gpu,
                    &mut self.tile_pool,
                    &mut self.origin_slots,
                    tile,
                    fingerprint,
                ) else {
                    previous.insert(key, existing);
                    log::warn!("远景瓦片超出共享页大小，保留旧瓦片: {key:?}");
                    failed = true;
                    break;
                };
                self.upload_bytes += bytes as usize;
                replaced.push((key, existing));
                next.insert(key, uploaded);
                fresh_keys.push(key);
                built += 1;
                continue;
            }
            let tile = mesh::build_tile_mesh(&summary);
            let Some((uploaded, bytes)) = TileRenderMesh::upload(
                gpu,
                &mut self.tile_pool,
                &mut self.origin_slots,
                tile,
                fingerprint,
            ) else {
                log::warn!("远景瓦片超出共享页大小，暂停精化: {key:?}");
                failed = true;
                break;
            };
            self.upload_bytes += bytes as usize;
            next.insert(key, uploaded);
            fresh_keys.push(key);
            built += 1;
        }
        if failed {
            for key in fresh_keys {
                if let Some(mesh) = next.remove(&key) {
                    self.tile_pool.retire_mesh(mesh.mesh, self.tile_frame);
                    self.origin_slots.free(mesh.origin_slot);
                }
            }
            for (key, old) in replaced {
                previous.insert(key, old);
            }
            previous.extend(next);
            self.tile_meshes = previous;
            // 同一视角与版本不再反复尝试失败的上传，继续绘制已就绪的父级/旧瓦片。
            self.tile_keys = selection.leaves.clone();
            self.tile_revision = revision;
        } else {
            for (_, old) in replaced {
                self.tile_pool.retire_mesh(old.mesh, self.tile_frame);
                self.origin_slots.free(old.origin_slot);
            }
            let changed = built > 0 || !previous.is_empty();
            for (_, mesh) in previous {
                self.tile_pool.retire_mesh(mesh.mesh, self.tile_frame);
                self.origin_slots.free(mesh.origin_slot);
            }
            self.tile_meshes = next;
            self.tile_keys = selection.leaves.clone();
            self.tile_revision = revision;
            if changed {
                self.mark_geometry_changed();
            }
            if built > 0 {
                log::debug!("远景瓦片上传: 新建/替换 {built} 块，当前 {}", self.tile_meshes.len());
            }
        }
        self.upload_ms += start.elapsed().as_secs_f32() * 1000.0;
    }

    pub(super) fn tile_keys(&self) -> Vec<TileKey> {
        self.tile_keys.clone()
    }
}
