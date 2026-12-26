use super::*;
use crate::units::DEFAULT_WORLD_HEIGHT;
use crate::world::coords::ChunkPos;
use crate::world::surface::{SolidSpan, Surface};

fn make_surface(mut column: impl FnMut(usize, usize) -> Vec<SolidSpan>) -> SurfaceChunk {
    let mut surface = SurfaceChunk::new();
    for z in 0..GENERATION_PAGE_Z {
        for x in 0..GENERATION_PAGE_X {
            surface.push_column(&column(x, z));
        }
    }
    surface
}

fn span(start: u16, end: u16, base: BlockId, grass: bool) -> SolidSpan {
    SolidSpan {
        start,
        end,
        base,
        surface: if grass { Surface::Grass } else { Surface::Bare },
    }
}

#[test]
fn bitmask_handles_word_boundaries_full_and_empty_columns() {
    let mut mask = BitMask::new(130).unwrap();
    assert!(mask.is_empty());
    assert_eq!(mask.count_ones(), 0);
    assert_eq!(mask.count_below(0), 0);
    for layer in [0usize, 63, 64, 127] {
        mask.set(layer).unwrap();
    }
    assert_eq!(mask.count_ones(), 4);
    assert_eq!(mask.count_below(0), 0);
    assert_eq!(mask.count_below(63), 1);
    assert_eq!(mask.count_below(64), 2);
    assert_eq!(mask.count_below(65), 3);
    assert_eq!(mask.count_below(127), 3);
    assert_eq!(mask.count_below(128), 4);
    assert_eq!(mask.count_below(130), 4);
    assert!(mask.get(63).unwrap());
    assert!(mask.get(64).unwrap());
    assert!(!mask.get(62).unwrap());
    assert_eq!(mask.get(130), Err(ChunkError::InvalidLayer { layer: 130, layers: 130 }));
    assert_eq!(mask.set(130), Err(ChunkError::InvalidLayer { layer: 130, layers: 130 }));

    mask.clear(64).unwrap();
    assert!(!mask.get(64).unwrap());
    assert_eq!(mask.count_ones(), 3);

    let mut full = BitMask::new(130).unwrap();
    full.fill_all();
    assert_eq!(full.count_ones(), 130);
    assert!(full.get(0).unwrap() && full.get(63).unwrap() && full.get(64).unwrap() && full.get(129).unwrap());
    assert_eq!(full.count_below(64), 64);
    assert_eq!(full.count_below(130), 130);
    assert_eq!(BitMask::new(0), Err(ChunkError::InvalidMaskWidth(0)));
}

#[test]
fn cube_blocks_validate_lengths_and_indexes_and_uniform_has_zero_allocation() {
    let uniform = CubeBlocks::uniform(block::STONE);
    assert_eq!(uniform.byte_size(), 0);
    assert_eq!(uniform.get(16, [0, 0, 0]), Ok(block::STONE));
    assert_eq!(uniform.get(16, [16, 0, 0]), Err(ChunkError::IndexOutOfRange));
    assert!(uniform.get(16, [15, 15, 15]).is_ok());

    let mut dense = vec![block::StateId::AIR; 16 * 16 * 16];
    dense[15] = block::StateId::default_for(block::GRASS).unwrap();
    let dense = CubeBlocks::dense(16, dense.into_boxed_slice()).unwrap();
    assert_eq!(dense.byte_size(), 16 * 16 * 16 * 2);
    assert_eq!(dense.get(16, [15, 0, 0]), Ok(block::GRASS));
    assert_eq!(dense.get(16, [7, 8, 9]), Ok(block::AIR));
    assert!(matches!(dense, CubeBlocks::Dense(_)));

    let too_short = CubeBlocks::Dense(vec![block::StateId::AIR; 10].into_boxed_slice());
    assert_eq!(
        too_short.validate(16),
        Err(ChunkError::InvalidDenseLength {
            expected: 4096,
            actual: 10
        })
    );
    assert_eq!(CubeBlocks::dense(0, Box::new([])), Err(ChunkError::InvalidSide(0)));

    let uniform_built = CubeBlocks::from_fn(4, |_| block::STONE).unwrap();
    assert_eq!(uniform_built, CubeBlocks::uniform(block::STONE));
    let mixed = CubeBlocks::from_fn(4, |[x, _, _]| if x == 0 { block::AIR } else { block::STONE }).unwrap();
    assert!(matches!(mixed, CubeBlocks::Dense(_)));
    assert_eq!(mixed.get(4, [0, 0, 0]), Ok(block::AIR));
    assert_eq!(mixed.get(4, [3, 3, 3]), Ok(block::STONE));
}

