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
use crate::world::terrain::tile::mesh;
use crate::world::terrain::tile::{TileKey, TileSelectionConfig};

/// 摘要流收敛后，用固定每帧上限补齐延迟的邻居接缝，避免一次重建整圈瓦片。
const TILE_NEIGHBOR_REBUILDS_PER_FRAME: usize = 8;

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

/// 邻接判定向外扩一个聚簇宽：瓦片接缝会采样外侧一格的近景状态。
fn tile_touches_near(key: TileKey, dirty: &[(i32, i32)]) -> bool {
    if dirty.is_empty() {
        return true;
    }
    let [ox, oz] = key.origin();
    let width = i64::from(key.width_blocks());
    let size = crate::units::RENDER_CLUSTER_BLOCKS as i64;
    let (min_x, max_x) = (i64::from(ox) - size, i64::from(ox) + width + size);
    let (min_z, max_z) = (i64::from(oz) - size, i64::from(oz) + width + size);
    dirty.iter().any(|&(cx, cz)| {
        let x0 = i64::from(cx) * size;
        let z0 = i64::from(cz) * size;
        x0 + size > min_x && x0 < max_x && z0 + size > min_z && z0 < max_z
    })
}

/// 两个瓦片相接或重叠时，任一方的叶级拓扑变化都可能改变另一方的边界邻居。
fn tiles_touch(a: TileKey, b: TileKey) -> bool {
    let [ax, az] = a.origin();
    let [bx, bz] = b.origin();
    let (aw, bw) = (i64::from(a.width_blocks()), i64::from(b.width_blocks()));
    let (ax, az, bx, bz) = (i64::from(ax), i64::from(az), i64::from(bx), i64::from(bz));
    ax + aw >= bx && bx + bw >= ax && az + aw >= bz && bz + bw >= az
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

fn stage_tile_mesh(
    gpu: &GpuContext,
    pool: &mut SharedMeshPool,
    belt: &mut wgpu::util::StagingBelt,
    encoder: &mut wgpu::CommandEncoder,
    mut mesh: mesh::TileMesh,
) -> Option<SharedMesh> {
    let mut translucent = Vec::new();
    let mut water = Vec::new();
    super::mesh::split_transparent(
        &mesh.vertices,
        &mut mesh.indices,
        &mut translucent,
        &mut water,
    );
    let opaque_count = mesh.indices.len() as u32;
    let translucent_count = translucent.len() as u32;
    mesh.indices.append(&mut translucent);
    mesh.indices.append(&mut water);
    pool.allocate_mesh_staged(
        &gpu.device,
        belt,
        encoder,
        &mesh.vertices,
        &mesh.indices,
        opaque_count,
        translucent_count,
    )
}

impl TileRenderMesh {
    fn upload_staged(
        gpu: &GpuContext,
        pool: &mut SharedMeshPool,
        belt: &mut wgpu::util::StagingBelt,
        encoder: &mut wgpu::CommandEncoder,
        origin_slots: &mut OriginSlots,
        mesh: mesh::TileMesh,
        neighbors: Vec<mesh::EdgeNeighbor>,
        mask: mesh::NearMask,
        joins: Vec<mesh::TerrainJoin>,
        existing_origin_slot: Option<u32>,
    ) -> Option<(Self, u64)> {
        let origin = mesh.origin;
        let min_local_i = mesh.min_local;
        let max_local_i = mesh.max_local;
        let hiz_id = tile_hiz_id(origin, min_local_i, max_local_i);
        let shared = stage_tile_mesh(gpu, pool, belt, encoder, mesh)?;
        let origin_slot = existing_origin_slot.unwrap_or_else(|| origin_slots.alloc(origin));
        let bytes = shared.byte_size;
        Some((
            Self {
                mesh: shared,
                origin_slot,
                origin,
                min_local: Vec3::new(
                    min_local_i[0] as f32,
                    min_local_i[1] as f32,
                    min_local_i[2] as f32,
                ),
                max_local: Vec3::new(
                    max_local_i[0] as f32,
                    max_local_i[1] as f32,
                    max_local_i[2] as f32,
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
        // 按 256 格分档，额外加载一圈；远景驻留半径只跟随当前天气的可见度。
        let visible = self
            .aerial_perspective()
            .map_or(f32::INFINITY, |value| value.visibility);
        let radius = far_radius_blocks.min((visible / 256.0).ceil() * 256.0 + 256.0);
        let mut config = TileSelectionConfig::for_view(
            crate::lod::section_eye(camera.position).to_array(),
            gpu.size().1 as f32,
            camera.fov_y,
            radius,
            world.height(),
            4096,
        );
        config.near_clusters = self.near_clusters.clone();
        let scheduler = world.tile_scheduler_mut();
        let view_changed =
        scheduler.advance_view(config, Instant::now() + Duration::from_millis(2));
        let scheduler_busy = scheduler.active_count() > 0 || scheduler.pending_count() > 0;
        self.tile_far_radius = far_radius_blocks;
        self.tile_frame = self.tile_frame.wrapping_add(1);
        self.tile_pool.reclaim(self.tile_frame);
        if self.tile_retry_at.is_some_and(|time| Instant::now() < time) {
            return;
        }
        self.tile_retry_at = None;
        let revision = scheduler.revision();
        let selection_revision = scheduler.selection_revision();
        let source = scheduler.source_version();
        let same_source = self.tile_source == Some(source);
        let selection_unchanged =
            same_source && !view_changed && selection_revision == self.tile_selection_revision;
        if selection_unchanged && !self.near_changed && self.tile_deferred_neighbors.is_empty() {
            self.tile_revision = revision;
            return;
        }
        let deferred_only =
            selection_unchanged && !self.near_changed && !self.tile_deferred_neighbors.is_empty();
        let dirty_clusters: Vec<_> = if self.near_changed {
            self.near_dirty_clusters.iter().copied().collect()
        } else {
            Vec::new()
        };
        let all_near_dirty = self.near_changed && dirty_clusters.is_empty();
        let selection_leaves = if deferred_only {
            None
        } else {
            let mut selection = scheduler.visible_selection();
            selection.leaves.sort_unstable();
            Some(selection.leaves)
        };
        let summaries = world.tile_scheduler().summaries();
        let leaves = if let Some(selected) = &selection_leaves {
            mesh::enforce_2_to_1(selected.iter().copied(), summaries).0
        } else {
            let mut current: Vec<_> = self.tile_meshes.keys().copied().collect();
            current.sort_unstable();
            current
        };
        let leaf_set: HashSet<_> = leaves.iter().copied().collect();
        let start = Instant::now();
        let mut previous = std::mem::take(&mut self.tile_meshes);
        let mut changed_keys = Vec::new();
        if same_source {
            changed_keys.extend(
                previous
                    .keys()
                    .copied()
                    .filter(|key| !leaf_set.contains(key)),
            );
            changed_keys.extend(
                leaves
                    .iter()
                    .copied()
                    .filter(|key| !previous.contains_key(key)),
            );
        }
        let mut deferred = self.tile_deferred_neighbors.clone();
        let mut next = HashMap::with_capacity(leaves.len());
        let mut fresh_keys = Vec::new();
        let mut replaced = Vec::new();
        let mut built = 0usize;
        let mut neighbor_rebuilds = 0usize;
        let mut failed = false;
        let mut upload_encoder = None;
        for key in leaves {
            let near_dirty =
                self.near_changed && (all_near_dirty || tile_touches_near(key, &dirty_clusters));
            let topology_touches = !changed_keys.is_empty()
                && changed_keys
                    .iter()
                    .any(|&changed| tiles_touch(key, changed));
            let refreshed = world
                .tile_scheduler()
                .refreshed_since(key, self.tile_revision);
            let needs_neighbor_check = refreshed
                || !same_source
                || near_dirty
                || topology_touches
                || (deferred.contains(&key) && !scheduler_busy);
            if same_source
                && !needs_neighbor_check
                && let Some(existing) = previous.remove(&key)
            {
                next.insert(key, existing);
                continue;
            }
            let neighbors = mesh::edge_neighbors(key, &leaf_set, &self.near_clusters);
            let summary = &summaries[&key];
            let existing = (same_source && !refreshed)
                .then(|| previous.get(&key))
                .flatten();
            if let Some(existing) = existing
                && !near_dirty
                && existing.neighbors == neighbors
            {
                deferred.remove(&key);
                next.insert(key, previous.remove(&key).unwrap());
                continue;
            }
            // 未受近景变化影响的瓦片保留原来的遮罩和接缝世界样本，避免每帧重查边界列。
            let stored_mask = existing.filter(|_| !near_dirty).map(|tile| tile.mask);
            let stored_joins = existing
                .filter(|_| !near_dirty)
                .map(|tile| tile.joins.clone());
            let mask = stored_mask.unwrap_or_else(|| mesh::NearMask::new(key, &self.near_clusters));
            let joins = stored_joins
                .unwrap_or_else(|| mesh::terrain_joins(summary, &self.near_clusters, &mask, world));
            if let Some(existing) = existing {
                if existing.mask == mask
                    && existing.neighbors == neighbors
                    && existing.joins == joins
                {
                    deferred.remove(&key);
                next.insert(key, previous.remove(&key).unwrap());
                continue;
            }
                // 摘要仍在大批生成时，现有瓦片的旧接缝继续覆盖；等收敛后再补齐，
                // 避免每出一个父级细分就重建周围一整圈瓦片。
                let neighbor_only = !near_dirty && existing.mask == mask && existing.joins == joins;
                if neighbor_only
                    && (scheduler_busy || neighbor_rebuilds >= TILE_NEIGHBOR_REBUILDS_PER_FRAME)
                {
                    deferred.insert(key);
                    next.insert(key, previous.remove(&key).unwrap());
                    continue;
                }
                if neighbor_only {
                    neighbor_rebuilds += 1;
                }
            }
            let mut tile = mesh::build_leaf_mesh(summary, &mask, &neighbors, summaries);
            tile.append_joins(&joins);
            let encoder = upload_encoder.get_or_insert_with(|| {
                gpu.device
                    .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                        label: Some("tile-upload-encoder"),
                    })
            });
            let existing_slot = previous.get(&key).map(|mesh| mesh.origin_slot);
            let Some((uploaded, bytes)) = TileRenderMesh::upload_staged(
                gpu,
                &mut self.tile_pool,
                &mut self.mesh_upload_belt,
                encoder,
                &mut self.origin_slots,
                tile,
                neighbors,
                mask,
                joins,
                existing_slot,
            ) else {
                log::warn!("远景瓦片超出共享页大小，暂停精化: {key:?}");
                failed = true;
                break;
            };
            if let Some(existing) = previous.remove(&key) {
                replaced.push((key, existing));
            } else {
                fresh_keys.push(key);
            }
            self.upload_bytes += bytes as usize;
            next.insert(key, uploaded);
            deferred.remove(&key);
            built += 1;
        }
        deferred.retain(|key| leaf_set.contains(key));
        if let Some(encoder) = upload_encoder {
            self.mesh_upload_belt.finish_and_recall_on_submit(&encoder);
            gpu.queue.submit(std::iter::once(encoder.finish()));
        }
        if failed {
            for key in fresh_keys {
                if let Some(tile) = next.remove(&key) {
                    self.tile_pool.retire_mesh(tile.mesh, self.tile_frame);
                    self.origin_slots.free(tile.origin_slot);
                }
            }
            for (key, old) in replaced {
                if let Some(updated) = next.remove(&key) {
                    self.tile_pool.retire_mesh(updated.mesh, self.tile_frame);
                }
                previous.insert(key, old);
            }
            previous.extend(next);
            self.tile_meshes = previous;
            // 保留已提交的键和版本，给共享池留出回收时间后重试。
            self.tile_retry_at = Some(Instant::now() + Duration::from_millis(250));
        } else {
            for (_, old) in replaced {
                self.tile_pool.retire_mesh(old.mesh, self.tile_frame);
            }
            let changed = built > 0 || !previous.is_empty();
            for (_, tile) in previous {
                self.tile_pool.retire_mesh(tile.mesh, self.tile_frame);
                self.origin_slots.free(tile.origin_slot);
            }
            self.tile_meshes = next;
            self.near_changed = false;
            self.near_dirty_clusters.clear();
            if let Some(selected) = selection_leaves {
                self.tile_keys = selected;
            }
            self.tile_revision = revision;
            self.tile_selection_revision = selection_revision;
            self.tile_source = Some(source);
            self.tile_deferred_neighbors = deferred;
            if changed {
                self.mark_geometry_changed();
                self.invalidate_shadows();
            }
            if built > 0 {
                log::debug!(
                    "远景瓦片上传: 新建/替换 {built} 块，当前 {}",
                    self.tile_meshes.len()
                );
            }
        }
        self.upload_ms += start.elapsed().as_secs_f32() * 1000.0;
    }

    pub(super) fn tile_keys(&self) -> Vec<TileKey> {
        self.tile_keys.clone()
    }

    pub fn tile_neighbors_settled(&self) -> bool {
        self.tile_deferred_neighbors.is_empty()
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
                show_clouds: true,
            },
        );
        let mut world = World::new(42);
        let mut camera = Camera::new(Vec3::new(-1.0, 100.0, -1.0), 0.0, -0.5);
        let settle = |renderer: &mut Renderer, world: &mut World, camera: &Camera| {
            let deadline = Instant::now() + Duration::from_secs(15);
            loop {
                renderer.update_tiles(&gpu, world, camera, 96.0);
                if world.tile_scheduler().convergence_status(0).converged
                    && renderer.tile_neighbors_settled()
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
                let tile = &renderer.tile_meshes[&key];
                assert!(tile.mesh.index_count > 0);
            }
        };
        settle(&mut renderer, &mut world, &camera);
        camera.position.x = 1.0;
        settle(&mut renderer, &mut world, &camera);
        let snapshot = |renderer: &Renderer| {
            renderer
                .tile_meshes
                .iter()
                .map(|(&key, tile)| (key, (tile.mesh.vertex, tile.mesh.index, tile.origin_slot)))
                .collect::<HashMap<_, _>>()
        };
        let before = snapshot(&renderer);
        let committed = renderer.tile_keys();
        camera.position.x = 4096.0;
        // 预先交付整批摘要，确保失败发生在同一批的第二次上传。
        let scheduler = world.tile_scheduler_mut();
        let config = TileSelectionConfig::for_view(
            camera.position.to_array(),
            180.0,
            camera.fov_y,
            96.0,
            512,
            4096,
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
