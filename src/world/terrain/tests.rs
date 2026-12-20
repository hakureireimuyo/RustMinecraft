//! 游戏适配层的回归测试：验证共享生成器仍能驱动原有植被、区块和瓦片摘要。

mod cave_lod;

use super::*;
use crate::world::block;
use crate::world::chunk::Chunk;
use crate::world::coords::ChunkPos;
use crate::world::surface::{ColumnStep, SolidSpan};
use crate::world::vegetation::{
    PlantSource, SurfaceKey, VegetationSource, WorldXZ, fixture_feature,
};

#[test]
fn lavender_fixture_is_compatible_with_terrain_scale_and_masks() {
    let source = PlantSource::fixture(42);
    let feature = fixture_feature(42);
    assert_eq!(feature.center, [1024.0, 1024.0]);
    assert_eq!(feature.radii, [240.0, 130.0]);
    assert_eq!(feature.rotation_deg, 37.0);
    assert_eq!(feature.base_density, 0.75);
    let min_ground = source.support().ground_height(1024.0 - 240.0, 1024.0);
    let max_ground = source.support().ground_height(1024.0 + 240.0, 1024.0);
    assert!(min_ground < max_ground && min_ground > 100.0 && max_ground < 150.0);
    let island = source.support().island_surface_y(1060.0, 1040.0).unwrap();
    assert!(island > max_ground + 100.0);
    let ground = SurfaceKey::ground();
    for point in [
        WorldXZ::new(1030.0, 950.0),
        WorldXZ::new(1110.0, 1070.0),
        WorldXZ::new(940.0, 1085.0),
    ] {
        assert_eq!(source.sample_point(ground, point).density, 0.0);
    }
    let canopy = source.sample_point(ground, WorldXZ::new(1020.0, 920.0)).density;
    assert!(canopy > 0.0 && canopy < 0.15);
    assert_eq!(
        source
            .sample_point(
                SurfaceKey::floating_island(island as u16),
                WorldXZ::new(1060.0, 1040.0),
            )
            .density,
        0.0
    );
}

#[test]
fn shared_surface_sampling_matches_full_chunk_voxels() {
    let terrain = Terrain::new(TerrainConfig::from_seed(1234));
    let pos = ChunkPos::new(-2, 1);
    let surface = terrain.generate_surface(pos);
    let full = Chunk::from_surface(
        terrain.generate_surface(pos),
        crate::units::DEFAULT_WORLD_HEIGHT,
    );
    assert_eq!(full.sections().cube_bytes(), 0, "未物化前不分配稠密立方块");
    assert_eq!(surface.max_y(), full.max_y());
    for y in 0..crate::units::DEFAULT_WORLD_HEIGHT {
        for z in 0..crate::units::GENERATION_PAGE_Z {
            for x in 0..crate::units::GENERATION_PAGE_X {
                assert_eq!(surface.get(x, y, z), full.get(x, y, z));
            }
        }
    }
}