#[test]
fn section_column_tracks_known_occupied_and_materialized_states() {
    let mut column = SectionColumn::new(16, 130).unwrap();
    assert_eq!(column.state(63), Ok(LayerState::Unknown));
    assert_eq!(column.get(63, [0, 0, 0]), None);
    assert_eq!(
        column.materialize(63, CubeBlocks::uniform(block::STONE)),
        Err(ChunkError::UnknownLayer(63))
    );

    column.set_known(2, true).unwrap();
    column.set_known(63, true).unwrap();
    column.set_known(64, true).unwrap();
    column.set_known(65, false).unwrap();
    assert_eq!(column.state(65), Ok(LayerState::Empty));
    assert_eq!(column.get(65, [0, 0, 0]), Some(block::AIR));
    assert_eq!(
        column.materialize(65, CubeBlocks::uniform(block::STONE)),
        Err(ChunkError::EmptyLayer(65))
    );
    assert_eq!(column.get(63, [0, 0, 0]), None, "非空未物化层应回查精确列");

    column.materialize(2, CubeBlocks::uniform(block::DIRT)).unwrap();
    column.materialize(64, CubeBlocks::uniform(block::GRASS)).unwrap();
    column.materialize(63, CubeBlocks::uniform(block::STONE)).unwrap();
    assert_eq!(column.state(63), Ok(LayerState::Materialized));
    assert_eq!(column.materialized_count(), 3);
    assert_eq!(column.get(2, [1, 2, 3]), Some(block::DIRT));
    assert_eq!(column.get(63, [1, 2, 3]), Some(block::STONE));
    assert_eq!(column.get(64, [1, 2, 3]), Some(block::GRASS));
    assert_eq!(
        column.materialize(2, CubeBlocks::uniform(block::AIR)),
        Err(ChunkError::EmptyLayer(2))
    );

    // 替换已物化层，不改变其他层的紧凑下标。
    column.materialize(63, CubeBlocks::uniform(block::OAK_LEAVES)).unwrap();
    assert_eq!(column.get(63, [1, 2, 3]), Some(block::OAK_LEAVES));
    assert_eq!(column.get(2, [1, 2, 3]), Some(block::DIRT));
    assert_eq!(column.get(64, [1, 2, 3]), Some(block::GRASS));

    // 清除已知状态同时清除 occupied 和立方块，维持 occupied ⊆ known。
    column.clear_known(63).unwrap();
    assert_eq!(column.state(63), Ok(LayerState::Unknown));
    assert_eq!(column.cube(63), None);
    assert_eq!(column.get(63, [0, 0, 0]), None);
    assert_eq!(column.known_count(), 3);

    column.set_known(64, false).unwrap();
    assert_eq!(column.state(64), Ok(LayerState::Empty));
    assert_eq!(column.cube(64), None);
    assert_eq!(column.occupied_count(), 1);
    assert_eq!(column.materialized_count(), 1);
}

#[test]
fn clipping_spans_preserves_original_grass_and_dirt_material() {
    let grass = span(0, 66, block::STONE, true);
    let column = [grass];
    // 原始语义：65 是草，62..=64 是土，63 是土，31 是基岩/石头。
    assert_eq!(grass.material(65), block::GRASS);
    assert_eq!(grass.material(62), block::DIRT);
    assert_eq!(grass.material(63), block::DIRT);
    assert_eq!(grass.material(31), block::STONE);

    let full: Vec<_> = SurfaceChunk::clipped_solid_runs(&column, 48, 66).collect();
    assert_eq!(full.len(), 18);
    assert!(full.contains(&(65, block::GRASS)));
    assert!(full.iter().filter(|(y, _)| (62..=64).contains(y)).all(|(_, id)| *id == block::DIRT));

    let below_top: Vec<_> = SurfaceChunk::clipped_solid_runs(&column, 48, 64).collect();
    assert_eq!(below_top.len(), 16);
    assert!(!below_top.iter().any(|(_, id)| *id == block::GRASS));
    assert_eq!(below_top.last(), Some(&(63, block::DIRT)));

    let lower: Vec<_> = SurfaceChunk::clipped_solid_runs(&column, 16, 48).collect();
    assert!(lower.contains(&(31, block::STONE)));
    assert_eq!(lower.len(), 32);
}

