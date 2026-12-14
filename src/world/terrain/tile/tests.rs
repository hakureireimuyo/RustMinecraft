use super::*;
use crate::world::terrain::TerrainConfig;
use std::collections::HashMap;

fn synthetic_summary(key: TileKey, error: u16) -> TileSummary {
    TileSummary {
        key,
        height_grid: vec![32; GRID * GRID],
        layers: Vec::new(),
        min_height: 32,
        max_height: 32,
        min_solid: 0,
        max_solid: 32,
        solid_bands: vec![TileSolidBand {
            start: 0,
            end: 32,
            coverage: 1.0,
        }],
        material_weights: vec![(block::GRASS, 1.0)],
        error: TileError {
            max_height_delta: error,
            missing_solid_samples: 0,
            probes: 1,
        },
    }
}

#[test]
fn tile_keys_cover_parent_children_and_negative_origins() {
    let key = TileKey::new(3, -1, 2);
    assert_eq!(key.width_blocks(), 256);
    assert_eq!(key.sample_step(), 8);
    assert_eq!(key.origin(), [-256, 512]);
    let children = key.children().expect("层级 3 仍有子级");
    assert_eq!(children.len(), 4);
    for child in children {
        assert_eq!(child.parent(), Some(key));
        let [ox, oz] = child.origin();
        let [px, pz] = key.origin();
        assert!(ox >= px && ox < px + key.width_blocks());
        assert!(oz >= pz && oz < pz + key.width_blocks());
    }
    assert_eq!(TileKey::new(0, -1, -1).origin(), [-32, -32]);
    assert_eq!(TileKey::new(7, 0, 0).width_blocks(), 4096);
    assert_eq!(TileKey::new(7, 0, 0).sample_step(), 128);
    assert_eq!(TileKey::new(0, 0, 0).children(), None);
    assert_eq!(TileKey::new(7, 0, 0).parent(), None);
    assert_eq!(TileKey::new(0, -1, 2).parent().unwrap().level, 1);
    assert_eq!(
        TileKey::new(0, -1, 2).parent().unwrap().children().unwrap()[0],
        TileKey::new(0, -2, 2)
    );
}

#[test]
fn generated_tile_summary_is_deterministic_and_shared_edges_match() {
    let terrain = Terrain::new(TerrainConfig::from_seed(42));
    let key = TileKey::new(1, 0, 0);
    let a = terrain.tile_summary(key);
    assert_eq!(a, terrain.tile_summary(key));
    assert_eq!(a.height_grid.len(), GRID * GRID);
    assert!(!a.layers.is_empty());
    assert_eq!(a.layers[0].top.len(), GRID * GRID);
    assert_eq!(a.layers[0].bottom.len(), GRID * GRID);
    assert!(a.max_height > 0 && a.max_height <= 512);
    assert!(a.min_height <= a.max_height);
    assert!(!a.solid_bands.is_empty());
    assert!(a.solid_bands.iter().all(|band| band.start < band.end));
    assert!(a.error.probes > 0);
    assert!(a.error.max_height_delta <= a.max_height);
    assert!(a.byte_size() > 0);
    let total_material: f32 = a.material_weights.iter().map(|(_, w)| *w).sum();
    assert!((total_material - 1.0).abs() < 1e-4);
    assert!(a.material_weights.iter().any(|(id, _)| *id == block::GRASS));

    let right = terrain.tile_summary(TileKey::new(1, 1, 0));
    let below = terrain.tile_summary(TileKey::new(1, 0, 1));
    for line in 0..GRID {
        assert_eq!(
            a.height_grid[line * GRID + GRID - 1],
            right.height_grid[line * GRID],
            "相邻瓦片共享竖直边必须使用同一采样坐标"
        );
        assert_eq!(
            a.height_grid[(GRID - 1) * GRID + line],
            below.height_grid[line],
            "相邻瓦片共享水平边必须使用同一采样坐标"
        );
    }
}

