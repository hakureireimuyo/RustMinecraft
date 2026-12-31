use super::{CLUSTER_CHUNKS, CLUSTER_WIDTH, ClusterPos, Renderer, nearest_ready_cluster};
use crate::lod::near_cluster_coverage_blocks;
use crate::world::World;
use crate::world::coords::ChunkPos;
use crate::world::terrain::tile::TileKey;
use std::collections::HashSet;

#[derive(Default, Debug)]
pub(crate) struct FrameCoverage {
    pub drawable: u64,
    pub empty: u64,
    pub missing: u64,
    pub pending_mesh: usize,
    pub pending_upload: usize,
    pub generation: u64,
}

impl FrameCoverage {
    pub fn complete(&self) -> bool {
        self.drawable + self.empty > 0
            && self.missing == 0
            && self.pending_mesh == 0
            && self.pending_upload == 0
    }
}

impl Renderer {
    /// 排队、建网和上传都已结束。圆形边缘可能还有永远缺邻页的半个聚簇，
    /// 它们交给远景覆盖，最后由 frame_coverage 验证整个目标区域。
    pub(crate) fn near_meshes_settled(&self) -> bool {
        self.mesh_candidates.queue.is_empty()
            && self.mesh_in_flight == 0
            && self.pending_uploads.is_empty()
    }

    pub(crate) fn frame_resources_ready(&self, world: &World) -> bool {
        let scheduler = world.tile_scheduler();
        world.pending_count() == 0
            && world.vegetation().pending_count() == 0
            && world.vegetation().active_count() == 0
            && scheduler.pending_count() == 0
            && scheduler.active_count() == 0
            && self.tile_source == Some(scheduler.source_version())
            && self.tile_selection_revision == scheduler.selection_revision()
            && self.tile_retry_at.is_none()
            && !self.near_changed
            && self.tile_neighbors_settled()
            && (!self.settings.shadows || self.tile_shadows.len() == self.tile_meshes.len())
    }

    /// 出生点附近近景聚簇的建网与上传进度；存在有效网格或明确为空的聚簇都算就绪。
    pub(crate) fn cluster_region_progress(
        &self,
        center: ChunkPos,
        detail_radius_blocks: i32,
    ) -> (usize, usize) {
        let center = ClusterPos::from_chunk(center);
        let radius = detail_radius_blocks.max(0) as f32;
        let rings = (detail_radius_blocks.max(0) / CLUSTER_WIDTH as i32).max(1);
        let (mut ready, mut total) = (0usize, 0usize);
        for dz in -rings..=rings {
            for dx in -rings..=rings {
                let cp = ClusterPos {
                    x: center.x + dx,
                    z: center.z + dz,
                };
                if crate::lod::cluster_ring_distance_blocks((cp.x, cp.z), (center.x, center.z))
                    > radius
                {
                    continue;
                }
                total += 1;
                ready += usize::from(self.clusters.contains_key(&cp));
            }
        }
        (ready, total)
    }

    /// 进图和离屏验收共用。按世界水平投影面积统计，包含视锥外的目标根瓦片。
    pub(crate) fn frame_coverage(&self, world: &World, center: ChunkPos) -> FrameCoverage {
        let mut report = FrameCoverage {
            generation: self.geometry_generation,
            pending_upload: self.pending_uploads.len() + usize::from(self.tile_retry_at.is_some()),
            ..Default::default()
        };
        // 圆形需求边缘可能只加载了聚簇的一部分。仅完整拥有一圈邻居时要求近景建网。
        let radius = near_cluster_coverage_blocks(self.layout().distance_blocks());
        let queued: HashSet<_> = self
            .pending_uploads
            .iter()
            .map(|upload| upload.cp)
            .collect();
        nearest_ready_cluster(ClusterPos::from_chunk(center), radius, |cp| {
            if !self.clusters.contains_key(&cp) && !queued.contains(&cp) {
                let first = cp.first_chunk();
                let ready = (-1..=CLUSTER_CHUNKS).all(|z| {
                    (-1..=CLUSTER_CHUNKS).all(|x| {
                        world
                            .slot(ChunkPos::new(first.x + x, first.z + z))
                            .is_some()
                    })
                });
                if ready {
                    report.pending_mesh += 1;
                }
            }
            false
        });

        let scheduler = world.tile_scheduler();
        let mut stack = scheduler.view_roots();
        while let Some(key) = stack.pop() {
            let width = key.width_blocks();
            let area = (width as u64).pow(2);
            if width <= CLUSTER_WIDTH as i32 {
                let [x, z] = key.origin();
                let cp = ClusterPos::from_chunk(ChunkPos::from_block(x, z));
                // 与 frame.rs 的绘制集合一致。等待新网格时旧聚簇仍覆盖地面。
                let drawn = self
                    .clusters
                    .get(&cp)
                    .and_then(Option::as_ref)
                    .or_else(|| self.retired.get(&cp));
                match drawn {
                    Some(mesh) if mesh.mesh.index_count > 0 => {
                        report.drawable += area;
                        continue;
                    }
                    None if matches!(self.clusters.get(&cp), Some(None)) => {
                        report.empty += area;
                        continue;
                    }
                    _ => {}
                }
            }
            if let Some(tile) = self.tile_meshes.get(&key) {
                if tile.mesh.index_count > 0 {
                    report.drawable += area;
                } else if scheduler
                    .published(key)
                    .is_some_and(|summary| tile.mask.empty_at_level(summary))
                {
                    report.empty += area;
                } else {
                    report.missing += area;
                }
            } else if let Some(children) = TileKey::children(key) {
                stack.extend(children);
            } else {
                report.missing += area;
            }
        }
        report
    }
}