#[test]
fn chunk_queries_match_surface_before_and_after_cheap_materialization() {
    let make = || {
        make_surface(|x, z| {
            if x == 0 && z == 0 {
                vec![span(0, 66, block::STONE, true)]
            } else if x == 5 && z == 5 {
                vec![span(200, 220, block::STONE, false)]
            } else if x == 7 && z == 8 {
                vec![span(70, 75, block::OAK_LEAVES, false)]
            } else {
                Vec::new()
            }
        })
    };
    let expected = make();
    let mut chunk = Chunk::from_surface(make(), DEFAULT_WORLD_HEIGHT);
    assert_eq!(chunk.sections().known_count(), DEFAULT_WORLD_HEIGHT / VOXEL_SECTION_HEIGHT);
    assert_eq!(chunk.sections().occupied_count(), 7); // 草柱 0..80 五层 + 空岛 192..224 两层
    assert_eq!(chunk.sections().materialized_count(), 0);
    assert_eq!(chunk.sections().cube_bytes(), 0);

    for z in 0..GENERATION_PAGE_Z {
        for x in 0..GENERATION_PAGE_X {
            for y in 0..DEFAULT_WORLD_HEIGHT {
                assert_eq!(chunk.get(x, y, z), expected.get(x, y, z), "({x},{y},{z})");
            }
        }
    }

    let built = chunk.materialize_all_occupied().unwrap();
    assert_eq!(built, 7);
    assert_eq!(chunk.sections().materialized_count(), 7);
    assert_eq!(chunk.materialize_section(5).unwrap(), false, "空层不分配立方块");
    assert_eq!(chunk.materialize_section(0).unwrap(), true, "已物化层幂等");
    for layer in 0..chunk.sections().layers() {
        if chunk.sections().state(layer).unwrap() == LayerState::Empty {
            assert!(chunk.sections().cube(layer).is_none());
        }
    }
    for z in 0..GENERATION_PAGE_Z {
        for x in 0..GENERATION_PAGE_X {
            for y in 0..DEFAULT_WORLD_HEIGHT {
                assert_eq!(chunk.get(x, y, z), expected.get(x, y, z), "物化后 ({x},{y},{z})");
            }
        }
    }
}

#[test]
fn expanded_world_height_tracks_high_sections_without_dense_allocation() {
    let make = || {
        make_surface(|_, _| {
            vec![
                span(0, 64, block::STONE, false),
                span(1520, 1536, block::STONE, false),
                span(1888, 1904, block::OAK_LEAVES, false),
            ]
        })
    };
    let mut chunk = Chunk::from_surface(make(), 2048);
    assert_eq!(chunk.sections().layers(), 128);
    assert_eq!(chunk.sections().known_count(), 128);
    assert_eq!(chunk.sections().occupied_count(), 4 + 1 + 1);
    assert_eq!(chunk.sections().cube_bytes(), 0);
    assert_eq!(chunk.get(15, 1520, 15), block::STONE);
    assert_eq!(chunk.get(7, 1902, 7), block::OAK_LEAVES);
    assert_eq!(chunk.get(0, 2047, 0), block::AIR);
    assert_eq!(chunk.materialize_all_occupied().unwrap(), 6);
    assert_eq!(chunk.sections().cube_bytes(), 0);
    assert_eq!(
        chunk.sections().cube(0).unwrap(),
        &CubeBlocks::uniform(block::STONE)
    );
    assert_eq!(
        chunk.sections().cube(95).unwrap(),
        &CubeBlocks::uniform(block::STONE)
    );
    assert_eq!(
        chunk.sections().cube(118).unwrap(),
        &CubeBlocks::uniform(block::OAK_LEAVES)
    );
    assert!(chunk.sections().cube(100).is_none());
    assert_eq!(chunk.get(7, 1902, 7), block::OAK_LEAVES);
}

