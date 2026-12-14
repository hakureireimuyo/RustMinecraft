use super::*;
use crate::world::vegetation::{LavenderSource, PlantKey, VEGETATION_VERSION};
use std::time::{Duration, Instant};

fn identity(seed: u32) -> VegetationIdentity {
    VegetationIdentity {
        world: 7,
        seed,
        version: VEGETATION_VERSION,
    }
}

fn fixture(seed: u32) -> SharedVegetationSource {
    Arc::new(LavenderSource::fixture(seed))
}

fn deadline() -> Instant {
    Instant::now() + Duration::from_secs(10)
}

fn drain_manual(scheduler: &mut VegetationScheduler) {
    let mut jobs = Vec::new();
    while let Some(job) = scheduler.take_manual_job() {
        jobs.push(job);
    }
    for job in jobs {
        let result = VegetationScheduler::execute_manual_job(job);
        scheduler.deliver_manual_result(result);
    }
}

fn settle(scheduler: &mut VegetationScheduler, rounds: usize) {
    for _ in 0..rounds {
        scheduler.advance(deadline());
        drain_manual(scheduler);
        if scheduler.pending_count() == 0 && scheduler.active_count() == 0 {
            return;
        }
    }
}

fn publish_ready_results(scheduler: &mut VegetationScheduler) {
    for _ in 0..8 {
        scheduler.advance(deadline());
        drain_manual(scheduler);
    }
}

#[test]
fn coarse_summaries_publish_before_delayed_exact_instances_and_match_reference() {
    let source = fixture(42);
    let mut scheduler = VegetationScheduler::new(source.clone(), identity(42));
    scheduler.use_manual();
    scheduler.set_limits(VegetationLimits {
        max_in_flight: 16,
        max_reserved_bytes: 8 * 1024 * 1024,
        max_apply_per_frame: 64,
        max_summary_per_frame: 8,
        max_features_per_frame: 8,
        max_instances_per_frame: 8,
    });

    let center = WorldXZ::new(1264.0, 1024.0);
    let (min_x, max_x, min_z, max_z) =
        tile_range(center, 64.0, VEGETATION_INSTANCE_TILE);
    let blocked: Vec<(i32, i32)> = (min_z..=max_z)
        .flat_map(|z| (min_x..=max_x).map(move |x| (x, z)))
        .collect();
    for &(x, z) in &blocked {
        scheduler.set_exact_page_ready(x, z, false);
    }

    scheduler.set_view(center, 64.0, 400.0);
    publish_ready_results(&mut scheduler);

    assert!(scheduler.summary_publish_count() > 0);
    assert_eq!(scheduler.instance_publish_count(), 0);
    assert_eq!(scheduler.published_instances().count(), 0);

    let summary_key = SummaryKey::new(
        identity(42),
        2,
        2,
        SurfaceKey::ground(),
        SUMMARY_FOOTPRINT,
    );
    let published = scheduler.summary(summary_key).expect("粗摘要应先发布");
    let reference = source.summarize_area(
        summary_key.surface,
        summary_key.bounds(),
        summary_key.footprint(),
    );
    assert_eq!(published, &reference);
    assert!(published.coverage() > 0.0);

    for &(x, z) in &blocked {
        scheduler.set_exact_page_ready(x, z, true);
    }
    settle(&mut scheduler, 80);

    let published: Vec<(InstanceKey, Vec<PlantInstance>)> = scheduler
        .published_instances()
        .map(|(key, value)| (*key, value.to_vec()))
        .collect();
    assert!(!published.is_empty());
    let edge_tile = InstanceKey {
        identity: identity(42),
        tile_x: 19,
        tile_z: 16,
        surface: SurfaceKey::ground(),
    };
    let edge = published
        .iter()
        .find(|(key, _)| *key == edge_tile)
        .expect("花田边缘实例应发布");
    assert!(!edge.1.is_empty());
    let reference = source.instances_in(edge_tile.surface, edge_tile.bounds());
    assert_eq!(edge.1, reference);
    let mut keys: Vec<PlantKey> = edge.1.iter().map(|plant| plant.key).collect();
    let unique = keys.iter().copied().collect::<HashSet<_>>();
    assert_eq!(unique.len(), keys.len());
    keys.sort_unstable();
    assert!(edge.1.windows(2).all(|pair| pair[0].key < pair[1].key));
    assert_eq!(scheduler.pending_count(), 0);
}

