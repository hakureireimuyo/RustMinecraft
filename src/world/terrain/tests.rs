mod cave_lod;

#[test]
fn metre_scale_relief() {
    let mut changes = [Vec::new(), Vec::new(), Vec::new()];
    for seed in [42, 999, WORLD_SEED] {
        let terrain = Terrain::new(TerrainConfig::from_seed(seed));
        for z in (-4096..4096).step_by(64) {
            for x in (-4096..4096).step_by(64) {
                let h = |x, z| terrain.ground_height(x as f32, z as f32);
                let base = h(x, z);
                for (samples, distance) in changes.iter_mut().zip([16, 100, 1000]) {
                    samples.push(base.abs_diff(h(x + distance, z)));
                    samples.push(base.abs_diff(h(x, z + distance)));
                }
            }
        }
    }
    for ((samples, distance), (median, upper)) in changes.iter_mut().zip([16, 100, 1000])
        .zip([(0..=2, 6), (2..=8, 30), (18..=45, 140)]) {
        samples.sort_unstable();
        let percentiles = [50, 90, 95, 99].map(|p| samples[samples.len() * p / 100]);
        println!("{distance} m: {percentiles:?}");
        assert!(median.contains(&percentiles[0]) && percentiles[2] <= upper);
    }
}

    use super::*;
    use crate::world::block;
    use crate::world::vegetation::{
        fixture_feature, LavenderSource, SurfaceKey, VegetationSource, WorldXZ,
    };

    #[test]
    fn mesa_has_two_cliffs_in_the_shared_ground_profile() {
        let terrain = Terrain::new(TerrainConfig::from_seed(42));
        let heights: Vec<_> = (-474..=-300)
            .map(|z| terrain.ground_height(-554.0, z as f32))
            .collect();
        assert_eq!(heights[0], 179);
        assert!(heights.windows(2).all(|pair| pair[0].abs_diff(pair[1]) <= 4));
        assert!(heights[72] >= heights[82] + 15);
        assert!(heights[137] >= heights[147] + 15);
    }

    #[test]
    fn lavender_fixture_is_compatible_with_terrain_scale_and_masks() {
        let source = LavenderSource::fixture(42);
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
                    WorldXZ::new(1060.0, 1040.0)
                )
                .density,
            0.0
        );
    }

    #[test]
    #[ignore = "release-mode CPU generation experiment"]
    fn generation_lod_benchmark() {
        let terrain = Terrain::new(TerrainConfig::from_seed(20261205));
        let mut positions: Vec<_> = (-8..=8)
            .flat_map(|z| (-8..=8).map(move |x| ChunkPos::new(x * 23, z * 23)))
            .collect();
        // Include an actual island and its edges; uniform sampling can now miss every island.
        let island = (-4096..4096).step_by(16).find_map(|z| {
            (-4096..4096).step_by(16).find(|&x| terrain.island_envelope(x as f32, z as f32).is_some())
                .map(|x| ChunkPos::from_block(x, z))
        }).unwrap();
        for dz in -3..=3 { for dx in -3..=3 { positions.push(ChunkPos::new(island.x + dx, island.z + dz)); } }
        let measure = |step| {
            let start = std::time::Instant::now();
            for &pos in &positions {
                std::hint::black_box(terrain.generate_far_surface(pos, step));
            }
            start.elapsed().as_secs_f64() * 1000.0
        };
        let steps = [
            ColumnStep::Exact,
            ColumnStep::Two,
            ColumnStep::Four,
            ColumnStep::Eight,
        ];
        let mut times = [[0.0; 5]; 4];
        for round in 0..5 {
            for i in 0..4 {
                let level = (i + round) % 4;
                times[level][round] = measure(steps[level]);
            }
        }
        for row in &mut times {
            row.sort_by(f64::total_cmp);
        }
        println!("{} chunks, exact {:.2} ms", positions.len(), times[0][2]);
        for level in 1..4 {
            let step = steps[level];
            let (mut total, mut worst, mut cliff_worst) = (0, 0, 0);
            let (mut island_union, mut island_intersection) = (0, 0);
            for &pos in &positions {
                let far = terrain.generate_far_surface(pos, step);
                let exact = terrain.generate_surface(pos);
                let (ox, oz) = pos.origin();
                for z in 0..GENERATION_PAGE_Z {
                    for x in 0..GENERATION_PAGE_X {
                        let h =
                            terrain.ground_height((ox + x as i32) as f32, (oz + z as i32) as f32);
                        // 洞底也可能是第一段的顶面。单独比较挖洞前的地貌高度。
                        let width = step as usize;
                        let center = (width - 1) as f32 * 0.5;
                        let sx = (ox + (x / width * width) as i32) as f32 + center;
                        let sz = (oz + (z / width * width) as i32) as f32 + center;
                        let (sampled_h, allowed) = terrain.relief(sx, sz);
                        let expected_top = features::cave_at_step(terrain.config.seed, sx, sz, sampled_h, allowed, width as i32)
                            .filter(|gap| gap.end == sampled_h)
                            .map_or(sampled_h, |gap| gap.start);
                        // 只比较基准高度以下的部分，竖井上方可能另有扰动岩层。
                        let ground_top = far.column(x, z).iter()
                            .take_while(|span| (span.start as usize) < sampled_h)
                            .last().unwrap().end as usize;
                        assert_eq!(ground_top, expected_top);
                        let error = h.abs_diff(sampled_h);
                        let plateau = features::mesa(
                            terrain.config.seed, &terrain.noise, (ox + x as i32) as f32, (oz + z as i32) as f32,
                        );
                        if plateau != features::mesa(terrain.config.seed, &terrain.noise, sx, sz) {
                            cliff_worst = cliff_worst.max(error);
                        } else {
                            worst = worst.max(error);
                        }
                        let has_island = |surface: &SurfaceChunk| {
                            surface.column(x, z).iter().any(|s| {
                                s.base == block::STONE && s.start as usize >= h + ISLAND_GAP
                            })
                        };
                        let a = has_island(&exact);
                        let b = far.column(x, z).iter().any(|span| {
                            span.start as usize >= sampled_h + ISLAND_GAP
                        });
                        island_union += usize::from(a || b);
                        island_intersection += usize::from(a && b);
                        total += error;
                    }
                }
            }
            let mae = total as f64 / (positions.len() * GENERATION_PAGE_X * GENERATION_PAGE_Z) as f64;
            let speedup = times[0][2] / times[level][2];
            let island_iou = island_intersection as f64 / island_union as f64;
            println!(
                "step {step:?}: {:.2} ms, {speedup:.1}x; ground MAE {mae:.2}, same plateau max {worst}, across cliffs max {cliff_worst} blocks; island footprint IoU {island_iou:.3}",
                times[level][2]
            );
            assert!(island_iou > 0.70);
            assert!(mae < 3.0 && worst <= 24);
            assert!(cliff_worst <= 166, "固定样本跨高原崖线的最大高差增大");
            assert!(speedup > 2.0);
        }
    }

    #[test]
    fn natural_columns_are_ordered_and_trees_are_reproducible() {
        let terrain = Terrain::new(TerrainConfig::from_seed(WORLD_SEED));
        let mut tree_logs = 0;
        let mut tree_leaves = 0;
        let mut verified_tree_determinism = false;
        for cz in -5..=5 {
            for cx in -5..=5 {
                let pos = ChunkPos::new(cx, cz);
                let surface = terrain.generate_surface(pos);
                for z in 0..GENERATION_PAGE_Z {
                    for x in 0..GENERATION_PAGE_X {
                        let spans = surface.column(x, z);
                        assert_eq!(spans[0].start, 0);
                        assert!(
                            spans.windows(2).all(|pair| pair[0].end <= pair[1].start),
                            "overlapping spans at chunk {pos:?}, column ({x}, {z}): {spans:?}"
                        );
                        tree_logs += spans
                            .iter()
                            .filter(|span| span.base == block::JUNGLE_LOG)
                            .count();
                        tree_leaves += spans
                            .iter()
                            .filter(|span| span.base == block::OAK_LEAVES)
                            .count();
                    }
                }
                if !verified_tree_determinism
                    && (0..GENERATION_PAGE_Z).any(|z| {
                        (0..GENERATION_PAGE_X).any(|x| {
                            surface.column(x, z).iter().any(|span| {
                                matches!(span.base, block::JUNGLE_LOG | block::OAK_LEAVES)
                            })
                        })
                    })
                {
                    let repeated = terrain.generate_surface(pos);
                    for z in 0..GENERATION_PAGE_Z {
                        for x in 0..GENERATION_PAGE_X {
                            assert_eq!(surface.column(x, z), repeated.column(x, z));
                        }
                    }
                    verified_tree_determinism = true;
                }
            }
        }
        assert!(tree_logs > 10 && tree_leaves > 100 && verified_tree_determinism);
    }

    #[test]
    fn natural_terrain_folds_above_and_below_the_heightfield() {
        let terrain = Terrain::new(TerrainConfig::from_seed(WORLD_SEED));
        let (mut raised, mut lowered, mut columns) = (0, 0, 0);
        for chunk_z in -2..=2 {
            for chunk_x in -2..=2 {
                let pos = ChunkPos::new(chunk_x * 7, chunk_z * 5);
                let surface = terrain.generate_surface(pos);
                let (ox, oz) = pos.origin();
                for z in 0..GENERATION_PAGE_Z {
                    for x in 0..GENERATION_PAGE_X {
                        let h =
                            terrain.ground_height((ox + x as i32) as f32, (oz + z as i32) as f32);
                        let spans = surface.column(x, z);
                        let top = spans.iter().rev().find(|span| span.base == block::STONE)
                            .map_or(0, |span| span.end as usize);
                        // 扰动只是折出少量悬垂，不应该把每列切成很多段。
                        assert!(spans.len() <= 6, "{spans:?}");
                        columns += 1;
                        raised += usize::from(top > h + 2);
                        lowered += usize::from(top + 2 < h);
                    }
                }
            }
        }
        // 普通地面应以小幅扰动为主，仍允许少量岩层抬升和下陷。
        assert!(raised > 0 && lowered > 0 && raised + lowered < columns / 5,
            "raised={raised} lowered={lowered} columns={columns}");
    }

    #[test]
    fn sparse_caves_have_deep_roofs_and_rare_connected_openings() {
        let terrain = Terrain::new(TerrainConfig::from_seed(42));
        let mut caves = 0;
        let mut entrances = 0;
        let mut connected = false;
        let mut checked_protected = 0;
        let mut samples = 0;
        let mut islands = 0;
        for z in (-2048..2048).step_by(4) {
            for x in (-2048..2048).step_by(4) {
                let (wx, wz) = (x as f32, z as f32);
                samples += 1;
                islands += usize::from(terrain.island_envelope(wx, wz).is_some());
                if features::cave(42, wx, wz, 160, true).is_none() { continue; }
                let (h, allowed) = terrain.relief(wx, wz);
                if !allowed {
                    if checked_protected < 32 {
                        // 3D 扰动让整张地形都可能出现小空腔，但只发生在 height ± BAND 以内；
                        // 带以下仍然必然实心，这条不变量必须一直成立。
                        let s = terrain.generate_surface(ChunkPos::from_block(x, z));
                        let floor = h.saturating_sub(volume::BAND);
                        let column = |y| s.get(ChunkPos::local_x(x), y, ChunkPos::local_z(z));
                        assert!((0..floor).all(|y| column(y) != block::AIR));
                        checked_protected += 1;
                    }
                    continue;
                }
                let gap = features::cave(42, wx, wz, h, true).unwrap();
                caves += 1;
                if gap.end < h {
                    assert!(h - gap.end >= 30);
                    continue;
                }
                entrances += 1;
                if connected { continue; }
                let pos = ChunkPos::from_block(x, z);
                let surface = terrain.generate_surface(pos);
                let column = |y| surface.get(ChunkPos::local_x(x), y, ChunkPos::local_z(z));
                assert!((gap.start..h).all(|y| column(y) == block::AIR));
                // Follow the shaft sideways into a column with an intact roof.
                for (dx, dz) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                    let y = gap.start + 6;
                    for i in 1..=6 {
                        let (px, pz) = (x + dx*i, z + dz*i);
                        let s = terrain.generate_surface(ChunkPos::from_block(px, pz));
                        let at = |y| s.get(ChunkPos::local_x(px), y, ChunkPos::local_z(pz));
                        if at(y) != block::AIR { break; }
                        if at(y+20) != block::AIR { connected = true; break; }
                    }
                }
            }
        }
        assert!(connected && entrances > 0 && entrances * 50 < caves);
        assert_eq!(checked_protected, 32);
        assert!(caves * 50 < samples);
        assert!(islands > 0 && islands * 500 < samples);
    }

    #[test]
    fn expanded_world_heights_keep_512_content_and_leave_upper_sky_empty() {
        let positions = [ChunkPos::new(0, 0), ChunkPos::new(-3, 5), ChunkPos::new(11, -7)];
        let baseline = Terrain::new(TerrainConfig::from_seed(42));
        for height in [1024, 2048] {
            let terrain = Terrain::new(TerrainConfig::from_seed(42).with_height(height));
            assert_eq!(terrain.height(), height);
            for pos in positions {
                let exact = terrain.generate_surface(pos);
                let reference = baseline.generate_surface(pos);
                for z in 0..GENERATION_PAGE_Z {
                    for x in 0..GENERATION_PAGE_X {
                        assert_eq!(exact.column(x, z), reference.column(x, z), "height {height} {pos:?}");
                        assert!(exact.column(x, z).iter().all(|span| usize::from(span.end) <= height));
                    }
                }
                assert!(exact.max_y() <= 512);
                for far_step in [ColumnStep::Two, ColumnStep::Four, ColumnStep::Eight] {
                    let far = terrain.generate_far_surface(pos, far_step);
                    assert!(far.column(0, 0).iter().all(|span| usize::from(span.end) <= height));
                }
                assert_eq!(exact.get(0, height - 1, 0), block::AIR);
            }
        }
    }

    #[test]
    fn density_grid_agrees_at_negative_chunk_border() {
        let noise = Perlin::new(19);
        let mut left = DensityGrid::new(&noise, -16, -32, crate::units::DEFAULT_WORLD_HEIGHT);
        let mut right = DensityGrid::new(&noise, 0, -32, crate::units::DEFAULT_WORLD_HEIGHT);
        for level in [0, 7, 26, 45, 64] {
            for z in 0..GENERATION_PAGE_Z {
                assert_eq!(
                    left.sample(GENERATION_PAGE_X, z, level),
                    right.sample(0, z, level)
                );
            }
        }
    }

    #[test]
    fn generated_terrain_contains_each_new_biome_material() {
        for seed in [42, 20261208] {
            let terrain = Terrain::new(TerrainConfig::from_seed(seed));
            let mut found = [0usize; 5];
            for z in (-8192..8192).step_by(64) {
                for x in (-8192..8192).step_by(64) {
                    let info = terrain.relief_info(x as f32, z as f32);
                    let base = landforms::sample(
                        &terrain.noise,
                        terrain.config.persistence,
                        x as f32,
                        z as f32,
                    );
                    found[0] += usize::from(info.height + 8 < (base.height.round() as usize));
                    match info.surface {
                        Surface::Sand => found[1] += 1,
                        Surface::Ice => found[2] += 1,
                        Surface::Basalt => found[3] += 1,
                        Surface::Bare => found[4] += 1,
                        Surface::Grass | Surface::Snow => {}
                    }
                }
            }
            assert!(found.iter().all(|&count| count > 0), "seed {seed}: {found:?}");
        }
    }

    #[test]
    fn surface_matches_full_and_world_seeds_are_independent() {
        let pos = ChunkPos::new(-2, 1);
        let a = Terrain::new(TerrainConfig::from_seed(1234));
        let b = Terrain::new(TerrainConfig::from_seed(1235));
        let surface = a.generate_surface(pos);
        let other = b.generate_surface(pos);
        let full = crate::world::chunk::Chunk::from_surface(
            a.generate_surface(pos),
            crate::units::DEFAULT_WORLD_HEIGHT,
        );
        assert!(
            (0..GENERATION_PAGE_Z)
                .any(|z| (0..GENERATION_PAGE_X).any(|x| surface.column(x, z) != other.column(x, z)))
        );
        assert_eq!(full.sections().cube_bytes(), 0, "未物化前不分配稠密立方块");
        assert_eq!(surface.max_y(), full.max_y());
        for y in 0..crate::units::DEFAULT_WORLD_HEIGHT {
            for z in 0..GENERATION_PAGE_Z {
                for x in 0..GENERATION_PAGE_X {
                    assert_eq!(surface.get(x, y, z), full.get(x, y, z));
                }
            }
        }
    }
