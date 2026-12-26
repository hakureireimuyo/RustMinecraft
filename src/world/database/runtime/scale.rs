//! Headless saved-world route. All counters are scoped to a single test session.
use super::*;
use crate::world::{database::tests::Temp, terrain::tile::TileSelectionConfig};
use std::{
    sync::atomic::{AtomicU64, Ordering::Relaxed},
    time::{Duration, Instant},
};

#[derive(Default)]
struct Work {
    count: AtomicU64,
    nanos: AtomicU64,
}

#[derive(Default)]
pub(super) struct Metrics {
    pub(super) generated_hits: AtomicU64,
    leaf_hits: AtomicU64,
    leaf_misses: AtomicU64,
    parent_hits: AtomicU64,
    parent_misses: AtomicU64,
    stream: Arc<Work>,
    tile: Arc<Work>,
    procedural: Arc<Work>,
    with_saved: Arc<Work>,
}
impl Metrics {
    pub(super) fn lookup(&self, leaf: bool, hit: bool) {
        let counter = match (leaf, hit) {
            (true, true) => &self.leaf_hits,
            (true, false) => &self.leaf_misses,
            (false, true) => &self.parent_hits,
            (false, false) => &self.parent_misses,
        };
        counter.fetch_add(1, Relaxed);
    }
}
struct Timer(Arc<Work>, Instant);
impl Drop for Timer {
    fn drop(&mut self) {
        self.0
            .nanos
            .fetch_add(self.1.elapsed().as_nanos() as u64, Relaxed);
        self.0.count.fetch_add(1, Relaxed);
    }
}
impl ReaderHandle {
    pub(in crate::world) fn time_stream(&self) -> impl Drop + use<> {
        Timer(self.metrics.stream.clone(), Instant::now())
    }
    pub(in crate::world) fn time_summary(&self, procedural: bool) -> impl Drop + use<> {
        let work = if procedural {
            &self.metrics.procedural
        } else {
            &self.metrics.with_saved
        };
        Timer(work.clone(), Instant::now())
    }
    pub(in crate::world) fn time_tile(&self) -> impl Drop + use<> {
        Timer(self.metrics.tile.clone(), Instant::now())
    }
}

#[derive(Default)]
struct Phase {
    times: Vec<Duration>,
    chunks: usize,
    summaries: usize,
    reserve: usize,
    slots: usize,
    edits: Duration,
}

impl Phase {
    fn stop(&mut self, world: &mut World, x: i32, radius: f32) {
        let start = Instant::now();
        let end = start + Duration::from_secs(30);
        let center = ChunkPos::new(x, 0);
        let view = TileSelectionConfig::for_view(
            [(x * 16) as f32, 448., 0.],
            180.,
            1.,
            radius,
            world.height(),
            4096,
        );
        world.tiles.set_view(view);
        loop {
            world.advance_stream(
                center,
                0,
                128,
                16,
                32,
                Instant::now() + Duration::from_millis(2),
            );
            world
                .tiles
                .advance(Instant::now() + Duration::from_millis(2));
            let stream = world.stream_stats();
            assert_eq!(world.storage_error, None);
            assert_eq!(world.tiles.storage_error, None);
            assert_eq!(stream.io_errors, 0);
            self.chunks = self.chunks.max(world.memory_bytes());
            self.slots = self.slots.max(world.loaded_count());
            self.reserve = self
                .reserve
                .max(stream.reserved_bytes + world.tiles.reserved_bytes());
            if stream.queue_depth == 0
                && stream.in_flight == 0
                && stream.io_in_flight == 0
                && world.tiles.active_count() == 0
                && world.tiles.pending_count() == 0
            {
                assert_eq!(stream.reserved_bytes + world.tiles.reserved_bytes(), 0);
                assert!(world.tiles.published_len() > 0);
                assert!(world.chunk(center).is_some());
                break;
            }
            assert!(
                Instant::now() < end,
                "x={x}, stream={stream:?}, tiles={:?}",
                world.tiles.convergence_status(4)
            );
            std::thread::sleep(Duration::from_micros(100));
        }
        self.times.push(start.elapsed());
        self.summaries = self.summaries.max(
            world
                .tiles
                .summaries()
                .values()
                .map(|s| s.byte_size())
                .sum(),
        );
    }

