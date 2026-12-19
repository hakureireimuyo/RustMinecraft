//! S5 远景水平瓦片的 GPU 提交：按帧快照替换叶瓦片，避免父子重复绘制。

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use glam::Vec3;

use crate::camera::Camera;
use crate::gpu::GpuContext;
use crate::render::OriginSlots;
use crate::render::hiz;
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
    pub(super) hiz_id: hiz::Id,
    neighbors: Vec<mesh::EdgeNeighbor>,
    mask: mesh::NearMask,
    joins: Vec<mesh::TerrainJoin>,
}

fn tile_hiz_id(origin: [i32; 3], min_local: [i32; 3], max_local: [i32; 3]) -> hiz::Id {
    [min_local, max_local].map(|p| std::array::from_fn(|axis| origin[axis] + p[axis]))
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
        mut mesh: mesh::TileMesh,
        neighbors: Vec<mesh::EdgeNeighbor>,
        mask: mesh::NearMask,
        joins: Vec<mesh::TerrainJoin>,
    ) -> Option<(Self, u64)> {
        let mut water = Vec::new();
        super::mesh::split_water(&mesh.vertices, &mut mesh.indices, &mut water);
        let opaque_count = mesh.indices.len() as u32;
        mesh.indices.append(&mut water);
        let hiz_id = tile_hiz_id(mesh.origin, mesh.min_local, mesh.max_local);
        let shared = pool.allocate_mesh(
            &gpu.device,
            &gpu.queue,
            &mesh.vertices,
            &mesh.indices,
            opaque_count,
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
                hiz_id,
                neighbors,
                mask,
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
        // 按 256 格分档，额外加载一圈，避免昼夜变化时不断重排远景。
        let visible = self.visibility_blocks(self.time());
        let radius = far_radius_blocks.min((visible / 256.0).ceil() * 256.0 + 256.0);
        let mut config = TileSelectionConfig::for_view(
            camera.position.to_array(),
            gpu.size().1 as f32,
            camera.fov_y,
            radius,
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
        let mut selection = scheduler.visible_selection();
        selection.leaves.sort_unstable();
        let revision = scheduler.revision();
        let source = scheduler.source_version();
        let same_source = self.tile_source == Some(source);
        if same_source && selection.leaves == self.tile_keys && revision == self.tile_revision && !self.near_changed {
            return;
        }
        let summaries = world.tile_scheduler().summaries();
        let (leaves, _) = mesh::enforce_2_to_1(selection.leaves.iter().copied(), summaries);
        let leaf_set: HashSet<_> = leaves.iter().copied().collect();
        let start = Instant::now();
        let mut previous = std::mem::take(&mut self.tile_meshes);
        let mut next = HashMap::with_capacity(leaves.len());
        let mut fresh_keys = Vec::new();
        let mut replaced = Vec::new();
        let mut built = 0usize;
        let mut failed = false;
        for key in leaves {
            let neighbors = mesh::edge_neighbors(key, &leaf_set, &self.near_clusters);
            let reusable = same_source && previous.get(&key)
                .is_some_and(|existing| existing.neighbors == neighbors);
            if reusable && !self.near_changed {
                next.insert(key, previous.remove(&key).unwrap());
                continue;
            }
            let summary = &summaries[&key];
            let mask = mesh::NearMask::new(key, &self.near_clusters);
            let joins = mesh::terrain_joins(summary, &self.near_clusters, &mask, world);
            if reusable && previous[&key].mask == mask && previous[&key].joins == joins {
                next.insert(key, previous.remove(&key).unwrap());
                continue;
            }
            let mut tile = mesh::build_leaf_mesh(
                summary, &mask, &neighbors, summaries,
            );
            tile.append_joins(&joins);
            let Some((uploaded, bytes)) = TileRenderMesh::upload(
                gpu,
                &mut self.tile_pool,
                &mut self.origin_slots,
                tile,
                neighbors,
                mask,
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
            self.tile_source = Some(source);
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::Renderer;
    use crate::settings::Settings;
    use crate::texture::MaterialLibrary;
    use std::path::Path;

    #[test]
    fn tile_hiz_id_uses_world_bounds() {
        assert_eq!(
            tile_hiz_id([-64, 0, 128], [0, 10, 0], [32, 20, 32]),
            [[-64, 10, 128], [-32, 20, 160]]
        );
    }

    #[test]
    #[ignore = "需要可用的 wgpu 离屏设备"]
    fn tile_upload_rollback_and_recovery_across_camera_jumps() {
        let gpu = GpuContext::headless(320, 180);
        let names: Vec<_> = crate::world::block::names().collect();
        let materials = MaterialLibrary::load(&names, Path::new("assets"), None).unwrap();
        let mut renderer = Renderer::new(
            &gpu,
            materials,
            &Settings::default(),
            crate::render::RendererOptions {
                preview: false,
                greedy: true,
                post: false,
                terrain_seed: 42,
            },
        );
        let mut world = World::new(42);
        let mut camera = Camera::new(Vec3::new(-1.0, 100.0, -1.0), 0.0, -0.5);
        let settle = |renderer: &mut Renderer, world: &mut World, camera: &Camera| {
            let deadline = Instant::now() + Duration::from_secs(15);
            loop {
                renderer.update_tiles(&gpu, world, camera, 96.0);
                if world.tile_scheduler().convergence_status(0).converged
                    && renderer.tile_retry_at.is_none()
                {
                    break;
                }
                assert!(Instant::now() < deadline);
                std::thread::yield_now();
            }
            let selection = world.tile_scheduler().visible_selection();
            assert!(!selection.leaves.is_empty());
            assert_eq!(renderer.tile_meshes.len(), selection.leaves.len());
            for key in selection.leaves {
                assert!(renderer.tile_meshes[&key].mesh.index_count > 0);
            }
        };
        settle(&mut renderer, &mut world, &camera);
        camera.position.x = 1.0;
        settle(&mut renderer, &mut world, &camera);
        let snapshot = |renderer: &Renderer| {
            renderer.tile_meshes.iter().map(|(&key, tile)| {
                (key, (tile.mesh.vertex, tile.mesh.index, tile.origin_slot))
            }).collect::<HashMap<_, _>>()
        };
        let before = snapshot(&renderer);
        let committed = renderer.tile_keys();
        camera.position.x = 4096.0;
        // 预先交付整批摘要，确保失败发生在同一批的第二次上传。
        let scheduler = world.tile_scheduler_mut();
        let config = TileSelectionConfig::for_view(
            camera.position.to_array(), 180.0, camera.fov_y, 96.0, 512, 4096,
        );
        scheduler.set_view(config);
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            scheduler.advance(deadline);
            if scheduler.convergence_status(0).converged {
                break;
            }
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        }
        renderer.tile_pool.fail_at_write = Some(renderer.tile_pool.stats().writes + 1);
        renderer.update_tiles(&gpu, &mut world, &camera, 96.0);
        assert!(renderer.tile_retry_at.is_some());
        assert_eq!(renderer.tile_keys(), committed);
        assert_eq!(snapshot(&renderer), before);
        renderer.tile_retry_at = Some(Instant::now());
        settle(&mut renderer, &mut world, &camera);
        assert_ne!(renderer.tile_keys(), committed);
        camera.position.x = 1.0;
        settle(&mut renderer, &mut world, &camera);
        assert_eq!(renderer.tile_keys(), committed);
        let stable = snapshot(&renderer);
        renderer.near_changed = true;
        renderer.update_tiles(&gpu, &mut world, &camera, 96.0);
        assert_eq!(snapshot(&renderer), stable);
        let mut other_world = World::new(43);
        settle(&mut renderer, &mut other_world, &camera);
        assert_ne!(snapshot(&renderer), stable);
    }
}
