//! S5 远景水平瓦片的 GPU 提交：按帧快照替换叶瓦片，避免父子重复绘制。

use std::collections::HashMap;
use std::time::{Duration, Instant};

use glam::Vec3;

use crate::camera::Camera;
use crate::gpu::GpuContext;
use crate::render::OriginSlots;
use crate::render::mesh::{SharedMesh, SharedMeshPool};
use crate::world::World;
use crate::world::terrain::tile::{TileKey, TileSelectionConfig};
use crate::world::terrain::tile::mesh;

pub(super) struct TileRenderMesh {
    pub(super) mesh: SharedMesh,
    pub(super) origin_slot: u32,
    pub(super) origin: [i32; 3],
    pub(super) min_local: Vec3,
    pub(super) max_local: Vec3,
    pub(super) fingerprint: u64,
    joins: Vec<mesh::TerrainJoin>,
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
        joins: Vec<mesh::TerrainJoin>,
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
                joins,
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
        world: &mut World,
        camera: &Camera,
        far_radius_blocks: f32,
    ) {
        let mut config = TileSelectionConfig::for_view(
            camera.position.to_array(),
            gpu.size().1 as f32,
            camera.fov_y,
            far_radius_blocks,
            world.height(),
            4096,
        );
        config.near_clusters = self.near_clusters.clone();
        let scheduler = world.tile_scheduler_mut();
        scheduler.advance_view(config, Instant::now() + Duration::from_millis(2));
        self.tile_far_radius = far_radius_blocks;
        self.tile_frame = self.tile_frame.wrapping_add(1);
        self.tile_pool.reclaim(self.tile_frame);
        if self.tile_retry_at.is_some_and(|time| Instant::now() < time) {
            return;
        }
        self.tile_retry_at = None;
        let selection = scheduler.visible_selection();
        let revision = scheduler.revision();
        if selection.leaves == self.tile_keys && revision == self.tile_revision && !self.near_changed {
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
            let joins = mesh::terrain_joins(&summary, &self.near_clusters, world);
            if previous.get(&key).is_some_and(|existing| {
                existing.fingerprint == fingerprint && existing.joins == joins
            }) {
                next.insert(key, previous.remove(&key).unwrap());
                continue;
            }
            let mut tile = mesh::build_tile_mesh(&summary);
            tile.append_joins(&joins);
            let Some((uploaded, bytes)) = TileRenderMesh::upload(
                gpu,
                &mut self.tile_pool,
                &mut self.origin_slots,
                tile,
                fingerprint,
                joins,
            ) else {
                log::warn!("远景瓦片超出共享页大小，暂停精化: {key:?}");
                failed = true;
                break;
            };
            if let Some(existing) = previous.remove(&key) {
                replaced.push((key, existing));
            }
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
            // 保留已提交的键和版本，给共享池留出回收时间后重试。
            self.tile_retry_at = Some(Instant::now() + Duration::from_millis(250));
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
            self.near_changed = false;
            self.tile_keys = selection.leaves;
            self.tile_revision = revision;
            if changed {
                self.mark_geometry_changed();
                self.invalidate_shadows();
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
