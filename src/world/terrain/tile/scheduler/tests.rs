use super::*;
use crate::world::source::TerrainSource;
use crate::world::terrain::TerrainConfig;
use crate::world::{MapKind, terrain::tile::TILE_SUMMARY_VERSION};
use std::time::{Duration, Instant};

fn source(seed: u32) -> Arc<TerrainSource> {
    Arc::new(TerrainSource::new(
        TerrainConfig::from_seed(seed),
        MapKind::Natural,
    ))
}

fn identity(seed: u32) -> TileIdentity {
    TileIdentity {
        world: u64::from(seed) ^ 7,
        height: 512,
        version: TILE_SUMMARY_VERSION,
    }
}

fn deadline() -> Instant {
    Instant::now() + Duration::from_secs(10)
}

fn config(camera: [f32; 3], view_radius: f32) -> TileSelectionConfig {
    TileSelectionConfig {
        camera,
        viewport_height_px: 1080.0,
        vertical_fov_rad: 70.0f32.to_radians(),
        view_radius_blocks: view_radius,
        near_clusters: Default::default(),
        world_height: 512,
        max_tiles: 128,
        near_plane_blocks: 0.5,
    }
}

fn execute_result(job: TileJob) -> TileResult {
    TileScheduler::execute_manual_job(job)
}

#[test]
fn parent_stays_drawable_until_all_children_publish() {
    let mut scheduler = TileScheduler::new(source(42), identity(42));
    scheduler.use_manual();
    scheduler.set_limits(TileLimits {
        max_in_flight: 512,
        max_reserved_bytes: 32 * 1024 * 1024,
        max_apply_per_frame: 512,
        max_tasks_per_frame: 512,
    });
    let view = config([32.0, 24.0, 32.0], 257.0);
    scheduler.advance_view(view, deadline());
    let jobs: Vec<_> = std::iter::from_fn(|| scheduler.take_manual_job()).collect();
    assert!(!jobs.is_empty());
    for job in jobs {
        let result = execute_result(job);
        scheduler.deliver_manual_result(result);
    }
    scheduler.advance(deadline());

    let root = TileKey::new(1, 0, 0);
    assert!(scheduler.published(root).is_some());
    assert!(scheduler.visible_selection().leaves.contains(&root));
    let children = root.children().unwrap();

    // 只完成目标根的四个子瓦片，其余根继续作为父级兜底。
    scheduler.advance(deadline());
    let jobs: Vec<_> = std::iter::from_fn(|| scheduler.take_manual_job()).collect();
    for job in jobs {
        if children.contains(&job.key) {
            let result = execute_result(job);
            scheduler.deliver_manual_result(result);
        }
    }
    scheduler.advance(deadline());
    for child in children {
        assert!(scheduler.published(child).is_some());
    }
    let selection = scheduler.visible_selection();
    assert!(!selection.leaves.contains(&root));
    for child in children {
        assert!(selection.leaves.contains(&child));
    }
    assert!(scheduler.published_count() >= 1);
}

#[test]
fn selection_revision_only_advances_when_a_tile_group_becomes_drawable() {
    let mut scheduler = TileScheduler::new(source(42), identity(42));
    scheduler.use_manual();
    scheduler.set_limits(TileLimits {
        max_in_flight: 512,
        max_reserved_bytes: 32 * 1024 * 1024,
        max_apply_per_frame: 512,
        max_tasks_per_frame: 512,
    });
    assert!(scheduler.advance_view(config([32.0, 24.0, 32.0], 257.0), deadline()));
    let roots: Vec<_> = std::iter::from_fn(|| scheduler.take_manual_job()).collect();
    for job in roots {
        scheduler.deliver_manual_result(execute_result(job));
    }
    scheduler.advance(deadline());

    let children = TileKey::new(1, 0, 0).children().unwrap();
    let mut child_jobs: Vec<_> = std::iter::from_fn(|| scheduler.take_manual_job())
        .filter(|job| children.contains(&job.key))
        .collect();
    assert!(child_jobs.len() >= 4);
    let initial = scheduler.visible_selection();
    let count = initial.leaves.len();
    let mut cache = SelectionCache::snapshot(&scheduler, initial, count);
    let published = scheduler.revision();
    let before = scheduler.selection_revision();
    for child in &children[..3] {
        let index = child_jobs
            .iter()
            .position(|job| job.key == *child)
            .expect("子摘要任务");
        let job = child_jobs.remove(index);
        scheduler.deliver_manual_result(execute_result(job));
        scheduler.advance(deadline());
        assert_eq!(scheduler.selection_revision(), before);
    }
    let last = child_jobs
        .into_iter()
        .find(|job| job.key == children[3])
        .expect("最后一个子摘要任务");
    scheduler.deliver_manual_result(execute_result(last));
    scheduler.advance(deadline());
    assert_eq!(scheduler.selection_revision(), before + 1);
    // A newly drawable group can push the whole view over budget even when
    // the individual root fits. Only the full selection may decide priority.
    let previous_budget = scheduler.config.as_ref().unwrap().max_tiles;
    scheduler.config.as_mut().unwrap().max_tiles = count;
    assert!(cache.patch(&scheduler, before, published).is_none());
    scheduler.config.as_mut().unwrap().max_tiles = previous_budget;
    // A failed upload can ask for exactly the same delta again.
    for _ in 0..2 {
        let delta = cache.patch(&scheduler, before, published).unwrap();
        assert_eq!(delta.removed, [TileKey::new(1, 0, 0)]);
        assert_eq!(delta.added.len(), 4);
        assert!(delta.added.iter().all(|key| children.contains(key)));
    }
    cache.commit(cache.patch(&scheduler, before, published).unwrap());
    let mut expected = scheduler.visible_selection().leaves;
    expected.sort_unstable();
    assert_eq!(cache.keys(), expected);
    scheduler.reconcile();
    assert!(cache.patch(&scheduler, before, published).is_none());
}

