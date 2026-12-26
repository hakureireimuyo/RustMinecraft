//! 植被任务调度原型：把特征描述、区域摘要和近景实例拆成可取消、可限流的任务。
//!
//! 摘要任务只依赖生态源和区域键，近景实例还要等对应区块的精确页就绪。
//! 任务结果带世界代次和任务令牌，切换种子或页面失效率后晚到的旧结果只会被丢弃。

use std::cmp::{Ordering, Reverse};
use std::collections::{BinaryHeap, HashMap, HashSet, VecDeque};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use super::{
    FeatureDescriptor, PlantInstance, SurfaceKey, VegetationSource, VegetationSummary, WorldRect,
    WorldXZ,
};

pub const VEGETATION_SUMMARY_TILE: f32 = 512.0;
pub const VEGETATION_INSTANCE_TILE: f32 = 64.0;
const SUMMARY_FOOTPRINT: f32 = 8.0;
const STARVATION_FRAMES: u64 = 8;
const RESERVE_FEATURES: usize = 8 * 1024;
const RESERVE_SUMMARY: usize = 64 * 1024;
const RESERVE_INSTANCES: usize = 128 * 1024;

pub type SharedVegetationSource = Arc<dyn VegetationSource + Send + Sync>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct VegetationIdentity {
    /// 外部世界身份（种子、算法、高度等组合后的稳定标识）。
    pub world: u64,
    pub seed: u32,
    pub version: u16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SummaryKey {
    pub identity: VegetationIdentity,
    pub region_x: i32,
    pub region_z: i32,
    pub surface: SurfaceKey,
    pub footprint_bits: u32,
}

impl SummaryKey {
    pub fn new(
        identity: VegetationIdentity,
        region_x: i32,
        region_z: i32,
        surface: SurfaceKey,
        footprint: f32,
    ) -> Self {
        Self {
            identity,
            region_x,
            region_z,
            surface,
            footprint_bits: footprint.to_bits(),
        }
    }

    pub fn bounds(self) -> WorldRect {
        tile_bounds(self.region_x, self.region_z, VEGETATION_SUMMARY_TILE)
    }

    pub fn footprint(self) -> f32 {
        f32::from_bits(self.footprint_bits)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FeatureTileKey {
    pub identity: VegetationIdentity,
    pub region_x: i32,
    pub region_z: i32,
    pub surface: SurfaceKey,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct InstanceKey {
    pub identity: VegetationIdentity,
    pub tile_x: i32,
    pub tile_z: i32,
    pub surface: SurfaceKey,
}

impl InstanceKey {
    pub fn bounds(self) -> WorldRect {
        tile_bounds(self.tile_x, self.tile_z, VEGETATION_INSTANCE_TILE)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum TaskKey {
    Summary(SummaryKey),
    Features(FeatureTileKey),
    Instances(InstanceKey),
}

impl TaskKey {
    fn tier(self) -> u8 {
        match self {
            Self::Summary(_) => 0,
            Self::Features(_) => 1,
            Self::Instances(_) => 2,
        }
    }

    fn center(self) -> [f32; 2] {
        let (x, z, size) = match self {
            Self::Summary(key) => (key.region_x, key.region_z, VEGETATION_SUMMARY_TILE),
            Self::Features(key) => (key.region_x, key.region_z, VEGETATION_SUMMARY_TILE),
            Self::Instances(key) => (key.tile_x, key.tile_z, VEGETATION_INSTANCE_TILE),
        };
        [
            (x as f32 + 0.5) * size,
            (z as f32 + 0.5) * size,
        ]
    }

    fn instance_tile(self) -> Option<(i32, i32)> {
        match self {
            Self::Instances(key) => Some((key.tile_x, key.tile_z)),
            _ => None,
        }
    }

    fn reserve_bytes(self) -> usize {
        match self {
            Self::Summary(_) => RESERVE_SUMMARY,
            Self::Features(_) => RESERVE_FEATURES,
            Self::Instances(_) => RESERVE_INSTANCES,
        }
    }
}

fn tile_bounds(tile_x: i32, tile_z: i32, size: f32) -> WorldRect {
    let min_x = tile_x as f32 * size;
    let min_z = tile_z as f32 * size;
    WorldRect::new(min_x, min_z, min_x + size, min_z + size)
}

fn tile_range(center: WorldXZ, radius: f32, size: f32) -> (i32, i32, i32, i32) {
    let radius = radius.max(0.0);
    let min_x = ((center.x - radius) / size).floor() as i32;
    let max_x = ((center.x + radius) / size).floor() as i32;
    let min_z = ((center.z - radius) / size).floor() as i32;
    let max_z = ((center.z + radius) / size).floor() as i32;
    (min_x, max_x, min_z, max_z)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VegetationLimits {
    pub max_in_flight: usize,
    pub max_reserved_bytes: usize,
    pub max_apply_per_frame: usize,
    pub max_summary_per_frame: usize,
    pub max_features_per_frame: usize,
    pub max_instances_per_frame: usize,
}

impl Default for VegetationLimits {
    fn default() -> Self {
        Self {
            max_in_flight: 24,
            max_reserved_bytes: 4 * 1024 * 1024,
            max_apply_per_frame: 64,
            max_summary_per_frame: 2,
            max_features_per_frame: 2,
            max_instances_per_frame: 4,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BackendMode {
    Async,
    Manual,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct TaskToken {
    epoch: u64,
    task_id: u64,
}

#[derive(Clone, Copy, Debug)]
struct Demand {
    demand_id: u64,
    enqueued_frame: u64,
    promoted: bool,
}

struct Active {
    token: TaskToken,
    reserved_bytes: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct ReadyKey {
    tier: u8,
    dist_sq: u64,
    seq: u64,
    task: TaskKey,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ReadyEntry {
    key: ReadyKey,
    demand_id: u64,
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

enum TaskValue {
    Summary(VegetationSummary),
    Features(Vec<FeatureDescriptor>),
    Instances(Vec<PlantInstance>),
}

pub(super) struct VegetationJob {
    token: TaskToken,
    key: TaskKey,
    source: SharedVegetationSource,
}

pub(super) struct VegetationResult {
    token: TaskToken,
    key: TaskKey,
    value: TaskValue,
    reserved_bytes: usize,
}

impl VegetationJob {
    fn execute(self) -> VegetationResult {
        let value = match self.key {
            TaskKey::Summary(key) => TaskValue::Summary(self.source.summarize_area(
                key.surface,
                key.bounds(),
                key.footprint(),
            )),
            TaskKey::Features(key) => {
                TaskValue::Features(self.source.features_in(tile_bounds(
                    key.region_x,
                    key.region_z,
                    VEGETATION_SUMMARY_TILE,
                )))
            }
            TaskKey::Instances(key) => {
                TaskValue::Instances(self.source.instances_in(key.surface, key.bounds()))
            }
        };
        VegetationResult {
            token: self.token,
            reserved_bytes: self.key.reserve_bytes(),
            key: self.key,
            value,
        }
    }
}

// A new scheduler can have the same seed and publication counts as the last world.
fn next_draw_revision() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

pub struct VegetationScheduler {
    draw_revision: u64,
    source: SharedVegetationSource,
    identity: VegetationIdentity,
    limits: VegetationLimits,
    mode: BackendMode,
    epoch: u64,
    next_task_id: u64,
    next_demand_id: u64,
    next_seq: u64,
    frame: u64,
    center: Option<WorldXZ>,
    detail_radius: f32,
    summary_radius: f32,
    demands: HashMap<TaskKey, Demand>,
    ready: BinaryHeap<Reverse<ReadyEntry>>,
    pending: usize,
    active: HashMap<TaskKey, Active>,
    reserved_bytes: usize,
    max_reserved_bytes_seen: usize,
    dropped_stale: u64,
    deferred_backpressure: u64,
    published_summaries: HashMap<SummaryKey, VegetationSummary>,
    published_features: HashMap<FeatureTileKey, Vec<FeatureDescriptor>>,
    published_instances: HashMap<InstanceKey, Arc<[PlantInstance]>>,
    summary_publish_count: u64,
    feature_publish_count: u64,
    instance_publish_count: u64,
    exact_blocked: HashSet<(i32, i32)>,
    tx: Sender<VegetationResult>,
    rx: Mutex<Receiver<VegetationResult>>,
    manual_jobs: VecDeque<VegetationJob>,
    manual_results: VecDeque<VegetationResult>,
}

impl VegetationScheduler {
    pub fn new(source: SharedVegetationSource, identity: VegetationIdentity) -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            draw_revision: next_draw_revision(),
            source,
            identity,
            limits: VegetationLimits::default(),
            mode: BackendMode::Async,
            epoch: 0,
            next_task_id: 0,
            next_demand_id: 0,
            next_seq: 0,
            frame: 0,
            center: None,
            detail_radius: 0.0,
            summary_radius: 0.0,
            demands: HashMap::new(),
            ready: BinaryHeap::new(),
            pending: 0,
            active: HashMap::new(),
            reserved_bytes: 0,
            max_reserved_bytes_seen: 0,
            dropped_stale: 0,
            deferred_backpressure: 0,
            published_summaries: HashMap::new(),
            published_features: HashMap::new(),
            published_instances: HashMap::new(),
            summary_publish_count: 0,
            feature_publish_count: 0,
            instance_publish_count: 0,
            exact_blocked: HashSet::new(),
            tx,
            rx: Mutex::new(rx),
            manual_jobs: VecDeque::new(),
            manual_results: VecDeque::new(),
        }
    }

    pub(crate) fn draw_revision(&self) -> u64 {
        self.draw_revision
    }

    pub fn identity(&self) -> VegetationIdentity {
        self.identity
    }

    pub fn limits(&self) -> VegetationLimits {
        self.limits
    }

    pub fn set_limits(&mut self, limits: VegetationLimits) {
        self.limits = limits;
    }

    pub fn switch_source(&mut self, source: SharedVegetationSource, identity: VegetationIdentity) {
        self.draw_revision = next_draw_revision();
        self.source = source;
        self.identity = identity;
        self.epoch = self.epoch.wrapping_add(1);
        self.demands.clear();
        self.ready.clear();
        self.active.clear();
        self.pending = 0;
        self.reserved_bytes = 0;
        self.center = None;
        self.published_summaries.clear();
        self.published_features.clear();
        self.published_instances.clear();
        self.summary_publish_count = 0;
        self.feature_publish_count = 0;
        self.instance_publish_count = 0;
        self.manual_jobs.clear();
    }

    pub fn set_exact_page_ready(&mut self, tile_x: i32, tile_z: i32, ready: bool) {
        let tile = (tile_x, tile_z);
        if ready {
            if self.exact_blocked.remove(&tile) {
                let keys: Vec<(TaskKey, u64)> = self
                    .demands
                    .iter()
                    .filter(|(key, _)| key.instance_tile() == Some(tile) && !self.is_satisfied(**key))
                    .map(|(key, demand)| (*key, demand.demand_id))
                    .collect();
                for (key, demand_id) in keys {
                    self.push_ready(key, demand_id, key.tier());
                }
            }
            return;
        }
        if !self.exact_blocked.insert(tile) {
            return;
        }
        let canceled: Vec<TaskKey> = self
            .active
            .keys()
            .copied()
            .filter(|key| key.instance_tile() == Some(tile))
            .collect();
        for key in canceled {
            if let Some(active) = self.active.remove(&key) {
                self.reserved_bytes = self
                    .reserved_bytes
                    .saturating_sub(active.reserved_bytes);
            }
        }
        self.draw_revision = next_draw_revision();
        self.published_instances
            .retain(|key, _| (key.tile_x, key.tile_z) != tile);
    }

    fn is_satisfied(&self, key: TaskKey) -> bool {
        match key {
            TaskKey::Summary(key) => self.published_summaries.contains_key(&key),
            TaskKey::Features(key) => self.published_features.contains_key(&key),
            TaskKey::Instances(key) => self.published_instances.contains_key(&key),
        }
    }

    fn exact_ready(&self, key: TaskKey) -> bool {
        key.instance_tile()
            .map_or(true, |tile| !self.exact_blocked.contains(&tile))
    }

    fn push_ready(&mut self, task: TaskKey, demand_id: u64, tier: u8) {
        let center = self.center.unwrap_or(WorldXZ::new(0.0, 0.0));
        let [cx, cz] = task.center();
        let dx = f64::from(cx) - f64::from(center.x);
        let dz = f64::from(cz) - f64::from(center.z);
        let dist_sq = (dx * dx + dz * dz).sqrt() as u64;
        self.next_seq = self.next_seq.wrapping_add(1);
        self.ready.push(Reverse(ReadyEntry {
            key: ReadyKey {
                tier,
                dist_sq,
                seq: self.next_seq,
                task,
            },
            demand_id,
        }));
    }

    fn add_demand(&mut self, key: TaskKey) {
        if self.demands.contains_key(&key) {
            return;
        }
        self.next_demand_id = self.next_demand_id.wrapping_add(1);
        let demand = Demand {
            demand_id: self.next_demand_id,
            enqueued_frame: self.frame,
            promoted: false,
        };
        self.demands.insert(key, demand);
        if !self.is_satisfied(key) {
            self.pending += 1;
        }
    }

    fn remove_demand(&mut self, key: TaskKey) {
        if self.demands.remove(&key).is_none() {
            return;
        }
        if !self.is_satisfied(key) {
            self.pending = self.pending.saturating_sub(1);
        }
        if let Some(active) = self.active.remove(&key) {
            self.reserved_bytes = self
                .reserved_bytes
                .saturating_sub(active.reserved_bytes);
        }
    }

    pub fn set_view(&mut self, center: WorldXZ, detail_radius: f32, summary_radius: f32) {
        let surface = SurfaceKey::ground();
        let identity = self.identity;
        let (min_sx, max_sx, min_sz, max_sz) =
            tile_range(center, summary_radius, VEGETATION_SUMMARY_TILE);
        let (min_ix, max_ix, min_iz, max_iz) =
            tile_range(center, detail_radius, VEGETATION_INSTANCE_TILE);
        if self.pending == 0 && self.center.is_some_and(|old| {
            tile_range(old, self.detail_radius, VEGETATION_INSTANCE_TILE)
                == (min_ix, max_ix, min_iz, max_iz)
                && tile_range(old, self.summary_radius, VEGETATION_SUMMARY_TILE)
                    == (min_sx, max_sx, min_sz, max_sz)
        }) {
            self.center = Some(center);
            self.detail_radius = detail_radius;
            self.summary_radius = summary_radius;
            return;
        }
        let mut desired = HashSet::new();
        for region_z in min_sz..=max_sz {
            for region_x in min_sx..=max_sx {
                let summary = SummaryKey::new(
                    identity,
                    region_x,
                    region_z,
                    surface,
                    SUMMARY_FOOTPRINT,
                );
                let feature = FeatureTileKey {
                    identity,
                    region_x,
                    region_z,
                    surface,
                };
                desired.insert(TaskKey::Summary(summary));
                desired.insert(TaskKey::Features(feature));
            }
        }
        for tile_z in min_iz..=max_iz {
            for tile_x in min_ix..=max_ix {
                desired.insert(TaskKey::Instances(InstanceKey {
                    identity,
                    tile_x,
                    tile_z,
                    surface,
                }));
            }
        }

        let removed: Vec<TaskKey> = self
            .demands
            .keys()
            .copied()
            .filter(|key| !desired.contains(key))
            .collect();
        let removed_pages = removed.iter().any(|k| matches!(k, TaskKey::Instances(_)));
        for key in removed {
            self.remove_demand(key);
        }
        let added: Vec<TaskKey> = desired
            .iter()
            .copied()
            .filter(|key| !self.demands.contains_key(key))
            .collect();
        let added_pages = added.iter().any(|k| matches!(k, TaskKey::Instances(_)));
        for key in added {
            self.add_demand(key);
        }

        let before = (self.published_summaries.len(), self.published_instances.len());
        self.published_summaries
            .retain(|key, _| desired.contains(&TaskKey::Summary(*key)));
        self.published_features
            .retain(|key, _| desired.contains(&TaskKey::Features(*key)));
        self.published_instances
            .retain(|key, _| desired.contains(&TaskKey::Instances(*key)));

        if added_pages
            || removed_pages
            || before
                != (
                    self.published_summaries.len(),
                    self.published_instances.len(),
                )
        {
            self.draw_revision = next_draw_revision();
        }
        self.center = Some(center);
        self.detail_radius = detail_radius;
        self.summary_radius = summary_radius;
        self.rebuild_ready();
    }

    fn rebuild_ready(&mut self) {
        self.ready.clear();
        let entries: Vec<(TaskKey, u64, bool)> = self
            .demands
            .iter()
            .filter(|(key, _)| {
                !self.is_satisfied(**key)
                    && !self.active.contains_key(key)
                    && self.exact_ready(**key)
            })
            .map(|(key, demand)| (*key, demand.demand_id, demand.promoted))
            .collect();
        for (key, demand_id, promoted) in entries {
            let tier = if promoted { 0 } else { key.tier() };
            self.push_ready(key, demand_id, tier);
        }
    }

    fn promote_starved(&mut self) {
        let frame = self.frame;
        let promote: Vec<TaskKey> = self
            .demands
            .iter()
            .filter(|(key, demand)| {
                !demand.promoted
                    && key.tier() > 0
                    && !self.is_satisfied(**key)
                    && !self.active.contains_key(key)
                    && self.exact_ready(**key)
                    && frame.saturating_sub(demand.enqueued_frame) >= STARVATION_FRAMES
            })
            .map(|(key, _)| *key)
            .collect();
        for key in promote {
            let Some(demand) = self.demands.get_mut(&key) else {
                continue;
            };
            demand.promoted = true;
            let demand_id = demand.demand_id;
            self.push_ready(key, demand_id, 0);
        }
    }

    fn pop_valid_ready(&mut self) -> Option<ReadyEntry> {
        loop {
            let Reverse(entry) = self.ready.pop()?;
            let Some(demand) = self.demands.get(&entry.key.task) else {
                continue;
            };
            if demand.demand_id != entry.demand_id {
                continue;
            }
            if self.is_satisfied(entry.key.task)
                || self.active.contains_key(&entry.key.task)
                || !self.exact_ready(entry.key.task)
            {
                continue;
            }
            return Some(entry);
        }
    }

    fn next_result(&mut self) -> Option<VegetationResult> {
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
            let key = result.key;
            let valid = result.token.epoch == self.epoch
                && self
                    .active
                    .get(&key)
                    .is_some_and(|active| active.token == result.token);
            if !valid {
                self.dropped_stale += 1;
                continue;
            }
            let active = self.active.remove(&key).expect("已校验活动任务");
            self.reserved_bytes = self
                .reserved_bytes
                .saturating_sub(active.reserved_bytes);
            if !self.demands.contains_key(&key) {
                self.dropped_stale += 1;
                continue;
            }
            let was_satisfied = self.is_satisfied(key);
            match result.value {
                TaskValue::Summary(summary) => {
                    let TaskKey::Summary(summary_key) = key else {
                        continue;
                    };
                    self.published_summaries.insert(summary_key, summary);
                    self.summary_publish_count += 1;
                    self.draw_revision = next_draw_revision();
                }
                TaskValue::Features(features) => {
                    let TaskKey::Features(feature_key) = key else {
                        continue;
                    };
                    self.published_features.insert(feature_key, features);
                    self.feature_publish_count += 1;
                }
                TaskValue::Instances(instances) => {
                    let TaskKey::Instances(instance_key) = key else {
                        continue;
                    };
                    self.published_instances.insert(instance_key, instances.into());
                    self.instance_publish_count += 1;
                    self.draw_revision = next_draw_revision();
                }
            }
            if !was_satisfied {
                self.pending = self.pending.saturating_sub(1);
            }
        }
    }

    fn dispatch(&mut self, deadline: Instant) {
        let limits = self.limits;
        let mut counts = [0usize; 3];
        loop {
            if Instant::now() >= deadline {
                break;
            }
            let Some(entry) = self.pop_valid_ready() else {
                break;
            };
            let key = entry.key.task;
            let tier = key.tier() as usize;
            let budget = [
                limits.max_summary_per_frame,
                limits.max_features_per_frame,
                limits.max_instances_per_frame,
            ][tier];
            if counts[tier] >= budget {
                self.ready.push(Reverse(entry));
                break;
            }
            let reserve = key.reserve_bytes();
            if self.active.len() >= limits.max_in_flight
                || self.reserved_bytes.saturating_add(reserve) > limits.max_reserved_bytes
            {
                self.deferred_backpressure += 1;
                self.ready.push(Reverse(entry));
                break;
            }
            self.next_task_id = self.next_task_id.wrapping_add(1);
            let token = TaskToken {
                epoch: self.epoch,
                task_id: self.next_task_id,
            };
            self.active.insert(
                key,
                Active {
                    token,
                    reserved_bytes: reserve,
                },
            );
            self.reserved_bytes += reserve;
            self.max_reserved_bytes_seen =
                self.max_reserved_bytes_seen.max(self.reserved_bytes);
            counts[tier] += 1;
            let job = VegetationJob {
                token,
                key,
                source: self.source.clone(),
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
        self.frame = self.frame.wrapping_add(1);
        self.drain_results(self.limits.max_apply_per_frame);
        self.promote_starved();
        self.dispatch(deadline);
    }

    pub fn advance_view(
        &mut self,
        center: WorldXZ,
        detail_radius: f32,
        summary_radius: f32,
        deadline: Instant,
    ) {
        let eye = crate::lod::section_eye(glam::Vec3::new(center.x, 0., center.z));
        self.set_view(WorldXZ::new(eye.x, eye.z), detail_radius, summary_radius);
        self.advance(deadline);
    }

    pub fn use_manual(&mut self) {
        self.mode = BackendMode::Manual;
    }

    pub(super) fn take_manual_job(&mut self) -> Option<VegetationJob> {
        self.manual_jobs.pop_front()
    }

    pub(super) fn execute_manual_job(job: VegetationJob) -> VegetationResult {
        job.execute()
    }

    pub(super) fn deliver_manual_result(&mut self, result: VegetationResult) {
        self.manual_results.push_back(result);
    }

    pub fn summary(&self, key: SummaryKey) -> Option<&VegetationSummary> {
        self.published_summaries.get(&key)
    }

    pub fn features(&self, key: FeatureTileKey) -> Option<&[FeatureDescriptor]> {
        self.published_features.get(&key).map(Vec::as_slice)
    }

    pub fn instances(&self, key: InstanceKey) -> Option<&[PlantInstance]> {
        self.published_instances.get(&key).map(AsRef::as_ref)
    }

    pub fn summaries(&self) -> impl Iterator<Item = (&SummaryKey, &VegetationSummary)> {
        self.published_summaries.iter()
    }

    // Known voxels can be drawn before any procedural fallback has finished.
    pub(crate) fn instance_pages(
        &self,
    ) -> impl Iterator<Item = (&InstanceKey, Option<&Arc<[PlantInstance]>>)> {
        self.demands.keys().filter_map(|task| match task {
            TaskKey::Instances(key) => Some((key, self.published_instances.get(key))),
            _ => None,
        })
    }

    pub fn published_instances(&self) -> impl Iterator<Item = (&InstanceKey, &[PlantInstance])> {
        self.published_instances
            .iter()
            .map(|(key, value)| (key, value.as_ref()))
    }

    pub fn pending_count(&self) -> usize {
        self.pending
    }

    pub fn active_count(&self) -> usize {
        self.active.len()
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

    pub fn summary_publish_count(&self) -> u64 {
        self.summary_publish_count
    }

    pub fn instance_publish_count(&self) -> u64 {
        self.instance_publish_count
    }

    #[cfg(test)]
    pub(super) fn ready_len(&self) -> usize {
        self.ready.len()
    }
}

#[cfg(test)]
mod tests;
