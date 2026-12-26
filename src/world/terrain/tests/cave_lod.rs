use super::*;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};

const STEPS: [i32; 6] = [1, 2, 4, 8, 16, 32];

fn page_ranges(terrain: &Terrain, x: i32, z: i32, step: ColumnStep) -> Vec<std::ops::Range<u16>> {
    if step != ColumnStep::Exact {
        return coarse_column(terrain, x, z, step)
            .iter()
            .map(|s| s.start..s.end)
            .collect();
    }
    let page = terrain.generate_surface(ChunkPos::from_block(x, z));
    page.column(ChunkPos::local_x(x), ChunkPos::local_z(z))
        .iter()
        .map(|s| s.start..s.end)
        .collect()
}

fn coarse_column(terrain: &Terrain, x: i32, z: i32, step: ColumnStep) -> Vec<SolidSpan> {
    let step = step as i32;
    let center = |v: i32| (v.div_euclid(step) * step) as f32 + (step - 1) as f32 * 0.5;
    let mut spans = Vec::new();
    terrain.sample_far_column(center(x), center(z), step, &mut spans);
    spans
}

fn tile_ranges(terrain: &Terrain, x: i32, z: i32) -> Vec<std::ops::Range<u16>> {
    let width = crate::lod::TILE_SAMPLE_CELLS as i32;
    let key = tile::TileKey::new(0, x.div_euclid(width), z.div_euclid(width));
    let index = (z.rem_euclid(width) * (width + 1) + x.rem_euclid(width)) as usize;
    terrain
        .tile_summary(key)
        .layers
        .iter()
        .map(|layer| layer.bottom[index]..layer.top[index])
        .filter(|range| !range.is_empty())
        .collect()
}

#[test]
fn cave_reference_profiles() {
    let terrain = Terrain::new(TerrainConfig::from_seed(42));
    assert!(connected(&terrain, 1184, -3632));
    assert_eq!(gap_at(&terrain, 1184, -3632), Some(73..121));
    assert_eq!(tile_ranges(&terrain, 1184, -3632), [0..73]);
    assert_eq!(
        page_ranges(&terrain, 1184, -3632, ColumnStep::Two),
        [0..73, 89..121]
    );
    assert!(features::cave(42, -233., -1000., 170, CavePolicy::Allowed).is_some());
    assert!(gap_at(&terrain, -160, 0).is_none());
    for (x, z, expected) in [
        (2311, -3888, vec![0..67, 83..124]), // roofed chamber
        (1184, -3632, vec![0..73]),          // vertical entrance
        (2312, -3888, vec![0..67, 123..124]), // shaft with displaced roof at coarse step
        (23582, -21058, vec![0..53, 57..99, 99..100, 372..402]), // island above a chamber
        (-160, 0, vec![0..437]),             // protected ground
        (-233, -1000, vec![0..129, 131..179]), // negative wobble overhang
    ] {
        let exact = page_ranges(&terrain, x, z, ColumnStep::Exact);
        assert_eq!(exact, expected, "({x},{z})");
        let coarse = page_ranges(&terrain, x, z, ColumnStep::Two);
        let tile = tile_ranges(&terrain, x, z);
        println!("({x},{z}) exact={exact:?} page2={coarse:?} tile0={tile:?}");
    }
}

#[test]
fn far_caves_match_undisturbed_ground_and_preserve_island_layers() {
    let terrain = Terrain::new(TerrainConfig {
        wobble: false,
        ..TerrainConfig::from_seed(42)
    });
    let mut spans = Vec::new();
    for (x, z) in [
        (2311, -3888),
        (2312, -3888),
        (1184, -3632),
        (-160, 0),
    ] {
        let page = terrain.generate_surface(ChunkPos::from_block(x, z));
        let exact = page.column(ChunkPos::local_x(x), ChunkPos::local_z(z));
        terrain.sample_far_column(x as f32, z as f32, 1, &mut spans);
        assert_eq!(spans, exact, "({x},{z})");
        assert_eq!(
            tile_ranges(&terrain, x, z),
            page_ranges(&terrain, x, z, ColumnStep::Exact)
        );
    }
    let (x, z) = (2311, -3888);
    let column = coarse_column(&terrain, x, z, ColumnStep::Two);
    assert_eq!(column.len(), 2);
    assert_eq!(column[0].end, 67);
    assert_eq!(column[1].start, 83);
    assert_eq!(column[1].end, 123);
    assert_ne!(column[1].material(122), block::AIR);
    let island = page_ranges(&terrain, 23582, -21058, ColumnStep::Exact);
    assert_eq!(
        tile_ranges(&terrain, 23582, -21058),
        [0..53, 57..99, 99..100, 374..401]
    );
    assert!(island.len() >= 3 && island.last().unwrap().start > 300);
}