#[test]
fn late_results_after_source_switch_never_publish() {
    let mut scheduler = TileScheduler::new(source(42), identity(42));
    scheduler.use_manual();
    scheduler.set_limits(TileLimits {
        max_in_flight: 1,
        max_reserved_bytes: 1024 * 1024,
        max_apply_per_frame: 8,
        max_tasks_per_frame: 1,
    });
    let view = config([32.0, 24.0, 32.0], 257.0);
    scheduler.advance_view(view, deadline());
    let old_job = scheduler.take_manual_job().expect("首个根瓦片任务");
    let old_key = old_job.key;
    let old_result = execute_result(old_job);

    scheduler.switch_source(source(43), identity(43));
    scheduler.deliver_manual_result(old_result);
    scheduler.advance(deadline());
    assert_eq!(scheduler.dropped_stale(), 1);
    assert_eq!(scheduler.published_count(), 0);
    assert_eq!(scheduler.published_len(), 0);
    assert!(scheduler.published(old_key).is_none());

    scheduler.advance(deadline());
    let new_job = scheduler.take_manual_job().expect("切换后的新任务");
    scheduler.deliver_manual_result(execute_result(new_job));
    scheduler.advance(deadline());
    assert!(scheduler.published_count() > 0);
    assert_eq!(scheduler.identity(), identity(43));
}

#[test]
fn convergence_status_reports_pending_coverage_and_unfinished_keys() {
    let mut scheduler = TileScheduler::new(source(42), identity(42));
    scheduler.use_manual();
    scheduler.set_limits(TileLimits {
        max_in_flight: 512,
        max_reserved_bytes: 32 * 1024 * 1024,
        max_apply_per_frame: 512,
        max_tasks_per_frame: 512,
    });
    scheduler.advance_view(config([32.0, 24.0, 32.0], 257.0), deadline());
    let status = scheduler.convergence_status(4);
    assert!(!status.settled);
    assert!(!status.converged);
    assert!(status.pending > 0);
    assert_eq!(status.ready, 0);
    assert_eq!(status.coarse_coverage, 0.0);
    assert_eq!(status.target_coverage, 0.0);
    assert!(status.unfinished.len() <= 4);
    assert!(!status.unfinished.is_empty());

    let job = scheduler.take_manual_job().expect("根瓦片任务");
    let key = job.key;
    scheduler.deliver_manual_result(execute_result(job));
    scheduler.advance(deadline());
    let status = scheduler.convergence_status(4);
    assert!(scheduler.published(key).is_some());
    assert!(status.ready >= 1);
    assert!(status.coarse_coverage > 0.0);
    assert!(status.target_coverage > 0.0);
    assert!(!status.settled);
    assert!(!status.converged);
}

