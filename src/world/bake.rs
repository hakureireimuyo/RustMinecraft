//! 预生成：把配置范围内的地形按游戏内同样的精度分层写进磁盘缓存。
//!
//! 与流式加载共用需求队列。自然地形始终保存精确列，超平坦的均匀地层可按渲染网格压缩。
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
        let queue = self.queue_entries(center, detail_radius_blocks, load_radius_blocks);
        let total = queue.len();
        let mut stats = BakeStats::default();
        let mut cursor = 0usize;
        while cursor < total {
            let end = (cursor + BATCH).min(total);
            let batch = &queue[cursor..end];
            for (_, target) in batch {
                stats.chunks += 1;
                match target {
                    GenerationTarget::Full => stats.full += 1,
                    GenerationTarget::Surface(_) => stats.surface += 1,
                }
            }
            cursor = end;
            self.generate_batch(batch.iter().copied(), &mut Vec::new());
            // 预生成只写缓存，不保留整张地图；否则全细节区会常驻几百 MB。
            self.chunks.clear();
            self.controls = Default::default();
            self.memory_bytes = 0;
            self.full_count = 0;
            self.surface_count = 0;
            progress(cursor, total);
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
    fn baking_natural_terrain_preserves_exact_columns_at_every_distance() {
        let name = format!("bake-test-{}", std::process::id());
        let dir = WorldSpec::dir(&name).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        let terrain = crate::config::terrain(7);
        let key = CacheKey::from_terrain(&terrain, Algorithm::Natural);
        let store = ChunkStore::open(&name, key.clone()).unwrap();
        let mut world = World::with_store(terrain, MapKind::Natural, store);
        let center = ChunkPos::new(0, 0);
        let (detail, load) = (16, 128);
        let stats = world.bake(center, detail, load, |_, _| {});

        let store = ChunkStore::open(&name, key).unwrap();
        let center_surface = store.load(center).unwrap().expect("中心区块已缓存");
        assert_eq!(center_surface.step(), ColumnStep::Exact);
        let far = ChunkPos::new(7, 0);
        let far_surface = store.load(far).unwrap().expect("远处区块已缓存");
        assert_eq!(far_surface.step(), ColumnStep::Exact);
        assert!(stats.full > 0 && stats.surface > 0);
        assert!(stats.full < stats.chunks);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
