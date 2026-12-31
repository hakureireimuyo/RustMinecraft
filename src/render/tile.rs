//! S5 远景水平瓦片的 GPU 提交：按帧快照替换叶瓦片，避免父子重复绘制。

#[cfg(test)]
use std::collections::HashMap;
use std::collections::HashSet;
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

pub(super) struct TileShadow {
    pub(super) mesh: SharedMesh,
    pub(super) min_local: Vec3,
    pub(super) max_local: Vec3,
}

pub(super) struct TileRenderMesh {
    pub(super) mesh: SharedMesh,
    pub(super) origin_slot: u32,
    pub(super) origin: [i32; 3],
    pub(super) min_local: Vec3,
    pub(super) max_local: Vec3,
    pub(super) hiz_id: hiz::Id,
    neighbors: Vec<mesh::EdgeNeighbor>,
    pub(super) mask: mesh::NearMask,
    joins: Vec<mesh::TerrainJoin>,
}

fn tile_hiz_id(origin: [i32; 3], min_local: [i32; 3], max_local: [i32; 3]) -> hiz::Id {
    [min_local, max_local].map(|p| std::array::from_fn(|axis| origin[axis] + p[axis]))
}

// Invert the one-cluster seam margin: probe the dirty cluster and its eight
// neighbors at each level instead of comparing every tile with every cluster.
fn near_frontier(leaves: &HashSet<TileKey>, dirty: &HashSet<(i32, i32)>) -> HashSet<TileKey> {
    if dirty.is_empty() {
        return leaves.clone();
    }
    let size = crate::units::RENDER_CLUSTER_BLOCKS as i64;
    let mut result = HashSet::new();
    for &(cx, cz) in dirty {
        let range = |c: i32, width: i64| {
            let lo = ((i64::from(c) - 1) * size).div_euclid(width);
            let hi = ((i64::from(c) + 2) * size - 1).div_euclid(width);
            lo as i32..=hi as i32
        };
        for level in 0..=crate::lod::TILE_MAX_LEVEL {
            let width = i64::from(crate::lod::tile_width_blocks(level));
            for z in range(cz, width) {
                for x in range(cx, width) {
                    let key = TileKey::new(level, x, z);
                    if leaves.contains(&key) {
                        result.insert(key);
                    }
                }
            }
        }
    }
    result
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
        // 运行中开启增强阴影时，静止相机也要补齐所有驻留瓦片的投影。
        let populate_shadows =
            self.settings.shadows && self.tile_shadows.len() != self.tile_meshes.len();
        let selection_unchanged = same_source
            && !populate_shadows
            && !view_changed
            && selection_revision == self.tile_selection_revision;
        if selection_unchanged && !self.near_changed && self.tile_deferred_neighbors.is_empty() {
            self.tile_revision = revision;
            return;
        }
        let deferred_only =
            selection_unchanged && !self.near_changed && !self.tile_deferred_neighbors.is_empty();
        if deferred_only && scheduler_busy {
            return;
        }
        let start = Instant::now();
        let scheduler = world.tile_scheduler();
        let summaries = scheduler.summaries();
        let mut checks = HashSet::new();
        let mut removed = Vec::new();
        let mut refreshed = HashSet::new();
        let mut seam_changes = HashSet::new();
        let mut patch = None;
        let mut staged = None;
        if !deferred_only {
            if same_source
                && !self.near_changed
                && let Some(delta) = self.tile_selection.patch(
                    scheduler,
                    self.tile_selection_revision,
                    self.tile_revision,
                )
                && let Some((touched, waiting)) =
                    self.tile_topology
                        .stage_edges(&delta.added, &delta.removed, summaries)
            {
                checks = touched;
                removed.extend(&delta.removed);
                refreshed.extend(&delta.refreshed);
                patch = Some((delta, waiting));
            } else {
                let selected = scheduler.visible_selection();
                let (topology, touched) = self.tile_topology.update(&selected.leaves, summaries);
                checks = touched;
                removed.extend(
                    self.tile_topology
                        .leaves
                        .difference(&topology.leaves)
                        .copied(),
                );
                if !same_source {
                    checks.extend(&topology.leaves);
                } else if revision != self.tile_revision {
                    for &key in &topology.leaves {
                        if self.tile_meshes.contains_key(&key)
                            && scheduler.refreshed_since(key, self.tile_revision)
                        {
                            refreshed.insert(key);
                        }
                    }
                }
                let cache = crate::world::terrain::tile::scheduler::SelectionCache::snapshot(
                    scheduler,
                    selected,
                    topology.leaves.len(),
                );
                staged = Some((cache, topology));
            }
        }
        let leaf_set = staged
            .as_ref()
            .map_or(&self.tile_topology.leaves, |(_, t)| &t.leaves);
        if populate_shadows {
            checks.extend(leaf_set);
        }
        for &key in &refreshed {
            mesh::adjacent(key, leaf_set, &mut seam_changes);
        }
        checks.extend(&refreshed);
        checks.extend(&seam_changes);
        let near_changes = if self.near_changed {
            near_frontier(leaf_set, &self.near_dirty_clusters)
        } else {
            HashSet::new()
        };
        checks.extend(&near_changes);
        let mut deferred = self.tile_deferred_neighbors.clone();
        for key in &removed {
            deferred.remove(key);
        }
        if !scheduler_busy {
            checks.extend(&deferred);
        }
        let mut checks: Vec<_> = checks.into_iter().collect();
        checks.sort_unstable();
        // Stage only replacements. Until the entire upload succeeds the old
        // meshes, origin slots and topology remain the committed snapshot.
        let mut uploads = Vec::new();
        let mut shadow_uploads = Vec::new();
        let mut neighbor_rebuilds = 0usize;
        let mut failed = false;
        let mut upload_encoder = None;
        let new_encoder = || {
            gpu.device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("tile-upload-encoder"),
                })
        };
        for key in checks {
            if deferred_only && neighbor_rebuilds >= TILE_NEIGHBOR_REBUILDS_PER_FRAME {
                break;
            }
            let near_dirty = near_changes.contains(&key);
            let seam_dirty = seam_changes.contains(&key);
            let neighbors = mesh::edge_neighbors(key, leaf_set, &self.near_clusters);
            let summary = &summaries[&key];
            let existing = (same_source && !refreshed.contains(&key))
                .then(|| self.tile_meshes.get(&key))
                .flatten();
            if let Some(existing) = existing
                && !populate_shadows
                && !near_dirty
                && !seam_dirty
                && existing.neighbors == neighbors
            {
                deferred.remove(&key);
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
            // 投影与显示网格共享原点和提交边界。邻居换档只重建显示接缝。
            let same_input = existing.is_some_and(|old| old.mask == mask && old.joins == joins);
            if self.settings.shadows && (!same_input || !self.tile_shadows.contains_key(&key)) {
                let shadow = mesh::build_shadow_mesh(summary, &mask, &joins);
                let encoder = upload_encoder.get_or_insert_with(new_encoder);
                let count = shadow.indices.len() as u32;
                let Some(mesh) = self.tile_pool.allocate_mesh_staged(
                    &gpu.device,
                    &mut self.mesh_upload_belt,
                    encoder,
                    &shadow.vertices,
                    &shadow.indices,
                    count,
                    0,
                ) else {
                    log::warn!("远景投影上传失败，暂停精化: {key:?}");
                    failed = true;
                    break;
                };
                self.upload_bytes += mesh.byte_size as usize;
                shadow_uploads.push((
                    key,
                    TileShadow {
                        mesh,
                        min_local: Vec3::from_array(shadow.min_local.map(|v| v as f32)),
                        max_local: Vec3::from_array(shadow.max_local.map(|v| v as f32)),
                    },
                ));
            }
            if let Some(existing) = existing {
                if !seam_dirty && same_input && existing.neighbors == neighbors {
                    deferred.remove(&key);
                    continue;
                }
                // 摘要仍在大批生成时，现有瓦片的旧接缝继续覆盖；等收敛后再补齐，
                // 避免每出一个父级细分就重建周围一整圈瓦片。
                let neighbor_only = !near_dirty && !seam_dirty;
                if neighbor_only
                    && (scheduler_busy || neighbor_rebuilds >= TILE_NEIGHBOR_REBUILDS_PER_FRAME)
                {
                    deferred.insert(key);
                    continue;
                }
                if neighbor_only {
                    neighbor_rebuilds += 1;
                }
            }
            let mut tile = mesh::build_leaf_mesh(summary, &mask, &neighbors, summaries);
            tile.append_joins(&joins);
            let encoder = upload_encoder.get_or_insert_with(new_encoder);
            let existing_slot = self.tile_meshes.get(&key).map(|mesh| mesh.origin_slot);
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
            self.upload_bytes += bytes as usize;
            uploads.push((key, uploaded));
            deferred.remove(&key);
        }
        if let Some(encoder) = upload_encoder {
            self.mesh_upload_belt.finish_and_recall_on_submit(&encoder);
            gpu.queue.submit(std::iter::once(encoder.finish()));
        }
        if failed {
            if let Some((delta, _)) = patch {
                self.tile_topology.replace(&delta.removed, &delta.added);
            }
            for (key, tile) in uploads {
                self.tile_pool.retire_mesh(tile.mesh, self.tile_frame);
                if !self.tile_meshes.contains_key(&key) {
                    self.origin_slots.free(tile.origin_slot);
                }
            }
            for (_, shadow) in shadow_uploads {
                self.tile_pool.retire_mesh(shadow.mesh, self.tile_frame);
            }
            self.tile_retry_at = Some(Instant::now() + Duration::from_millis(250));
        } else {
            let built = uploads.len();
            let changed = built > 0 || !removed.is_empty();
            let shadows_changed = !shadow_uploads.is_empty() || !removed.is_empty();
            for key in removed {
                let tile = self.tile_meshes.remove(&key).unwrap();
                self.tile_pool.retire_mesh(tile.mesh, self.tile_frame);
                if let Some(shadow) = self.tile_shadows.remove(&key) {
                    self.tile_pool.retire_mesh(shadow.mesh, self.tile_frame);
                }
                self.origin_slots.free(tile.origin_slot);
            }
            for (key, shadow) in shadow_uploads {
                if let Some(old) = self.tile_shadows.insert(key, shadow) {
                    self.tile_pool.retire_mesh(old.mesh, self.tile_frame);
                }
            }
            for (key, tile) in uploads {
                if let Some(old) = self.tile_meshes.insert(key, tile) {
                    self.tile_pool.retire_mesh(old.mesh, self.tile_frame);
                }
            }
            self.near_changed = false;
            self.near_dirty_clusters.clear();
            if let Some((selected, topology)) = staged {
                self.tile_selection = selected;
                self.tile_topology = topology;
            } else if let Some((delta, waiting)) = patch {
                self.tile_topology.commit_edges(waiting);
                self.tile_selection.commit(delta);
            }
            self.tile_revision = revision;
            self.tile_selection_revision = selection_revision;
            self.tile_source = Some(source);
            self.tile_deferred_neighbors = deferred;
            if changed {
                self.mark_geometry_changed();
            }
            if shadows_changed {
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

    #[cfg(test)]
    pub(super) fn tile_keys(&self) -> Vec<TileKey> {
        self.tile_selection.keys()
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

    #[test]
    fn dirty_cluster_lookup_matches_expanded_tile_bounds() {
        let mut leaves = HashSet::new();
        for level in 0..=crate::lod::TILE_MAX_LEVEL {
            for x in -9..=9 {
                for z in -9..=9 {
                    leaves.insert(TileKey::new(level, x, z));
                }
            }
        }
        let dirty = HashSet::from([(-3, 2), (2, -1)]);
        let size = crate::units::RENDER_CLUSTER_BLOCKS as i32;
        let expected = leaves
            .iter()
            .copied()
            .filter(|key| {
                let [x, z] = key.origin();
                let w = key.width_blocks();
                dirty.iter().any(|&(cx, cz)| {
                    (cx + 1) * size > x - size
                        && cx * size < x + w + size
                        && (cz + 1) * size > z - size
                        && cz * size < z + w + size
                })
            })
            .collect::<HashSet<_>>();
        assert_eq!(near_frontier(&leaves, &dirty), expected);
    }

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
        let mut gpu = GpuContext::headless(320, 180);
        let materials = MaterialLibrary::builtins();
        let mut renderer = Renderer::new(
            &gpu,
            materials,
            &Settings::default(),
            crate::render::RendererOptions {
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
        assert!(renderer.tile_shadows.is_empty());
        let enhanced = Settings {
            enhanced_lighting: true,
            atmosphere: crate::settings::Air::Clear,
            ..Settings::default()
        };
        let classic = renderer.memory_usage().gpu_tile_bytes;
        renderer.apply_settings(&gpu, &enhanced);
        settle(&mut renderer, &mut world, &camera);
        assert_eq!(renderer.tile_meshes.len(), renderer.tile_shadows.len());
        assert!(renderer.memory_usage().gpu_tile_bytes > classic);
        let snapshot = |renderer: &Renderer| {
            renderer
                .tile_meshes
                .iter()
                .map(|(&key, tile)| {
                    let shadow = renderer.tile_shadows[&key].mesh;
                    (
                        key,
                        (
                            tile.mesh.vertex,
                            tile.mesh.index,
                            tile.origin_slot,
                            shadow.vertex,
                            shadow.index,
                        ),
                    )
                })
                .collect::<HashMap<_, _>>()
        };
        // 模拟延迟接缝需要更新，显示网格换新，投影保留原有分配。
        let key = renderer.tile_keys()[0];
        let display = renderer.tile_meshes[&key].mesh.vertex;
        let shadow = renderer.tile_shadows[&key].mesh.vertex;
        renderer
            .tile_meshes
            .get_mut(&key)
            .unwrap()
            .neighbors
            .clear();
        renderer.tile_deferred_neighbors.insert(key);
        settle(&mut renderer, &mut world, &camera);
        assert_ne!(renderer.tile_meshes[&key].mesh.vertex, display);
        assert_eq!(renderer.tile_shadows[&key].mesh.vertex, shadow);
        let before = snapshot(&renderer);
        let committed = renderer.tile_keys();
        camera.position.x = 4096.0;
        // 预先交付整批摘要，确保多个瓦片同时进入提交。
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
        // 第一块的两份几何已上传，第二块的投影上传失败，整批必须回滚。
        renderer.tile_pool.fail_at_write = Some(renderer.tile_pool.stats().writes + 2);
        renderer.update_tiles(&gpu, &mut world, &camera, 96.0);
        assert!(renderer.tile_retry_at.is_some());
        assert!(!renderer.frame_resources_ready(&world));
        assert_eq!(renderer.tile_keys(), committed);
        assert_eq!(
            renderer.tile_topology.leaves,
            before.keys().copied().collect()
        );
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
        renderer.apply_settings(&gpu, &Settings::default());
        assert!(renderer.tile_shadows.is_empty());
        renderer.apply_settings(&gpu, &enhanced);
        settle(&mut renderer, &mut other_world, &camera);
        assert_eq!(renderer.tile_meshes.len(), renderer.tile_shadows.len());
        renderer.enable_capture(&gpu, 320, 180);
        renderer.set_time(42_600.0);
        renderer.freeze_time(true);
        renderer.update_environment(&other_world, camera.position);
        let stable = snapshot(&renderer);
        assert!(renderer.render(&mut gpu, &camera, Default::default()));
        let cascades = renderer.shadow_cache;
        assert!(cascades.iter().all(Option::is_some));
        for yaw in [std::f32::consts::PI, 0.0] {
            camera.yaw = yaw;
            renderer.update_tiles(&gpu, &mut other_world, &camera, 96.0);
            renderer.invalidate_shadows();
            assert!(renderer.render(&mut gpu, &camera, Default::default()));
            assert_eq!(renderer.shadow_cache, cascades);
            assert_eq!(snapshot(&renderer), stable);
        }
    }
}
