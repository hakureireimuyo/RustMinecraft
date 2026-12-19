use super::{CLUSTER_CHUNKS, CLUSTER_WIDTH, ClusterPos, Renderer, nearest_ready_cluster};
use crate::lod::near_cluster_coverage_blocks;
use crate::preview::Preview;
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

    /// 只供离屏验收调用。按世界水平投影面积统计，包含视锥外的目标根瓦片。
    pub(crate) fn frame_coverage(
        &self,
        world: &World,
        center: ChunkPos,
        preview: Option<Preview>,
    ) -> FrameCoverage {
        let mut report = FrameCoverage {
            generation: self.geometry_generation,
            pending_upload: self.pending_uploads.len() + usize::from(self.tile_retry_at.is_some()),
            ..Default::default()
        };
        if let Some(profile) = preview {
            let half = profile.size.half_chunks() / CLUSTER_CHUNKS;
            let area = (CLUSTER_WIDTH * CLUSTER_WIDTH) as u64;
            for z in -half..half {
                for x in -half..half {
                    match self.clusters.get(&ClusterPos { x, z }) {
                        Some(Some(mesh)) if mesh.mesh.index_count > 0 => report.drawable += area,
                        Some(None) => report.empty += area,
                        _ => report.missing += area,
                    }
                }
            }
            return report;
        }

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
                    .is_some_and(|summary| summary.max_solid == 0)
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