#[test]
fn repeated_view_jumps_keep_queues_reservations_and_cache_bounded() {
    let mut scheduler = TileScheduler::new(source(42), identity(42));
    scheduler.use_manual();
    let limits = TileLimits {
        max_in_flight: 2,
        max_reserved_bytes: 2 * TILE_RESERVE_BYTES,
        max_apply_per_frame: 8,
        max_tasks_per_frame: 4,
    };
    scheduler.set_limits(limits);
    let cameras = [
        [32.0, 24.0, 32.0],
        [-4096.0, 24.0, 8192.0],
        [9000.0, 24.0, -7000.0],
    ];
    for i in 0..100 {
        scheduler.set_view(config(cameras[i % cameras.len()], 257.0));
        scheduler.advance(deadline());
        assert!(scheduler.manual_jobs.len() <= limits.max_in_flight);
        assert!(scheduler.active_count() <= limits.max_in_flight);
        assert!(scheduler.reserved_bytes() <= limits.max_reserved_bytes);
        assert!(scheduler.reserved_bytes() <= scheduler.max_reserved_bytes_seen());
        assert!(scheduler.ready_len() <= 256);
        assert!(scheduler.pending_count() <= 256);
        assert_eq!(scheduler.published_len(), 0);
    }
    assert!(scheduler.deferred_backpressure() > 0);
    let held = scheduler.take_manual_job().unwrap();
    let late = scheduler.take_manual_job().unwrap();
    scheduler.invalidate_all();
    scheduler.advance(deadline());
    assert_eq!(scheduler.reserved_bytes(), 2 * TILE_RESERVE_BYTES);
    assert!(scheduler.take_manual_job().is_none());
    scheduler.deliver_manual_result(execute_result(held));
    scheduler.advance(deadline());
    assert_eq!(scheduler.dropped_stale(), 1);
    assert_eq!(scheduler.manual_jobs.len(), 1);
    assert_eq!(scheduler.published_len(), 0);
    scheduler.invalidate_all();
    assert_eq!(scheduler.reserved_bytes(), TILE_RESERVE_BYTES);
    scheduler.deliver_manual_result(execute_result(late));
    scheduler.advance(Instant::now());
    assert_eq!(scheduler.reserved_bytes(), 0);
    assert_eq!(scheduler.active_count(), 0);
}

#[test]
fn changed_chunk_keeps_coverage_and_rejects_late_tiles() {
    let mut scheduler = TileScheduler::new(source(42), identity(42));
    scheduler.use_manual();
    scheduler.advance_view(config([0.0, 64.0, 0.0], 64.0), deadline());
    let job = scheduler.take_manual_job().unwrap();
    let key = job.key;
    let [x, z] = key.origin();
    let pos = crate::world::ChunkPos::from_block(x, z);
    scheduler.deliver_manual_result(execute_result(job));
    scheduler.drain_results(1);
    let revision = scheduler.revision();
    scheduler.invalidate_chunk(pos);
    assert!(scheduler.published(key).is_some());
    scheduler.reconcile();
    scheduler.set_limits(TileLimits {
        max_tasks_per_frame: 128,
        max_in_flight: 128,
        ..TileLimits::default()
    });
    scheduler.dispatch(deadline());
    let replacement = std::iter::from_fn(|| scheduler.take_manual_job())
        .find(|job| job.key == key)
        .unwrap();
    scheduler.invalidate_chunk(pos);
    scheduler.deliver_manual_result(execute_result(replacement));
    scheduler.drain_results(1);
    assert_eq!(scheduler.revision(), revision);
    assert_eq!(scheduler.dropped_stale(), 1);
    scheduler.advance(deadline());
    let latest = std::iter::from_fn(|| scheduler.take_manual_job())
        .find(|job| job.key == key)
        .unwrap();
    scheduler.deliver_manual_result(execute_result(latest));
    scheduler.drain_results(1);
    assert!(scheduler.refreshed_since(key, revision));
    assert!(!scheduler.stale.contains(&key));
}

#[test]
fn settled_motion_reuses_only_equivalent_selections() {
    let mut scheduler = TileScheduler::new(source(42), identity(42));
    scheduler.use_manual();
    let mut view = config([32.0, 4000.0, 32.0], 257.0);
    scheduler.advance_view(view.clone(), deadline());
    for _ in 0..64 {
        while let Some(job) = scheduler.take_manual_job() {
            scheduler.deliver_manual_result(execute_result(job));
        }
        scheduler.advance(deadline());
        if scheduler.pending_count() == 0 {
            break;
        }
    }
    assert_eq!(scheduler.pending_count(), 0);
    let before = scheduler.selection_revision();
    let mut leaves = scheduler.visible_selection().leaves;
    leaves.sort_unstable();
    view.camera[0] += 0.125;
    assert!(!scheduler.advance_view(view.clone(), deadline()));
    assert_eq!(scheduler.selection_revision(), before);
    let mut expected = select_visible_tiles(&view, scheduler.summaries()).leaves;
    expected.sort_unstable();
    assert_eq!(leaves, expected);
    let mut changed = view.clone();
    changed.camera[0] += 512.0;
    assert!(scheduler.set_view(changed));
    scheduler.set_view(view.clone());
    scheduler.reconcile();
    changed = view.clone();
    changed.camera[1] = 24.0;
    assert!(scheduler.set_view(changed));
    scheduler.set_view(view.clone());
    scheduler.reconcile();
    changed = view.clone();
    Arc::make_mut(&mut changed.near_clusters).insert((0, 0));
    assert!(scheduler.set_view(changed));
    scheduler.set_view(view.clone());
    scheduler.reconcile();
    view.max_tiles = 1;
    scheduler.advance_view(view.clone(), deadline());
    view.camera[0] += 0.125;
    assert!(scheduler.advance_view(view, deadline()));
}

