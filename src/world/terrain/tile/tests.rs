use super::*;
use crate::world::surface::Surface;
use crate::world::terrain::{TerrainConfig, push_span};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

fn synthetic_summary(key: TileKey, error: u16) -> TileSummary {
    TileSummary {
        key,
        forest: Default::default(),
        patches: Vec::new(),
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
            entrance_error: 0,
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
fn tile_materials_follow_individual_columns_and_compress_uniform_layers() {
    struct Mixed;
    impl TileColumnSampler for Mixed {
        fn height_limit(&self) -> usize { 64 }
        fn sample(&self, x: f32, _: f32, spans: &mut Vec<SolidSpan>) {
            spans.clear();
            push_span(
                spans,
                0,
                10,
                if x < 16.0 { Surface::Grass } else { Surface::Bare },
            );
            push_span(spans, 30, 32, Surface::Bare);
        }
    }
    let summary = summarize(&Mixed, TileKey::new(0, 0, 0));
    assert_eq!(summary.layers[0].material(15), block::GRASS);
    assert_eq!(summary.layers[0].material(16), block::STONE);
    assert_eq!(summary.layers[1].materials, vec![block::STONE]);
    let mesh = mesh::build_tile_mesh(&summary);
    for quad in mesh.vertices.chunks_exact(4).filter(|q| q[0].packed & 7 == 2) {
        let [x, y, ..] = quad[0].pos;
        let expected = if y == 10 && x < 16 { block::GRASS } else { block::STONE };
        assert_eq!((quad[0].packed >> 8) as u16, expected);
    }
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
    assert!(a.max_height > 0 && usize::from(a.max_height) <= terrain.height());
    assert!(a.min_height <= a.max_height);
    assert!(!a.solid_bands.is_empty());
    assert!(a.solid_bands.iter().all(|band| band.start < band.end));
    assert!(a.error.probes > 0);
    assert!(a.error.max_height_delta <= a.max_height);
    assert!(a.byte_size() > 0);
    let total_material: f32 = a.material_weights.iter().map(|(_, w)| *w).sum();
    assert!((total_material - 1.0).abs() < 1e-4);
    assert!(a
        .material_weights
        .iter()
        .any(|(id, _)| matches!(*id, block::GRASS | block::DRY_GRASS | block::SAND | block::SNOW | block::ICE | block::BASALT | block::STONE | block::GRANITE)));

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
                3 * TILE_SAMPLE_CELLS * TILE_SAMPLE_CELLS
            );
            assert!(summary.error.max_height_delta <= summary.max_height);
            saw_height_error |= summary.error.max_height_delta > 0;
        }
    }
    assert!(saw_height_error, "粗采样应至少在一处山脊/谷地探针发现高度误差");
}

#[test]
fn step_error_respects_aligned_cliffs_and_detects_roofs_under_islands() {
    struct Cliff {
        edge: f32,
        opening: bool,
    }
    impl TileColumnSampler for Cliff {
        fn height_limit(&self) -> usize { 512 }
        fn sample(&self, x: f32, _: f32, spans: &mut Vec<SolidSpan>) {
            spans.clear();
            if self.opening {
                push_span(spans, 0, 108, Surface::Bare);
                if x != 2.0 {
                    push_span(spans, 124, 160, Surface::Grass);
                }
                push_span(spans, 350, 372, Surface::Grass);
            } else {
                push_span(
                    spans,
                    0,
                    if x < self.edge { 160 } else { 100 },
                    Surface::Grass,
                );
            }
        }
    }
    let key = TileKey::new(2, 0, 0);
    let cliff = |edge| summarize(&Cliff { edge, opening: false }, key);
    assert_eq!(cliff(4.0).error.max_height_delta, 0);
    assert_eq!(cliff(2.0).error.max_height_delta, 60);
    let cave = Cliff { edge: 0.0, opening: true };
    let summary = summarize(&cave, key);
    assert!(summary.height_grid.iter().all(|&height| height == 372));
    assert_eq!(summary.error.max_height_delta, 4);
    assert_eq!(summarize(&cave, TileKey::new(0, 0, 0)).error.probes, 0);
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
        near_clusters: Default::default(),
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
    let selection = select_visible_tiles(&config, &summaries);
    assert!(!selection.leaves.contains(&root));
    for child in children {
        assert!(selection.leaves.contains(&child));
    }
    assert!(selection.missing_summary > 0, "视野内未缓存的根瓦片应计入缺失");

    let mut budgeted = config;
    budgeted.max_tiles = 2;
    let selection = select_visible_tiles(&budgeted, &summaries);
    assert!(selection.leaves.len() <= 2);
    assert!(selection.leaves.contains(&root), "预算不足时必须保留父级覆盖");
    assert!(selection.rejected_budget > 0);
}

#[test]
fn negative_boundary_keeps_far_geometry_until_near_cluster_is_committed() {
    let mut config = TileSelectionConfig::for_view([0.0, 220.0, 0.0], 450.0, 1.2, 256.0, 512, 64);
    let key = TileKey::new(0, -5, -3);
    let summaries = HashMap::from([(key, synthetic_summary(key, 0))]);
    config.near_clusters = Arc::new(HashSet::from([(-2, -1)]));
    assert_eq!(select_visible_tiles(&config, &summaries).leaves, vec![key]);
    Arc::make_mut(&mut config.near_clusters).insert((-3, -2));
    assert!(select_visible_tiles(&config, &summaries).leaves.is_empty());
    Arc::make_mut(&mut config.near_clusters).remove(&(-3, -2));
    assert_eq!(select_visible_tiles(&config, &summaries).leaves, vec![key]);
}

#[test]
fn partial_near_coverage_preserves_parent_until_remaining_children_are_ready() {
    let mut config = TileSelectionConfig::for_view([0.0, 20.0, 0.0], 450.0, 1.2, 1024.0, 512, 64);
    let root = TileKey::new(2, 0, 0);
    let mut summaries = HashMap::from([(root, synthetic_summary(root, 0))]);
    config.near_clusters = Arc::new(HashSet::from([(0, 0), (0, 1), (1, 0)]));
    assert_eq!(select_visible_tiles(&config, &summaries).leaves, vec![root]);
    let missing = TileKey::new(1, 1, 1);
    summaries.insert(missing, synthetic_summary(missing, 0));
    assert_eq!(select_visible_tiles(&config, &summaries).leaves, vec![missing]);
    Arc::make_mut(&mut config.near_clusters).insert((1, 1));
    assert!(select_visible_tiles(&config, &summaries).leaves.is_empty());
}

#[test]
fn tile_selection_keeps_parent_when_child_summaries_are_missing() {
    let config = TileSelectionConfig {
        camera: [32.0, 24.0, 32.0],
        viewport_height_px: 1080.0,
        vertical_fov_rad: 70.0f32.to_radians(),
        view_radius_blocks: 512.0,
        near_clusters: Default::default(),
        world_height: 512,
        max_tiles: 16,
        near_plane_blocks: 0.5,
    };
    let root = TileKey::new(1, 0, 0);
    let mut summaries = HashMap::new();
    summaries.insert(root, synthetic_summary(root, 0));
    let selection = select_visible_tiles(&config, &summaries);
    assert!(selection.leaves.contains(&root));
    assert!(selection.missing_children >= 1);
}