#[test]
fn uniform_and_empty_sections_do_not_allocate_dense_blocks() {
    let empty = Chunk::from_surface(make_surface(|_, _| Vec::new()), DEFAULT_WORLD_HEIGHT);
    assert_eq!(empty.sections().occupied_count(), 0);
    assert_eq!(empty.sections().materialized_count(), 0);
    assert_eq!(empty.sections().cube_bytes(), 0);

    let mut stone = Chunk::from_surface(make_surface(|_, _| vec![span(0, 512, block::STONE, false)]), DEFAULT_WORLD_HEIGHT);
    assert_eq!(stone.sections().occupied_count(), 32);
    assert_eq!(stone.materialize_all_occupied().unwrap(), 32);
    assert_eq!(stone.sections().materialized_count(), 32);
    assert_eq!(
        stone.sections().cube_bytes(),
        0,
        "纯石层应是 Uniform，不分配稠密数组"
    );
    assert!(
        stone
            .sections()
            .cube(0)
            .is_some_and(|cube| *cube == CubeBlocks::uniform(block::STONE))
    );
    assert_eq!(stone.get(15, 511, 15), block::STONE);

    let grass = Chunk::from_surface(make_surface(|_, _| vec![span(0, 66, block::STONE, true)]), DEFAULT_WORLD_HEIGHT);
    assert_eq!(grass.sections().state(3).unwrap(), LayerState::Occupied);
    assert_eq!(grass.sections().cube_bytes(), 0);
}

#[test]
fn materializing_section_uses_original_span_end_for_grass_layers() {
    let mut chunk = Chunk::from_surface(make_surface(|_, _| vec![span(0, 66, block::STONE, true)]), DEFAULT_WORLD_HEIGHT);
    assert_eq!(chunk.get(0, 63, 0), block::DIRT);
    chunk.materialize_section(3).unwrap();
    assert_eq!(chunk.get(0, 63, 0), block::DIRT, "裁剪到 [48,64) 不能把 63 重算成草顶");
    chunk.materialize_section(4).unwrap();
    assert_eq!(chunk.get(0, 65, 0), block::GRASS);
    assert_eq!(chunk.get(0, 64, 0), block::DIRT);
    assert_eq!(chunk.get(0, 66, 0), block::AIR);
}

type PageMap = std::collections::HashMap<ChunkPos, SurfaceChunk>;

const CONTENT_MIN_PAGE: i32 = -4;
const CONTENT_PAGES: i32 = 4;
const BENCH_HEIGHT: usize = 128;

fn cube_origin(side: usize, hx: usize, hz: usize, layer: usize) -> [i32; 3] {
    let start = CONTENT_MIN_PAGE * GENERATION_PAGE_X as i32;
    [
        start + (hx * side) as i32,
        (layer * side) as i32,
        start + (hz * side) as i32,
    ]
}

fn exact_block(pages: &PageMap, wx: i32, wy: i32, wz: i32) -> BlockId {
    if !(0..crate::units::DEFAULT_WORLD_HEIGHT as i32).contains(&wy) {
        return block::AIR;
    }
    let pos = ChunkPos::from_block(wx, wz);
    pages.get(&pos).map_or(block::AIR, |surface| {
        surface.get(
            ChunkPos::local_x(wx),
            wy as usize,
            ChunkPos::local_z(wz),
        )
    })
}

fn build_cube_from_pages(side: usize, origin: [i32; 3], pages: &PageMap) -> CubeBlocks {
    let mut blocks = vec![block::StateId::AIR; side * side * side];
    let x0 = origin[0];
    let z0 = origin[2];
    let y0 = origin[1] as u16;
    let y1 = (origin[1] + side as i32) as u16;
    let first_page = ChunkPos::from_block(x0, z0);
    let last_page = ChunkPos::from_block(x0 + side as i32 - 1, z0 + side as i32 - 1);
    for pz in first_page.z..=last_page.z {
        for px in first_page.x..=last_page.x {
            let Some(surface) = pages.get(&ChunkPos::new(px, pz)) else {
                continue;
            };
            let (pox, poz) = ChunkPos::new(px, pz).origin();
            for lz in 0..GENERATION_PAGE_Z {
                let wz = poz + lz as i32;
                if !(z0..z0 + side as i32).contains(&wz) {
                    continue;
                }
                for lx in 0..GENERATION_PAGE_X {
                    let wx = pox + lx as i32;
                    if !(x0..x0 + side as i32).contains(&wx) {
                        continue;
                    }
                    for (wy, id) in
                        SurfaceChunk::clipped_solid_runs(surface.column(lx, lz), y0, y1)
                    {
                        if id == block::AIR {
                            continue;
                        }
                        let local = [
                            (wx - x0) as usize,
                            (wy as i32 - origin[1]) as usize,
                            (wz - z0) as usize,
                        ];
                        blocks[(local[1] * side + local[2]) * side + local[0]] =
                            block::StateId::default_for(id).unwrap();
                    }
                }
            }
        }
    }
    let first = blocks[0];
    if blocks.iter().all(|&id| id == first) {
        CubeBlocks::Uniform(first)
    } else {
        CubeBlocks::Dense(blocks.into_boxed_slice())
    }
}