#[test]
fn sampled_island_above_a_cave_survives_every_tile_step() {
    let terrain = Terrain::new(TerrainConfig {
        wobble: false,
        ..TerrainConfig::from_seed(42)
    });
    // 固定世界采样点，只改变步长。实际粗网格可能错过该点。
    let mut spans = Vec::new();
    for level in 0..=crate::lod::TILE_MAX_LEVEL {
        let step = crate::lod::tile_sample_step(level);
        terrain.sample_far_column(23582.0, -21058.0, step, &mut spans);
        let ranges: Vec<_> = spans.iter().map(|s| s.start..s.end).collect();
        assert_eq!(ranges, [0..53, 57..99, 99..100, 374..401], "step={step}");
    }
}

fn gap_at(terrain: &Terrain, x: i32, z: i32) -> Option<std::ops::Range<usize>> {
    let (height, policy) = terrain.relief(x as f32, z as f32);
    features::cave(terrain.config.seed, x as f32, z as f32, height, policy)
}

#[test]
fn wide_cells_preserve_the_chamber_and_signal_a_missed_shaft() {
    let terrain = Terrain::new(TerrainConfig::from_seed(42));
    let mut spans = Vec::new();
    for step in [8, 16, 32, 64, 128] {
        assert!(!terrain.sample_far_column(2311.0, -3888.0, step, &mut spans));
        assert_eq!(spans.len(), 2);
        assert_eq!(spans[0].end, 67);
        assert_eq!(spans[1].end, 123);
    }
    let width = crate::lod::tile_width_blocks(3);
    let key = tile::TileKey::new(
        3,
        1184i32.div_euclid(width),
        (-3632i32).div_euclid(width),
    );
    let mut summary = terrain.tile_summary(key);
    assert_eq!(summary.error.entrance_error, 6);
    // Isolate the entrance signal from other relief in this tile.
    summary.error.max_height_delta = 0;
    let [ox, oz] = key.origin();
    let mut config = tile::TileSelectionConfig {
        camera: [ox as f32 + 40.0, 100.0, oz as f32 + 120.0],
        viewport_height_px: 1080.0,
        vertical_fov_rad: 70.0f32.to_radians(),
        view_radius_blocks: 4096.0,
        near_clusters: Default::default(),
        world_height: 512,
        max_tiles: 64,
        near_plane_blocks: 0.5,
    };
    assert!(tile::tile_needs_refine(&config, 770.0, key, &summary));
    config.camera[2] = 3000.0;
    assert!(!tile::tile_needs_refine(&config, 770.0, key, &summary));
    summary.error.max_height_delta = 166;
    assert!(!tile::tile_needs_refine(&config, 770.0, key, &summary));
    config.camera[2] = oz as f32 + 120.0;
    summary.error.entrance_error = 0;
    assert!(tile::tile_needs_refine(&config, 770.0, key, &summary));
}

// Search through face-adjacent air. A shaft must reach both sky and a roofed
// chamber in the same connected component, even when the exit bends sideways.
fn connected(terrain: &Terrain, x: i32, z: i32) -> bool {
    let mut pages = HashMap::new();
    let mut visited = HashSet::new();
    let mut queue = VecDeque::from([(x, gap_at(terrain, x, z).unwrap().start + 6, z)]);
    let mut sky = false;
    let mut chamber = false;
    while let Some((px, y, pz)) = queue.pop_front() {
        if px.abs_diff(x) > 12 || pz.abs_diff(z) > 12 || !visited.insert((px, y, pz)) {
            continue;
        }
        let pos = ChunkPos::from_block(px, pz);
        let surface = pages
            .entry(pos)
            .or_insert_with(|| terrain.generate_surface(pos));
        let column = surface.column(ChunkPos::local_x(px), ChunkPos::local_z(pz));
        if column
            .iter()
            .any(|span| (span.start..span.end).contains(&(y as u16)))
        {
            continue;
        }
        if y >= column.last().unwrap().end as usize {
            sky = true;
        } else if !chamber {
            let height = terrain.ground_height(px as f32, pz as f32);
            chamber =
                gap_at(terrain, px, pz).is_some_and(|gap| gap.end < height && gap.contains(&y));
        }
        if sky && chamber {
            return true;
        }
        queue.extend([
            (px - 1, y, pz),
            (px + 1, y, pz),
            (px, y, pz - 1),
            (px, y, pz + 1),
        ]);
        if y > 0 {
            queue.push_back((px, y - 1, pz));
        }
        if y + 1 < terrain.height() {
            queue.push_back((px, y + 1, pz));
        }
    }
    false
}