#[test]
fn generated_tiles_probe_centers_and_edges_for_error() {
    let terrain = Terrain::new(TerrainConfig::from_seed(42));
    let mut saw_height_error = false;
    for tz in -2..=2 {
        for tx in -2..=2 {
            let summary = terrain.tile_summary(TileKey::new(2, tx, tz));
            assert_eq!(
                summary.error.probes as usize,
                TILE_SAMPLE_CELLS * TILE_SAMPLE_CELLS + 2 * TILE_SAMPLE_CELLS * GRID
            );
            assert!(summary.error.max_height_delta <= summary.max_height);
            saw_height_error |= summary.error.max_height_delta > 0;
        }
    }
    assert!(saw_height_error, "粗采样应至少在一处山脊/谷地探针发现高度误差");
}

#[test]
fn fixed_scene_tile_summary_reads_scene_columns() {
    let scene = Scene::load("occlusion-test").expect("测试场景应存在");
    let key = TileKey::new(0, -1, -1);
    let summary = summarize_scene(&scene, 512, key);
    assert_eq!(summary, summarize_scene(&scene, 512, key));
    assert_eq!(summary.height_grid.len(), GRID * GRID);
    assert!(summary.byte_size() > 0);
}

#[test]
fn tile_selection_refines_to_ready_children_and_honors_budget() {
    let config = TileSelectionConfig {
        camera: [32.0, 24.0, 32.0],
        viewport_height_px: 1080.0,
        vertical_fov_rad: 70.0f32.to_radians(),
        view_radius_blocks: 512.0,
        inner_radius_blocks: 0.0,
        world_height: 512,
        max_tiles: 64,
        near_plane_blocks: 0.5,
    };
    let root = TileKey::new(1, 0, 0);
    let children = root.children().unwrap();
    let mut summaries = HashMap::new();
    summaries.insert(root, synthetic_summary(root, 0));
    for child in children {
        summaries.insert(child, synthetic_summary(child, 0));
    }
    let selection = select_visible_tiles(config, &summaries);
    assert!(!selection.leaves.contains(&root));
    for child in children {
        assert!(selection.leaves.contains(&child));
    }
    assert!(selection.missing_summary > 0, "视野内未缓存的根瓦片应计入缺失");

    let mut budgeted = config;
    budgeted.max_tiles = 2;
    let selection = select_visible_tiles(budgeted, &summaries);
    assert!(selection.leaves.len() <= 2);
    assert!(selection.leaves.contains(&root), "预算不足时必须保留父级覆盖");
    assert!(selection.rejected_budget > 0);
}

#[test]
fn tile_selection_skips_tiles_fully_inside_the_inner_radius() {
    let config = TileSelectionConfig {
        camera: [32.0, 24.0, 32.0],
        viewport_height_px: 1080.0,
        vertical_fov_rad: 70.0f32.to_radians(),
        view_radius_blocks: 512.0,
        inner_radius_blocks: 200.0,
        world_height: 512,
        max_tiles: 64,
        near_plane_blocks: 0.5,
    };
    let root = TileKey::new(1, 0, 0);
    let children = root.children().unwrap();
    let mut summaries = HashMap::new();
    summaries.insert(root, synthetic_summary(root, 0));
    for child in children {
        summaries.insert(child, synthetic_summary(child, 0));
    }
    let selection = select_visible_tiles(config, &summaries);
    assert!(!selection.leaves.contains(&root));
    assert!(
        selection
            .leaves
            .iter()
            .all(|key| !tile_inside_inner(&config, *key))
    );
}

#[test]
fn tile_selection_keeps_parent_when_child_summaries_are_missing() {
    let config = TileSelectionConfig {
        camera: [32.0, 24.0, 32.0],
        viewport_height_px: 1080.0,
        vertical_fov_rad: 70.0f32.to_radians(),
        view_radius_blocks: 512.0,
        inner_radius_blocks: 0.0,
        world_height: 512,
        max_tiles: 16,
        near_plane_blocks: 0.5,
    };
    let root = TileKey::new(1, 0, 0);
    let mut summaries = HashMap::new();
    summaries.insert(root, synthetic_summary(root, 0));
    let selection = select_visible_tiles(config, &summaries);
    assert!(selection.leaves.contains(&root));
    assert!(selection.missing_children >= 1);
}
