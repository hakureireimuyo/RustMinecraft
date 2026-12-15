use super::*;
use crate::world::spec::WorldSpec;
use crate::world::{Algorithm, CacheKey, MapKind, terrain::TerrainConfig};
use std::time::{Duration, Instant};

fn deadline() -> Instant {
    Instant::now() + Duration::from_secs(5)
}

fn manual_world(seed: u32) -> World {
    let mut world = World::new(seed);
    world.use_manual_stream();
    world
}

fn take_compute_at(
    world: &mut World,
    pos: ChunkPos,
    target: GenerationTarget,
) -> Option<ComputeJob> {
    let jobs = std::iter::from_fn(|| world.take_manual_compute()).collect::<Vec<_>>();
    let mut selected = None;
    for job in jobs {
        if job.token.pos == pos && job.token.target == target {
            selected = Some(job);
        } else {
            world.stream.manual_compute.push_back(job);
        }
    }
    selected
}

fn take_any_compute(world: &mut World) -> Option<ComputeJob> {
    world.take_manual_compute()
}

fn deliver_compute(world: &mut World, job: ComputeJob) {
    let result = World::execute_manual_compute(job);
    world.deliver_manual_compute(result);
}

fn pump_manual(
    world: &mut World,
    center: ChunkPos,
    detail: i32,
    load: i32,
    refined: &mut Vec<ChunkPos>,
) {
    for _ in 0..2048 {
        for job in std::iter::from_fn(|| take_any_compute(world)).collect::<Vec<_>>() {
            deliver_compute(world, job);
        }
        refined.extend(world.advance_stream(center, detail, load, 1000, 1000, deadline()));
        if world.pending_count() == 0
            && world.active_task_count() == 0
            && world.manual_compute_job_count() == 0
        {
            return;
        }
    }
    panic!("手动执行器未能收敛，pending={}", world.pending_count());
}

#[test]
fn walking_reprioritizes_the_whole_center_mesh_and_upgrades_surface_demand() {
    let mut world = manual_world(42);
    let origin = ChunkPos::new(0, 0);
    world.advance_stream(origin, 32, 256, 0, 0, deadline());
    let center = ChunkPos::new(-4, 0);
    world.advance_stream(center, 32, 256, 36, 0, deadline());
    let jobs = &world.stream.manual_compute;
    assert_eq!(jobs.len(), 36);
    assert_eq!(jobs.front().unwrap().token.pos, center);
    for job in jobs {
        let pos = job.token.pos;
        assert!((-5..=0).contains(&pos.x) && (-1..=4).contains(&pos.z));
        assert_eq!(job.token.target, GenerationTarget::Full);
    }
    assert_eq!(world.stream.demands[&ChunkPos::new(-10, 0)].target, GenerationTarget::Full);
    pump_manual(&mut world, center, 32, 256, &mut Vec::new());
    assert!(world.chunk(ChunkPos::new(-10, 0)).is_some());
}

#[test]
fn stale_results_and_cancelled_tasks_never_publish() {
    let mut world = manual_world(42);
    let center = ChunkPos::new(0, 0);
    world.advance_stream(center, 0, 0, 100, 100, deadline());
    let old_job = take_compute_at(&mut world, center, GenerationTarget::Full)
        .expect("center job");
    let old_pos = old_job.token.pos;
    let old_generation = old_job.token.world_generation;
    let old_result = World::execute_manual_compute(old_job);

    // 瞬移会重建需求并取消旧任务。
    let moved = ChunkPos::new(32, 0);
    world.advance_stream(moved, 0, 0, 100, 100, deadline());
    assert_eq!(world.stream_stats().in_flight, 10);
    assert!(world.chunk(old_pos).is_none());
    world.deliver_manual_compute(old_result);
    world.advance_stream(moved, 0, 0, 0, 0, deadline());
    let stats = world.stream_stats();
    assert!(stats.dropped_stale >= 1);
    assert_eq!(stats.in_flight, 9);
    assert!(world.chunk(old_pos).is_none(), "旧结果不得发布");
    assert_ne!(world.stream.world_generation, old_generation);

    let new_job = take_compute_at(&mut world, moved, GenerationTarget::Full)
        .expect("moved center job");
    deliver_compute(&mut world, new_job);
    world.advance_stream(moved, 0, 0, 0, 0, deadline());
    assert!(world.chunk(moved).is_some(), "当前任务应正常发布");
}