#[test]
fn late_results_after_seed_switch_never_publish() {
    let mut scheduler = VegetationScheduler::new(fixture(42), identity(42));
    scheduler.use_manual();
    scheduler.set_limits(VegetationLimits {
        max_summary_per_frame: 8,
        max_features_per_frame: 8,
        max_instances_per_frame: 8,
        ..VegetationLimits::default()
    });
    let center = WorldXZ::new(1264.0, 1024.0);
    scheduler.set_view(center, 0.0, 0.0);
    scheduler.advance(deadline());
    let jobs: Vec<_> = std::iter::from_fn(|| scheduler.take_manual_job()).collect();
    assert!(jobs.iter().any(|job| matches!(job.key, TaskKey::Summary(_))));
    assert!(jobs.iter().any(|job| matches!(job.key, TaskKey::Instances(_))));

    scheduler.switch_source(fixture(43), identity(43));
    for job in jobs {
        let result = VegetationScheduler::execute_manual_job(job);
        scheduler.deliver_manual_result(result);
    }
    scheduler.advance(deadline());

    assert_eq!(scheduler.identity(), identity(43));
    assert_eq!(scheduler.dropped_stale(), 3);
    assert_eq!(scheduler.summary_publish_count(), 0);
    assert_eq!(scheduler.instance_publish_count(), 0);
    assert_eq!(scheduler.summaries().count(), 0);
    assert_eq!(scheduler.published_instances().count(), 0);

    scheduler.set_view(center, 0.0, 0.0);
    settle(&mut scheduler, 40);
    assert!(scheduler.summary_publish_count() > 0);
    assert!(scheduler.instance_publish_count() > 0);
    assert!(
        scheduler
            .summaries()
            .all(|(key, _)| key.identity == identity(43))
    );
    assert!(
        scheduler
            .published_instances()
            .all(|(key, _)| key.identity == identity(43))
    );
}

#[test]
fn exact_page_invalidation_cancels_inflight_instances_and_recovers() {
    let source = fixture(42);
    let mut scheduler = VegetationScheduler::new(source.clone(), identity(42));
    scheduler.use_manual();
    scheduler.set_limits(VegetationLimits {
        max_summary_per_frame: 8,
        max_features_per_frame: 8,
        max_instances_per_frame: 8,
        ..VegetationLimits::default()
    });
    let center = WorldXZ::new(1264.0, 1024.0);
    scheduler.set_view(center, 0.0, 0.0);
    scheduler.advance(deadline());
    let mut instance_job = None;
    let mut others = Vec::new();
    while let Some(job) = scheduler.take_manual_job() {
        if matches!(job.key, TaskKey::Instances(_)) {
            instance_job = Some(job);
        } else {
            others.push(job);
        }
    }
    let instance_job = instance_job.expect("应有实例任务");
    assert_eq!(
        scheduler.reserved_bytes(),
        RESERVE_SUMMARY + RESERVE_FEATURES + RESERVE_INSTANCES
    );
    scheduler.set_exact_page_ready(19, 16, false);
    assert_eq!(scheduler.active_count(), 2);
    assert_eq!(scheduler.reserved_bytes(), RESERVE_SUMMARY + RESERVE_FEATURES);

    for job in others.into_iter().chain(std::iter::once(instance_job)) {
        let result = VegetationScheduler::execute_manual_job(job);
        scheduler.deliver_manual_result(result);
    }
    scheduler.advance(deadline());
    assert_eq!(scheduler.dropped_stale(), 1);
    assert_eq!(scheduler.published_instances().count(), 0);

    scheduler.set_exact_page_ready(19, 16, true);
    settle(&mut scheduler, 40);
    assert_eq!(scheduler.pending_count(), 0);
    let reference = source.instances_in(
        SurfaceKey::ground(),
        tile_bounds(19, 16, VEGETATION_INSTANCE_TILE),
    );
    let key = InstanceKey {
        identity: identity(42),
        tile_x: 19,
        tile_z: 16,
        surface: SurfaceKey::ground(),
    };
    assert_eq!(scheduler.instances(key).unwrap(), reference.as_slice());
}

#[test]
fn repeated_teleports_keep_queue_reservations_and_cache_bounded() {
    let source: SharedVegetationSource = Arc::new(LavenderSource::empty(42));
    let mut scheduler = VegetationScheduler::new(source, identity(42));
    scheduler.use_manual();
    let limits = VegetationLimits {
        max_in_flight: 3,
        max_reserved_bytes: 2 * RESERVE_SUMMARY,
        max_apply_per_frame: 16,
        max_summary_per_frame: 2,
        max_features_per_frame: 2,
        max_instances_per_frame: 2,
    };
    scheduler.set_limits(limits);
    let centers = [
        WorldXZ::new(1264.0, 1024.0),
        WorldXZ::new(-4096.0, 8192.0),
        WorldXZ::new(9000.0, -7000.0),
    ];
    for i in 0..100 {
        let center = centers[i % centers.len()];
        scheduler.set_view(center, 64.0, 256.0);
        scheduler.advance(deadline());
        drain_manual(&mut scheduler);
        assert!(scheduler.active_count() <= limits.max_in_flight);
        assert!(scheduler.reserved_bytes() <= limits.max_reserved_bytes);
        assert!(scheduler.reserved_bytes() <= scheduler.max_reserved_bytes_seen());
        assert!(scheduler.ready_len() <= 32);
        assert!(scheduler.pending_count() <= 64);
        assert!(scheduler.summaries().count() <= 4);
    }
    let final_center = centers[0];
    scheduler.set_view(final_center, 0.0, 0.0);
    settle(&mut scheduler, 80);
    assert_eq!(scheduler.pending_count(), 0);
    assert_eq!(scheduler.active_count(), 0);
    assert_eq!(scheduler.reserved_bytes(), 0);
    assert!(scheduler.summaries().count() <= 4);
    assert!(scheduler.published_instances().count() <= 4);
}
