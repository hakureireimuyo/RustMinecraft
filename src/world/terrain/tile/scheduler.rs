//! S5 瓦片摘要的异步调度器：父级兜底、按需细化、版本校验与预算限制。

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::lod::{focal_px, tile_level_for_distance};
use crate::world::database::TileBuild;
use crate::world::source::TerrainSource;

use super::{
    TileKey, TileSelection, TileSelectionConfig, TileSummary, covered_by_near, root_tile_keys,
    select_visible_tiles, tile_needs_refine,
};

pub const TILE_RESERVE_BYTES: usize = 8 * 1024;
// A saved tile retains probe samples, projected faces and partial parent grids between slices.
const BUILD_RESERVE_BYTES: usize = 512 * 1024;
const MAX_RUNNING_SLICES: usize = 2;
const SLICE_STEPS: usize = 32;
const SLICE_TIME: Duration = Duration::from_millis(3);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TileIdentity {
    pub world: u64,
    pub height: usize,
    pub version: u16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TileLimits {
    pub max_in_flight: usize,
    pub max_reserved_bytes: usize,
    pub max_apply_per_frame: usize,
    pub max_tasks_per_frame: usize,
}

impl Default for TileLimits {
    fn default() -> Self {
        Self {
            max_in_flight: 32,
            max_reserved_bytes: 4 * 1024 * 1024,
            max_apply_per_frame: 64,
            max_tasks_per_frame: 4,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BackendMode {
    Async,
    Manual,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct TileToken {
    epoch: u64,
    task_id: u64,
}

struct Active {
    cancelled: Arc<AtomicBool>,
    token: TileToken,
    reserved_bytes: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct ReadyKey {
    tier: u8,
    dist_sq: u64,
    seq: u64,
    key: TileKey,
}

pub(super) struct TileJob {
    build: Option<Box<TileBuild>>,
    cancelled: Arc<AtomicBool>,
    database: Option<crate::world::database::ReaderHandle>,
    token: TileToken,
    key: TileKey,
    source: Arc<TerrainSource>,
}

pub(super) struct TileResult {
    token: TileToken,
    key: TileKey,
    outcome: Result<Outcome, String>,
}

enum Outcome {
    Paused(Box<TileBuild>),
    Complete(TileSummary),
    Cancelled,
}

impl TileJob {
    fn execute(self) -> TileResult {
        #[cfg(test)]
        let _timer = self.database.as_ref().map(|db| db.time_tile());
        TileResult {
            token: self.token,
            key: self.key,
            outcome: self.run().map_err(|e| e.to_string()),
        }
    }

    fn run(self) -> Result<Outcome, Box<dyn std::error::Error>> {
        if self.cancelled.load(Ordering::Relaxed) {
            return Ok(Outcome::Cancelled);
        }
        let Some(db) = &self.database else {
            return Ok(Outcome::Complete(self.source.tile_summary(self.key)));
        };
        let deadline = Instant::now() + SLICE_TIME;
        let mut build = match self.build {
            Some(build) => build,
            None => Box::new(db.plan_tile(self.key)?),
        };
        let complete = build.advance(db, self.key, SLICE_STEPS, || {
            self.cancelled.load(Ordering::Relaxed) || Instant::now() >= deadline
        })?;
        if self.cancelled.load(Ordering::Relaxed) {
            return Ok(Outcome::Cancelled);
        }
        if !complete {
            return Ok(Outcome::Paused(build));
        }
        Ok(Outcome::Complete(super::summary_from_input(
            &self.source,
            self.key,
            build.input,
            db,
        )))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct TileConvergence {
    pub converged: bool,
    pub pending: usize,
    pub active: usize,
    pub desired: usize,
    pub ready: usize,
    pub coarse_coverage: f32,
    pub target_coverage: f32,
    pub max_error_blocks: u16,
    pub missing_summary: usize,
    pub missing_children: usize,
    pub rejected_budget: usize,
    pub unfinished: Vec<TileKey>,
}

pub struct TileScheduler {
    pub(in crate::world) database: Option<crate::world::database::ReaderHandle>,
    pub(crate) storage_error: Option<String>,
    refreshed: HashMap<TileKey, u64>,
    stale: HashSet<TileKey>,
    source: Arc<TerrainSource>,
    identity: TileIdentity,
    limits: TileLimits,
    mode: BackendMode,
    epoch: u64,
    next_task_id: u64,
    next_seq: u64,
    config: Option<TileSelectionConfig>,
    requested: HashSet<TileKey>,
    ready: BinaryHeap<Reverse<ReadyKey>>,
    queued: HashSet<TileKey>,
    active: HashMap<TileKey, Active>,
    paused: VecDeque<(TileKey, Box<TileBuild>)>,
    prefer_resume: bool,
    // 已离开视野的任务仍持有工作线程和结果内存，收到完成通知后才能释放预算。
    retiring: HashMap<u64, usize>,
    reserved_bytes: usize,
    max_reserved_bytes_seen: usize,
    dropped_stale: u64,
    deferred_backpressure: u64,
    published: HashMap<TileKey, TileSummary>,
    published_count: u64,
    revision: u64,
    selection_revision: u64,
    needs_reconcile: bool,
    tx: Sender<TileResult>,
    rx: Mutex<Receiver<TileResult>>,
    manual_jobs: VecDeque<TileJob>,
    manual_results: VecDeque<TileResult>,
}

impl TileScheduler {
    pub fn new(source: Arc<TerrainSource>, identity: TileIdentity) -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            source,
            database: None,
            storage_error: None,
            refreshed: HashMap::new(),
            stale: HashSet::new(),
            identity,
            limits: TileLimits::default(),
            mode: BackendMode::Async,
            epoch: 0,
            next_task_id: 0,
            next_seq: 0,
            config: None,
            requested: HashSet::new(),
            ready: BinaryHeap::new(),
            queued: HashSet::new(),
            active: HashMap::new(),
            paused: VecDeque::new(),
            prefer_resume: false,
            retiring: HashMap::new(),
            reserved_bytes: 0,
            max_reserved_bytes_seen: 0,
            dropped_stale: 0,
            deferred_backpressure: 0,
            published: HashMap::new(),
            published_count: 0,
            revision: 0,
            selection_revision: 0,
            needs_reconcile: false,
            tx,
            rx: Mutex::new(rx),
            manual_jobs: VecDeque::new(),
            manual_results: VecDeque::new(),
        }
    }

    pub fn identity(&self) -> TileIdentity {
        self.identity
    }

    pub(crate) fn source_version(&self) -> (TileIdentity, u64) {
        (self.identity, self.epoch)
    }

    pub fn limits(&self) -> TileLimits {
        self.limits
    }

    pub fn set_limits(&mut self, limits: TileLimits) {
        self.limits = limits;
    }

    pub fn published(&self, key: TileKey) -> Option<&TileSummary> {
        self.published.get(&key)
    }

    pub fn summaries(&self) -> &HashMap<TileKey, TileSummary> {
        &self.published
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// 只有可见叶集合可能改变时才递增，用于跳过无关摘要发布后的整树重选。
    pub fn selection_revision(&self) -> u64 {
        self.selection_revision
    }

    pub fn published_count(&self) -> u64 {
        self.published_count
    }

    pub fn published_len(&self) -> usize {
        self.published.len()
    }

    pub fn pending_count(&self) -> usize {
        // Published tiles remain requested until both sets are pruned together.
        self.requested.len() - self.published.len() + self.stale.len()
    }

    pub fn active_count(&self) -> usize {
        self.active.len() + self.retiring.len()
    }

    pub fn reserved_bytes(&self) -> usize {
        self.reserved_bytes
    }

    pub fn max_reserved_bytes_seen(&self) -> usize {
        self.max_reserved_bytes_seen
    }

    pub fn dropped_stale(&self) -> u64 {
        self.dropped_stale
    }

    pub fn deferred_backpressure(&self) -> u64 {
        self.deferred_backpressure
    }

    pub fn visible_selection(&self) -> TileSelection {
        self.config
            .as_ref()
            .map_or_else(TileSelection::default, |config| {
            select_visible_tiles(config, &self.published)
        })
    }

    pub(crate) fn view_roots(&self) -> Vec<TileKey> {
        self.config.as_ref().map(root_tile_keys).unwrap_or_default()
    }

    pub fn convergence_status(&self, unfinished_limit: usize) -> TileConvergence {
        let selection = self.visible_selection();
        let pending = self.pending_count();
        let active = self.active_count();
        let desired = self.requested.len();
        let ready = self
            .requested
            .iter()
            .filter(|key| self.published.contains_key(key))
            .count();
        let (coarse_coverage, target_coverage) = match &self.config {
            Some(config) => {
                let roots = root_tile_keys(config);
                let coarse = if roots.is_empty() {
                    1.0
                } else {
                    roots
                        .iter()
                        .filter(|key| self.published.contains_key(key))
                        .count() as f32
                        / roots.len() as f32
                };
                let target = if desired == 0 {
                    1.0
                } else {
                    ready as f32 / desired as f32
                };
                (coarse, target)
            }
            None => (0.0, 0.0),
        };
        let max_error_blocks = selection
            .leaves
            .iter()
            .filter_map(|key| self.published.get(key))
            .map(|summary| summary.error.max_blocks())
            .max()
            .unwrap_or(0);
        let mut unfinished: Vec<TileKey> = self
            .requested
            .iter()
            .filter(|key| !self.published.contains_key(key) || self.stale.contains(key))
            .copied()
            .collect();
        unfinished.sort_unstable();
        unfinished.truncate(unfinished_limit);
        let converged = self.config.is_some()
            && desired > 0
            && pending == 0
            && active == 0
            && self.published_len() > 0
            && selection.missing_summary == 0
            && selection.missing_children == 0
            && selection.rejected_budget == 0;
        TileConvergence {
            converged,
            pending,
            active,
            desired,
            ready,
            coarse_coverage,
            target_coverage,
            max_error_blocks,
            missing_summary: selection.missing_summary,
            missing_children: selection.missing_children,
            rejected_budget: selection.rejected_budget,
            unfinished,
        }
    }

    // Once settled, movement only affects the root footprint, subdivision and
    // budget priority. Compare the exact decisions before rebuilding the tree.
    fn can_reuse_selection(&self, next: &TileSelectionConfig) -> bool {
        let Some(old) = &self.config else { return false };
        if self.needs_reconcile || self.pending_count() != 0
            || super::root_bounds(old) != super::root_bounds(next)
            || &(TileSelectionConfig { camera: next.camera, ..old.clone() }) != next
        {
            return false;
        }
        let focal = focal_px(next.viewport_height_px, next.vertical_fov_rad);
        let mut leaf_bound = self.published.len();
        for (&key, summary) in &self.published {
            if key.level == 0 {
                continue;
            }
            let refined = tile_needs_refine(next, focal, key, summary);
            if refined != tile_needs_refine(old, focal, key, summary) {
                return false;
            }
            // A refined parent is either hidden by near meshes or replaced by
            // its children. With spare budget, distance ordering cannot matter.
            leaf_bound -= usize::from(refined);
        }
        leaf_bound <= next.max_tiles
    }

    pub fn set_view(&mut self, config: TileSelectionConfig) -> bool {
        if self.config.as_ref() == Some(&config) {
            return false;
        }
        if self.can_reuse_selection(&config) {
            self.config = Some(config);
            return false;
        }
        self.config = Some(config);
        self.needs_reconcile = true;
        true
    }

    pub fn switch_source(&mut self, source: Arc<TerrainSource>, identity: TileIdentity) {
        self.source = source;
        self.identity = identity;
        self.invalidate_all();
    }

    pub(crate) fn refreshed_since(&self, key: TileKey, revision: u64) -> bool {
        self.refreshed.get(&key).is_some_and(|&r| r > revision)
    }

    fn retire(&mut self, key: TileKey) -> bool {
        let Some(active) = self.active.remove(&key) else {
            return false;
        };
        if let Some(i) = self.paused.iter().position(|(k, _)| *k == key) {
            self.paused.remove(i);
            self.reserved_bytes -= active.reserved_bytes;
        } else {
            active.cancelled.store(true, Ordering::Relaxed);
            self.retiring
                .insert(active.token.task_id, active.reserved_bytes);
        }
        true
    }

    pub(in crate::world) fn invalidate_chunk(&mut self, p: crate::world::ChunkPos) {
        let (x, z) = p.origin();
        // A sample on a shared edge belongs to both adjacent tiles.
        for level in 0..=crate::lod::TILE_MAX_LEVEL {
            let width = crate::lod::tile_width_blocks(level);
            for tx in x.saturating_sub(1).div_euclid(width)..=x.div_euclid(width) {
                for tz in z.saturating_sub(1).div_euclid(width)..=z.div_euclid(width) {
                    let key = TileKey::new(level, tx, tz);
                    let stale = self.published.contains_key(&key);
                    if stale {
                        self.stale.insert(key);
                    }
                    let active = self.retire(key);
                    if stale || active {
                        self.needs_reconcile = self.config.is_some();
                        self.selection_revision = self.selection_revision.wrapping_add(1);
                    }
                }
            }
        }
    }

    pub fn invalidate_all(&mut self) {
        self.epoch = self.epoch.wrapping_add(1);
        self.requested.clear();
        self.ready.clear();
        self.queued.clear();
        for key in self.active.keys().copied().collect::<Vec<_>>() {
            self.retire(key);
        }
        for job in self.manual_jobs.drain(..) {
            if let Some(bytes) = self.retiring.remove(&job.token.task_id) {
                self.reserved_bytes -= bytes;
            }
        }
        self.published.clear();
        self.refreshed.clear();
        self.stale.clear();
        self.published_count = 0;
        self.revision = self.revision.wrapping_add(1);
        self.selection_revision = self.selection_revision.wrapping_add(1);
        self.needs_reconcile = self.config.is_some();
    }

    fn reconcile(&mut self) {
        let Some(config) = &self.config else {
            return;
        };
        let focal = focal_px(config.viewport_height_px, config.vertical_fov_rad);
        let mut desired = HashSet::new();
        let mut stack = root_tile_keys(config);
        while let Some(key) = stack.pop() {
            if !desired.insert(key) {
                continue;
            }
            if let Some(summary) = self.published.get(&key)
                && !covered_by_near(config, key)
                && tile_needs_refine(config, focal, key, summary)
                && key.level > 0
                && let Some(children) = key.children()
            {
                for child in children {
                    if !desired.contains(&child) && !covered_by_near(config, child) {
                        stack.push(child);
                    }
                }
            }
        }
        let removed: Vec<TileKey> = self
            .requested
            .iter()
            .copied()
            .filter(|key| !desired.contains(key))
            .collect();
        for key in removed {
            self.requested.remove(&key);
            self.queued.remove(&key);
            self.retire(key);
        }
        for key in &desired {
            if !self.published.contains_key(key) || self.stale.contains(key) {
                self.requested.insert(*key);
            }
        }
        self.requested.retain(|key| desired.contains(key));
        self.published.retain(|key, _| desired.contains(key));
        self.stale.retain(|key| desired.contains(key));
        self.refreshed.retain(|key, _| desired.contains(key));

        self.ready.clear();
        self.queued.clear();
        let missing: Vec<_> = self
            .requested
            .iter()
            .copied()
            .filter(|key| {
                (!self.published.contains_key(key) || self.stale.contains(key))
                    && !self.active.contains_key(key)
            })
            .collect();
        for key in missing {
            self.queue_ready(key);
            }
        self.selection_revision = self.selection_revision.wrapping_add(1);
        self.needs_reconcile = false;
    }

    fn queue_ready(&mut self, key: TileKey) {
        if (self.published.contains_key(&key) && !self.stale.contains(&key))
            || self.active.contains_key(&key)
            || !self.queued.insert(key)
        {
            return;
        }
        let Some(config) = &self.config else {
            self.queued.remove(&key);
            return;
        };
        let root_level = tile_level_for_distance(config.view_radius_blocks);
            let [ox, oz] = key.origin();
            let width = key.width_blocks() as f32;
            let cx = ox as f32 + width * 0.5;
            let cz = oz as f32 + width * 0.5;
            let dx = f64::from(cx) - f64::from(config.camera[0]);
            let dz = f64::from(cz) - f64::from(config.camera[2]);
            let dist_sq = (dx * dx + dz * dz).sqrt() as u64;
            self.next_seq = self.next_seq.wrapping_add(1);
            self.ready.push(Reverse(ReadyKey {
                tier: root_level.saturating_sub(key.level),
                dist_sq,
                seq: self.next_seq,
            key,
            }));
        }

    /// 固定视角下，摘要发布只会沿自己的子树继续展开，无需重扫整棵可见树。
    fn expand_published(&mut self, key: TileKey) {
        let Some(config) = &self.config else {
            return;
        };
        let focal = focal_px(config.viewport_height_px, config.vertical_fov_rad);
        let Some(summary) = self.published.get(&key) else {
            return;
        };
        if covered_by_near(config, key)
            || !tile_needs_refine(config, focal, key, summary)
            || key.level == 0
        {
            return;
        }
        let Some(children) = key.children() else {
            return;
        };
        let mut next = Vec::with_capacity(4);
        for child in children {
            if !covered_by_near(config, child) && !self.requested.contains(&child) {
                next.push(child);
            }
        }
        for child in next {
            self.requested.insert(child);
            self.queue_ready(child);
        }
    }

    fn selection_may_change(&self, key: TileKey) -> bool {
        let Some(parent) = key.parent() else {
            return true;
        };
        if !self.requested.contains(&parent) {
            return true;
        }
        parent.children().is_some_and(|children| {
            children
                .iter()
                .all(|child| self.published.contains_key(child))
        })
    }

    fn pop_valid_ready(&mut self) -> Option<ReadyKey> {
        loop {
            let Reverse(entry) = self.ready.pop()?;
            self.queued.remove(&entry.key);
            if !self.requested.contains(&entry.key)
                || (self.published.contains_key(&entry.key) && !self.stale.contains(&entry.key))
                || self.active.contains_key(&entry.key)
            {
                continue;
            }
            return Some(entry);
        }
    }

    fn next_result(&mut self) -> Option<TileResult> {
        if self.mode == BackendMode::Manual {
            self.manual_results.pop_front()
        } else {
            self.rx.lock().ok()?.try_recv().ok()
        }
    }

    fn drain_results(&mut self, limit: usize) {
        let mut processed = 0;
        while processed < limit {
            let Some(result) = self.next_result() else {
                break;
            };
            processed += 1;
            let valid = result.token.epoch == self.epoch
                && self
                    .active
                    .get(&result.key)
                    .is_some_and(|active| active.token == result.token);
            if !valid {
                if let Some(bytes) = self.retiring.remove(&result.token.task_id) {
                    self.reserved_bytes -= bytes;
                }
                self.dropped_stale += 1;
                continue;
            }
            if let Ok(Outcome::Paused(build)) = result.outcome {
                self.paused.push_back((result.key, build));
                continue;
            }
            let active = self.active.remove(&result.key).expect("已校验活动瓦片");
            self.reserved_bytes = self.reserved_bytes.saturating_sub(active.reserved_bytes);
            if !self.requested.contains(&result.key) {
                self.dropped_stale += 1;
                continue;
            }
            let summary = match result.outcome {
                Ok(Outcome::Complete(summary)) => summary,
                Ok(Outcome::Cancelled | Outcome::Paused(_)) => unreachable!("已校验任务状态"),
                Err(error) => {
                    self.storage_error = Some(format!("读取远景 {:?} 失败: {error}", result.key));
                    continue;
                }
            };
            if self.stale.remove(&result.key) {
                self.needs_reconcile = true;
            }
            self.published.insert(result.key, summary);
            self.refreshed
                .insert(result.key, self.revision.wrapping_add(1));
            self.published_count += 1;
            self.revision = self.revision.wrapping_add(1);
            if self.selection_may_change(result.key) {
                self.selection_revision = self.selection_revision.wrapping_add(1);
            }
            self.expand_published(result.key);
        }
    }

    fn dispatch(&mut self, deadline: Instant) {
        let limits = self.limits;
        let mut dispatched = 0usize;
        loop {
            if dispatched >= limits.max_tasks_per_frame || Instant::now() >= deadline {
                break;
            }
            let reserve = if self.database.is_some() {
                BUILD_RESERVE_BYTES
            } else {
                TILE_RESERVE_BYTES
            };
            if self.ready.is_empty() && self.paused.is_empty() {
                break;
            }
            if self.database.is_some()
                && self.active_count() - self.paused.len() >= MAX_RUNNING_SLICES
            {
                self.deferred_backpressure += 1;
                break;
            }
            let can_start = self.active_count() < limits.max_in_flight
                && self.reserved_bytes.saturating_add(reserve) <= limits.max_reserved_bytes;
            // Alternate new work and FIFO continuations. A full reservation budget must
            // still allow the jobs that own it to finish.
            let fresh = if can_start && (!self.prefer_resume || self.paused.is_empty()) {
                self.pop_valid_ready()
            } else {
                None
            };
            let (key, build) = if let Some(entry) = fresh {
                self.next_task_id = self.next_task_id.wrapping_add(1);
                let token = TileToken {
                    epoch: self.epoch,
                    task_id: self.next_task_id,
                };
                self.active.insert(
                    entry.key,
                    Active {
                        token,
                        reserved_bytes: reserve,
                        cancelled: Arc::new(AtomicBool::new(false)),
                    },
                );
                self.reserved_bytes += reserve;
                self.max_reserved_bytes_seen =
                    self.max_reserved_bytes_seen.max(self.reserved_bytes);
                self.prefer_resume = true;
                (entry.key, None)
            } else if let Some((key, build)) = self.paused.pop_front() {
                self.prefer_resume = false;
                (key, Some(build))
            } else {
                if !can_start && !self.ready.is_empty() {
                    self.deferred_backpressure += 1;
                }
                break;
            };
            dispatched += 1;
            let active = &self.active[&key];
            let job = TileJob {
                build,
                cancelled: active.cancelled.clone(),
                token: active.token,
                key,
                source: self.source.clone(),
                database: self.database.clone(),
            };
            if self.mode == BackendMode::Manual {
                self.manual_jobs.push_back(job);
            } else {
                let tx = self.tx.clone();
                rayon::spawn(move || {
                    let _ = tx.send(job.execute());
                });
            }
        }
    }

    pub fn advance(&mut self, deadline: Instant) {
        self.drain_results(self.limits.max_apply_per_frame);
        if self.needs_reconcile {
            self.reconcile();
        }
        self.dispatch(deadline);
    }

    pub fn advance_view(&mut self, config: TileSelectionConfig, deadline: Instant) -> bool {
        let changed = self.set_view(config);
        self.advance(deadline);
        changed
    }

    pub fn use_manual(&mut self) {
        self.mode = BackendMode::Manual;
    }

    pub(super) fn take_manual_job(&mut self) -> Option<TileJob> {
        self.manual_jobs.pop_front()
    }

    pub(super) fn execute_manual_job(job: TileJob) -> TileResult {
        job.execute()
    }

    pub(super) fn deliver_manual_result(&mut self, result: TileResult) {
        self.manual_results.push_back(result);
    }

    #[cfg(test)]
    pub(in crate::world) fn run_manual_slice(&mut self) -> TileKey {
        let job = self.take_manual_job().expect("缺少待执行瓦片");
        let key = job.key;
        self.deliver_manual_result(job.execute());
        self.advance(Instant::now());
        key
    }

    #[cfg(test)]
    pub(super) fn ready_len(&self) -> usize {
        self.ready.len()
    }
}

#[cfg(test)]
mod tests;