    fn report(mut self, world: &World, dir: &Path, label: &str) -> Result<(i64, u64)> {
        let runtime = world.database.as_ref().unwrap();
        let storage = runtime.storage.lock().unwrap();
        let cache = storage.cache.as_ref().unwrap();
        let count =
            |c: &rusqlite::Connection, sql: &str| c.query_row(sql, [], |r| r.get::<_, i64>(0));
        let chunks = count(&storage.session.db, "SELECT count(*) FROM chunks")?;
        let nodes = count(cache, "SELECT count(*) FROM lod_patches")?;
        let generated = count(cache, "SELECT count(*) FROM generated_tiles")?;
        let size = |name: &str| std::fs::metadata(dir.join(name)).unwrap().len();
        self.times.sort_unstable();
        let n = self.times.len();
        let p95 = self.times[(95 * n).div_ceil(100) - 1];
        let take = |c: &AtomicU64| c.swap(0, Relaxed);
        let m = &runtime.metrics;
        let (lh, lm, ph, pm) = (
            take(&m.leaf_hits),
            take(&m.leaf_misses),
            take(&m.parent_hits),
            take(&m.parent_misses),
        );
        println!(
            "{label} stops={n} wall_ms={} p95_ms={} chunks={chunks} nodes={nodes} world_B={} cache_B={} slots={} chunk_B={} summary_B={} reserved_B={} leaf_hit={lh} leaf_miss={lm} parent_hit={ph} parent_miss={pm} stream_jobs={} stream_ms={} tile_slices={} tile_ms={} algorithm_only={} algorithm_ms={} with_saved={} with_saved_ms={} edit_us={} generated={generated} generated_hits={}",
            self.times.iter().sum::<Duration>().as_millis(),
            p95.as_millis(),
            size("world.sqlite"),
            size("cache.sqlite"),
            self.slots,
            self.chunks,
            self.summaries,
            self.reserve,
            take(&m.stream.count),
            take(&m.stream.nanos) / 1_000_000,
            take(&m.tile.count),
            take(&m.tile.nanos) / 1_000_000,
            take(&m.procedural.count),
            take(&m.procedural.nanos) / 1_000_000,
            take(&m.with_saved.count),
            take(&m.with_saved.nanos) / 1_000_000,
            self.edits.as_micros(),
            take(&m.generated_hits),
        );
        Ok((chunks, lm + pm))
    }
}

fn route(extent: i32, radius: f32) -> Result<()> {
    let dir = Temp::new();
    let open = || {
        World::open_saved(
            &dir.0,
            TerrainConfig::from_seed(42).with_height(512),
            MapKind::GenerationLod,
        )
    };
    let (mut world, _) = open()?;

    let mut edited = HashSet::new();
    for (i, label) in ["explore", "return", "edit", "reopen", "replay"]
        .into_iter()
        .enumerate()
    {
        if i == 3 {
            world.save_progress(WorldState {
                elapsed_seconds: 123.,
            })?;
            drop(world);
            let (loaded, time) = open()?;
            assert_eq!(time, 123.);
            world = loaded;
        }
        // The last edit is at the turn-around point. A later view may request a
        // stale parent for the first time, even after an entire return trip.
        if i == 4 {
            let db = world.database.as_ref().unwrap().storage.lock().unwrap();
            db.cache.as_ref().unwrap().execute_batch(
                "CREATE TEMP TABLE rebuilt(x, z, depth, old_rev, new_rev);
                 CREATE TEMP TRIGGER audit BEFORE INSERT ON lod_patches BEGIN
                     INSERT INTO rebuilt SELECT new.cx, new.cz, new.depth,
                         (SELECT revision FROM lod_patches WHERE cx=new.cx AND cz=new.cz AND depth=new.depth),
                         new.revision;
                 END;"
            )?;
        }
        let mut phase = Phase::default();
        let mut expected = HashSet::new();
        for dx in (0..=2 * extent).step_by(4) {
            let x = if i % 2 == 0 {
                -extent + dx
            } else {
                extent - dx
            };
            phase.stop(&mut world, x, radius);
            // Detail radius zero still includes four chunks of full-resolution margin.
            for z in -4..=4 {
                for offset in -4..=4 {
                    if offset * offset + z * z <= 16 {
                        expected.insert((x + offset, z));
                    }
                }
            }
            let pos = [x * 16, 511, 0];
            if i == 2 && x % 16 == 0 {
                let start = Instant::now();
                assert!(world.set_block(pos, block::GLOWSTONE)?);
                phase.edits += start.elapsed();
                edited.insert(x);
            }
            if edited.contains(&x) {
                assert_eq!(world.block_at(pos[0], pos[1], pos[2]), block::GLOWSTONE);
            }
        }
        let (chunks, misses) = phase.report(&world, &dir.0, label)?;
        assert_eq!(chunks as usize, expected.len());
        if i == 4 {
            let db = world.database.as_ref().unwrap().storage.lock().unwrap();
            let mut stmt = db
                .cache
                .as_ref()
                .unwrap()
                .prepare("SELECT x,z,depth,old_rev,new_rev FROM rebuilt")?;
            let mut rows = stmt.query([])?;
            let mut writes = 0;
            while let Some(row) = rows.next()? {
                let p = ChunkPos::new(row.get(0)?, row.get(1)?);
                let depth: u32 = row.get(2)?;
                let old: Option<i64> = row.get(3)?;
                let new: i64 = row.get(4)?;
                println!("replay_write pos={p:?} depth={depth} old={old:?} new={new}");
                assert!(old.is_none_or(|v| v < new), "rewrote a current cache node");
                assert_eq!(db.session.source_revision(p, depth)?.1, Some(new));
                writes += 1;
            }
            assert_eq!(writes, misses);
        }
    }
    assert!(!edited.is_empty());
    Ok(())
}

#[test]
#[ignore = "headless saved-world route, 5 passes over 2048 blocks"]
fn saved_world_scale_route() -> Result<()> {
    route(64, 1025.)
}

#[test]
#[ignore = "short calibration of the headless route"]
fn saved_world_short_route() -> Result<()> {
    route(4, 1025.)
}
