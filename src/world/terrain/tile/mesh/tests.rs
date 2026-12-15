use super::*;
use crate::world::terrain::TerrainConfig;
use crate::world::terrain::tile::TILE_SAMPLE_CELLS;
use crate::world::terrain::Terrain;

fn generated_summary(level: u8, x: i32, z: i32) -> TileSummary {
    let terrain = Terrain::new(TerrainConfig::from_seed(42));
    terrain.tile_summary(TileKey::new(level, x, z))
}

#[test]
fn fine_edge_is_constrained_to_coarse_linear_interpolation() {
    let coarse: Vec<u16> = (0..17).map(|i| i * 10).collect();
    let mut fine = vec![999u16; 33];
    assert!(constrain_fine_edge_to_coarse(&mut fine, &coarse));
    for (i, &height) in fine.iter().enumerate() {
        let expected = if i % 2 == 0 {
            coarse[i / 2]
        } else {
            (u32::from(coarse[i / 2]) + u32::from(coarse[i / 2 + 1])).div_ceil(2) as u16
        };
        assert_eq!(height, expected, "index {i}");
    }
    assert!(!constrain_fine_edge_to_coarse(&mut fine, &coarse[..16]));
}

#[test]
fn generated_summary_builds_full_top_heightfield_mesh() {
    let summary = generated_summary(2, 0, 0);
    let mesh = build_tile_mesh(&summary);
    let cells = (TILE_SAMPLE_CELLS * TILE_SAMPLE_CELLS) as u32;
    assert_eq!(mesh.key, summary.key);
    assert_eq!(mesh.quads, cells);
    assert_eq!(mesh.vertices.len(), cells as usize * 4);
    assert_eq!(mesh.indices.len(), cells as usize * 6);
    assert!(mesh.vertices.iter().all(|vertex| {
        vertex.pos[0] <= mesh.key.width_blocks() as u16
            && vertex.pos[2] <= mesh.key.width_blocks() as u16
            && u32::from(vertex.pos[1]) <= u32::from(summary.max_height)
    }));
    assert_eq!(mesh.origin, [0, 0, 0]);
    assert_eq!(mesh.min_local[0], 0);
    assert_eq!(mesh.max_local[0], mesh.key.width_blocks());
    assert_eq!(mesh.max_local[1], i32::from(summary.max_height));
    assert!(mesh.byte_size() > 0);
    let material = (mesh.vertices[0].packed >> 8) & 0xffff;
    assert_eq!(material as u16, summary.material_weights[0].0);
}

#[test]
fn top_quad_winding_faces_upward() {
    let summary = TileSummary {
        key: TileKey::new(0, 0, 0),
        height_grid: vec![10; (TILE_SAMPLE_CELLS + 1) * (TILE_SAMPLE_CELLS + 1)],
        layers: Vec::new(),
        min_height: 10,
        max_height: 10,
        min_solid: 0,
        max_solid: 10,
        solid_bands: Vec::new(),
        material_weights: vec![(block::GRASS, 1.0)],
        error: Default::default(),
    };
    let mesh = build_tile_mesh(&summary);
    let corners = &mesh.vertices[..4];
    let a = glam::Vec3::new(corners[1].pos[0] as f32, corners[1].pos[1] as f32, corners[1].pos[2] as f32);
    let b = glam::Vec3::new(corners[2].pos[0] as f32, corners[2].pos[1] as f32, corners[2].pos[2] as f32);
    let c = glam::Vec3::new(corners[3].pos[0] as f32, corners[3].pos[1] as f32, corners[3].pos[2] as f32);
    assert!((b - a).cross(c - a).y > 0.0);
}

fn flat_summary(key: TileKey, height: u16) -> TileSummary {
    TileSummary {
        key,
        height_grid: vec![height; (TILE_SAMPLE_CELLS + 1) * (TILE_SAMPLE_CELLS + 1)],
        layers: Vec::new(),
        min_height: height,
        max_height: height,
        min_solid: 0,
        max_solid: height,
        solid_bands: Vec::new(),
        material_weights: vec![(block::GRASS, 1.0)],
        error: Default::default(),
    }
}

#[test]
fn fallback_parent_leaves_committed_blocks_uncovered_and_seals_internal_edges() {
    let key = TileKey::new(2, -1, -1);
    let summary = flat_summary(key, 1);
    let near = HashSet::from([(-1, -1)]);
    let mask = NearMask::new(key, &near);
    let mesh = build_visible_tile_mesh(&summary, &mask);
    assert_eq!(mesh.quads, 3 * 16 * 16);
    for quad in mesh.vertices.chunks_exact(4) {
        assert!(quad.iter().all(|v| v.pos[0] <= 64) || quad.iter().all(|v| v.pos[2] <= 64));
    }
    let mut world = crate::world::World::new(42);
    world.stream(
        crate::world::coords::ChunkPos::new(-4, -4),
        0, 0, 5, 0,
        std::time::Instant::now() + std::time::Duration::from_secs(5),
    );
    let joins = terrain_joins(&summary, &near, &mask, &world);
    assert!(!joins.is_empty());
    let mut walls = mesh;
    let start = walls.vertices.len();
    walls.append_joins(&joins);
    assert!(walls.vertices[start..].iter().all(|v| v.pos[0] == 64 || v.pos[2] == 64));
    assert_eq!(build_tile_mesh(&summary).quads, 32 * 32);
}