#[test]
#[ignore = "CPU comparison for a settled synthetic view"]
fn compare_settled_tile_motion() {
    let mut scheduler = TileScheduler::new(source(42), identity(42));
    let mut view = config([32.0, 64.0, 32.0], 6144.0);
    view.max_tiles = 4096;
    let mut template = scheduler.source.tile_summary(TileKey::new(0, 0, 0));
    template.error = Default::default();
    scheduler.set_view(view.clone());
    loop {
        scheduler.reconcile();
        if scheduler.pending_count() == 0 {
            break;
        }
        for &key in &scheduler.requested {
            scheduler.published.entry(key).or_insert_with(|| TileSummary { key, ..template.clone() });
        }
    }
    let mut reference = TileScheduler::new(source(42), identity(42));
    reference.published = scheduler.published.clone();
    reference.requested = scheduler.requested.clone();
    let mut leaves = scheduler.visible_selection().leaves;
    leaves.sort_unstable();
    let mut reuse = Duration::ZERO;
    let mut full = Duration::ZERO;
    for i in 0..100 {
        view.camera[0] = 32.0 + (i % 2) as f32 * 0.1;
        let start = Instant::now();
        assert!(!scheduler.set_view(view.clone()));
        reuse += start.elapsed();
        let start = Instant::now();
        reference.config = Some(view.clone());
        reference.reconcile();
        let mut expected = reference.visible_selection().leaves;
        expected.sort_unstable();
        full += start.elapsed();
        assert_eq!(expected, leaves);
    }
    eprintln!("{} leaves, full {:?}, reuse {:?} per frame", leaves.len(), full / 100, reuse / 100);
}

#[test]
fn section_motion_matches_full_quadtree_after_every_split_and_merge() {
    let mut incremental = TileScheduler::new(source(42), identity(42));
    let mut reference = TileScheduler::new(source(42), identity(42));
    let mut template = incremental.source.tile_summary(TileKey::new(0, 0, 0));
    template.error = Default::default();
    template.min_solid = 16;
    template.max_solid = 72;
    let fill = |scheduler: &mut TileScheduler| {
        if scheduler.needs_reconcile {
            scheduler.reconcile();
        }
        while scheduler.pending_count() > 0 {
            let missing: Vec<_> = scheduler.requested.iter().copied()
                .filter(|key| !scheduler.published.contains_key(key)).collect();
            for key in missing {
                scheduler.invalidate_guards(key);
                let mut summary = TileSummary { key, ..template.clone() };
                if key.x.rem_euclid(5) == 1 { summary.error.entrance_error = 2; }
                scheduler.published.insert(key, summary);
                scheduler.expand_published(key);
            }
        }
        scheduler.ready.clear();
        scheduler.queued.clear();
    };
    let mut cache = SelectionCache::default();
    let mut cursor = 0;
    let mut patches = 0;
    let mut local_changes = 0;
    let mut reused = 0;
    for i in (0..36).chain((0..36).rev()) {
        let mut view = config([8. + i as f32 * 16., 40. + (i % 13) as f32 * 16., -24.], 1024.);
        view.max_tiles = 4096;
        Arc::make_mut(&mut view.near_clusters).insert((0, 0));
        let changed = incremental.set_view(view.clone());
        if changed && !incremental.needs_reconcile { local_changes += 1; }
        if incremental.guards.values().any(|guard| guard.eye != glam::Vec3::from_array(view.camera)) {
            reused += 1;
        }
        reference.config = Some(view);
        reference.reconcile();
        assert_eq!(incremental.pending_count(), incremental.requested.len() - incremental.published.len());
        fill(&mut incremental);
        fill(&mut reference);
        assert_eq!(incremental.requested, reference.requested, "step {i}");
        assert_eq!(incremental.visible_selection(), reference.visible_selection());
        if i % 3 == 2 { continue; } // Simulate an upload retry spanning two views.
        let mut expected = reference.visible_selection();
        expected.leaves.sort_unstable();
        if let Some(delta) = cache.patch(&incremental, cursor, 0) {
            cache.commit(delta);
            patches += 1;
        } else {
            cache = SelectionCache::snapshot(&incremental, expected.clone(), expected.leaves.len());
        }
        cursor = incremental.selection_revision();
        assert_eq!(cache.keys(), expected.leaves, "committed selection at step {i}");
    }
    assert!(local_changes > 0 && reused > 0 && patches > 30);
    // 所有请求已经完成，即使预算只允许保留整圈父级，进图也能检查最终覆盖。
    let roots = incremental.view_roots().len();
    incremental.config.as_mut().unwrap().max_tiles = roots;
    let status = incremental.convergence_status(0);
    assert!(status.settled && !status.converged && status.rejected_budget > 0);
    assert_eq!(incremental.visible_selection().leaves.len(), roots);
    eprintln!("72 samples, {local_changes} local updates, {reused} samples with cached subtrees");
}

