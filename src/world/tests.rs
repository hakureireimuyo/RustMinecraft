use crate::units::DEFAULT_WORLD_HEIGHT;
use crate::world::vegetation::{
    FeatureDescriptor, FeatureKey, PlantSource, PlantInstance, Species, SurfaceKind,
    SurfaceKey, VEGETATION_VERSION, VegetationSource, WorldRect, WorldXZ,
};
use crate::world::{Algorithm, CacheKey};
use std::time::Instant;

fn sorted_instances(mut instances: Vec<PlantInstance>) -> Vec<PlantInstance> {
    instances.sort_by_key(|instance| instance.key);
    instances
}

fn cache_key(seed: u32) -> CacheKey {
    CacheKey::from_terrain(&TerrainConfig::from_seed(seed), Algorithm::Natural)
}

#[test]
fn finite_preview_is_complete_and_its_outer_faces_can_be_meshed() {
    let p = crate::preview::Preview::default();
    let world = World::preview(TerrainConfig::from_seed(0), MapKind::named("occlusion-test").unwrap(), p);
    let start = p.size.camera(&world);
    assert_eq!(start.position, crate::preview::Size::parse("10x").unwrap().camera(&world).position);
    let local_top = world.slot(ChunkPos::from_block(start.position.x as i32, start.position.z as i32)).unwrap().max_y();
    assert!((1.0..=32.0).contains(&(start.position.y - local_top as f32)));
    let half = p.size.half_chunks();
    assert_eq!(world.surface_count(), (2 * half).pow(2) as usize);
    assert_eq!(world.pending_count(), 0);
    for z in -half..half {
        for x in -half..half {
            let pos = ChunkPos::new(x, z);
            let slot = world.slot(pos).unwrap();
            assert_eq!(slot.surface().step, p.generation);
            let exact = world.terrain.generate_surface(pos);
            assert_eq!(slot.surface().column(0, 0), exact.column(2, 2));
        }
    }
    let corner = ChunkPos::new(-half, -half);
    let (x, z) = corner.origin();
    assert!(world.slot(ChunkPos::new(-half - 1, -half)).is_none());
    assert!(mesher::build_mesh(&world, corner, true, [x, 0, z], 1).is_none());
    let mesh = mesher::build_loaded_mesh(&world, corner, true, [x, 0, z], 1).unwrap();
    assert!(!mesh.is_empty());
}

use super::*;
use crate::world::coords::{GENERATION_PAGE_X, GENERATION_PAGE_Z};
use crate::world::surface::Surface;

#[test]
fn occlusion_map_has_hidden_and_visible_targets_from_spawn() {
    let mut world = World::with_map(TerrainConfig::from_seed(0), MapKind::named("occlusion-test").unwrap());
    for z in -2..=3 {
        for x in 0..=2 {
            let pos = ChunkPos::new(x, z);
            let surface = world.terrain.generate_surface(pos);
            world.chunks.insert(pos, ChunkSlot::Surface(Box::new(surface)));
        }
    }
    let eye = [8.0, 40.0, 56.0];
    // Probe the front faces of the towers, not points buried inside them.
    for (x, y, hidden) in [(8, 40, true), (8, 84, false), (46, 40, false)] {
        assert_ne!(world.block_at(x, y, -17), block::AIR);
        assert_eq!(world.ray_occluded(eye, glam::Vec3::new(x as f32, y as f32, -16.0)), hidden);
    }
}

#[test]
fn initial_stream_loads_nearby_chunks_within_the_frame_budget() {
    let mut world = World::new(20261205);
    let center = ChunkPos::new(-1, 0);
    let deadline = Instant::now() + std::time::Duration::from_secs(10);

    world.stream(center, 256, 3072, 2, 12, Instant::now());
    assert_eq!(world.loaded_count(), 0);
    world.stream(center, 256, 3072, 2, 12, deadline);
    assert!(world.chunk(center).is_some());
    assert_eq!((world.full_count(), world.surface_count()), (2, 12));

    for _ in 0..4 {
        world.stream(center, 256, 3072, 2, 12, deadline);
    }
    assert!(world.has_neighbors(center));
    assert_eq!(world.full_count(), 10);
    assert_eq!(world.surface_count(), 60);
    assert!(world.pending_count() > 100_000);
}

