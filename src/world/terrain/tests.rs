mod cave_lod;

#[test]
fn biome_heights_and_transitions_are_continuous() {
    let extent = 4096;
    let step = 64;
    let size = (2 * extent / step) as usize;
    for seed in [42, 20261208] {
        let terrain = Terrain::new(TerrainConfig::from_seed(seed));
        let mut heights: [Vec<usize>; climate::Biome::ALL.len()] =
            std::array::from_fn(|_| Vec::new());
        let mut grid = vec![(Biome::Plains, 0usize); size * size];
        for iz in 0..size {
            for ix in 0..size {
                let x = -extent + ix as i32 * step;
                let z = -extent + iz as i32 * step;
                let info = terrain.relief_info(x as f32, z as f32);
                heights[info.biome.index()].push(info.height);
                grid[iz * size + ix] = (info.biome, info.height);
            }
        }
        for samples in &heights {
            if samples.len() < 20 {
                continue;
            }
            let min = *samples.iter().min().unwrap();
            let max = *samples.iter().max().unwrap();
            assert!(min > 60 && max < terrain.height() - 24, "seed {seed}: height range {min}..{max}");
        }
        // 沿跨群系的采样线逐格检查，允许长坡积累较大的总落差。
        for iz in 0..size {
            for ix in 0..size {
                let (biome, height) = grid[iz * size + ix];
                for (dx, dz) in [(1, 0), (0, 1)] {
                    if ix + dx >= size || iz + dz >= size {
                        continue;
                    }
                    let (other, end) = grid[(iz + dz) * size + ix + dx];
                    if biome == other {
                        continue;
                    }
                    assert!(height.abs_diff(end) <= 2 * step as usize);
                    let mut previous = height;
                    for offset in 1..=step {
                        let x = -extent + ix as i32 * step + offset * dx as i32;
                        let z = -extent + iz as i32 * step + offset * dz as i32;
                        let h = terrain.ground_height(x as f32, z as f32);
                        assert!(previous.abs_diff(h) <= 12, "seed {seed}: ({x},{z}) {previous} -> {h}");
                        previous = h;
                    }
                }
            }
        }
    }
}

    use super::*;
    use crate::world::block;
    use crate::world::vegetation::{
        fixture_feature, PlantSource, SurfaceKey, VegetationSource, WorldXZ,
    };

    #[test]
    fn mesa_has_two_cliffs_in_the_shared_ground_profile() {
        let terrain = Terrain::new(TerrainConfig::from_seed(42).with_biome(Some(Biome::Desert)));
        let line: Vec<_> = (-932..=-584)
            .map(|x| {
                (
                    x,
                    terrain.ground_height(x as f32, -3528.0),
                    terrain.relief_info(x as f32, -3528.0).surface,
                )
            })
            .collect();
        assert!(line.windows(2).all(|pair| pair[1].1.abs_diff(pair[0].1) <= 4));
        assert_eq!(line[0].2, Surface::Sand);
        assert_eq!(line.last().unwrap().2, Surface::Sand);
        assert!(line.iter().any(|entry| entry.2 == Surface::Bare));
        assert!(line[32].1 >= line[0].1 + 15);
        assert!(line[304].1 >= line[348].1 + 15);
    }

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
                        let (sampled_h, policy) = terrain.relief(sx, sz);
                        let expected_top = features::cave_at_step(terrain.config.seed, sx, sz, sampled_h, policy, width as i32)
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
        let terrain = Terrain::new(TerrainConfig::from_seed(42));
        let mut tree_logs = 0;
        let mut tree_leaves = 0;
        let mut verified_tree_determinism = false;
        for cz in -402..=-398 {
            for cx in -142..=-138 {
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
        assert!(
            tree_logs > 10 && tree_leaves > 100 && verified_tree_determinism,
            "logs={tree_logs} leaves={tree_leaves} determined={verified_tree_determinism}"
        );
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
    fn cave_policies_keep_roofs_and_rare_openings() {
        let terrain = Terrain::new(TerrainConfig::from_seed(42));
        assert!(features::cave(42, -233., -1000., 170, CavePolicy::Disabled).is_none());
        let capped = features::cave(
            42,
            -233.,
            -1000.,
            170,
            CavePolicy::UndergroundOnly { min_cover: 32 },
        )
        .unwrap();
        assert!(capped.end <= 170 - 32 && capped.end < 170);

        let (height, policy) = terrain.relief(2312.0, -3888.0);
        assert_eq!(policy, CavePolicy::Allowed);
        let shaft = features::cave(42, 2312.0, -3888.0, height, policy).unwrap();
        assert_eq!(shaft.end, height);

        let mut underground = 0;
        let mut checked = 0;
        for z in (-1024..1024).step_by(16) {
            for x in (-1024..1024).step_by(16) {
                let (h, policy) = terrain.relief(x as f32, z as f32);
                let CavePolicy::UndergroundOnly { min_cover } = policy else {
                    continue;
                };
                let Some(gap) = features::cave(42, x as f32, z as f32, h, policy) else {
                    continue;
                };
                underground += 1;
                assert!(gap.end + min_cover <= h && gap.end < h);
                if checked < 2 {
                    let surface = terrain.generate_surface(ChunkPos::from_block(x, z));
                    let at = |y| {
                        surface.get(ChunkPos::local_x(x), y, ChunkPos::local_z(z))
                    };
                    assert!((gap.end..gap.end + min_cover).all(|y| at(y) != block::AIR));
                    checked += 1;
                }
            }
        }
        assert!(underground > 0, "origin alpine region should have underground-only caves");
        assert_eq!(checked, 2);
        assert!(terrain.island_envelope(-3456.0, 240.0).is_some());
    }

    #[test]
    fn islands_are_filtered_by_biome_footprint_and_material() {
        let terrain = Terrain::new(TerrainConfig::from_seed(42));
        let (_, _, surface) = terrain.island_envelope(-3456.0, 240.0).unwrap();
        let center_biome = super::climate::weights(&terrain.noise, -3456.0, 240.0)
            .dominant()
            .0;
        assert_eq!(
            surface,
            match center_biome {
                Biome::Alpine => Surface::Snow,
                Biome::Steppe | Biome::Karst => Surface::DryGrass,
                _ => Surface::Grass,
            }
        );

        let mut rejected = false;
        for cz in -30..30 {
            for cx in -30..30 {
                let Some(site) = features::island_site(42, cx, cz) else {
                    continue;
                };
                let center_biome = super::climate::weights(
                    &terrain.noise,
                    site.center_x,
                    site.center_z,
                )
                .dominant()
                .0;
                if matches!(center_biome, Biome::Desert | Biome::Volcanic | Biome::Badlands) {
                    assert!(terrain
                        .island_envelope(site.center_x, site.center_z)
                        .is_none());
                    rejected = true;
                }
            }
        }
        assert!(rejected, "should encounter an island candidate in an excluded biome");
    }

    #[test]
    fn mountain_ranges_have_deep_valleys_and_scale_to_lower_ceilings() {
        let config = TerrainConfig::from_seed(42);
        let terrain = Terrain::new(config);
        assert_eq!(terrain.height(), 2048);
        let peak = terrain.ground_height(9808.0, 8784.0);
        assert!(peak > 1650);
        // 主峰周围三公里应当是连续的高原，且有足够宽的山体支撑。
        let mut high_slopes = 0;
        for dz in (-1500..=1500).step_by(100) {
            for dx in (-1500..=1500).step_by(100) {
                let h = terrain.ground_height((9808 + dx) as f32, (8784 + dz) as f32);
                assert!(h > 550, "lowland beside summit at {dx}, {dz}");
                high_slopes += usize::from(h > 1000);
            }
        }
        assert!(high_slopes > 450);
        let mut previous = peak;
        for height in [1024, 512] {
            let short = Terrain::new(config.with_height(height));
            let summit = short.ground_height(9808.0, 8784.0);
            assert!(summit > 300 && summit < height - 24 && summit < previous);
            previous = summit;
        }

        let range = Terrain::new(config.with_biome(Some(Biome::Alpine)));
        let mut peaks = 0;
        let mut in_valley = true;
        let mut last = range.ground_height(-8192.0, 0.0);
        for x in -8192..8192 {
            let h = range.ground_height(x as f32, 0.0);
            assert!(last.abs_diff(h) <= 12, "x={x}: {last} -> {h}");
            if h < 790 {
                in_valley = true;
            } else if h > 1260 && in_valley {
                peaks += 1;
                in_valley = false;
            }
            last = h;
        }
        assert!(peaks >= 2, "distinct ridges: {peaks}");
    }

    #[test]
    fn volcanic_rim_encircles_a_bowl_with_an_uneven_lip() {
        let terrain = Terrain::new(TerrainConfig::from_seed(42));
        let (x, z) = (-1538.0, 14393.0);
        let floor = terrain.ground_height(x, z);
        let mut rim = Vec::new();
        for i in 0..32 {
            let (sin, cos) = (i as f32 * std::f32::consts::TAU / 32.0).sin_cos();
            let height = |r: f32| terrain.ground_height(x + cos * r, z + sin * r);
            let lip = (380..=540).step_by(10).map(|r| height(r as f32)).max().unwrap();
            if lip > floor + 150 && lip > height(800.0) {
                rim.push(lip);
            }
        }
        assert!(rim.len() >= 24, "intact rim sectors: {}", rim.len());
        assert!(rim.iter().max().unwrap() - rim.iter().min().unwrap() > 100);
    }

    #[test]
    fn coastal_clouds_have_more_moisture_than_arid_interiors() {
        let terrain = Terrain::new(TerrainConfig::from_seed(42));
        assert!(terrain.cloud_moisture(3264.0, 2400.0) > 0.90);
        for (x, z, biome) in [
            (-15200.0, 20000.0, Biome::Desert),
            (-1538.0, 14393.0, Biome::Volcanic),
        ] {
            assert_eq!(terrain.relief_info(x, z).biome, biome);
            assert!(terrain.cloud_moisture(x, z) < 0.10);
        }
    }

    #[test]
    fn lowlands_match_across_world_heights() {
        let positions = [
            ChunkPos::from_block(2312, -3888),
            ChunkPos::from_block(1184, -3632),
            ChunkPos::from_block(-2816, -8192),
        ];
        let baseline = Terrain::new(TerrainConfig::from_seed(42).with_height(512));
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
            let mut found = [0usize; 6];
            let mut materials = std::collections::BTreeSet::new();
            for z in (-12288..12288).step_by(64) {
                for x in (-12288..12288).step_by(64) {
                    let info = terrain.relief_info(x as f32, z as f32);
                    let span = SolidSpan {
                        start: 0,
                        end: info.height as u16,
                        base: block::STONE,
                        surface: info.surface,
                    };
                    materials.insert(span.material(span.end - 1));
                    if info.biome == Biome::Volcanic {
                        let site = terrain.environment(x as f32, z as f32, 0.0);
                        assert!(site.temperature_c > 40.0);
                        if info.surface == Surface::SolidMagma {
                            assert!(site.temperature_c >= 70.0);
                        }
                    }
                    assert_eq!(Surface::from_u8(info.surface as u8), Some(info.surface));
                    found[0] += usize::from(info.biome == Biome::Plains);
                    match info.surface {
                        Surface::Sand => found[1] += 1,
                        Surface::Ice => found[2] += 1,
                        Surface::Basalt => found[3] += 1,
                        Surface::Bare => found[4] += 1,
                        Surface::DryGrass => found[5] += 1,
                        _ => {}
                    }
                }
            }
            for id in [
                block::LIMESTONE, block::SANDSTONE, block::RED_SAND, block::TERRACOTTA,
                block::GRAVEL, block::MUD, block::CLAY, block::MOSS, block::ASH, block::GRANITE,
                block::OBSIDIAN, block::SOLID_MAGMA,
            ] {
                assert!(materials.contains(&id), "seed {seed} missing {}", block::info(id).name);
            }
            assert!(found.iter().all(|&count| count > 0), "seed {seed}: {found:?}");
        }
    }

    #[test]
    fn forced_biome_parameter_keeps_only_that_landform() {
        let natural = Terrain::new(TerrainConfig::from_seed(42));
        let steppe = Terrain::new(TerrainConfig::from_seed(42).with_biome(Some(Biome::Steppe)));
        let (x, z) = (-5760.0, -8192.0);
        let natural_sample = natural.relief_info(x, z);
        let steppe_sample = steppe.relief_info(x, z);
        assert_eq!(natural_sample.biome, Biome::Desert);
        assert_eq!(steppe_sample.biome, Biome::Steppe);
        assert_eq!(steppe_sample.surface, Surface::DryGrass);
        assert_ne!(steppe_sample.height, natural_sample.height);

        for biome in Biome::ALL {
            let terrain = Terrain::new(TerrainConfig::from_seed(42).with_biome(Some(biome)));
            for (x, z) in [(0.0, 0.0), (-5760.0, -8192.0), (8192.0, -1536.0)] {
                let info = terrain.relief_info(x, z);
                assert_eq!(info.biome, biome, "{biome:?} at ({x},{z})");
                assert!((60..terrain.height() - 24).contains(&info.height));
                if biome == Biome::Steppe {
                    if info.height <= 102 {
                        assert_eq!(info.surface, Surface::Gravel);
                        assert_eq!(info.habitat.grass, 0.0);
                    } else {
                        assert_eq!(info.surface, Surface::DryGrass);
                    }
                }
            }
        }
        let desert = Terrain::new(TerrainConfig::from_seed(42).with_biome(Some(Biome::Desert)));
        let info = desert.relief_info(123.0, 456.0);
        assert_eq!(info.biome, Biome::Desert);
        assert_eq!(info.surface, Surface::Sand);
        assert_eq!(info.habitat.grass, 0.0);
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