struct CubeBuild {
    columns: std::collections::HashMap<(i32, i32), SectionColumn>,
    cube_bytes: usize,
    dense_cubes: usize,
    uniform_cubes: usize,
    submissions: usize,
    task_us: Vec<f64>,
    peak_bytes: usize,
}

fn build_region_columns(
    side: usize,
    pages: &PageMap,
    pages_bytes: usize,
) -> CubeBuild {
    let cells = (CONTENT_PAGES as usize * GENERATION_PAGE_X) / side;
    let layers = BENCH_HEIGHT / side;
    let mut columns = std::collections::HashMap::new();
    let mut build = CubeBuild {
        columns: std::collections::HashMap::new(),
        cube_bytes: 0,
        dense_cubes: 0,
        uniform_cubes: 0,
        submissions: 0,
        task_us: Vec::new(),
        peak_bytes: pages_bytes,
    };
    for hz in 0..cells {
        for hx in 0..cells {
            let mut column = SectionColumn::new(side, layers).unwrap();
            for layer in 0..layers {
                let started = std::time::Instant::now();
                let origin = cube_origin(side, hx, hz, layer);
                let cube = build_cube_from_pages(side, origin, pages);
                let occupied = !cube.is_air();
                column.set_known(layer, occupied).unwrap();
                if occupied {
                    match cube {
                        CubeBlocks::Uniform(_) => build.uniform_cubes += 1,
                        CubeBlocks::Dense(_) => build.dense_cubes += 1,
                    }
                    column.materialize(layer, cube).unwrap();
                    build.submissions += 1;
                }
                build.task_us.push(started.elapsed().as_secs_f64() * 1_000_000.0);
            }
            build.cube_bytes += column.cube_bytes();
            build.peak_bytes = build.peak_bytes.max(pages_bytes + build.cube_bytes);
            columns.insert((hx as i32, hz as i32), column);
        }
    }
    build.columns = columns;
    build
}

fn query_columns(
    build: &CubeBuild,
    side: usize,
    pages: &PageMap,
    wx: i32,
    wy: i32,
    wz: i32,
) -> BlockId {
    let start = CONTENT_MIN_PAGE * GENERATION_PAGE_X as i32;
    if !(start..start + CONTENT_PAGES * GENERATION_PAGE_X as i32).contains(&wx)
        || !(start..start + CONTENT_PAGES * GENERATION_PAGE_Z as i32).contains(&wz)
        || !(0..BENCH_HEIGHT as i32).contains(&wy)
    {
        return exact_block(pages, wx, wy, wz);
    }
    let hx = (wx - start) as usize / side;
    let hz = (wz - start) as usize / side;
    let layer = wy as usize / side;
    let local = [
        (wx - start) as usize % side,
        wy as usize % side,
        (wz - start) as usize % side,
    ];
    build
        .columns
        .get(&(hx as i32, hz as i32))
        .and_then(|column| column.get(layer, local))
        .unwrap_or_else(|| exact_block(pages, wx, wy, wz))
}