#[test]
#[ignore = "fixed-seed cave entrance survey"]
fn cave_sampling_survey() {
    let terrain = Terrain::new(TerrainConfig::from_seed(42));
    let mut shafts = BTreeMap::new();
    for z in -1920i32..1920 {
        for x in -1920i32..1920 {
            let (wx, wz) = (x as f32, z as f32);
            // Height 160 clears every depth check. Only use this as a footprint filter.
            if features::cave(42, wx, wz, 160, CavePolicy::Allowed).is_none() {
                continue;
            }
            let (height, policy) = terrain.relief(wx, wz);
            if let Some(gap) = features::cave(42, wx, wz, height, policy) {
                if gap.end == height {
                    let key = (x.div_euclid(160), z.div_euclid(160));
                    shafts.entry(key).or_insert_with(Vec::new).push((x, z));
                }
            }
        }
    }
    let mut hits = [0; STEPS.len()];
    let mut candidates = HashSet::new();
    features::any_entrance(42, [-1920, -1920], 3840, |x, z| {
        let (height, policy) = terrain.relief(x as f32, z as f32);
        if features::cave(42, x as f32, z as f32, height, policy)
            .is_some_and(|gap| gap.end == height)
        {
            assert!(candidates.insert((x, z)));
        }
        false
    });
    assert_eq!(candidates, shafts.values().flatten().copied().collect());
    let mut direct_hits = [0; STEPS.len()];
    let mut open = 0;
    let mut checked = 0;
    let mut roofs = 0;
    let mut spans = Vec::new();
    for columns in shafts.values() {
        for &(x, z) in columns {
            let page = terrain.generate_surface(ChunkPos::from_block(x, z));
            let exact = page.column(ChunkPos::local_x(x), ChunkPos::local_z(z));
            terrain.sample_far_column(x as f32, z as f32, 1, &mut spans);
            let height = terrain.ground_height(x as f32, z as f32);
            let roof = |column: &[SolidSpan]| {
                let mut layers = column.iter().filter(|span| {
                    span.base == block::STONE
                        && (height..height + DISTURBANCE_BAND).contains(&(span.start as usize))
                });
                let first = layers.next()?;
                Some(first.start..layers.last().unwrap_or(first).end)
            };
            let expected = roof(exact);
            assert_eq!(roof(&spans), expected, "shaft ({x},{z})");
            checked += 1;
            roofs += usize::from(expected.is_some());
        }
        if !columns.iter().any(|&(x, z)| connected(&terrain, x, z)) {
            continue;
        }
        open += 1;
        let direct: Vec<_> = columns
            .iter()
            .copied()
            .filter(|&(x, z)| {
                let floor = gap_at(&terrain, x, z).unwrap().start;
                let exact = page_ranges(&terrain, x, z, ColumnStep::Exact);
                exact.last().unwrap().end as usize == floor && connected(&terrain, x, z)
            })
            .collect();
        if let Some(&(x, z)) = direct.first() {
            for level in 3..=5 {
                let width = crate::lod::tile_width_blocks(level);
                let key = tile::TileKey::new(level, x.div_euclid(width), z.div_euclid(width));
                assert_eq!(terrain.tile_summary(key).error.entrance_error, 6, "{key:?}");
            }
        }
        for (i, step) in STEPS.iter().enumerate() {
            let on_grid = |(x, z): &(i32, i32)| x % step == 0 && z % step == 0;
            hits[i] += usize::from(columns.iter().any(on_grid));
            direct_hits[i] += usize::from(direct.iter().any(on_grid));
        }
    }
    println!("checked {checked} shaft columns, {roofs} with roofs");
    println!(
        "candidates={} open={open} steps={STEPS:?} hits={hits:?} direct={direct_hits:?}",
        shafts.len()
    );
    assert_eq!((shafts.len(), open), (13, 5));
    assert_eq!(hits, [5, 5, 5, 2, 1, 0]);
    assert_eq!(direct_hits, [4, 3, 3, 1, 0, 0]);
}
