use super::*;
use crate::world::terrain::Terrain;
use crate::world::terrain::TerrainConfig;
use crate::world::terrain::TerrainTileExt;
use crate::world::terrain::tile::TILE_SAMPLE_CELLS;

fn generated_summary(level: u8, x: i32, z: i32) -> TileSummary {
    let terrain = Terrain::new(TerrainConfig::from_seed(42));
    terrain.tile_summary(TileKey::new(level, x, z))
}

fn top_area(mesh: &TileMesh) -> u32 {
    mesh.vertices
        .chunks_exact(4)
        .filter(|q| {
            q[0].packed & 7 == TOP_FACE
                && !matches!((q[0].packed >> 8) as u16, block::OAK_LEAVES | block::JUNGLE_LOG)
        })
        .map(|q| {
            u32::from(q[0].pos[0].abs_diff(q[2].pos[0]))
                * u32::from(q[0].pos[2].abs_diff(q[2].pos[2]))
        })
        .sum()
}

#[test]
fn forest_proxies_share_trunk_positions_and_respect_near_mask() {
    use crate::world::coords::ChunkPos;
    let terrain = Terrain::new(TerrainConfig::from_seed(42));
    let key = TileKey::new(2, 13, -65);
    let summary = terrain.tile_summary(key);
    let [ox, oz] = key.origin();
    let mut trunks = HashSet::new();
    for tree in &summary.forest.trees {
        let x = ox + i32::from(tree.x);
        let z = oz + i32::from(tree.z);
        let page = terrain.generate_surface(ChunkPos::from_block(x, z));
        let column = page.column(ChunkPos::local_x(x), ChunkPos::local_z(z));
        assert!(column.iter().any(|span| span.base == block::JUNGLE_LOG));
        assert!(trunks.insert((x, z)));
        let index = tree.z as usize / 4 * GRID + tree.x as usize / 4;
        assert!(summary.layers.iter().any(|layer| {
            layer.top[index] == tree.base && block::is_grass(layer.material(index))
        }));
    }
    let cluster_size = crate::units::RENDER_CLUSTER_BLOCKS as i32;
    let near = HashSet::from([(
        ox.div_euclid(cluster_size) + 1,
        oz.div_euclid(cluster_size) + 1,
    )]);
    let mesh = build_visible_tile_mesh(&summary, &NearMask::new(key, &near));
    let trunks_drawn = mesh.vertices.chunks_exact(4).filter(|q| {
        q[0].packed & 7 == 0 && (q[0].packed >> 8) as u16 == block::JUNGLE_LOG
    });
    let half = key.width_blocks() / 2;
    let visible = trunks
        .iter()
        .filter(|&&(x, z)| x - ox < half || z - oz < half)
        .count();
    assert!(visible > 0 && visible < trunks.len());
    assert_eq!(trunks_drawn.count(), visible);
    assert!(mesh
        .vertices
        .iter()
        .all(|v| v.pos[0] <= half as u16 || v.pos[2] <= half as u16));
}

#[test]
fn canopy_only_loses_the_area_inside_a_near_cluster() {
    use crate::world::terrain::tile::forest::Canopy;
    let mut summary = generated_summary(3, -1, -1);
    summary.forest.trees = vec![Canopy { x: 63, z: 63, base: 80, top: 86 }];
    for (cluster, expected) in [((-1, -1), 25), ((-3, -3), 21), ((-3, -4), 19), ((-4, -4), 0)] {
        let mask = NearMask::new(summary.key, &HashSet::from([cluster]));
        let mesh = build_visible_tile_mesh(&summary, &mask);
        let mut footprint = HashSet::new();
        for q in mesh.vertices.chunks_exact(4) {
            if q[0].packed & 7 != TOP_FACE || (q[0].packed >> 8) as u16 != block::OAK_LEAVES {
                continue;
            }
            let [x0, _, z0, _] = q[0].pos;
            let [x1, _, z1, _] = q[2].pos;
            for x in x0.min(x1)..x0.max(x1) {
                for z in z0.min(z1)..z0.max(z1) {
                    assert!(!mask.covered(x as usize / 8, z as usize / 8));
                    assert!(footprint.insert((x, z)));
                }
            }
        }
        assert_eq!(footprint.len(), expected);
    }
}