#[test]
fn lavender_fixture_instances_match_across_partitions_threads_and_reload() {
    let source = PlantSource::fixture(42);
    let ground = SurfaceKey::ground();
    let bounds = WorldRect::from_center_radius([1024.0, 1024.0], [270.0, 210.0]);
    let full = source.instances_in(ground, bounds);
    assert!(!full.is_empty());
    assert!(full.windows(2).all(|pair| pair[0].key < pair[1].key));
    let unique: std::collections::HashSet<_> = full.iter().map(|instance| instance.key).collect();
    assert_eq!(unique.len(), full.len(), "整片查询不应产生重复实例");

    let halves = [
        WorldRect::new(754.0, 814.0, 1024.0, 1024.0),
        WorldRect::new(1024.0, 814.0, 1294.0, 1024.0),
        WorldRect::new(754.0, 1024.0, 1024.0, 1234.0),
        WorldRect::new(1024.0, 1024.0, 1294.0, 1234.0),
    ];
    let partitioned = sorted_instances(
        halves
            .iter()
            .flat_map(|bounds| source.instances_in(ground, *bounds))
            .collect(),
    );
    assert_eq!(partitioned, full, "分块生成必须与整片生成一致");

    let reversed = sorted_instances(
        halves
            .iter()
            .rev()
            .flat_map(|bounds| source.instances_in(ground, *bounds))
            .collect(),
    );
    assert_eq!(reversed, full, "反向遍历必须与整片生成一致");

    let threaded = std::thread::scope(|scope| {
        let handles: Vec<_> = halves
            .iter()
            .map(|bounds| {
                let source = &source;
                let bounds = *bounds;
                scope.spawn(move || source.instances_in(ground, bounds))
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|handle| handle.join().expect("植被线程不应 panic"))
            .collect::<Vec<_>>()
    });
    assert_eq!(
        sorted_instances(threaded),
        full,
        "不同线程数必须得到相同实例"
    );

    drop(source);
    let reloaded = PlantSource::fixture(42);
    assert_eq!(
        reloaded.instances_in(ground, bounds),
        full,
        "卸载重载后实例位置与外观必须保持一致"
    );
}

#[test]
fn lavender_field_across_four_tile_corner_has_no_duplicates() {
    let source = PlantSource::empty(42)
        .with_support(crate::world::vegetation::SupportProfile::flat(80.0))
        .add_feature(FeatureDescriptor::new(
            FeatureKey::new(
                VEGETATION_VERSION,
                42,
                Species::Lavender,
                0,
                0,
                0,
                SurfaceKind::Ground,
            ),
            [0.0, 0.0],
            [90.0, 65.0],
            15.0,
            0.8,
        ));
    let ground = SurfaceKey::ground();
    let bounds = WorldRect::new(-72.0, -72.0, 72.0, 72.0);
    let full = source.instances_in(ground, bounds);
    assert!(!full.is_empty());
    let quadrants = [
        WorldRect::new(-72.0, -72.0, 0.0, 0.0),
        WorldRect::new(0.0, -72.0, 72.0, 0.0),
        WorldRect::new(-72.0, 0.0, 0.0, 72.0),
        WorldRect::new(0.0, 0.0, 72.0, 72.0),
    ];
    let mut merged = Vec::new();
    for bounds in quadrants {
        merged.extend(source.instances_in(ground, bounds));
    }
    assert_eq!(sorted_instances(merged), full);
    assert!(full.iter().any(|instance| instance.position[0] < 0.0));
    assert!(full.iter().any(|instance| instance.position[0] >= 0.0));
    assert!(full.iter().any(|instance| instance.position[1] < 0.0));
    assert!(full.iter().any(|instance| instance.position[1] >= 0.0));
    assert!(full
        .iter()
        .all(|instance| bounds.contains(WorldXZ::new(instance.position[0], instance.position[1]))));
}

#[test]
fn world_height_bounds_queries_and_streaming_slots() {
    let config = TerrainConfig::from_seed(42).with_height(2048);
    let mut world = World::with_map(config, MapKind::Natural);
    assert_eq!(world.height(), 2048);
    assert_eq!(world.block_at(0, 2047, 0), block::AIR);
    assert_eq!(world.block_at(0, 2048, 0), block::AIR);
    assert_eq!(world.block_at(0, -1, 0), block::AIR);
    world.generate_batch([(ChunkPos::new(0, 0), GenerationTarget::Full)], &mut Vec::new());
    let chunk = world.chunk(ChunkPos::new(0, 0)).expect("full chunk");
    assert_eq!(chunk.sections().layers(), 128);
    assert_eq!(chunk.get(0, 2047, 0), block::AIR);
}

#[test]
fn terrain_parameters_are_local_to_each_world() {
    let base = TerrainConfig::from_seed(42);
    let make = |config| World::with_map(config, MapKind::Natural);
    let sample = |world: &World| {
        let surface = world.terrain.generate_surface(ChunkPos::new(-3, 5));
        (0..GENERATION_PAGE_Z).flat_map(|z| {
            (0..GENERATION_PAGE_X).map(move |x| (x, z))
        }).map(|(x, z)| surface.column(x, z).to_vec()).collect::<Vec<_>>()
    };
    let original = make(base);
    let changed = make(TerrainConfig { persistence: 0.9, ..base });
    let flat = make(TerrainConfig { wobble: false, ..base });
    let expected = sample(&original);
    assert_ne!(sample(&changed), expected);
    assert_ne!(sample(&flat), expected);
    assert_eq!(sample(&make(base)), expected);
}

#[test]
fn parallel_preview_matches_single_thread_generation() {
    let preview = |threads| {
        rayon::ThreadPoolBuilder::new().num_threads(threads).build().unwrap().install(|| {
            World::preview(TerrainConfig::from_seed(42), MapKind::Natural, crate::preview::Preview::default())
        })
    };
    let serial = preview(1);
    let parallel = preview(4);
    assert_eq!(parallel.loaded_count(), serial.loaded_count());
    assert_eq!(parallel.memory_bytes(), serial.memory_bytes());
    for (pos, slot) in serial.chunks() {
        let other = parallel.slot(*pos).unwrap();
        for z in 0..GENERATION_PAGE_Z {
            for x in 0..GENERATION_PAGE_X {
                assert_eq!(other.surface().column(x, z), slot.surface().column(x, z));
            }
        }
    }
}

#[test]
fn switching_generation_settings_reuses_finer_columns_without_regenerating() {
    let center = ChunkPos::new(0, 0);
    let far = ChunkPos::new(6, 0);
    let mut world = World::new(20261205);
    world.set_generation_lod(false);
    world.stream(center, 0, 96, 200, 200, Instant::now() + std::time::Duration::from_secs(30));
    let Some(ChunkSlot::Surface(s)) = world.slot(far) else { panic!("missing far chunk"); };
    assert_eq!(s.step, ColumnStep::Exact);

    // 切到 generation-lod：已有精确列已经比目标更细，直接复用，不重算。
    world.set_generation_lod(true);
    let refined = world.stream(center, 0, 96, 200, 200, Instant::now() + std::time::Duration::from_secs(30));
    let Some(ChunkSlot::Surface(s)) = world.slot(far) else { panic!("missing far chunk"); };
    assert_eq!(s.step, ColumnStep::Exact);
    assert!(refined.is_empty());
    assert!(world.chunk(center).is_some());
}

#[test]
fn stream_stats_report_queue_drops_and_cache_outcomes() {
    let deadline = || Instant::now() + std::time::Duration::from_secs(10);
    let center = ChunkPos::new(0, 0);
    let mut world = World::with_map(TerrainConfig::from_seed(77), MapKind::Natural);
    world.stream(center, 0, 64, 0, 0, deadline());
    let first_pending = world.pending_count();
    assert!(first_pending > 0);
    let stats = world.stream_stats();
    assert_eq!(stats.queue_depth, first_pending);
    assert!(stats.oldest_task_ms >= 0.0);

    world.stream(ChunkPos::new(10, 0), 0, 64, 0, 0, deadline());
    assert_eq!(world.stream_stats().dropped_camera_move, first_pending as u64);
    let before_radius_change = world.pending_count();
    world.stream(ChunkPos::new(10, 0), 0, 80, 0, 0, deadline());
    assert_eq!(
        world.stream_stats().dropped_radius_change,
        before_radius_change as u64
    );

    let name = format!("stream-stats-{}", std::process::id());
    let dir = crate::world::spec::WorldSpec::dir(&name).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    let mut stored = World::with_store(
        TerrainConfig::from_seed(77),
        MapKind::Natural,
        ChunkStore::open(&name, cache_key(77)).unwrap(),
    );
    stored.generate_batch([(center, GenerationTarget::Full)], &mut Vec::new());
    let mut cached = World::with_store(
        TerrainConfig::from_seed(77),
        MapKind::Natural,
        ChunkStore::open(&name, cache_key(77)).unwrap(),
    );
    cached.generate_batch([(center, GenerationTarget::Full)], &mut Vec::new());
    let hit = cached.stream_stats();
    assert_eq!((hit.cache_hits, hit.cache_misses), (1, 0));
    assert_eq!(hit.cache_hit_rate(), 1.0);

    cached.generate_batch([(ChunkPos::new(1, 0), GenerationTarget::Full)], &mut Vec::new());
    let mixed = cached.stream_stats();
    assert_eq!((mixed.cache_hits, mixed.cache_misses), (1, 1));
    assert_eq!(mixed.cache_hit_rate(), 0.5);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn full_chunks_load_from_the_cache_instead_of_regenerating() {
    let name = format!("cache-world-{}", std::process::id());
    let dir = crate::world::spec::WorldSpec::dir(&name).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    let pos = ChunkPos::new(0, 0);
    let mut surface = SurfaceChunk::at_step(ColumnStep::Exact);
    for _ in 0..GENERATION_PAGE_X * GENERATION_PAGE_Z {
        surface.push_column(&[SolidSpan {
            start: 0,
            end: 2,
            base: block::STONE,
            surface: Surface::Bare,
        }]);
    }
    ChunkStore::open(&name, cache_key(99))
        .unwrap()
        .save(pos, &surface)
        .unwrap();

    let mut world = World::with_store(
        TerrainConfig::from_seed(99),
        MapKind::Natural,
        ChunkStore::open(&name, cache_key(99)).unwrap(),
    );
    world.generate_batch([(pos, GenerationTarget::Full)], &mut Vec::new());
    let chunk = world.chunk(pos).expect("full chunk");
    assert_eq!(chunk.get(0, 0, 0), block::STONE);
    assert_eq!(
        chunk.get(0, 10, 0),
        block::AIR,
        "缓存里的列数据优先于重新生成"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn generation_lod_stream_refines_to_the_original_world() {
    let seed = 20261205;
    let pos = ChunkPos::new(-22, 0);
    let mut world = World::with_map(TerrainConfig::from_seed(seed), MapKind::GenerationLod);
    let exact = TerrainSource::new(TerrainConfig::from_seed(seed), MapKind::Natural).generate_chunk(pos);
    let deadline = || Instant::now() + std::time::Duration::from_secs(30);
    for (cx, step) in [(0, ColumnStep::Eight), (-6, ColumnStep::Four), (-13, ColumnStep::Two)] {
        world.stream(ChunkPos::new(cx, 0), 64, 384, 200, 3000, deadline());
        let Some(ChunkSlot::Surface(far)) = world.slot(pos) else {
            panic!("missing distant surface");
        };
        assert_eq!(far.step, step);
        assert!((0..GENERATION_PAGE_Z).any(|z| {
            (0..GENERATION_PAGE_X).any(|x| far.column(x, z) != exact.surface().column(x, z))
        }));
    }
    let refined = world.stream(pos, 64, 384, 1, 0, deadline());
    let no_changes = world.stream(pos, 64, 384, 0, 0, deadline());
    assert!(no_changes.is_empty());
    assert!(refined.contains(&pos));
    let near = world.chunk(pos).unwrap();
    for z in 0..GENERATION_PAGE_Z {
        for x in 0..GENERATION_PAGE_X {
            for y in 0..DEFAULT_WORLD_HEIGHT {
                assert_eq!(near.get(x, y, z), exact.get(x, y, z));
            }
        }
    }
}

#[test]
fn surface_steps_follow_the_render_layout_at_any_load_radius() {
    let center = ChunkPos::new(0, 0);
    let detail = 8;
    let load = 40;
    let layout = crate::lod::LodLayout::from_chunk_radii(detail, load);
    let mut world = World::with_map(TerrainConfig::from_seed(20261205), MapKind::GenerationLod);
    world.stream(
        center,
        layout.detail_blocks(),
        layout.distance_blocks(),
        500,
        200_000,
        Instant::now() + std::time::Duration::from_secs(30),
    );
    for pos in [ChunkPos::new(13, 0), ChunkPos::new(20, 0), ChunkPos::new(36, 0)] {
        let Some(ChunkSlot::Surface(surface)) = world.slot(pos) else {
            panic!("missing surface chunk {pos:?}");
        };
        let ring = crate::lod::chunk_cluster_distance_blocks((center.x, center.z), (pos.x, pos.z));
        assert_eq!(surface.step as i32, layout.generation_step_blocks(ring), "chunk {pos:?}");
    }
    assert_eq!(layout.generation_step_blocks(12.0 * 16.0), 2);
    assert_eq!(layout.generation_step_blocks(20.0 * 16.0), 4);
    assert_eq!(layout.generation_step_blocks(36.0 * 16.0), 8);
}

#[test]
fn upgrading_a_surface_keeps_its_spans_and_occupancy() {
    let pos = ChunkPos::new(-2, 1);
    let (x, z) = pos.origin();
    let mut world = World::new(20261205);
    let surface = world.terrain.generate_surface(pos);
    let spans = surface.column(0, 0).to_vec();
    world.chunks.insert(pos, ChunkSlot::Surface(Box::new(surface)));
    world.surface_count = 1;
    let before: Vec<_> = (0..DEFAULT_WORLD_HEIGHT as i32).map(|y| world.block_at(x, y, z)).collect();

    let mut refined = Vec::new();
    world.generate_batch([(pos, GenerationTarget::Full)], &mut refined);
    assert!(refined.is_empty());

    assert_eq!((world.full_count(), world.surface_count()), (1, 0));
    assert_eq!(world.column(x, z), spans);
    for (y, id) in before.into_iter().enumerate() {
        assert_eq!(world.block_at(x, y as i32, z), id);
    }
}

fn world_with_wall(
    pos: ChunkPos,
    block_id: BlockId,
    opening_z: Option<i32>,
) -> World {
    let mut world = World::new(0);
    let mut surface = SurfaceChunk::new();
    for z in 0..GENERATION_PAGE_Z as i32 {
        for x in 0..GENERATION_PAGE_X as i32 {
            if x == 6 && opening_z != Some(z) {
                surface.push_column(&[SolidSpan {
                    start: 0,
                    end: DEFAULT_WORLD_HEIGHT as u16,
                    base: block_id,
                    surface: Surface::Bare,
                }]);
            } else {
                surface.push_column(&[]);
            }
        }
    }
    world
        .chunks
        .insert(pos, ChunkSlot::Surface(Box::new(surface)));
    world
}

#[test]
fn line_of_sight_detects_solid_walls_but_respects_openings() {
    let from = [2.5, 10.0, 8.5];
    let to = glam::Vec3::new(13.5, 10.0, 8.5);

    let pos = ChunkPos::new(0, 0);
    assert!(world_with_wall(pos, block::STONE, None).ray_occluded(from, to));
    assert!(!world_with_wall(pos, block::STONE, Some(8)).ray_occluded(from, to));
}

#[test]
fn cutout_foliage_does_not_count_as_a_solid_sight_blocker() {
    let world = world_with_wall(ChunkPos::new(0, 0), block::OAK_LEAVES, None);

    assert!(!world.ray_occluded([2.5, 10.0, 8.5], glam::Vec3::new(13.5, 10.0, 8.5)));
}

#[test]
fn unloaded_columns_are_treated_as_open() {
    let world = World::new(0);

    assert!(!world.ray_occluded([-2.5, 10.0, 8.5], glam::Vec3::new(13.5, 10.0, 8.5)));
}

#[test]
fn line_of_sight_works_across_negative_chunk_coordinates() {
    let world = world_with_wall(ChunkPos::new(-1, 0), block::STONE, None);

    assert!(world.ray_occluded(
        [-14.5, 10.0, 8.5],
        glam::Vec3::new(-1.5, 10.0, 8.5)
    ));
}

#[test]
fn occlusion_samples_include_cave_floor_and_ceiling_surfaces() {
    let mut world = World::new(0);
    let mut surface = SurfaceChunk::new();
    let spans = [
        SolidSpan {
            start: 0,
            end: 5,
            base: block::STONE,
            surface: Surface::Bare,
        },
        SolidSpan {
            start: 10,
            end: 20,
            base: block::STONE,
            surface: Surface::Bare,
        },
    ];
    for _ in 0..GENERATION_PAGE_X * GENERATION_PAGE_Z {
        surface.push_column(&spans);
    }
    world
        .chunks
        .insert(ChunkPos::new(0, 0), ChunkSlot::Surface(Box::new(surface)));

    let samples = world.occlusion_points(ChunkPos::new(0, 0));
    assert!(samples.iter().any(|point| (point.y - 4.98).abs() < 0.001));
    assert!(samples.iter().any(|point| (point.y - 10.02).abs() < 0.001));
}

struct Fnv64(u64);

impl Fnv64 {
    fn new() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }
    fn bytes(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 ^= u64::from(b);
            self.0 = self.0.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    fn u8(&mut self, value: u8) {
        self.bytes(&[value]);
    }
    fn i32(&mut self, value: i32) {
        self.bytes(&value.to_le_bytes());
    }
    fn u32(&mut self, value: u32) {
        self.bytes(&value.to_le_bytes());
    }
    fn text(&mut self, value: &str) {
        self.bytes(value.as_bytes());
        self.u8(0);
    }
    fn finish(&self) -> u64 {
        self.0
    }
}

const TRUTH_SAMPLE_CHUNKS: [ChunkPos; 4] = [
    ChunkPos::new(0, 0),
    ChunkPos::new(-1, 2),
    ChunkPos::new(5, -3),
    ChunkPos::new(-22, 7),
];
const TRUTH_SAMPLE_AXES: [usize; 4] = [0, 5, 10, 15];
const TRUTH_SAMPLE_Y: [usize; 8] = [0, 16, 31, 63, 127, 255, 383, 511];
const TRUTH_FACE_DIRS: [(i32, i32, i32); 6] = [
    (1, 0, 0),
    (-1, 0, 0),
    (0, 1, 0),
    (0, -1, 0),
    (0, 0, 1),
    (0, 0, -1),
];

/// 精确地形真值摘要：固定采样坐标的方块查询与外露面集合。
/// 方块用名字入摘要，不依赖内部数字 ID、顶点压缩或网格排序。
fn terrain_truth_512(seed: u32) -> (u64, u64) {
    let source = TerrainSource::new(TerrainConfig::from_seed(seed), MapKind::Natural);
    let mut queries = Fnv64::new();
    queries.text("MC-S0-BLOCK-QUERIES-v1");
    queries.u32(seed);
    let mut surfaces = std::collections::HashMap::new();
    for pos in TRUTH_SAMPLE_CHUNKS {
        let surface = source.generate_surface(pos);
        for dz in -1..=1 {
            for dx in -1..=1 {
                let neighbor = ChunkPos::new(pos.x + dx, pos.z + dz);
                surfaces
                    .entry(neighbor)
                    .or_insert_with(|| source.generate_surface(neighbor));
            }
        }
        for z in TRUTH_SAMPLE_AXES {
            for x in TRUTH_SAMPLE_AXES {
                for y in TRUTH_SAMPLE_Y {
                    let id = surface.get(x, y, z);
                    queries.i32(pos.x);
                    queries.i32(pos.z);
                    queries.u8(x as u8);
                    queries.u8(y as u8);
                    queries.u8(z as u8);
                    queries.text(block::info(id).name);
                }
            }
        }
        surfaces.insert(pos, surface);
    }

    let mut faces = Fnv64::new();
    faces.text("MC-S0-EXPOSED-FACES-v1");
    faces.u32(seed);
    for pos in TRUTH_SAMPLE_CHUNKS {
        let (ox, oz) = pos.origin();
        let surface = &surfaces[&pos];
        for z in 0..super::coords::GENERATION_PAGE_Z {
            for x in 0..super::coords::GENERATION_PAGE_X {
                let wx = ox + x as i32;
                let wz = oz + z as i32;
                for span in surface.column(x, z) {
                    for y in span.start..span.end {
                        let id = span.material(y);
                        for (face, (dx, dy, dz)) in
                            TRUTH_FACE_DIRS.into_iter().enumerate()
                        {
                            let nx = wx + dx;
                            let ny = i32::from(y) + dy;
                            let nz = wz + dz;
                            let neighbor = if !(0..DEFAULT_WORLD_HEIGHT as i32).contains(&ny) {
                                block::AIR
                            } else {
                                let npos = ChunkPos::from_block(nx, nz);
                                surfaces.get(&npos).map_or(block::AIR, |s| {
                                    s.get(
                                        ChunkPos::local_x(nx),
                                        ny as usize,
                                        ChunkPos::local_z(nz),
                                    )
                                })
                            };
                            if id != neighbor && !block::info(neighbor).is_opaque {
                                faces.i32(wx);
                                faces.i32(i32::from(y));
                                faces.i32(wz);
                                faces.u8(face as u8);
                                faces.text(block::info(id).name);
                            }
                        }
                    }
                }
            }
        }
    }
    (queries.finish(), faces.finish())
}

#[test]
fn frozen_terrain_truth_512_matches_baseline() {
    // 区域山地生成基线，种子、采样坐标与摘要算法见上方常量。
    const EXPECTED: [(u32, u64, u64); 2] = [
        (42, 0x77ed_0945_5a95_8c86, 0xd044_152e_b7b8_ad6c),
        (999, 0xe659_6d90_5fa8_6455, 0x9d18_d8e5_0ec8_2782),
    ];
    let actual: Vec<_> = EXPECTED
        .iter()
        .map(|&(seed, _, _)| (seed, terrain_truth_512(seed)))
        .collect();
    for (seed, (blocks, faces)) in &actual {
        eprintln!("terrain truth 512 seed={seed}: blocks={blocks:#018x} faces={faces:#018x}");
    }
    for (&(seed, blocks, faces), (_, (actual_blocks, actual_faces))) in
        EXPECTED.iter().zip(&actual)
    {
        assert_eq!(
            (*actual_blocks, *actual_faces),
            (blocks, faces),
            "种子 {seed} 的精确地形真值发生变化（方块摘要 / 外露面摘要）"
        );
    }
}

#[test]
fn fixed_occlusion_workload_benchmark() {
    use std::hint::black_box;

    const WARMUP: usize = 10;
    const BATCHES: usize = 7;
    const ITERATIONS: usize = 50;

    let mut world = World::new(20261205);
    for z in -3..=3 {
        for x in -3..=3 {
            let pos = ChunkPos::new(x, z);
            let surface = world.terrain.generate_surface(pos);
            world
                .chunks
                .insert(pos, ChunkSlot::Surface(Box::new(surface)));
        }
    }
    let mut targets = Vec::new();
    for z in -2..=2 {
        for x in -2..=2 {
            let pos = ChunkPos::new(x, z);
            let points = world.occlusion_points(pos);
            if !points.is_empty() {
                let mesh = mesher::build_mesh(&world, pos, true, [0; 3], 1).unwrap();
                targets.push((pos, points, mesh.indices.len() / 3));
            }
        }
    }
    let from = [-8.0, 96.0, -8.0];
    let camera_xz = glam::Vec2::new(from[0], from[2]);
    let occluded: Vec<_> = targets
        .iter()
        .map(|(pos, points, _)| {
            let center = glam::Vec2::new(
                pos.x as f32 * GENERATION_PAGE_X as f32 + GENERATION_PAGE_X as f32 * 0.5,
                pos.z as f32 * GENERATION_PAGE_Z as f32 + GENERATION_PAGE_Z as f32 * 0.5,
            );
            camera_xz.distance(center) > 32.0
                && points.iter().all(|point| world.ray_occluded(from, *point))
        })
        .collect();
    assert!(!targets.is_empty());
    let occluded_count = occluded.iter().filter(|occluded| **occluded).count();
    assert!(occluded_count > 0);
    assert!(occluded_count < targets.len());
    let total_triangles: usize = targets.iter().map(|(_, _, triangles)| triangles).sum();
    let culled_triangles: usize = targets
        .iter()
        .zip(&occluded)
        .filter_map(|((_, _, triangles), occluded)| occluded.then_some(*triangles))
        .sum();
    assert!(total_triangles > 0);

    for _ in 0..WARMUP {
        let mut triangles = 0usize;
        for ((pos, points, chunk_triangles), expected) in targets.iter().zip(&occluded) {
            let center = glam::Vec2::new(
                pos.x as f32 * GENERATION_PAGE_X as f32 + GENERATION_PAGE_X as f32 * 0.5,
                pos.z as f32 * GENERATION_PAGE_Z as f32 + GENERATION_PAGE_Z as f32 * 0.5,
            );
            let hidden = camera_xz.distance(center) > 32.0
                && points.iter().all(|point| world.ray_occluded(from, *point));
            assert_eq!(hidden, *expected);
            if !hidden {
                triangles += *chunk_triangles;
            }
        }
        black_box(triangles);
    }

    let mut baseline_batch_us = Vec::with_capacity(BATCHES);
    let mut occlusion_batch_us = Vec::with_capacity(BATCHES);
    for _ in 0..BATCHES {
        let start = Instant::now();
        for _ in 0..ITERATIONS {
            let triangles: usize = targets
                .iter()
                .map(|(_, _, chunk_triangles)| *chunk_triangles)
                .sum();
            black_box(triangles);
        }
        baseline_batch_us.push(
            start.elapsed().as_secs_f64() * 1_000_000.0 / (ITERATIONS * targets.len()) as f64,
        );

        let start = Instant::now();
        for _ in 0..ITERATIONS {
            let mut triangles = 0usize;
            for ((pos, points, chunk_triangles), expected) in
                targets.iter().zip(&occluded)
            {
                let center = glam::Vec2::new(
                    pos.x as f32 * GENERATION_PAGE_X as f32 + GENERATION_PAGE_X as f32 * 0.5,
                    pos.z as f32 * GENERATION_PAGE_Z as f32 + GENERATION_PAGE_Z as f32 * 0.5,
                );
                let hidden = camera_xz.distance(center) > 32.0
                    && points.iter().all(|point| world.ray_occluded(from, *point));
                debug_assert_eq!(hidden, *expected);
                if !hidden {
                    triangles += *chunk_triangles;
                }
            }
            black_box(triangles);
        }
        occlusion_batch_us.push(
            start.elapsed().as_secs_f64() * 1_000_000.0 / (ITERATIONS * targets.len()) as f64,
        );
    }
    baseline_batch_us.sort_by(f64::total_cmp);
    occlusion_batch_us.sort_by(f64::total_cmp);
    eprintln!(
        "fixed occlusion CPU comparison: no-cull bookkeeping {:.3} us/chunk, \
         LOS classification {:.2} us/chunk; \
         culled {}/{} chunks, {} of {} triangles ({:.1}%)",
        baseline_batch_us[BATCHES / 2],
        occlusion_batch_us[BATCHES / 2],
        occluded_count,
        targets.len(),
        culled_triangles,
        total_triangles,
        culled_triangles as f64 * 100.0 / total_triangles as f64
    );
}