#[test]
fn coarse_surface_upgrades_to_full_and_notifies_dependents() {
    let mut world = World::with_map(
        TerrainConfig::from_seed(20261205),
        MapKind::GenerationLod,
    );
    world.use_manual_stream();
    world.set_stream_limits(StreamLimits {
        max_in_flight: 512,
        max_io_in_flight: 64,
        max_reserved_bytes: 64 * 1024 * 1024,
        max_apply_per_frame: 64,
    });
    let center = ChunkPos::new(0, 0);
    let pos = ChunkPos::new(6, 0);
    world.advance_stream(center, 0, 112, 500, 500, deadline());
    let coarse = take_compute_at(
        &mut world,
        pos,
        GenerationTarget::Surface(ColumnStep::Eight),
    )
    .expect("coarse surface job");
    deliver_compute(&mut world, coarse);
    world.advance_stream(center, 0, 112, 0, 0, deadline());
    assert!(matches!(
        world.slot(pos),
        Some(ChunkSlot::Surface(surface)) if surface.step() == ColumnStep::Eight
    ));

    // 拉大近景全细节半径：该位置升级为 Full，完成时通知相交网格重建。
    world.advance_stream(center, 64, 112, 500, 500, deadline());
    let full_job = take_compute_at(&mut world, pos, GenerationTarget::Full)
        .expect("full upgrade job");
    deliver_compute(&mut world, full_job);
    let refined = world.advance_stream(center, 64, 112, 0, 0, deadline());
    assert_eq!(refined, vec![pos], "粗面升级应通知相交网格重建");
    assert!(world.chunk(pos).is_some());
}

#[test]
fn full_quota_and_byte_pressure_do_not_block_smaller_surface_jobs() {
    for (budget, bytes, expected_full) in [
        (0, 3 * RESERVE_SURFACE_BYTES, 0),
        (1, 4 * RESERVE_FULL_BYTES, 1),
        (8, RESERVE_FULL_BYTES + 3 * RESERVE_SURFACE_BYTES, 1),
    ] {
        let mut world = manual_world(42);
        world.set_stream_limits(StreamLimits {
            max_reserved_bytes: bytes,
            ..StreamLimits::default()
        });
        world.advance_stream(ChunkPos::new(0, 0), 0, 112, budget, 3, deadline());
        let jobs = &world.stream.manual_compute;
        assert_eq!(jobs.len(), expected_full + 3);
        let full = jobs.iter()
            .filter(|job| job.token.target == GenerationTarget::Full)
            .count();
        assert_eq!(full, expected_full);
        assert!(world.stream_stats().reserved_bytes <= bytes);
        assert!(!world.stream.ready.full.is_empty());
    }
}

#[test]
fn queue_saturation_reserves_budget_and_eventually_converges() {
    let mut world = manual_world(7);
    world.set_stream_limits(StreamLimits {
        max_in_flight: 2,
        max_io_in_flight: 2,
        max_reserved_bytes: RESERVE_FULL_BYTES * 2,
        max_apply_per_frame: 8,
    });
    let center = ChunkPos::new(0, 0);
    world.advance_stream(center, 0, 0, 100, 100, deadline());
    let stats = world.stream_stats();
    assert_eq!(stats.in_flight, 2);
    assert!(stats.reserved_bytes <= world.stream_limits().max_reserved_bytes);
    assert!(stats.deferred_backpressure > 0, "队列饱和应触发背压");
    assert!(stats.max_reserved_bytes_seen <= world.stream_limits().max_reserved_bytes);

    let mut refined = Vec::new();
    pump_manual(&mut world, center, 0, 0, &mut refined);
    let stats = world.stream_stats();
    assert_eq!(stats.queue_depth, 0);
    assert_eq!(stats.in_flight, 0);
    assert_eq!(stats.reserved_bytes, 0);
    assert_eq!(world.loaded_count(), 5);
}

#[test]
fn repeated_teleports_return_to_bounded_state() {
    let mut world = manual_world(9);
    world.set_stream_limits(StreamLimits {
        max_in_flight: 2,
        max_reserved_bytes: 2 * RESERVE_FULL_BYTES,
        ..StreamLimits::default()
    });
    for i in 0..100 {
        let center = ChunkPos::new(i * 16, -i * 3);
        world.advance_stream(center, 0, 0, 5, 0, deadline());
        let stats = world.stream_stats();
        assert_eq!(stats.in_flight, 2);
        assert_eq!(stats.reserved_bytes, 2 * RESERVE_FULL_BYTES);
        assert_eq!(world.manual_compute_job_count(), 2);
        assert!(stats.queue_depth <= 5);
    }
    let origin = ChunkPos::new(0, 0);
    world.advance_stream(origin, 0, 0, 5, 0, deadline());
    pump_manual(&mut world, origin, 0, 0, &mut Vec::new());
    assert_eq!(world.stream_stats().reserved_bytes, 0);
    assert_eq!(world.stream_stats().dropped_stale, 2);
    assert_eq!(world.loaded_count(), 5);
}

