//! 预生成：把配置范围内的地形按游戏内同样的精度分层写进磁盘缓存。
//!
//! 近处（`detail + FULL_MARGIN` 区块）生成完整区块的精确列数据，远处只生成
//! 渲染 LOD 实际需要的采样列；和游戏里流式加载用的是同一张队列。
//! 预生成只关心写盘，所以每批生成完就丢掉内存里的区块，峰值内存只跟批次大小有关。

use super::{ChunkPos, GenerationTarget, World};

const BATCH: usize = 64;

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct BakeStats {
    pub chunks: usize,
    pub full: usize,
    pub surface: usize,
}

impl World {
    /// 生成 `load_radius` 内的全部区块并写入缓存；`progress(已完成, 总数)` 每批调用一次。
    pub fn bake(
        &mut self,
        center: ChunkPos,
        detail_radius_blocks: i32,
        load_radius_blocks: i32,
        mut progress: impl FnMut(usize, usize),
    ) -> BakeStats {
        self.rebuild_queue(center, detail_radius_blocks, load_radius_blocks);
        let total = self.queue.len();
        let mut stats = BakeStats::default();
        while self.cursor < self.queue.len() {
            let end = (self.cursor + BATCH).min(self.queue.len());
            let batch = self.queue[self.cursor..end].to_vec();
            for (_, target) in &batch {
                stats.chunks += 1;
                match target {
                    GenerationTarget::Full => stats.full += 1,
                    GenerationTarget::Surface(_) => stats.surface += 1,
                }
            }
            self.cursor = end;
            self.generate_batch(batch, &mut Vec::new());
            // 预生成只写缓存，不保留整张地图；否则全细节区会常驻几百 MB。
            self.chunks.clear();
            self.memory_bytes = 0;
            self.full_count = 0;
            self.surface_count = 0;
            progress(self.cursor, total);
        }
        stats
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::{Algorithm, CacheKey, ChunkStore, MapKind};
    use crate::world::spec::WorldSpec;
    use crate::world::surface::ColumnStep;

    #[test]
    fn baking_writes_the_same_mixed_precision_layers_as_streaming() {
        let name = format!("bake-test-{}", std::process::id());
        let dir = WorldSpec::dir(&name).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        let terrain = crate::config::terrain(7);
        let key = CacheKey::from_terrain(&terrain, Algorithm::GenerationLod);
        let store = ChunkStore::open(&name, key.clone()).unwrap();
        let mut world = World::with_store(terrain, MapKind::GenerationLod, store);
        let center = ChunkPos::new(0, 0);
        let (detail, load) = (16, 128);
        let stats = world.bake(center, detail, load, |_, _| {});

        // 中心区块是完整精度，远处按渲染 LOD 的步长；不是整张地图全精度。
        let store = ChunkStore::open(&name, key).unwrap();
        let center_surface = store.load(center).unwrap().expect("中心区块已缓存");
        assert_eq!(center_surface.step(), ColumnStep::Exact);
        let far = ChunkPos::new(7, 0);
        let far_surface = store.load(far).unwrap().expect("远处区块已缓存");
        assert!(far_surface.step() as u8 > 1, "远处应使用 LOD 精度");
        assert!(stats.full > 0 && stats.surface > 0);
        assert!(stats.full < stats.chunks);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