fn exposed_faces(mut query: impl FnMut(i32, i32, i32) -> BlockId) -> (u64, u64) {
    let start_x = CONTENT_MIN_PAGE * GENERATION_PAGE_X as i32;
    let start_z = CONTENT_MIN_PAGE * GENERATION_PAGE_Z as i32;
    let mut count = 0u64;
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    let mut mix = |bytes: &[u8]| {
        for &byte in bytes {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
    };
    for z in start_z..start_z + CONTENT_PAGES * GENERATION_PAGE_Z as i32 {
        for x in start_x..start_x + CONTENT_PAGES * GENERATION_PAGE_X as i32 {
            for y in 0..BENCH_HEIGHT as i32 {
                let id = query(x, y, z);
                if block::is_air(id) {
                    continue;
                }
                for (direction, (dx, dy, dz)) in [
                    (1, 0, 0),
                    (-1, 0, 0),
                    (0, 1, 0),
                    (0, -1, 0),
                    (0, 0, 1),
                    (0, 0, -1),
                ]
                .into_iter()
                .enumerate()
                {
                    if !block::info(query(x + dx, y + dy, z + dz)).is_opaque {
                        count += 1;
                        mix(&x.to_le_bytes());
                        mix(&y.to_le_bytes());
                        mix(&z.to_le_bytes());
                        mix(&[direction as u8]);
                        mix(&id.to_le_bytes());
                    }
                }
            }
        }
    }
    (count, hash)
}

fn scenario_pages() -> PageMap {
    let mut pages = PageMap::new();
    for pz in CONTENT_MIN_PAGE - 1..=CONTENT_MIN_PAGE + CONTENT_PAGES {
        for px in CONTENT_MIN_PAGE - 1..=CONTENT_MIN_PAGE + CONTENT_PAGES {
            let pos = ChunkPos::new(px, pz);
            let (ox, oz) = pos.origin();
            let mut surface = SurfaceChunk::new();
            for z in 0..GENERATION_PAGE_Z {
                for x in 0..GENERATION_PAGE_X {
                    let wx = ox + x as i32;
                    let wz = oz + z as i32;
                    let spans = if (wx + wz).rem_euclid(7) == 0 {
                        Vec::new()
                    } else if wx < -48 && wz < -48 {
                        vec![span(0, 128, block::STONE, false)]
                    } else if wx < -32 {
                        // 跨 Y=32/64 的草顶、洞穴缺口和空岛底面。
                        vec![
                            span(0, 12, block::STONE, false),
                            span(18, 26, block::STONE, false),
                            span(32, 70, block::STONE, true),
                        ]
                    } else if wx > -16 && wz > -16 {
                        vec![
                            span(0, 40, block::STONE, false),
                            span(40, 58, block::JUNGLE_LOG, false),
                            span(58, 64, block::OAK_LEAVES, false),
                            span(80, 96, block::STONE, false),
                        ]
                    } else {
                        vec![span(0, if (wx + wz) % 2 == 0 { 8 } else { 72 }, block::STONE, false)]
                    };
                    surface.push_column(&spans);
                }
            }
            pages.insert(pos, surface);
        }
    }
    pages
}

fn natural_pages() -> PageMap {
    let source = crate::world::source::TerrainSource::new(
        crate::world::terrain::TerrainConfig::from_seed(42),
        crate::world::MapKind::Natural,
    );
    let mut pages = PageMap::new();
    for pz in CONTENT_MIN_PAGE - 1..=CONTENT_MIN_PAGE + CONTENT_PAGES {
        for px in CONTENT_MIN_PAGE - 1..=CONTENT_MIN_PAGE + CONTENT_PAGES {
            let pos = ChunkPos::new(px, pz);
            pages.insert(pos, source.generate_surface(pos));
        }
    }
    pages
}

#[test]
fn section_sizes_match_exact_queries_and_empty_layers_stay_undense() {
    let pages = scenario_pages();
    let pages_bytes: usize = pages.values().map(SurfaceChunk::byte_size).sum();
    let baseline_faces = exposed_faces(|x, y, z| exact_block(&pages, x, y, z));
    for side in [16, 32, 64] {
        let build = build_region_columns(side, &pages, pages_bytes);
        let start = CONTENT_MIN_PAGE * GENERATION_PAGE_X as i32;
        for z in start..start + CONTENT_PAGES * GENERATION_PAGE_Z as i32 {
            for x in start..start + CONTENT_PAGES * GENERATION_PAGE_X as i32 {
                for y in 0..BENCH_HEIGHT as i32 {
                    let expected = exact_block(&pages, x, y, z);
                    let actual = query_columns(&build, side, &pages, x, y, z);
                    assert_eq!(actual, expected, "side {side} at ({x},{y},{z})");
                }
            }
        }
        assert!(build.columns.values().all(|column| {
            (0..column.layers()).all(|layer| {
                column.state(layer).unwrap() != LayerState::Empty || column.cube(layer).is_none()
            })
        }));
        let cube_faces = exposed_faces(|x, y, z| query_columns(&build, side, &pages, x, y, z));
        assert_eq!(cube_faces, baseline_faces, "side {side} exposed face set");
    }
}

#[test]
#[ignore = "release-mode section size memory and timing experiment"]
fn section_size_benchmark() {
    let pages = natural_pages();
    let pages_bytes: usize = pages.values().map(SurfaceChunk::byte_size).sum();
    let (faces, face_hash) = exposed_faces(|x, y, z| exact_block(&pages, x, y, z));
    let volume = (CONTENT_PAGES as u64 * GENERATION_PAGE_X as u64)
        * (CONTENT_PAGES as u64 * GENERATION_PAGE_Z as u64)
        * BENCH_HEIGHT as u64;
    let legacy_dense = CONTENT_PAGES as usize
        * CONTENT_PAGES as usize
        * GENERATION_PAGE_X
        * GENERATION_PAGE_Z
        * DEFAULT_WORLD_HEIGHT
        * std::mem::size_of::<BlockId>();
    eprintln!(
        "section benchmark region: {} pages, {} blocks, faces={} hash={face_hash:#018x}, legacy_dense={} KiB, pages={} KiB",
        pages.len(),
        volume,
        faces,
        legacy_dense / 1024,
        pages_bytes / 1024
    );
    // 原实现：每个精确页立刻铺满 16×512×16 稠密方块数组。
    let legacy_started = std::time::Instant::now();
    let mut legacy_peak = pages_bytes;
    for pz in CONTENT_MIN_PAGE..CONTENT_MIN_PAGE + CONTENT_PAGES {
        for px in CONTENT_MIN_PAGE..CONTENT_MIN_PAGE + CONTENT_PAGES {
            let surface = &pages[&ChunkPos::new(px, pz)];
            let mut blocks = vec![block::AIR; GENERATION_PAGE_X * DEFAULT_WORLD_HEIGHT * GENERATION_PAGE_Z];
            for z in 0..GENERATION_PAGE_Z {
                for x in 0..GENERATION_PAGE_X {
                    for &span in surface.column(x, z) {
                        for y in span.start..span.end {
                            blocks[(y as usize * GENERATION_PAGE_Z + z) * GENERATION_PAGE_X + x] =
                                span.material(y);
                        }
                    }
                }
            }
            legacy_peak = legacy_peak.max(pages_bytes + legacy_dense);
            std::hint::black_box(blocks);
        }
    }
    let legacy_ms = legacy_started.elapsed().as_secs_f64() * 1000.0;
    eprintln!(
        "legacy dense full-chunk baseline: pass_ms={legacy_ms:.2} ms_per_million={:.2} peak={legacy_peak}",
        legacy_ms * 1_000_000.0 / volume as f64
    );
    for side in [16, 32, 64] {
        let started = std::time::Instant::now();
        let build = build_region_columns(side, &pages, pages_bytes);
        let pass_ms = started.elapsed().as_secs_f64() * 1000.0;
        let mut times = build.task_us.clone();
        times.sort_by(f64::total_cmp);
        let pct = |p: f64| {
            let idx = ((p * times.len() as f64).ceil() as usize)
                .saturating_sub(1)
                .min(times.len().saturating_sub(1));
            times.get(idx).copied().unwrap_or(0.0)
        };
        let per_million = pass_ms * 1_000_000.0 / volume as f64;
        eprintln!(
            "side={side:2} cubes={:4} uniform={:3} dense={:3} submissions={:4} cube_bytes={:7} peak={:7} pass_ms={:7.2} ms_per_million={:6.2} task_p95_us={:6.1} task_p99_us={:6.1}",
            build.task_us.len(),
            build.uniform_cubes,
            build.dense_cubes,
            build.submissions,
            build.cube_bytes,
            build.peak_bytes,
            pass_ms,
            per_million,
            pct(0.95),
            pct(0.99),
        );
    }
}