#[test]
fn enforce_2_to_1_splits_a_coarse_neighbor_with_ready_children() {
    let coarse = TileKey::new(2, 1, 0);
    let fine = TileKey::new(0, 3, 0);
    let children = coarse.children().unwrap();
    let mut summaries = HashMap::new();
    summaries.insert(coarse, flat_summary(coarse, 30));
    summaries.insert(fine, flat_summary(fine, 100));
    for child in children {
        summaries.insert(child, flat_summary(child, 30));
    }
    let selection = TileSelection {
        leaves: vec![coarse, fine],
        ..Default::default()
    };
    let frame = build_tile_frame(&selection, &summaries);
    assert_eq!(frame.missing_children, 0);
    assert!(!frame.leaves.contains(&coarse));
    for child in children {
        assert!(frame.leaves.contains(&child));
    }
    assert!(frame.leaves.contains(&fine));
    assert_eq!(frame.meshes.len(), frame.leaves.len());
}

#[test]
fn seams_constrain_fine_edges_for_all_levels_directions_and_negative_origins() {
    for coarse_level in 1..=7 {
        let fine_level = coarse_level - 1;
        let coarse = TileKey::new(coarse_level, -1, 2);
        let cx = coarse.x * 2;
        let cz = coarse.z * 2;
        let candidates = [
            TileKey::new(fine_level, cx + 2, cz),
            TileKey::new(fine_level, cx - 1, cz),
            TileKey::new(fine_level, cx, cz + 2),
            TileKey::new(fine_level, cx, cz - 1),
        ];
        for fine in candidates {
            let mut summaries = HashMap::new();
            summaries.insert(coarse, flat_summary(coarse, 40));
            summaries.insert(fine, flat_summary(fine, 80));
            let selection = TileSelection {
                leaves: vec![coarse, fine],
                ..Default::default()
            };
            let frame = build_tile_frame(&selection, &summaries);
            let mesh = frame
                .meshes
                .iter()
                .find(|mesh| mesh.key == fine)
                .expect("细瓦片网格");
            let width = fine.width_blocks() as u16;
            let [fox, foz] = fine.origin();
            let [cox, coz] = coarse.origin();
            let cw = coarse.width_blocks();
            let on_edge = |vertex: &Vertex| {
                if fox + fine.width_blocks() == cox {
                    vertex.pos[0] == width
                } else if fox == cox + cw {
                    vertex.pos[0] == 0
                } else if foz + fine.width_blocks() == coz {
                    vertex.pos[2] == width
                } else {
                    assert_eq!(foz, coz + cw);
                    vertex.pos[2] == 0
                }
            };
            let edge: Vec<_> = mesh.vertices.iter().filter(|vertex| on_edge(vertex)).collect();
            assert!(!edge.is_empty(), "粗级 {coarse_level} / 细级 {fine_level}");
            assert!(
                edge.iter().all(|vertex| vertex.pos[1] == 40),
                "粗级 {coarse_level} / 细级 {fine_level} 的接缝应被约束到粗边"
            );
        }
    }
}

#[test]
fn partial_floating_layer_only_emits_present_cells_and_underside() {
    let key = TileKey::new(0, 0, 0);
    let grid = GRID * GRID;
    let cell_quads = (TILE_SAMPLE_CELLS * TILE_SAMPLE_CELLS) as u32;
    let mut island_top = vec![0u16; grid];
    let mut island_bottom = vec![0u16; grid];
    for iz in 4..=12 {
        for ix in 4..=12 {
            island_top[iz * GRID + ix] = 30;
            island_bottom[iz * GRID + ix] = 24;
        }
    }
    let summary = TileSummary {
        key,
        height_grid: vec![10; grid],
        layers: vec![
            crate::world::terrain::tile::TileLayerGrid {
                top: vec![10; grid],
                bottom: vec![0; grid],
                materials: vec![block::GRASS],
            },
            crate::world::terrain::tile::TileLayerGrid {
                top: island_top,
                bottom: island_bottom,
                materials: vec![block::STONE],
            },
        ],
        min_height: 10,
        max_height: 30,
        min_solid: 0,
        max_solid: 30,
        solid_bands: Vec::new(),
        material_weights: vec![(block::GRASS, 1.0)],
        error: Default::default(),
    };
    let mesh = build_tile_mesh(&summary);
    let island_cells = 9usize * 9;
    assert_eq!(mesh.quads, cell_quads + island_cells as u32 * 2 + 36);
    let mut counts = [0; 6];
    for quad in mesh.vertices.chunks_exact(4) {
        let face = (quad[0].packed & 7) as usize;
        if matches!(face, 2 | 3) {
            continue;
        }
        counts[face] += 1;
        let position = |i: usize| {
            let [x, y, z, _] = quad[i].pos;
            glam::Vec3::new(x as f32, y as f32, z as f32)
        };
        let normal = (position(1) - position(0)).cross(position(2) - position(0));
        assert!(normal.dot(position(0) - glam::vec3(8.5, 27.0, 8.5)) > 0.0);
        assert_eq!((quad[0].pos[1], quad[2].pos[1]), (24, 30));
    }
    assert_eq!(counts, [9, 9, 0, 0, 9, 9]);
    let face = |vertex: &Vertex| (vertex.packed >> 0) & 7;
    assert_eq!(
        mesh.vertices.iter().filter(|v| face(v) == 3).count(),
        island_cells * 4
    );
    assert!(mesh
        .vertices
        .iter()
        .filter(|v| face(v) == 2 && v.pos[1] == 30)
        .all(|v| v.pos[0] >= 4 && v.pos[0] <= 13 && v.pos[2] >= 4 && v.pos[2] <= 13));
}