#[test]
fn forest_coverage_tracks_sites_and_only_tints_ground_tops() {
    let terrain = Terrain::new(TerrainConfig::from_seed(42));
    for level in 4..=7 {
        let width = tile_width_blocks(level);
        let key = TileKey::new(
            level,
            (-2700i32).div_euclid(width),
            (-6350i32).div_euclid(width),
        );
        let summary = terrain.tile_summary(key);
        let coverage = &summary.forest.coverage;
        assert!(summary.forest.trees.is_empty());
        assert_eq!(*coverage, terrain.tile_summary(key).forest.coverage);
        let [ox, oz] = key.origin();
        let step = key.sample_step();
        let mesh = build_visible_tile_mesh(&summary, &NearMask::default());
        let mut tinted = 0;
        for quad in mesh.vertices.chunks_exact(4) {
            let v = quad[0];
            let value = v.pos[3];
            assert!(quad.iter().all(|v| v.pos[3] == value));
            if v.packed & 7 != TOP_FACE
                || !block::is_grass((v.packed >> 8) as u16)
            {
                assert_eq!(value, 0);
                continue;
            }
            let z = i32::from(quad[2].pos[2]);
            for x in (i32::from(v.pos[0])..i32::from(quad[2].pos[0])).step_by(step as usize) {
                let index = (z / step) as usize * GRID + (x / step) as usize;
                let ground = terrain.ground_height((ox + x) as f32, (oz + z) as f32);
                if v.pos[1] as usize != ground || v.pos[1] != summary.height_grid[index] {
                    assert_eq!(value, 0);
                    continue;
                }
                assert_eq!(value, u16::from(coverage[index]));
                if level == 4 {
                    let sites = |start: i32| (start - 2).div_euclid(9)..=(start + step + 1).div_euclid(9);
                    let mut count = 0;
                    for gz in sites(oz + z) {
                        for gx in sites(ox + x) {
                            if let Some(tree) = terrain.tree_site(gx, gz) {
                                if (0..step).contains(&(tree.x - ox - x))
                                    && (0..step).contains(&(tree.z - oz - z))
                                {
                                    count += 1;
                                }
                            }
                        }
                    }
                    assert_eq!(value, ((count * 21 * 255 + 128) / 256) as u16);
                }
                tinted += usize::from(value > 0);
            }
        }
        assert!(tinted > 0 && tinted < TILE_SAMPLE_CELLS * TILE_SAMPLE_CELLS);
    }
}

#[test]
fn mesa_renders_vertical_stone_cliffs_at_multiple_distances() {
    for level in 0..=4 {
        let width = tile_width_blocks(level);
        let summary = generated_summary(
            level,
            (-780i32).div_euclid(width),
            (-3528i32).div_euclid(width),
        );
        let mesh = build_tile_mesh(&summary);
        assert!(
            mesh.vertices.chunks_exact(4).any(|q| {
                let face = q[0].packed & 7;
                let vertical = if matches!(face, 4 | 5) {
                    q.iter().all(|v| v.pos[2] == q[0].pos[2])
                } else {
                    matches!(face, 0 | 1) && q.iter().all(|v| v.pos[0] == q[0].pos[0])
                };
                vertical
                    && (120..=170).contains(&q[2].pos[1])
                    && q[2].pos[1] >= q[0].pos[1] + 2
                    && (q[0].packed >> 8) as u16 == block::STONE
            }),
            "level {level}"
        );
    }
}

#[test]
fn generated_summary_builds_full_top_heightfield_mesh() {
    let summary = generated_summary(2, 0, 0);
    let mesh = build_tile_mesh(&summary);
    let cells = (TILE_SAMPLE_CELLS * TILE_SAMPLE_CELLS) as u32;
    assert_eq!(mesh.key, summary.key);
    assert_eq!(
        top_area(&mesh),
        cells * summary.key.sample_step().pow(2) as u32
    );
    assert_eq!(mesh.vertices.len(), mesh.quads as usize * 4);
    assert_eq!(mesh.indices.len(), mesh.quads as usize * 6);
    assert!(mesh.vertices.iter().all(|vertex| {
        vertex.pos[0] <= mesh.key.width_blocks() as u16
            && vertex.pos[2] <= mesh.key.width_blocks() as u16
            && u32::from(vertex.pos[1]) <= u32::from(summary.max_height)
    }));
    assert_eq!(mesh.origin, [0, 0, 0]);
    assert_eq!(mesh.min_local[0], 0);
    assert_eq!(mesh.max_local[0], mesh.key.width_blocks());
    assert!(mesh.max_local[1] <= i32::from(summary.max_height));
    assert!(mesh.byte_size() > 0);
    let material = (mesh.vertices[0].packed >> 8) & 0xffff;
    assert_eq!(material as u16, summary.layers[0].material(0));
}