#[test]
fn disk_full_and_queue_failures_do_not_break_publication() {
    let name = format!("stream-s4-io-{}", std::process::id());
    let dir = WorldSpec::dir(&name).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    let config = TerrainConfig::from_seed(77);
    let key = CacheKey::from_terrain(&config, Algorithm::Natural);
    let store = ChunkStore::open(&name, key).unwrap();
    let mut world = World::with_store(config, MapKind::Natural, store);
    world.use_manual_stream();
    let center = ChunkPos::new(0, 0);
    world.advance_stream(center, 0, 0, 100, 100, deadline());
    let request = take_io_matching(&mut world, true).expect("load request");
    let outcome = match request {
        IoRequest::Load { token } => IoOutcome::Load {
            token,
            result: Err("disk full".into()),
        },
        _ => panic!("expected load"),
    };
    world.deliver_manual_io(outcome);
    world.advance_stream(center, 0, 0, 0, 0, deadline());
    assert_eq!(world.stream_stats().io_errors, 1);
    assert_eq!(world.manual_compute_job_count(), 1);

    let job = take_any_compute(&mut world).expect("compute after load error");
    deliver_compute(&mut world, job);
    world.advance_stream(center, 0, 0, 0, 0, deadline());
    let save = take_io_matching(&mut world, false).expect("save request");
    let outcome = match save {
        IoRequest::Save { pos, .. } => IoOutcome::Save {
            pos,
            result: Err("disk full".into()),
        },
        _ => panic!("expected save"),
    };
    world.deliver_manual_io(outcome);
    world.advance_stream(center, 0, 0, 0, 0, deadline());
    assert_eq!(world.stream_stats().io_errors, 2);
    assert!(world.chunk(center).is_some(), "磁盘写失败不应影响已发布地形");

    let moved = ChunkPos::new(32, 0);
    world.advance_stream(moved, 0, 0, 0, 0, deadline());
    while let Some(IoRequest::Load { token }) = take_io_matching(&mut world, true) {
        world.deliver_manual_io(IoOutcome::Load { token, result: Ok(None) });
    }
    world.advance_stream(moved, 0, 0, 0, 0, deadline());
    assert_eq!(world.stream_stats().io_in_flight, 0);
    assert_eq!(world.stream_stats().in_flight, 0);
    assert_eq!(world.stream_stats().reserved_bytes, 0);
    assert_eq!(world.manual_compute_job_count(), 0);
    drop(world);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
#[ignore = "release-mode hot-cache scheduler benchmark"]
fn hot_cache_scheduler_benchmark() {
    let mut world = World::new(20261205);
    let center = ChunkPos::new(0, 0);
    world.stream(
        center,
        32,
        128,
        1000,
        1000,
        Instant::now() + Duration::from_secs(60),
    );
    assert_eq!(world.pending_count(), 0);
    let mut samples = Vec::with_capacity(300);
    for i in 0..300 {
        let cx = if i % 2 == 0 { -1 } else { 1 };
        let cz = if i % 3 == 0 { 0 } else { 1 };
        let center = ChunkPos::new(cx, cz);
        let start = Instant::now();
        let refined = world.advance_stream(
            center,
            32,
            64,
            64,
            64,
            start + Duration::from_millis(5),
        );
        std::hint::black_box(refined);
        samples.push(start.elapsed().as_secs_f64() * 1000.0);
    }
    samples.sort_by(f64::total_cmp);
    let pct = |p: f64| samples[((samples.len() - 1) as f64 * p).round() as usize];
    eprintln!(
        "hot stream scheduler: p50 {:.3} ms, p95 {:.3} ms, p99 {:.3} ms",
        pct(0.50),
        pct(0.95),
        pct(0.99)
    );
    assert!(pct(0.95) <= 2.0);
}

fn take_io_matching(world: &mut World, load: bool) -> Option<IoRequest> {
    world.stream.manual_io.make_contiguous();
    let index = world
        .stream
        .manual_io
        .iter()
        .position(|request| match request {
            IoRequest::Load { .. } => load,
            IoRequest::Save { .. } => !load,
        })?;
    world.stream.manual_io.remove(index)
}
