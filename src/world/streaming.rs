//! 流式加载：增量需求集合、优先级调度、有界 I/O 队列和异步生成结果发布。
//!
//! 同步 `stream` 与预生成仍可一次等待结果；游戏循环和离屏 capture 使用
//! `advance_stream`，每帧只派发/收取有限数量，命名世界在后台批量提交新块，收到成功回执后才发布。

mod writer;
use writer::CommitWorker;
use rayon::prelude::*;
use std::cmp::{Ordering, Reverse};
use std::collections::{BinaryHeap, HashMap, VecDeque};
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::mpsc::{self, Receiver, Sender, SyncSender, TrySendError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::lod::{LodLayout, chunk_cluster_distance_blocks};

use super::source::TerrainSource;
use super::state::WorldState;
use super::store::ChunkStore;
use super::surface::SurfaceChunk;
use super::{ChunkKind, ChunkPos, ChunkSlot, ColumnStep, GenerationTarget, StreamStats, World};

/// 相机移动超过这么多区块才视为瞬移并重建需求集合。
const TELEPORT_CHUNKS: i32 = 4;
/// 全细节精度要多铺出去的生成页数。
const FULL_MARGIN_CHUNKS: i32 = 4;
const FULL_MARGIN_BLOCKS: i32 = FULL_MARGIN_CHUNKS * super::coords::GENERATION_PAGE_X as i32;
const IO_QUEUE_CAPACITY: usize = 64;
const RESERVE_FULL_BYTES: usize = 64 * 1024;
const RESERVE_SURFACE_BYTES: usize = 16 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StreamLimits {
    pub max_in_flight: usize,
    pub max_io_in_flight: usize,
    pub max_reserved_bytes: usize,
    pub max_apply_per_frame: usize,
}

impl Default for StreamLimits {
    fn default() -> Self {
        Self {
            max_in_flight: 48,
            max_io_in_flight: 32,
            max_reserved_bytes: 8 * 1024 * 1024,
            max_apply_per_frame: 64,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BackendMode {
    Async,
    Manual,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct TaskToken {
    world_generation: u64,
    task_id: u64,
    pos: ChunkPos,
    target: GenerationTarget,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TaskStage {
    Loading,
    Computing,
}

struct ActiveTask {
    token: TaskToken,
    stage: TaskStage,
    reserved_bytes: usize,
    needs_refine_notice: bool,
    cached_step: Option<ColumnStep>,
    submitted: Instant,
}

#[derive(Clone, Copy, Debug)]
struct Demand {
    target: GenerationTarget,
    demand_id: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct ReadyKey {
    outside_center_mesh: bool,
    dist_sq: u64,
    seq: u64,
    x: i32,
    z: i32,
}

#[derive(Default)]
struct ReadyQueues {
    full: BinaryHeap<Reverse<ReadyEntry>>,
    surface: BinaryHeap<Reverse<ReadyEntry>>,
}

impl ReadyQueues {
    fn push(&mut self, target: GenerationTarget, entry: ReadyEntry) {
        match target {
            GenerationTarget::Full => self.full.push(Reverse(entry)),
            GenerationTarget::Surface(_) => self.surface.push(Reverse(entry)),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ReadyEntry {
    key: ReadyKey,
    demand_id: u64,
    pos: ChunkPos,
}

impl Ord for ReadyEntry {
    fn cmp(&self, other: &Self) -> Ordering {
        self.key
            .cmp(&other.key)
            .then_with(|| self.demand_id.cmp(&other.demand_id))
    }
}

impl PartialOrd for ReadyEntry {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

pub(super) struct ComputeJob {
    token: TaskToken,
    terrain: Arc<TerrainSource>,
    database: Option<super::database::ReaderHandle>,
    baked: Option<Arc<ChunkStore>>,
    cached_step: Option<ColumnStep>,
}

impl ComputeJob {
    fn execute(self) -> ComputeResult {
        #[cfg(test)]
        let _timer = self.database.as_ref().map(|db| db.time_stream());
        let pos = self.token.pos;
        let stored = self
            .database
            .as_ref()
            .map(|db| db.load(pos, self.token.target))
            .transpose()
            .map(Option::flatten)
            .map_err(|e| e.to_string());
        let generated = self.database.is_some()
            && self.token.target == GenerationTarget::Full
            && matches!(stored, Ok(None));
        let slot = stored.map(|existing| {
            existing
                .or_else(|| {
                    let store = self.baked.as_ref()?;
                    let surface = store.load(pos).ok()??;
                    if let GenerationTarget::Surface(step) = self.token.target
                        && surface.step() != step
                    {
                        return None;
                    }
                    slot_for(surface, self.token.target, &self.terrain, pos)
                })
                .unwrap_or_else(|| match self.token.target {
                    GenerationTarget::Full => {
                        let _timer = crate::runtime_log::FULL_GEN.start();
                        ChunkSlot::Full(Box::new(self.terrain.generate_chunk(pos)))
                    }
                    GenerationTarget::Surface(step) => {
                        let _timer = crate::runtime_log::SURFACE_GEN.start();
                        ChunkSlot::Surface(Box::new(self.terrain.surface_page(pos, step)))
                    }
                })
        });
        ComputeResult {
            token: self.token,
            slot,
            generated,
            cached_step: self.cached_step,
        }
    }
}

pub(super) struct ComputeResult {
    token: TaskToken,
    slot: Result<ChunkSlot, String>,
    generated: bool,
    cached_step: Option<ColumnStep>,
}

pub(super) enum IoRequest {
    Load {
        token: TaskToken,
    },
    Save {
        pos: ChunkPos,
        surface: SurfaceChunk,
    },
}

impl IoRequest {
    fn execute(self, store: &ChunkStore) -> IoOutcome {
        match self {
            Self::Load { token } => IoOutcome::Load {
                token,
                result: store.load(token.pos),
            },
            Self::Save { pos, surface } => IoOutcome::Save {
                pos,
                result: store.save(pos, &surface),
            },
        }
    }
}

pub(super) enum IoOutcome {
    Load {
        token: TaskToken,
        result: Result<Option<SurfaceChunk>, String>,
    },
    Save {
        pos: ChunkPos,
        result: Result<(), String>,
    },
}

struct IoWorker {
    tx: Option<SyncSender<IoRequest>>,
    rx: Mutex<Receiver<IoOutcome>>,
    join: Option<JoinHandle<()>>,
}

impl IoWorker {
    fn new(store: Arc<ChunkStore>) -> Self {
        let (req_tx, req_rx) = mpsc::sync_channel::<IoRequest>(IO_QUEUE_CAPACITY);
        let (out_tx, out_rx) = mpsc::channel::<IoOutcome>();
        let join = thread::Builder::new()
            .name("mc-cache-io".into())
            .spawn(move || {
                for request in req_rx {
                    let outcome = request.execute(&store);
                    if out_tx.send(outcome).is_err() {
                        break;
                    }
                }
            })
            .expect("无法启动地形缓存 I/O 线程");
        Self {
            tx: Some(req_tx),
            rx: Mutex::new(out_rx),
            join: Some(join),
        }
    }

    fn try_send(&self, request: IoRequest) -> Result<(), TrySendError<IoRequest>> {
        self.tx
            .as_ref()
            .expect("I/O worker 已关闭")
            .try_send(request)
    }

    fn try_recv(&self) -> Option<IoOutcome> {
        self.rx.lock().ok()?.try_recv().ok()
    }
}

impl Drop for IoWorker {
    fn drop(&mut self) {
        self.tx.take();
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

pub(super) struct StreamState {
    pub(super) limits: StreamLimits,
    mode: BackendMode,
    world_generation: u64,
    next_task_id: u64,
    next_demand_id: u64,
    next_ready_seq: u64,
    center: Option<ChunkPos>,
    detail_blocks: i32,
    load_blocks: i32,
    demands: HashMap<ChunkPos, Demand>,
    ready: ReadyQueues,
    pub(super) pending: usize,
    active: HashMap<ChunkPos, ActiveTask>,
    // Cancelled workers retain their slots and bytes until the result arrives.
    retiring: HashMap<u64, usize>,
    published: VecDeque<ChunkPos>,
    publication_count: u64,
    reserved_bytes: usize,
    max_reserved_bytes_seen: usize,
    io_in_flight: usize,
    compute_tx: Sender<ComputeResult>,
    compute_rx: Mutex<Receiver<ComputeResult>>,
    io_worker: Option<IoWorker>,
    writer: Option<CommitWorker>,
    committing: HashMap<ChunkPos, TaskToken>,
    manual_compute: VecDeque<ComputeJob>,
    manual_compute_results: VecDeque<ComputeResult>,
    manual_io: VecDeque<IoRequest>,
    manual_io_results: VecDeque<IoOutcome>,
    dropped_camera_move: u64,
    dropped_radius_change: u64,
    dropped_stale: u64,
    deferred_backpressure: u64,
    cache_saves_dropped: u64,
    io_errors: u64,
    cache_hits: u64,
    cache_misses: u64,
    oldest_pending_at: Option<Instant>,
}

impl StreamState {
    pub(super) fn new() -> Self {
        let (compute_tx, compute_rx) = mpsc::channel();
        Self {
            limits: StreamLimits::default(),
            mode: BackendMode::Async,
            world_generation: 0,
            next_task_id: 0,
            next_demand_id: 0,
            next_ready_seq: 0,
            center: None,
            detail_blocks: -1,
            load_blocks: -1,
            demands: HashMap::new(),
            ready: ReadyQueues::default(),
            pending: 0,
            active: HashMap::new(),
            retiring: HashMap::new(),
            published: VecDeque::new(),
            publication_count: 0,
            reserved_bytes: 0,
            max_reserved_bytes_seen: 0,
            io_in_flight: 0,
            compute_tx,
            compute_rx: Mutex::new(compute_rx),
            io_worker: None,
            writer: None,
            committing: HashMap::new(),
            manual_compute: VecDeque::new(),
            manual_compute_results: VecDeque::new(),
            manual_io: VecDeque::new(),
            manual_io_results: VecDeque::new(),
            dropped_camera_move: 0,
            dropped_radius_change: 0,
            dropped_stale: 0,
            deferred_backpressure: 0,
            cache_saves_dropped: 0,
            io_errors: 0,
            cache_hits: 0,
            cache_misses: 0,
            oldest_pending_at: None,
        }
    }
}

fn surface_satisfies(surface: &SurfaceChunk, target: GenerationTarget) -> bool {
    match target {
        GenerationTarget::Full => surface.step() == ColumnStep::Exact,
        GenerationTarget::Surface(step) => surface.step() as u8 <= step as u8,
    }
}

fn slot_for(
    surface: SurfaceChunk,
    target: GenerationTarget,
    terrain: &TerrainSource,
    pos: ChunkPos,
) -> Option<ChunkSlot> {
    surface_satisfies(&surface, target).then(|| match target {
        GenerationTarget::Full => ChunkSlot::Full(Box::new(terrain.materialize(pos, surface))),
        GenerationTarget::Surface(_) => ChunkSlot::Surface(Box::new(surface)),
    })
}

fn ceil_div(n: i32, d: i32) -> i32 {
    n.div_euclid(d) + i32::from(n.rem_euclid(d) != 0)
}

fn isqrt_i64(value: i64) -> i64 {
    let mut root = (value.max(0) as f64).sqrt() as i64;
    while (root + 1).saturating_mul(root + 1) <= value {
        root += 1;
    }
    while root.saturating_mul(root) > value {
        root -= 1;
    }
    root
}

fn outer_limit_sq(load_radius_blocks: i32) -> i64 {
    let page = super::coords::GENERATION_PAGE_X as i64;
    let outer = i64::from(load_radius_blocks.saturating_add(page as i32));
    outer.saturating_mul(outer) / (page * page)
}

fn row_x_range(world_z: i32, center: ChunkPos, limit_sq: i64) -> Option<(i64, i64)> {
    let dz = i64::from(world_z) - i64::from(center.z);
    let remaining = limit_sq - dz * dz;
    if remaining < 0 {
        return None;
    }
    let rx = isqrt_i64(remaining);
    Some((i64::from(center.x) - rx, i64::from(center.x) + rx))
}

fn interval_difference(a: (i64, i64), b: Option<(i64, i64)>, mut visit: impl FnMut(i64)) {
    let Some((blo, bhi)) = b else {
        for x in a.0..=a.1 {
            visit(x);
        }
        return;
    };
    if blo > a.0 {
        for x in a.0..=a.1.min(blo - 1) {
            visit(x);
        }
    }
    if bhi < a.1 {
        for x in a.0.max(bhi + 1)..=a.1 {
            visit(x);
        }
    }
}

impl World {
    fn chunk_satisfies(&self, pos: ChunkPos, target: GenerationTarget) -> bool {
        if self.stream.committing.contains_key(&pos) {
            return false;
        }
        match (self.chunks.get(&pos), target) {
            (Some(ChunkSlot::Full(_)), GenerationTarget::Surface(_)) if self.database.is_some() => {
                false
            }
            (Some(ChunkSlot::Full(_)), _) => true,
            (Some(ChunkSlot::Surface(surface)), GenerationTarget::Surface(step)) => {
                surface.step() == step
                    || (self.database.is_none() && surface.step() as u8 <= step as u8)
            }
            (Some(ChunkSlot::Surface(_)), GenerationTarget::Full) | (None, _) => false,
        }
    }

    // A coarse parent covering the near field must not force every coarser page to build.
    pub(super) fn limit_tile_depth(
        pos: ChunkPos,
        center: ChunkPos,
        detail: i32,
        load: i32,
        flat: bool,
        requested: u32,
    ) -> u32 {
        let dx = i64::from(pos.x) - i64::from(center.x);
        let dz = i64::from(pos.z) - i64::from(center.z);
        if dx * dx + dz * dz > outer_limit_sq(load) {
            return requested;
        }
        let layout = LodLayout::from_block_radii(detail, load);
        match Self::target_for(pos, center, detail, &layout, flat) {
            GenerationTarget::Full => 0,
            GenerationTarget::Surface(step) => requested.min((step as u8).ilog2()),
        }
    }

    fn target_for(
        pos: ChunkPos,
        center: ChunkPos,
        detail_radius_blocks: i32,
        layout: &LodLayout,
        flat: bool,
    ) -> GenerationTarget {
        let page = super::coords::GENERATION_PAGE_X as i64;
        let detail_blocks = i64::from(detail_radius_blocks.saturating_add(FULL_MARGIN_BLOCKS));
        let dx = i64::from(pos.x) - i64::from(center.x);
        let dz = i64::from(pos.z) - i64::from(center.z);
        let d2_blocks = (dx * dx + dz * dz)
            .checked_mul(page * page)
            .expect("加载半径平方溢出");
        if d2_blocks <= detail_blocks * detail_blocks {
            GenerationTarget::Full
        } else {
            // Uniform flat layers can use the render grid without losing any columns.
            GenerationTarget::Surface(if !flat {
                ColumnStep::Exact
            } else {
                let distance = chunk_cluster_distance_blocks((center.x, center.z), (pos.x, pos.z));
                match layout.step_at_blocks(distance) {
                    1 => ColumnStep::Exact,
                    2 => ColumnStep::Two,
                    4 => ColumnStep::Four,
                    _ => ColumnStep::Eight,
                }
            })
        }
    }

    fn ready_key(&self, pos: ChunkPos) -> ReadyKey {
        let center = self.stream.center.expect("派发前应已设置加载中心");
        let dx = i64::from(pos.x) - i64::from(center.x);
        let dz = i64::from(pos.z) - i64::from(center.z);
        // 整个中心聚簇及其一圈邻居到齐后，脚下方块才能替换远景。
        let width = crate::units::RENDER_CLUSTER_CHUNKS as i32;
        let local_x = pos.x - center.x.div_euclid(width) * width;
        let local_z = pos.z - center.z.div_euclid(width) * width;
        ReadyKey {
            outside_center_mesh: !(-1..=width).contains(&local_x)
                || !(-1..=width).contains(&local_z),
            dist_sq: (dx * dx + dz * dz) as u64,
            seq: self.stream.next_ready_seq,
            x: pos.x,
            z: pos.z,
        }
    }

    fn push_ready(&mut self, pos: ChunkPos, target: GenerationTarget, demand_id: u64) {
        let key = self.ready_key(pos);
        self.stream.next_ready_seq = self.stream.next_ready_seq.wrapping_add(1);
        self.stream.ready.push(
            target,
            ReadyEntry {
            key,
            demand_id,
            pos,
            },
        );
    }

    fn add_demand_at(&mut self, pos: ChunkPos, target: GenerationTarget) {
        self.stream.next_demand_id = self.stream.next_demand_id.wrapping_add(1);
        let demand_id = self.stream.next_demand_id;
        let satisfied = self.chunk_satisfies(pos, target);
        if !satisfied {
            if self.stream.pending == 0 {
                self.stream.oldest_pending_at = Some(Instant::now());
            }
            self.stream.pending += 1;
        }
        self.stream
            .demands
            .insert(pos, Demand { target, demand_id });
        if !satisfied {
            self.push_ready(pos, target, demand_id);
        }
    }

    fn remove_demand_at(&mut self, pos: ChunkPos, count_as_camera_move: bool) {
        let Some(demand) = self.stream.demands.remove(&pos) else {
            return;
        };
        let satisfied = self.chunk_satisfies(pos, demand.target);
        if !satisfied {
            self.stream.pending = self.stream.pending.saturating_sub(1);
            if count_as_camera_move {
                self.stream.dropped_camera_move += 1;
            }
            if self.stream.pending == 0 {
                self.stream.oldest_pending_at = None;
            }
        }
        if let Some(active) = self.stream.active.remove(&pos) {
            self.stream
                .retiring
                .insert(active.token.task_id, active.reserved_bytes);
            if count_as_camera_move {
                self.stream.dropped_camera_move += 1;
            }
        }
    }

    fn cancel_all_active(&mut self) {
        for (_, task) in self.stream.active.drain() {
            self.stream
                .retiring
                .insert(task.token.task_id, task.reserved_bytes);
        }
    }

    fn discard_stale_result(&mut self, token: TaskToken) {
        if let Some(bytes) = self.stream.retiring.remove(&token.task_id) {
            self.stream.reserved_bytes -= bytes;
        }
        self.stream.dropped_stale += 1;
        self.requeue_if_needed(token.pos);
    }

    fn clear_stream_demand(&mut self) {
        self.cancel_all_active();
        self.stream.demands.clear();
        self.stream.ready.full.clear();
        self.stream.ready.surface.clear();
        self.stream.pending = 0;
        self.stream.oldest_pending_at = None;
        self.stream.center = None;
        self.stream.detail_blocks = -1;
        self.stream.load_blocks = -1;
    }

    pub(super) fn invalidate_stream(&mut self) {
        self.clear_stream_demand();
        self.stream.world_generation = self.stream.world_generation.wrapping_add(1);
    }

    pub(super) fn build_stream_stats(&self) -> StreamStats {
        let queue_depth = self.stream.pending;
        let oldest_task_ms = if queue_depth == 0 {
            0.0
        } else {
            self.stream
                .oldest_pending_at
                .map_or(0.0, |since| since.elapsed().as_secs_f32() * 1000.0)
        };
        StreamStats {
            queue_depth,
            oldest_task_ms,
            dropped_camera_move: self.stream.dropped_camera_move,
            dropped_radius_change: self.stream.dropped_radius_change,
            cache_hits: self.stream.cache_hits,
            cache_misses: self.stream.cache_misses,
            in_flight: self.active_task_count(),
            io_in_flight: self.stream.io_in_flight + self.stream.committing.len(),
            reserved_bytes: self.stream.reserved_bytes,
            max_reserved_bytes_seen: self.stream.max_reserved_bytes_seen,
            dropped_stale: self.stream.dropped_stale,
            deferred_backpressure: self.stream.deferred_backpressure,
            cache_saves_dropped: self.stream.cache_saves_dropped,
            io_errors: self.stream.io_errors,
        }
    }

    fn rebuild_demand_set(
        &mut self,
        center: ChunkPos,
        detail_radius_blocks: i32,
        load_radius_blocks: i32,
        previous_center: Option<ChunkPos>,
        previous_detail: i32,
        previous_load: i32,
    ) {
        let radius_changed = previous_center.is_some()
            && (previous_detail != detail_radius_blocks || previous_load != load_radius_blocks);
        let camera_moved = previous_center.is_some_and(|old| old != center);
        if previous_center.is_some() {
            let dropped = self.stream.pending as u64;
            if camera_moved {
                self.stream.dropped_camera_move += dropped;
            } else if radius_changed {
                self.stream.dropped_radius_change += dropped;
            }
        }
        self.clear_stream_demand();
        self.stream.world_generation = self.stream.world_generation.wrapping_add(1);
        self.stream.center = Some(center);
        self.stream.detail_blocks = detail_radius_blocks;
        self.stream.load_blocks = load_radius_blocks;
        let layout = LodLayout::from_block_radii(detail_radius_blocks, load_radius_blocks);
        let page = super::coords::GENERATION_PAGE_X as i32;
        let outer_rings = ceil_div(load_radius_blocks.saturating_add(page), page);
        let limit_sq = outer_limit_sq(load_radius_blocks);
        for world_z in (center.z - outer_rings)..=(center.z + outer_rings) {
            let Some((lo, hi)) = row_x_range(world_z, center, limit_sq) else {
                continue;
            };
            for x in lo..=hi {
                let (Ok(x), Ok(z)) = (i32::try_from(x), i32::try_from(world_z)) else {
                    continue;
                };
                let pos = ChunkPos::new(x, z);
                let target = Self::target_for(
                    pos,
                    center,
                    detail_radius_blocks,
                    &layout,
                    self.terrain.is_flat(),
                );
                self.add_demand_at(pos, target);
            }
        }
        if previous_center.is_some() {
            self.unload_outside(
                center,
                load_radius_blocks.saturating_add(2 * super::coords::GENERATION_PAGE_X as i32),
            );
        }
    }

    /// System requests join the player demand on the next stream update.
    pub fn set_active_chunks(&mut self, requested: impl IntoIterator<Item = ChunkPos>) {
        let requested = requested.into_iter().collect();
        if self.pinned != requested {
            self.pinned = requested;
            self.invalidate_stream();
        }
    }

    fn update_demand_set(&mut self, center: ChunkPos, detail: i32, load: i32) {
        if self.stream.center == Some(center)
            && self.stream.detail_blocks == detail
            && self.stream.load_blocks == load
        {
            return;
        }
        self.update_player_demand(center, detail, load);
        if self.database.is_none() && self.pinned.is_empty() {
            return;
        }
        let layout = LodLayout::from_block_radii(detail, load);
        let mut changes = Vec::new();
        for (&pos, demand) in &self.stream.demands {
            if self.pinned.contains(&pos) {
                continue;
            }
            let target = Self::target_for(pos, center, detail, &layout, self.terrain.is_flat());
            if demand.target != target {
                changes.push((pos, target));
            }
        }
        for &pos in &self.pinned {
            if !self
                .stream
                .demands
                .get(&pos)
                .is_some_and(|d| d.target == GenerationTarget::Full)
            {
                changes.push((pos, GenerationTarget::Full));
            }
        }
        for (pos, target) in changes {
            self.remove_demand_at(pos, false);
            self.add_demand_at(pos, target);
        }
        if let Some(db) = &self.database {
            let active = self
                .stream
                .demands
                .iter()
                .filter_map(|(&p, d)| (d.target == GenerationTarget::Full).then_some(p))
                .collect();
            self.simulation.update_region(center, &active, &self.pinned);
            if db.retiring_timers(&self.simulation.active)
                && let Some(writer) = &self.stream.writer
                && let Err(error) = writer.save_timers()
            {
                self.storage_error = Some(error);
            }
            let (departed, arrived) =
                db.update_active(active, (center, detail, load, self.terrain.is_flat()));
            for (p, changed) in departed {
                if changed {
                    self.tiles.invalidate_chunk(p);
                }
                if !self.stream.demands.contains_key(&p) {
                    self.remove_slot(p);
                }
            }
            // A full page can become active again before its queued demotion finishes.
            for p in arrived {
                if self.chunk(p).is_some() {
                    self.recheck_boundaries(p);
                }
            }
        }
    }

    fn update_player_demand(
        &mut self,
        center: ChunkPos,
        detail_radius_blocks: i32,
        load_radius_blocks: i32,
    ) {
        let layout = LodLayout::from_block_radii(detail_radius_blocks, load_radius_blocks);
        let flat = self.terrain.is_flat();
        let some_center = self.stream.center;
        let previous_detail = self.stream.detail_blocks;
        let previous_load = self.stream.load_blocks;
        let needs_rebuild = match some_center {
            None => true,
            Some(old) => {
                (old.x - center.x).abs() > TELEPORT_CHUNKS
                    || (old.z - center.z).abs() > TELEPORT_CHUNKS
                    || previous_detail != detail_radius_blocks
                    || previous_load != load_radius_blocks
            }
        };
        if needs_rebuild {
            self.rebuild_demand_set(
                center,
                detail_radius_blocks,
                load_radius_blocks,
                some_center,
                previous_detail,
                previous_load,
            );
            return;
        }
        let old_center = some_center.expect("已有需求中心");
        if old_center == center {
            return;
        }
        let old_limit = outer_limit_sq(load_radius_blocks);
        let page = super::coords::GENERATION_PAGE_X as i32;
        let outer_rings = ceil_div(load_radius_blocks.saturating_add(page), page);
        let min_z = (old_center.z - outer_rings).min(center.z - outer_rings);
        let max_z = (old_center.z + outer_rings).max(center.z + outer_rings);
        let mut removed = Vec::new();
        let mut added = Vec::new();
        for world_z in min_z..=max_z {
            let old_range = row_x_range(world_z, old_center, old_limit);
            let new_range = row_x_range(world_z, center, old_limit);
            if let Some(old_range) = old_range {
                interval_difference(old_range, new_range, |x| {
                    if let (Ok(x), Ok(z)) = (i32::try_from(x), i32::try_from(world_z)) {
                        removed.push(ChunkPos::new(x, z));
                    }
                });
            }
            if let Some(new_range) = new_range {
                interval_difference(new_range, old_range, |x| {
                    if let (Ok(x), Ok(z)) = (i32::try_from(x), i32::try_from(world_z)) {
                        added.push(ChunkPos::new(x, z));
                    }
                });
            }
        }
        for pos in removed {
            self.remove_demand_at(pos, true);
        }
        self.stream.center = Some(center);
        self.stream.detail_blocks = detail_radius_blocks;
        self.stream.load_blocks = load_radius_blocks;
        for pos in added {
            let target = Self::target_for(pos, center, detail_radius_blocks, &layout, flat);
            self.add_demand_at(pos, target);
        }
        // 小步移动时，加载圆内部的地表页也可能刚进入全精度范围。
        let full_radius = detail_radius_blocks.saturating_add(FULL_MARGIN_BLOCKS);
        let full_limit = (i64::from(full_radius).pow(2) / i64::from(page).pow(2)).min(old_limit);
        let rows = isqrt_i64(full_limit) as i32;
        for z in center.z - rows..=center.z + rows {
            let Some(range) = row_x_range(z, center, full_limit) else {
                continue;
            };
            interval_difference(range, row_x_range(z, old_center, full_limit), |x| {
                let pos = ChunkPos::new(x as i32, z);
                if self
                    .stream
                    .demands
                    .get(&pos)
                    .is_some_and(|d| d.target != GenerationTarget::Full)
                {
                    self.remove_demand_at(pos, false);
                    self.add_demand_at(pos, GenerationTarget::Full);
                }
            });
        }
        let mut full = std::mem::take(&mut self.stream.ready.full).into_vec();
        for Reverse(entry) in &mut full {
            let mut key = self.ready_key(entry.pos);
            key.seq = entry.key.seq;
            entry.key = key;
        }
        self.stream.ready.full = BinaryHeap::from(full);
        self.unload_outside(
            center,
            load_radius_blocks.saturating_add(2 * super::coords::GENERATION_PAGE_X as i32),
        );
    }

    fn ensure_io_worker(&mut self) {
        if self.stream.mode != BackendMode::Async || self.stream.io_worker.is_some() {
            return;
        }
        if let Some(store) = self.store.clone() {
            self.stream.io_worker = Some(IoWorker::new(store));
        }
    }

    fn submit_compute(&mut self, token: TaskToken, cached_step: Option<ColumnStep>) {
        let job = ComputeJob {
            token,
            terrain: self.terrain.clone(),
            database: self.database.as_ref().map(|db| db.reader()),
            baked: self.database.as_ref().and_then(|db| db.baked.clone()),
            cached_step,
        };
        if self.stream.mode == BackendMode::Manual {
            self.stream.manual_compute.push_back(job);
            return;
        }
        let tx = self.stream.compute_tx.clone();
        rayon::spawn(move || {
            let result = job.execute();
            let _ = tx.send(result);
        });
    }

    fn reserve_for(target: GenerationTarget) -> usize {
        match target {
            GenerationTarget::Full => RESERVE_FULL_BYTES,
            GenerationTarget::Surface(_) => RESERVE_SURFACE_BYTES,
        }
    }

    fn pop_valid_ready(&mut self, full: bool, deadline: Instant) -> Option<ReadyEntry> {
        while Instant::now() < deadline {
            let Reverse(entry) = if full {
                self.stream.ready.full.pop()?
            } else {
                self.stream.ready.surface.pop()?
            };
            let Some(demand) = self.stream.demands.get(&entry.pos) else {
                continue;
            };
            if demand.demand_id != entry.demand_id {
                continue;
            }
            if self.chunk_satisfies(entry.pos, demand.target) {
                continue;
            }
            if self.stream.active.contains_key(&entry.pos)
                || self.stream.committing.contains_key(&entry.pos)
            {
                continue;
            }
            return Some(entry);
        }
        None
    }

    fn requeue_if_needed(&mut self, pos: ChunkPos) {
        let Some(demand) = self.stream.demands.get(&pos).copied() else {
            return;
        };
        if self.chunk_satisfies(pos, demand.target)
            || self.stream.active.contains_key(&pos)
            || self.stream.center.is_none()
        {
            return;
        }
        self.push_ready(pos, demand.target, demand.demand_id);
    }

    fn dispatch_tasks(
        &mut self,
        budget_full: usize,
        budget_surface: usize,
        deadline: Instant,
    ) -> (usize, usize) {
        let mut made_full = 0usize;
        let mut made_surface = 0usize;
        let mut full_blocked = false;
        let limits = self.stream.limits;
        loop {
            if Instant::now() >= deadline {
                break;
            }
            let full =
                !full_blocked && made_full < budget_full && !self.stream.ready.full.is_empty();
            if !full && made_surface >= budget_surface {
                break;
            }
            let Some(entry) = self.pop_valid_ready(full, deadline) else {
                if full {
                    continue;
                }
                break;
            };
            let pos = entry.pos;
            let Some(demand) = self.stream.demands.get(&pos).copied() else {
                continue;
            };
            let target = demand.target;
            let reserve = Self::reserve_for(target);
            if self.stream.reserved_bytes.saturating_add(reserve) > limits.max_reserved_bytes {
                self.stream.deferred_backpressure += 1;
                self.stream.ready.push(target, entry);
                // 剩余字节可能仍能容纳较小的地表任务。
                if full {
                    full_blocked = true;
                    continue;
                }
                break;
            }
            let needs_io = self.store.is_some();
            if self.active_task_count() >= limits.max_in_flight
                || (needs_io && self.stream.io_in_flight >= limits.max_io_in_flight)
            {
                self.stream.deferred_backpressure += 1;
                self.stream.ready.push(target, entry);
                break;
            }
            self.stream.next_task_id = self.stream.next_task_id.wrapping_add(1);
            let token = TaskToken {
                world_generation: self.stream.world_generation,
                task_id: self.stream.next_task_id,
                pos,
                target,
            };
            let needs_refine_notice = (self.database.is_some() && self.chunks.contains_key(&pos))
                || matches!(
                    self.chunks.get(&pos),
                    Some(ChunkSlot::Surface(surface)) if !surface_satisfies(surface, target)
                );
            let cached_step = match self.chunks.get(&pos) {
                Some(ChunkSlot::Surface(surface)) => Some(surface.step()),
                _ => None,
            };
            if needs_io {
                let request = IoRequest::Load { token };
                if self.stream.mode == BackendMode::Manual {
                    self.stream.manual_io.push_back(request);
                    self.stream.io_in_flight += 1;
                } else {
                    self.ensure_io_worker();
                    let Some(worker) = self.stream.io_worker.as_ref() else {
                        self.stream.ready.push(target, entry);
                        break;
                    };
                    match worker.try_send(request) {
                        Ok(()) => self.stream.io_in_flight += 1,
                        Err(TrySendError::Full(_)) => {
                            self.stream.deferred_backpressure += 1;
                            self.stream.ready.push(target, entry);
                            break;
                        }
                        Err(TrySendError::Disconnected(_)) => {
                            self.stream.ready.push(target, entry);
                            break;
                        }
                    }
                }
                self.stream.active.insert(
                    pos,
                    ActiveTask {
                        token,
                        stage: TaskStage::Loading,
                        reserved_bytes: reserve,
                        needs_refine_notice,
                        cached_step,
                        submitted: Instant::now(),
                    },
                );
            } else {
                self.stream.active.insert(
                    pos,
                    ActiveTask {
                        token,
                        stage: TaskStage::Computing,
                        reserved_bytes: reserve,
                        needs_refine_notice,
                        cached_step,
                        submitted: Instant::now(),
                    },
                );
                self.submit_compute(token, cached_step);
            }
            self.stream.reserved_bytes += reserve;
            self.stream.max_reserved_bytes_seen = self
                .stream
                .max_reserved_bytes_seen
                .max(self.stream.reserved_bytes);
            match target {
                GenerationTarget::Full => made_full += 1,
                GenerationTarget::Surface(_) => made_surface += 1,
            }
        }
        (made_full, made_surface)
    }

    fn next_io_outcome(&mut self) -> Option<IoOutcome> {
        if self.stream.mode == BackendMode::Manual {
            self.stream.manual_io_results.pop_front()
        } else {
            self.stream.io_worker.as_ref()?.try_recv()
        }
    }

    fn next_compute_result(&mut self) -> Option<ComputeResult> {
        if self.stream.mode == BackendMode::Manual {
            self.stream
                .manual_compute_results
                .pop_front()
                .or_else(|| self.stream.compute_rx.lock().ok()?.try_recv().ok())
        } else {
            self.stream.compute_rx.lock().ok()?.try_recv().ok()
        }
    }

    fn drain_completions(&mut self, refined: &mut Vec<ChunkPos>, limit: usize) {
        if let Some(writer) = &self.stream.writer {
            match writer.poll_error() {
                Ok(Some(error)) => self.autosave_error = Some(error),
                Err(error) => self.storage_error = Some(error),
                Ok(None) => {}
            }
        }
        let mut fresh = Vec::new();
        let mut processed = 0usize;
        while processed < limit {
            if let Some(outcome) = self.next_io_outcome() {
                self.handle_io_outcome(outcome, refined);
                processed += 1;
                continue;
            }
            if let Some(result) = self.next_compute_result() {
                if result.generated && self.current_compute(result.token) {
                    fresh.push(result);
                } else {
                    self.handle_compute_result(result, refined);
                }
                processed += 1;
                continue;
            }
            break;
        }
        if !fresh.is_empty() {
            for result in &fresh {
                self.stream
                    .committing
                    .insert(result.token.pos, result.token);
            }
            let writer = self.stream.writer.as_ref().expect("命名世界已启动写入线程");
            if let Err(failed) = writer.submit(fresh) {
                for mut result in failed {
                    result.slot = Err("世界写入线程已关闭".into());
                    self.handle_compute_result(result, refined);
                }
            }
        }
    }

    fn handle_io_outcome(&mut self, outcome: IoOutcome, refined: &mut Vec<ChunkPos>) {
        self.stream.io_in_flight = self.stream.io_in_flight.saturating_sub(1);
        match outcome {
            IoOutcome::Load { token, result } => {
                let valid = token.world_generation == self.stream.world_generation
                    && self.stream.active.get(&token.pos).is_some_and(|active| {
                        active.token == token && active.stage == TaskStage::Loading
                    });
                if !valid {
                    self.discard_stale_result(token);
                    return;
                }
                let mut cached_step = self
                    .stream
                    .active
                    .get(&token.pos)
                    .and_then(|active| active.cached_step);
                match result {
                    Ok(Some(surface)) => {
                        if surface_satisfies(&surface, token.target) {
                            self.stream.cache_hits += 1;
                            if let Some(slot) =
                                slot_for(surface, token.target, &self.terrain, token.pos)
                            {
                                self.finish_task(token, slot, refined);
                                return;
                            }
                        } else {
                            self.stream.cache_misses += 1;
                            cached_step = Some(surface.step());
                        }
                    }
                    Ok(None) => {
                        self.stream.cache_misses += 1;
                    }
                    Err(err) => {
                        self.stream.cache_misses += 1;
                        self.stream.io_errors += 1;
                        log::warn!("读取地形缓存失败，改为重新生成: {err}");
                    }
                }
                if let Some(active) = self.stream.active.get_mut(&token.pos) {
                    active.stage = TaskStage::Computing;
                    active.cached_step = cached_step;
                }
                self.submit_compute(token, cached_step);
            }
            IoOutcome::Save { pos, result } => {
                if let Err(err) = result {
                    self.stream.io_errors += 1;
                    log::warn!("写入地形缓存失败: {pos:?}: {err}");
                }
            }
        }
    }

    fn finish_task(&mut self, token: TaskToken, slot: ChunkSlot, refined: &mut Vec<ChunkPos>) {
        let Some(active) = self.stream.active.remove(&token.pos) else {
            self.stream.dropped_stale += 1;
            return;
        };
        if active.token != token {
            self.stream.dropped_stale += 1;
            self.stream.active.insert(token.pos, active);
            return;
        }
        self.stream.reserved_bytes = self
            .stream
            .reserved_bytes
            .saturating_sub(active.reserved_bytes);
        let demand_target = self
            .stream
            .demands
            .get(&token.pos)
            .map(|demand| demand.target);
        let was_satisfied =
            demand_target.is_some_and(|target| self.chunk_satisfies(token.pos, target));
        self.install_slot(token.pos, slot);
        if demand_target == Some(GenerationTarget::Full) && self.database.is_some() {
            self.recheck_boundaries(token.pos);
        }
        let now_satisfied =
            demand_target.is_some_and(|target| self.chunk_satisfies(token.pos, target));
        if !was_satisfied && now_satisfied {
            self.stream.pending = self.stream.pending.saturating_sub(1);
            if self.stream.pending == 0 {
                self.stream.oldest_pending_at = None;
            }
        }
        if active.needs_refine_notice {
            refined.push(token.pos);
        }
    }

    fn current_compute(&self, token: TaskToken) -> bool {
        token.world_generation == self.stream.world_generation
            && self
                .stream
                .active
                .get(&token.pos)
                .is_some_and(|active| active.token == token && active.stage == TaskStage::Computing)
    }

    fn handle_compute_result(&mut self, result: ComputeResult, refined: &mut Vec<ChunkPos>) {
        let token = result.token;
        let current = self.current_compute(token);
        let committed = self.stream.committing.get(&token.pos) == Some(&token);
        if committed {
            self.stream.committing.remove(&token.pos);
            if !current {
                // The accepted write may have completed after departure. An old algorithmic
                // surface must not satisfy the replacement demand, even at the same step.
                self.remove_slot(token.pos);
                match &result.slot {
                    Ok(_) => self.tiles.invalidate_chunk(token.pos),
                    Err(error) => {
                        self.stream.io_errors += 1;
                        self.storage_error =
                            Some(format!("区块 {:?} 读写失败: {error}", token.pos));
                    }
                }
            } else if result.slot.is_ok() {
                self.database.as_ref().unwrap().mark_changed(token.pos);
            }
        }
        if !current {
            self.discard_stale_result(token);
            return;
        }
        let slot = match result.slot {
            Ok(slot) => slot,
            Err(error) => {
                self.remove_demand_at(token.pos, false);
                self.discard_stale_result(token);
                self.stream.io_errors += 1;
                self.storage_error = Some(format!("区块 {:?} 读写失败: {error}", token.pos));
                return;
            }
        };
        // New full chunks arrive via the writer. Stored chunks finish directly on read.
        if self.database.is_some() && token.target == GenerationTarget::Full {
            if committed {
                self.stream.cache_misses += 1;
            } else {
                self.stream.cache_hits += 1;
            }
        }
        let cached_step = result.cached_step;
        let surface_for_save = self.store.as_ref().and_then(|_| {
            let surface = slot.surface();
            let keep = cached_step.map_or(true, |step| surface.step() as u8 <= step as u8);
            keep.then(|| surface.clone())
        });
        let pos = token.pos;
        self.finish_task(token, slot, refined);
        if let Some(surface) = surface_for_save {
            self.enqueue_save(pos, surface);
        }
    }

    fn enqueue_save(&mut self, pos: ChunkPos, surface: SurfaceChunk) {
        if self.store.is_none() {
            return;
        }
        let request = IoRequest::Save { pos, surface };
        if self.stream.mode == BackendMode::Manual {
            self.stream.manual_io.push_back(request);
            self.stream.io_in_flight += 1;
            return;
        }
        self.ensure_io_worker();
        let Some(worker) = self.stream.io_worker.as_ref() else {
            self.stream.cache_saves_dropped += 1;
            return;
        };
        match worker.try_send(request) {
            Ok(()) => self.stream.io_in_flight += 1,
            Err(TrySendError::Full(_)) | Err(TrySendError::Disconnected(_)) => {
                self.stream.cache_saves_dropped += 1;
            }
        }
    }

    pub(super) fn remove_slot(&mut self, pos: ChunkPos) {
        if self.discard_slot(pos) {
            self.prune_model_controls();
        }
    }

    fn discard_slot(&mut self, pos: ChunkPos) -> bool {
        if let Some(old) = self.chunks.remove(&pos) {
            if let ChunkSlot::Full(chunk) = &old {
                self.simulation.detach(&mut self.controls, chunk);
            }
            self.memory_bytes = self.memory_bytes.saturating_sub(old.byte_size());
            match old.kind() {
                ChunkKind::Full => self.full_count = self.full_count.saturating_sub(1),
                ChunkKind::Surface => self.surface_count = self.surface_count.saturating_sub(1),
            }
            return old.kind() == ChunkKind::Full;
        }
        false
    }

    pub(super) fn install_slot(&mut self, pos: ChunkPos, slot: ChunkSlot) {
        let replaced_full = self.discard_slot(pos);
        self.insert_slot(pos, slot);
        if replaced_full {
            self.prune_model_controls();
        }
    }

    /// 游戏与离屏 capture 共用的每帧推进：更新需求、收取有限结果、按预算派发。
    pub fn advance_stream(
        &mut self,
        center: ChunkPos,
        detail_radius_blocks: i32,
        load_radius_blocks: i32,
        budget_full: usize,
        budget_surface: usize,
        deadline: Instant,
    ) -> Vec<ChunkPos> {
        let demand = crate::runtime_log::DEMAND.start();
        self.update_demand_set(center, detail_radius_blocks, load_radius_blocks);
        drop(demand);
        let mut refined = std::mem::take(&mut self.edited);
        let apply_limit = self.stream.limits.max_apply_per_frame;
        self.drain_completions(&mut refined, apply_limit);
        let _ = self.dispatch_tasks(budget_full, budget_surface, deadline);
        refined
    }

    /// 出生点附近全精度生成进度；半径包含三圈邻居安全边距，口径与 `target_for` 一致。
    pub fn full_region_progress(
        &self,
        center: ChunkPos,
        detail_radius_blocks: i32,
    ) -> (usize, usize) {
        let page = super::coords::GENERATION_PAGE_X as i64;
        let radius_blocks = detail_radius_blocks.saturating_add(FULL_MARGIN_BLOCKS);
        let limit_sq = i64::from(radius_blocks) * i64::from(radius_blocks);
        let rings = ceil_div(radius_blocks, page as i32);
        let (mut ready, mut total) = (0usize, 0usize);
        for dz in -rings..=rings {
            for dx in -rings..=rings {
                let d2_pages = i64::from(dx) * i64::from(dx) + i64::from(dz) * i64::from(dz);
                if d2_pages * page * page > limit_sq {
                    continue;
                }
                total += 1;
                let pos = ChunkPos::new(center.x + dx, center.z + dz);
                if matches!(self.chunks.get(&pos), Some(ChunkSlot::Full(_))) {
                    ready += 1;
                }
            }
        }
        (ready, total)
    }

    /// 同步流式入口：兼容测试/工具，按预算分波派发并在调用方期限内等待完成。
    pub fn stream(
        &mut self,
        center: ChunkPos,
        detail_radius_blocks: i32,
        load_radius_blocks: i32,
        budget_full: usize,
        budget_surface: usize,
        deadline: Instant,
    ) -> Vec<ChunkPos> {
        self.update_demand_set(center, detail_radius_blocks, load_radius_blocks);
        let mut refined = std::mem::take(&mut self.edited);
        if self.stream.mode == BackendMode::Manual {
            self.drain_completions(&mut refined, usize::MAX);
            let _ = self.dispatch_tasks(budget_full, budget_surface, deadline);
            return refined;
        }
        let mut used_full = 0usize;
        let mut used_surface = 0usize;
        loop {
            self.drain_completions(&mut refined, usize::MAX);
            let remaining_full = budget_full.saturating_sub(used_full);
            let remaining_surface = budget_surface.saturating_sub(used_surface);
            let (made_full, made_surface) =
                self.dispatch_tasks(remaining_full, remaining_surface, deadline);
            used_full += made_full;
            used_surface += made_surface;
            if self.active_task_count() == 0 {
                if made_full == 0 && made_surface == 0 {
                    break;
                }
                continue;
            }
            if Instant::now() >= deadline {
                break;
            }
            if made_full == 0
                && made_surface == 0
                && used_full >= budget_full
                && used_surface >= budget_surface
            {
                break;
            }
            thread::sleep(Duration::from_micros(50));
        }
        while self.active_task_count() != 0 && Instant::now() < deadline {
            self.drain_completions(&mut refined, usize::MAX);
            if self.active_task_count() == 0 {
                break;
            }
            thread::sleep(Duration::from_micros(50));
        }
        self.drain_completions(&mut refined, usize::MAX);
        refined
    }

    /// 返回游标之后的页。渲染器落后超过历史窗口时需重新检查整个视野。
    pub(crate) fn published_since(
        &self,
        cursor: &mut u64,
    ) -> Option<impl Iterator<Item = ChunkPos> + '_> {
        let count = self.stream.publication_count.wrapping_sub(*cursor);
        *cursor = self.stream.publication_count;
        let start = self
            .stream
            .published
            .len()
            .checked_sub(usize::try_from(count).ok()?)?;
        Some(self.stream.published.range(start..).copied())
    }

    pub(super) fn insert_slot(&mut self, pos: ChunkPos, slot: ChunkSlot) {
        self.memory_bytes += slot.byte_size();
        match slot.kind() {
            ChunkKind::Full => self.full_count += 1,
            ChunkKind::Surface => self.surface_count += 1,
        }
        if let (Some(db), ChunkSlot::Full(chunk)) = (&self.database, &slot) {
            db.share(pos, chunk);
            self.simulation.attach(&mut self.controls, chunk);
        }
        self.chunks.insert(pos, slot);
        if self.stream.published.len() == 1024 {
            self.stream.published.pop_front();
        }
        self.stream.published.push_back(pos);
        self.stream.publication_count = self.stream.publication_count.wrapping_add(1);
    }

    /// 同步批处理入口：bake 和需要确定顺序的工具仍一次生成一批。
    pub(super) fn generate_batch(
        &mut self,
        batch: impl IntoIterator<Item = (ChunkPos, GenerationTarget)>,
        refined: &mut Vec<ChunkPos>,
    ) {
        struct Job {
            pos: ChunkPos,
            target: GenerationTarget,
            cached_step: Option<ColumnStep>,
        }

        let mut jobs = Vec::new();
        let mut ready = Vec::new();
        for (pos, target) in batch {
            let mut cached_step = None;
            if let Some(slot) = self.chunks.remove(&pos) {
                match slot {
                    ChunkSlot::Surface(surface) => {
                        self.surface_count -= 1;
                        self.memory_bytes = self.memory_bytes.saturating_sub(surface.byte_size());
                        cached_step = Some(surface.step());
                        if let Some(slot) = slot_for(*surface, target, &self.terrain, pos) {
                            ready.push((pos, slot));
                            continue;
                        }
                        refined.push(pos);
                    }
                    ChunkSlot::Full(_) => unreachable!("full chunk is already loaded"),
                }
            }
            jobs.push(Job {
                pos,
                target,
                cached_step,
            });
        }

        #[derive(Clone, Copy)]
        enum CacheOutcome {
            NotUsed,
            Hit,
            Miss,
        }

        let terrain = self.terrain.clone();
        let store = self.store.clone();
        let generated: Vec<_> = jobs
            .into_par_iter()
            .map(|job| {
                let mut cached_step = job.cached_step;
                let mut cache_outcome = CacheOutcome::NotUsed;
                if let Some(store) = &store {
                    cache_outcome = CacheOutcome::Miss;
                    match store.load(job.pos) {
                        Ok(Some(surface)) => {
                            let step = surface.step();
                            if let Some(slot) = slot_for(surface, job.target, &terrain, job.pos) {
                                return (job.pos, slot, cached_step, true, CacheOutcome::Hit);
                            }
                            cached_step = Some(step);
                        }
                        Ok(None) => {}
                        Err(err) => log::warn!("读取地形缓存失败，改为重新生成: {err}"),
                    }
                }
                let slot = match job.target {
                    GenerationTarget::Full => {
                        ChunkSlot::Full(Box::new(terrain.generate_chunk(job.pos)))
                    }
                    GenerationTarget::Surface(step) => {
                        ChunkSlot::Surface(Box::new(terrain.surface_page(job.pos, step)))
                    }
                };
                (job.pos, slot, cached_step, false, cache_outcome)
            })
            .collect();
        for (pos, slot, cached_step, from_cache, cache_outcome) in generated {
            match cache_outcome {
                CacheOutcome::Hit => self.stream.cache_hits += 1,
                CacheOutcome::Miss => self.stream.cache_misses += 1,
                CacheOutcome::NotUsed => {}
            }
            if from_cache {
                self.insert_slot(pos, slot);
                continue;
            }
            if let Some(store) = &self.store {
                let surface = match &slot {
                    ChunkSlot::Full(chunk) => chunk.surface(),
                    ChunkSlot::Surface(surface) => surface,
                };
                let keep = cached_step.map_or(true, |step| surface.step() as u8 <= step as u8);
                if keep && let Err(err) = store.save(pos, surface) {
                    log::warn!("写入地形缓存失败: {err}");
                }
            }
            self.insert_slot(pos, slot);
        }
        for (pos, slot) in ready {
            self.insert_slot(pos, slot);
        }
    }

    /// 按同心环生成 bake 的完整任务列表（不改变流式状态）。
    pub(super) fn queue_entries(
        &self,
        center: ChunkPos,
        detail_radius_blocks: i32,
        load_radius_blocks: i32,
    ) -> Vec<(ChunkPos, GenerationTarget)> {
        let page = super::coords::GENERATION_PAGE_X as i64;
        let outer_blocks = load_radius_blocks.saturating_add(page as i32);
        let outer2 = i64::from(outer_blocks) * i64::from(outer_blocks);
        let layout = LodLayout::from_block_radii(detail_radius_blocks, load_radius_blocks);
        let outer_rings = ceil_div(outer_blocks, page as i32);
        let mut queue = Vec::new();
        for ring in 0..=outer_rings {
            for dz in -ring..=ring {
                let stride = if dz.abs() == ring { 1 } else { 2 * ring };
                for dx in (-ring..=ring).step_by(stride as usize) {
                    let d2_pages = i64::from(dx) * i64::from(dx) + i64::from(dz) * i64::from(dz);
                    let d2_blocks = d2_pages.checked_mul(page * page).expect("加载半径平方溢出");
                    if d2_blocks > outer2 {
                        continue;
                    }
                    let pos = ChunkPos::new(center.x + dx, center.z + dz);
                    let target = Self::target_for(
                        pos,
                        center,
                        detail_radius_blocks,
                        &layout,
                        self.terrain.is_flat(),
                    );
                    queue.push((pos, target));
                }
            }
        }
        queue
    }

    /// 卸载超出半径的区块（圆形，半径比加载半径大一些，避免来回抖动）。
    pub fn unload_outside(&mut self, center: ChunkPos, radius_blocks: i32) {
        let page = super::coords::GENERATION_PAGE_X as i64;
        let r2 = i64::from(radius_blocks) * i64::from(radius_blocks);
        let mut removed_full = 0usize;
        let mut removed_surface = 0usize;
        self.chunks.retain(|pos, slot| {
            let dx = (pos.x - center.x) as i64;
            let dz = (pos.z - center.z) as i64;
            let d2_blocks = (dx * dx + dz * dz)
                .checked_mul(page * page)
                .expect("卸载半径平方溢出");
            let keep = self.pinned.contains(pos) || d2_blocks <= r2;
            if !keep {
                if let ChunkSlot::Full(chunk) = slot {
                    self.simulation.detach(&mut self.controls, chunk);
                }
                match slot.kind() {
                    ChunkKind::Full => removed_full += 1,
                    ChunkKind::Surface => removed_surface += 1,
                }
                self.memory_bytes = self.memory_bytes.saturating_sub(slot.byte_size());
            }
            keep
        });
        self.full_count -= removed_full;
        self.surface_count -= removed_surface;
        if removed_full > 0 {
            self.prune_model_controls();
        }
    }

    pub(super) fn use_manual_stream(&mut self) {
        self.stream.mode = BackendMode::Manual;
    }

    pub(super) fn take_manual_compute(&mut self) -> Option<ComputeJob> {
        self.stream.manual_compute.pop_front()
    }

    pub(super) fn take_manual_compute_results(&mut self) -> Option<ComputeResult> {
        self.stream.manual_compute_results.pop_front()
    }

    pub(super) fn deliver_manual_compute(&mut self, result: ComputeResult) {
        self.stream.manual_compute_results.push_back(result);
    }

    pub(super) fn execute_manual_compute(job: ComputeJob) -> ComputeResult {
        job.execute()
    }

    pub(super) fn take_manual_io(&mut self) -> Option<IoRequest> {
        self.stream.manual_io.pop_front()
    }

    pub(super) fn deliver_manual_io(&mut self, outcome: IoOutcome) {
        self.stream.manual_io_results.push_back(outcome);
    }

    pub(super) fn execute_manual_io(&self, request: IoRequest) -> IoOutcome {
        request.execute(
            self.store
                .as_deref()
                .expect("手动 I/O 测试需要带缓存的世界"),
        )
    }

    pub(super) fn manual_io_request_count(&self) -> usize {
        self.stream.manual_io.len()
    }

    pub(super) fn manual_compute_job_count(&self) -> usize {
        self.stream.manual_compute.len()
    }

    pub(super) fn active_task_count(&self) -> usize {
        self.stream.active.len() + self.stream.retiring.len()
    }
}

#[cfg(test)]
mod tests;