#[test]
fn frame_has_no_parent_child_duplicates_and_level_gap_at_most_one() {
    let coarse = TileKey::new(2, 1, 0);
    let fine = TileKey::new(0, 3, 0);
    let children = coarse.children().unwrap();
    let mut summaries = HashMap::new();
    summaries.insert(coarse, flat_summary(coarse, 20));
    summaries.insert(fine, flat_summary(fine, 40));
    for child in children {
        summaries.insert(child, flat_summary(child, 20));
    }
    let selection = TileSelection {
        leaves: vec![coarse, fine],
        ..Default::default()
    };
    let frame = build_tile_frame(&selection, &summaries);
    let leaves: HashSet<TileKey> = frame.leaves.iter().copied().collect();
    assert_eq!(leaves.len(), frame.leaves.len());
    for key in &frame.leaves {
        let mut parent = key.parent();
        while let Some(ancestor) = parent {
            assert!(!leaves.contains(&ancestor), "父子瓦片不能同时提交");
            parent = ancestor.parent();
        }
    }
    for key in &frame.leaves {
        if let Some(neighbor) = edge_neighbor(*key, &leaves, 7) {
            assert!(
                neighbor.level.abs_diff(key.level) <= 1,
                "相邻叶瓦片层差超过一级: {:?} / {:?}",
                key,
                neighbor
            );
        }
    }
}

#[test]
fn multi_layer_summary_emits_top_and_floating_bottom_faces() {
    let key = TileKey::new(0, 0, 0);
    let cells = (TILE_SAMPLE_CELLS * TILE_SAMPLE_CELLS) as u32;
    let grid = GRID * GRID;
    let summary = TileSummary {
        key,
        height_grid: vec![30; grid],
        layers: vec![
            crate::world::terrain::tile::TileLayerGrid {
                top: vec![10; grid],
                bottom: vec![0; grid],
                materials: vec![block::GRASS],
            },
            crate::world::terrain::tile::TileLayerGrid {
                top: vec![30; grid],
                bottom: vec![20; grid],
                materials: vec![block::STONE],
            },
        ],
        min_height: 10,
        max_height: 30,
        min_solid: 0,
        max_solid: 30,
        solid_bands: Vec::new(),
        material_weights: vec![(block::GRASS, 1.0)],
        error: Default::default(),
    };
    let mesh = build_tile_mesh(&summary);
    assert_eq!(mesh.quads, cells * 3 + 4 * 32);
    let face = |vertex: &Vertex| (vertex.packed >> 0) & 7;
    assert!(mesh
        .vertices
        .iter()
        .any(|vertex| face(vertex) == 2 && vertex.pos[1] == 30));
    assert!(mesh
        .vertices
        .iter()
        .any(|vertex| face(vertex) == 2 && vertex.pos[1] == 10));
    assert!(mesh
        .vertices
        .iter()
        .any(|vertex| face(vertex) == 3 && vertex.pos[1] == 20));
    assert_eq!(mesh.min_local[1], 10);
    assert_eq!(mesh.max_local[1], 30);
}

#[test]
fn frame_constrains_fine_boundary_to_adjacent_coarse_edge() {
    let coarse = TileKey::new(1, 0, 0);
    let fine = TileKey::new(0, 2, 0);
    let mut summaries = HashMap::new();
    summaries.insert(coarse, flat_summary(coarse, 30));
    summaries.insert(fine, flat_summary(fine, 100));
    let selection = TileSelection {
        leaves: vec![coarse, fine],
        ..Default::default()
    };
    let frame = build_tile_frame(&selection, &summaries);
    let fine_mesh = frame
        .meshes
        .iter()
        .find(|mesh| mesh.key == fine)
        .expect("细瓦片网格应生成");
    let west_edge: Vec<_> = fine_mesh
        .vertices
        .iter()
        .filter(|vertex| vertex.pos[0] == 0)
        .collect();
    assert!(!west_edge.is_empty());
    assert!(
        west_edge.iter().all(|vertex| vertex.pos[1] == 30),
        "细侧边界应被约束到粗侧边缘高度"
    );
    assert_eq!(fine_mesh.quads, (TILE_SAMPLE_CELLS * TILE_SAMPLE_CELLS) as u32);
}