#[test]
fn top_quad_winding_faces_upward() {
    let summary = TileSummary {
        forest: Default::default(),
        patches: Vec::new(),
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
    let a = glam::Vec3::new(
        corners[1].pos[0] as f32,
        corners[1].pos[1] as f32,
        corners[1].pos[2] as f32,
    );
    let b = glam::Vec3::new(
        corners[2].pos[0] as f32,
        corners[2].pos[1] as f32,
        corners[2].pos[2] as f32,
    );
    let c = glam::Vec3::new(
        corners[3].pos[0] as f32,
        corners[3].pos[1] as f32,
        corners[3].pos[2] as f32,
    );
    assert!((b - a).cross(c - a).y > 0.0);
}

fn flat_summary(key: TileKey, height: u16) -> TileSummary {
    TileSummary {
        forest: Default::default(),
        patches: Vec::new(),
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
fn empty_tile_ignores_far_edge_probes_but_not_owned_columns() {
    let key = TileKey::new(2, -1, -1);
    let mut summary = flat_summary(key, 0);
    summary.height_grid[TILE_SAMPLE_CELLS] = 20;
    summary.max_solid = 20;
    assert!(NearMask::default().empty_at_level(&summary));
    summary.height_grid[20 * GRID + 20] = 12;
    assert!(!NearMask::default().empty_at_level(&summary));
    let mask = NearMask::new(key, &HashSet::from([(-1, -1)]));
    assert!(mask.empty_at_level(&summary));
}

#[test]
fn sun_mesh_seals_exterior_keeps_voids_and_skips_near_water_and_glass() {
    use crate::world::terrain::tile::TileLayerGrid;
    let key = TileKey::new(2, -1, -1);
    let mut summary = flat_summary(key, 20);
    let layer = |lo, hi, material| TileLayerGrid {
        bottom: vec![lo; GRID * GRID],
        top: vec![hi; GRID * GRID],
        materials: vec![material],
    };
    summary.layers = vec![
        layer(0, 4, block::STONE),
        layer(4, 6, block::WATER),
        layer(7, 8, block::GLASS),
        layer(12, 20, block::GRASS),
    ];
    let mask = NearMask::new(key, &HashSet::from([(-1, -1)]));
    let mesh = build_shadow_mesh(&summary, &mask, &[]);
    assert_eq!(top_area(&mesh), 2 * 3 * 64 * 64);
    assert!(
        mesh.vertices
            .iter()
            .all(|v| v.pos[0] <= 64 || v.pos[2] <= 64)
    );
    let exterior: Vec<_> = mesh
        .vertices
        .chunks_exact(4)
        .filter(|q| q.iter().all(|v| v.pos[0] == 0))
        .map(|q| (q[0].pos[1], q[2].pos[1]))
        .collect();
    assert_eq!(exterior.len(), 2 * TILE_SAMPLE_CELLS);
    assert!(
        exterior
            .iter()
            .all(|&span| matches!(span, (0, 4) | (12, 20)))
    );
}

#[test]
fn fallback_parent_leaves_committed_blocks_uncovered_and_seals_internal_edges() {
    let key = TileKey::new(2, -1, -1);
    let summary = flat_summary(key, 1);
    let near = HashSet::from([(-1, -1)]);
    let mask = NearMask::new(key, &near);
    let mesh = build_visible_tile_mesh(&summary, &mask);
    assert_eq!(top_area(&mesh), 3 * 64 * 64);
    for quad in mesh.vertices.chunks_exact(4) {
        assert!(quad.iter().all(|v| v.pos[0] <= 64) || quad.iter().all(|v| v.pos[2] <= 64));
    }
    let mut world = crate::world::World::new(42);
    world.stream(
        crate::world::coords::ChunkPos::new(-4, -4),
        0,
        0,
        5,
        0,
        std::time::Instant::now() + std::time::Duration::from_secs(5),
    );
    let joins = terrain_joins(&summary, &near, &mask, &world);
    assert!(!joins.is_empty());
    let mut walls = mesh;
    let start = walls.vertices.len();
    walls.append_joins(&joins);
    assert!(
        walls.vertices[start..]
            .iter()
            .all(|v| v.pos[0] == 64 || v.pos[2] == 64)
    );
    assert_eq!(top_area(&build_tile_mesh(&summary)), 128 * 128);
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
fn seams_cover_fine_edges_for_all_levels_directions_and_negative_origins() {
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
            let walls: Vec<_> = mesh
                .vertices
                .chunks_exact(4)
                .filter(|q| q.iter().all(on_edge))
                .collect();
            assert_eq!(walls.len(), 1);
            for wall in walls {
                assert_eq!((wall[0].pos[1], wall[2].pos[1]), (40, 80));
                assert_eq!(
                    wall[0].pos[0].abs_diff(wall[1].pos[0])
                        + wall[0].pos[2].abs_diff(wall[1].pos[2]),
                    width
                );
            }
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
        forest: Default::default(),
        patches: Vec::new(),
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
    assert_eq!(top_area(&mesh), cell_quads + island_cells as u32);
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
    assert_eq!(counts, [1, 1, 0, 0, 1, 1]);
    let face = |vertex: &Vertex| (vertex.packed >> 0) & 7;
    assert_eq!(mesh.vertices.iter().filter(|v| face(v) == 3).count(), 9 * 4);
    assert!(
        mesh.vertices
            .iter()
            .filter(|v| face(v) == 2 && v.pos[1] == 30)
            .all(|v| v.pos[0] >= 4 && v.pos[0] <= 13 && v.pos[2] >= 4 && v.pos[2] <= 13)
    );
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
        forest: Default::default(),
        patches: Vec::new(),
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
    assert_eq!(top_area(&mesh), cells * 2);
    assert_eq!(mesh.quads, 32 * 3 + 4);
    let face = |vertex: &Vertex| (vertex.packed >> 0) & 7;
    assert!(
        mesh.vertices
            .iter()
            .any(|vertex| face(vertex) == 2 && vertex.pos[1] == 30)
    );
    assert!(
        mesh.vertices
            .iter()
            .any(|vertex| face(vertex) == 2 && vertex.pos[1] == 10)
    );
    assert!(
        mesh.vertices
            .iter()
            .any(|vertex| face(vertex) == 3 && vertex.pos[1] == 20)
    );
    assert_eq!(mesh.min_local[1], 10);
    assert_eq!(mesh.max_local[1], 30);
}

#[test]
fn cliff_runs_stop_at_gaps_material_changes_and_steps() {
    let mut summary = flat_summary(TileKey::new(0, 0, 0), 10);
    let mut top = summary.height_grid.clone();
    top[..8].copy_from_slice(&[20, 20, 10, 20, 20, 20, 21, 21]);
    let mut materials = vec![block::STONE; GRID * GRID];
    materials[5] = block::DIRT;
    summary
        .layers
        .push(crate::world::terrain::tile::TileLayerGrid {
            top,
            bottom: vec![0; GRID * GRID],
            materials,
        });
    let mesh = build_tile_mesh(&summary);
    let walls: Vec<_> = mesh
        .vertices
        .chunks_exact(4)
        .filter(|q| q[0].packed & 7 == 4)
        .map(|q| {
            (
                q[0].pos[0],
                q[1].pos[0],
                q[2].pos[1],
                (q[0].packed >> 8) as u16,
            )
        })
        .collect();
    assert_eq!(
        walls,
        [
            (0, 2, 20, block::STONE),
            (3, 5, 20, block::STONE),
            (5, 6, 20, block::DIRT),
            (6, 8, 21, block::STONE),
        ]
    );
}

#[test]
fn shared_island_edge_only_exposes_the_difference_between_spans() {
    use crate::world::terrain::tile::TileLayerGrid;
    let left = TileKey::new(1, -1, 0);
    let right = TileKey::new(1, 0, 0);
    let mut summaries = HashMap::new();
    for (key, bottom, top) in [(left, 20, 32), (right, 24, 30)] {
        let mut summary = flat_summary(key, top);
        summary.layers.push(TileLayerGrid {
            top: summary.height_grid.clone(),
            bottom: vec![bottom; GRID * GRID],
            materials: vec![block::STONE],
        });
        summaries.insert(key, summary);
    }
    let selection = TileSelection {
        leaves: vec![left, right],
        ..Default::default()
    };
    let frame = build_tile_frame(&selection, &summaries);
    for mesh in frame.meshes {
        let shared: Vec<_> = mesh
            .vertices
            .chunks_exact(4)
            .filter(|q| q.iter().all(|v| mesh.origin[0] + i32::from(v.pos[0]) == 0))
            .map(|q| (q[0].packed & 7, q[0].pos[1], q[2].pos[1]))
            .collect();
        if mesh.key == left {
            assert_eq!(shared, [(0, 20, 24), (0, 30, 32)]);
        } else {
            assert!(shared.is_empty());
        }
    }
}

#[test]
fn coarse_cliff_faces_finer_neighbor_without_duplicate_wall() {
    let coarse = TileKey::new(1, 0, 0);
    let fine = TileKey::new(0, 2, 0);
    let summaries = HashMap::from([
        (coarse, flat_summary(coarse, 100)),
        (fine, flat_summary(fine, 30)),
    ]);
    let selection = TileSelection {
        leaves: vec![coarse, fine],
        ..Default::default()
    };
    let frame = build_tile_frame(&selection, &summaries);
    let walls: Vec<_> = frame
        .meshes
        .iter()
        .flat_map(|mesh| mesh.vertices.chunks_exact(4))
        .filter(|q| q[0].packed & 7 != TOP_FACE)
        .collect();
    assert_eq!(walls.len(), 1);
    for wall in walls {
        assert_eq!(wall[0].packed & 7, 0);
        assert_eq!((wall[0].pos[1], wall[2].pos[1]), (30, 100));
        assert_eq!(wall[0].pos[2].abs_diff(wall[1].pos[2]), 32);
    }
}

#[test]
fn incremental_edges_follow_splits_merges_and_late_child_summaries() {
    let mut summaries = HashMap::new();
    let mut selected = Vec::new();
    for x in -5..5 {
        for z in -5..5 {
            let key = TileKey::new(2, x, z);
            selected.push(key);
            summaries.insert(key, flat_summary(key, 30));
        }
    }
    let mut topology = Topology::default();
    let mut verify = |selected: &[TileKey], summaries: &HashMap<TileKey, TileSummary>| {
        let (next, touched) = topology.update(selected, summaries);
        let (full, _) = enforce_2_to_1(selected.iter().copied(), summaries);
        assert_eq!(next.leaves, full.into_iter().collect());
        for &key in &next.leaves {
            if !topology.leaves.contains(&key) || edge_neighbors(key, &topology.leaves, &HashSet::new()) != edge_neighbors(key, &next.leaves, &HashSet::new()) {
                assert!(touched.contains(&key), "missed edge {key:?}");
            }
        }
        topology = next;
        touched.len()
    };
    assert_eq!(verify(&selected, &summaries), 100);
    let original = selected.clone();
    let parent = TileKey::new(2, -1, 0);
    selected.retain(|&key| key != parent);
    for child in parent.children().unwrap() {
        for fine in child.children().unwrap() {
            selected.push(fine);
            summaries.insert(fine, flat_summary(fine, 40));
        }
    }
    assert_eq!(verify(&selected, &summaries), 20);
    assert_eq!(verify(&selected, &summaries), 0);
    for child in TileKey::new(2, 0, 0).children().unwrap() {
        summaries.insert(child, flat_summary(child, 20));
    }
    assert!(verify(&selected, &summaries) > 0);
    assert_eq!(verify(&selected, &summaries), 0);
    verify(&original, &summaries);
    verify(&[], &summaries);
}

#[test]
#[ignore = "CPU comparison for a local split in a large view"]
fn compare_local_tile_edges() {
    use std::time::{Duration, Instant};
    let grid: Vec<_> = (-32..32).flat_map(|x| (-32..32).map(move |z| TileKey::new(1, x, z))).collect();
    let mut split = grid.clone();
    let key = split.swap_remove(2047);
    split.extend(key.children().unwrap());
    let summaries = HashMap::new();
    let mut topology = Topology::default().update(&grid, &summaries).0;
    let mut local = Duration::ZERO;
    let mut full = Duration::ZERO;
    for step in 0..100 {
        let selected = if step % 2 == 0 { &split } else { &grid };
        let start = Instant::now();
        let (next, touched) = topology.update(selected, &summaries);
        local += start.elapsed();
        let start = Instant::now();
        let (reference, _) = enforce_2_to_1(selected.iter().copied(), &summaries);
        full += start.elapsed();
        assert_eq!(next.leaves, reference.into_iter().collect());
        assert!(touched.len() <= 8);
        topology = next;
    }
    eprintln!("4096 tiles, full {:?}, local {:?} per step", full/100, local/100);
}

#[test]
fn staged_edges_rollback_on_upload_failure_and_balance_cascade() {
    let parent = TileKey::new(1, -1, 0);
    let coarse = TileKey::new(2, 0, 0);
    let mut summaries = HashMap::new();
    let mut topology = Topology::default().update(&[parent, coarse], &summaries).0;
    let original = topology.leaves.clone();
    let children = parent.children().unwrap();
    let (touched, _) = topology.stage_edges(&children, &[parent], &summaries).unwrap();
    assert!(touched.contains(&coarse));
    topology.replace(&[parent], &children);
    assert_eq!(topology.leaves, original);
    for key in coarse.children().unwrap() { summaries.insert(key, flat_summary(key, 8)); }
    assert!(topology.stage_edges(&children, &[parent], &summaries).is_none());
    assert_eq!(topology.leaves, original);
}