#[test]
fn near_covered_sibling_does_not_block_edge_publication() {
    let mut scheduler = TileScheduler::new(source(42), identity(42));
    let parent = TileKey::new(2, -1, 0);
    let [hidden, a, b, c] = parent.children().unwrap();
    let mut view = config([8., 64., 8.], 1024.);
    let [x, z] = hidden.origin();
    let size = crate::units::RENDER_CLUSTER_BLOCKS as i32;
    Arc::make_mut(&mut view.near_clusters).insert((x.div_euclid(size), z.div_euclid(size)));
    assert!(covered_by_near(&view, hidden));
    scheduler.config = Some(view);
    scheduler.requested.extend([parent, a, b, c]);
    let template = scheduler.source.tile_summary(a);
    for key in [a, b, c] {
        scheduler.published.insert(key, TileSummary { key, ..template.clone() });
        assert_eq!(scheduler.selection_may_change(key), key == c);
    }
}

#[test]
#[ignore = "CPU comparison of branch updates against full visible selection and edge diff"]
fn compare_branch_selection_updates() {
    use crate::world::terrain::tile::mesh::Topology;
    let mut scheduler = TileScheduler::new(source(42), identity(42));
    let mut view = config([8., 64., 8.], 6144.);
    view.max_tiles = 4096;
    let mut template = scheduler.source.tile_summary(TileKey::new(0, 0, 0));
    template.error = Default::default();
    template.min_solid = 0;
    template.max_solid = 80;
    let mut cache = SelectionCache::default();
    let mut topology = Topology::default();
    let mut reference = Topology::default();
    let mut cursor = 0;
    let mut partial = Duration::ZERO;
    let mut full = Duration::ZERO;
    let mut samples = 0;
    for i in 0..=100 {
        view.camera[0] = 8. + (i % 50) as f32 * 16.;
        scheduler.set_view(view.clone());
        if scheduler.needs_reconcile { scheduler.reconcile(); }
        while scheduler.pending_count() != 0 {
            let missing: Vec<_> = scheduler.requested.iter().copied()
                .filter(|key| !scheduler.published.contains_key(key)).collect();
            for key in missing {
                scheduler.invalidate_guards(key);
                scheduler.published.insert(key, TileSummary { key, ..template.clone() });
                if scheduler.selection_may_change(key) {
                    scheduler.selection_revision += 1;
                    scheduler.mark_root(key);
                }
                scheduler.expand_published(key);
            }
        }
        scheduler.queued.clear();
        scheduler.ready.clear();
        let start = Instant::now();
        let selection = scheduler.visible_selection();
        let (next, _) = reference.update(&selection.leaves, scheduler.summaries());
        let elapsed = start.elapsed();
        reference = next;
        let start = Instant::now();
        if let Some(delta) = cache.patch(&scheduler, cursor, 0)
            && let Some((_, waiting)) = topology.stage_edges(&delta.added, &delta.removed, scheduler.summaries())
        {
            cache.commit(delta);
            topology.commit_edges(waiting);
            partial += start.elapsed();
            full += elapsed;
            samples += 1;
        } else {
            topology = topology.update(&selection.leaves, scheduler.summaries()).0;
            cache = SelectionCache::snapshot(&scheduler, selection, topology.leaves.len());
        }
        cursor = scheduler.selection_revision();
        assert_eq!(topology.leaves, reference.leaves, "step {i}");
    }
    assert!(samples >= 90);
    eprintln!("{samples} incremental updates, {} final leaves, full {:?}, delta {:?} per step", topology.leaves.len(), full/samples, partial/samples);
}
