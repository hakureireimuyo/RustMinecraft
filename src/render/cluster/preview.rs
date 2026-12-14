use super::{ClusterPos, PartialCluster, Renderer, CLUSTER_CHUNKS, CLUSTER_WIDTH};
use crate::gpu::GpuContext;
use crate::lod::LodLayout;
use crate::preview::Size;
use crate::units::GENERATION_PAGE_X;
use crate::world::{World, mesher};
use glam::Vec3;

/// 棰勮鍥哄畾浣跨敤鍚屼竴濂楀垎灞傦紝涓庢父鎴忛噷鐨勮缃棤鍏炽€?
fn preview_layout() -> LodLayout {
    LodLayout::from_block_radii(8 * GENERATION_PAGE_X as i32, 128 * GENERATION_PAGE_X as i32)
}

fn distance_blocks(cp: ClusterPos, eye: Vec3, height: usize) -> f32 {
    let [x, _, z] = cp.origin();
    let lo = Vec3::new(x as f32, 0.0, z as f32);
    let hi = lo + Vec3::new(CLUSTER_WIDTH as f32, height as f32, CLUSTER_WIDTH as f32);
    eye.distance(eye.clamp(lo, hi))
}

fn bake(world: &World, cp: ClusterPos, greedy: bool, step: i32) -> PartialCluster {
    let mut cluster = PartialCluster::new(step, world.height(), 0);
    for idx in 0..cluster.meshed.len() {
        let data = mesher::build_loaded_mesh(world, cp.chunk_at(idx), greedy, cp.origin(), step)
            .expect("preview extent must be generated before baking");
        cluster.append_mesh(idx, data);
    }
    cluster
}

impl Renderer {
    pub fn bake_preview(&mut self, gpu: &GpuContext, world: &World, size: Size, eye: Vec3) {
        self.upload_bytes = 0;
        if !self.clusters.is_empty() || !self.retired.is_empty() {
            self.retire_all_cluster_meshes();
            self.invalidate_shadows();
            if self.hiz.is_some() {
                self.hiz = Some(crate::render::hiz::HiZ::new(&gpu.device, &self.depth_view, gpu.size()));
            }
        }
        let layout = preview_layout();
        let half = size.half_chunks() / CLUSTER_CHUNKS;
        let side = 2 * half;
        let greedy = self.greedy;
        let workers = std::thread::available_parallelism().map_or(1, |n| n.get()).min(8) as i32;
        std::thread::scope(|scope| {
            let (tx, rx) = std::sync::mpsc::sync_channel(workers as usize);
            for worker in 0..workers {
                let tx = tx.clone();
                let layout = layout.clone();
                scope.spawn(move || {
                    for i in (worker..side * side).step_by(workers as usize) {
                        let cp = ClusterPos { x: i % side - half, z: i / side - half };
                        let step = layout.step_at_blocks(distance_blocks(cp, eye, world.height()));
                        tx.send((cp, bake(world, cp, greedy, step))).expect("preview upload receiver");
                    }
                });
            }
            drop(tx);
            for (cp, mesh) in rx { self.upload_cluster(gpu, cp, mesh); }
        });
    }

    pub fn update_preview(&mut self, gpu: &GpuContext, world: &World, eye: Vec3) {
        let layout = preview_layout();
        let next = self.clusters.iter().filter_map(|(&cp, mesh)| {
            let current = mesh.as_ref()?.step;
            let d = distance_blocks(cp, eye, world.height());
            let step = layout.step_hysteretic_blocks(Some(current), d);
            (current != step).then_some((cp, step, d))
        }).min_by(|a, b| a.2.total_cmp(&b.2));
        // Keep the previous mesh drawable until its replacement is complete.
        if let Some((cp, step, _)) = next {
            let cluster = bake(world, cp, self.greedy, step);
            self.upload_cluster(gpu, cp, cluster);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overview_coarsens_and_descent_restores_detail() {
        let cp = ClusterPos { x: -1, z: 0 };
        let layout = preview_layout();
        let height = crate::units::DEFAULT_WORLD_HEIGHT;
        let far = distance_blocks(cp, Vec3::new(0.0, 2400.0, 1400.0), height);
        let coarse = layout.step_at_blocks(far);
        assert!(coarse > 1);
        let close = distance_blocks(cp, Vec3::new(-24.0, 200.0, 24.0), height);
        assert_eq!(layout.step_hysteretic_blocks(Some(coarse), close), 1);
    }
}
