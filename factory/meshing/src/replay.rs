//! 单聚簇、确定性按帧派发。每个策略重放同一批输入，帧号仅表示任务预算。
use crate::{
    arena::{Arena, Resident, observed, usage},
    check::{compare, reference},
    measure::{Built, PAGE_COUNT, Packet, Work, micros},
    scene::{Cell, HEIGHT, Scene},
};
use content::block::{self, BlockId};
use mesh::{
    cluster::ClusterPos,
    layout::{Kind, Layout, Plan},
    pool::SHARED_RETIRE_DELAY_FRAMES,
    update::affected,
};
use std::fmt::Write;

mod faults;
const CLUSTER: ClusterPos = ClusterPos { x: 0, z: 0 };
const BUDGET: usize = 4;
const LAST_EDIT: u64 = 19;
const FULL_FRAMES: u64 = PAGE_COUNT.div_ceil(BUDGET) as u64;
// 最后一批最多涉及 16 页，允许补全一次全簇整理并等到旧范围全部回收。
const END: u64 = LAST_EDIT + 2 * FULL_FRAMES - 1 + SHARED_RETIRE_DELAY_FRAMES;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Policy {
    Cluster,
    Local,
    Idle,
    Ranges,
}

impl Policy {
    fn name(self) -> &'static str {
        match self {
            Self::Cluster => "cluster",
            Self::Local => "local",
            Self::Idle => "idle",
            Self::Ranges => "ranges",
        }
    }

    fn next(self, layout: &Layout<Resident>, can_merge: bool) -> Option<Plan> {
        if self == Self::Cluster {
            return layout.plan(Kind::Rebuild);
        }
        if !layout.dirty().is_empty() {
            return layout.plan(Kind::Patch);
        }
        match self {
            Self::Idle => layout.plan(Kind::Compact),
            Self::Ranges if can_merge => layout.plan(Kind::Compact),
            _ => None,
        }
    }
}

struct Job {
    plan: Plan,
    built: Vec<Built>,
}

impl Job {
    fn new(plan: Plan) -> Self {
        Self {
            plan,
            built: Vec::new(),
        }
    }

    fn advance(&mut self, scene: &Scene, work: &mut Work) -> bool {
        let partial = self.plan.kind() == Kind::Patch;
        let count = if partial {
            self.plan.bands().len()
        } else {
            PAGE_COUNT
        };
        let start = self.built.len();
        for i in start..count.min(start + BUDGET) {
            let band = self.plan.bands().get(i).copied();
            let page = band.map_or_else(|| CLUSTER.chunk_at(i), |b| b.page());
            self.built.push(work.build(scene, page, band));
        }
        self.built.len() == count
    }

    fn finish(self, work: &mut Work) -> (Plan, Vec<Packet>) {
        let packets = if self.plan.kind() == Kind::Patch {
            self.built
                .into_iter()
                .map(|page| work.pack(vec![page]))
                .collect()
        } else {
            vec![work.pack(self.built)]
        };
        (self.plan, packets)
    }
}

fn event(frame: u64, y: i32) -> (&'static str, Vec<Cell>, BlockId) {
    let row = || (20..28).map(|x| [x, y, 24]).collect();
    let column = || (0..8).map(|i| [24, y + 2 + i * 16, 24]);
    let glass = || vec![[8, y, 8], [40, y, 40], [56, y, 56]];
    let grid = || {
        (0..4)
            .flat_map(|x| (0..4).map(move |z| [8 + 16 * x, y + 1, 8 + 16 * z]))
            .collect()
    };
    match frame {
        1 => ("row", row(), block::STONE),
        2 => ("remove_row", row(), block::AIR),
        3 => ("column", column().collect(), block::STONE),
        4 => ("remove_middle", vec![column().nth(3).unwrap()], block::AIR),
        5 => ("glass", glass(), block::GLASS),
        6 => ("water", vec![[31, y, 26]], block::WATER),
        8 => ("interrupt", vec![[31, y, 26]], block::AIR),
        13 => (
            "remove_column",
            column()
                .enumerate()
                .filter_map(|(i, cell)| (i != 3).then_some(cell))
                .collect(),
            block::AIR,
        ),
        14 => ("remove_glass", glass(), block::AIR),
        15 => ("grid", grid(), block::STONE),
        LAST_EDIT => ("clear_grid", grid(), block::AIR),
        _ => ("idle", Vec::new(), block::AIR),
    }
}

fn full(scene: &Scene) -> crate::check::Surface {
    reference(scene, (0..PAGE_COUNT).map(|i| CLUSTER.chunk_at(i)))
}

fn initial(scene: &Scene, arena: &mut Arena) -> Layout<Resident> {
    let base = Work::default().cluster(scene, CLUSTER);
    Layout::new(
        CLUSTER,
        arena.reserve(base).expect("固定场景的基线超出页容量"),
    )
}

fn trace(
    name: &str,
    base: &Scene,
    fixed_y: Option<i32>,
    policy: Policy,
    csv: &mut String,
) -> Result<(), String> {
    let mut scene = base.clone();
    let mut arena = Arena::new();
    let mut layout = initial(&scene, &mut arena);
    let mut visible = full(&scene);
    let original = visible.clone();
    let mut job: Option<Job> = None;
    let mut pending_since = None;
    let mut compactions = 0;
    let mut interrupted = 0;
    let mut can_merge = false;
    for frame in 0..=END {
        arena.reclaim(frame);
        let (event, mut cells, id) = event(frame, fixed_y.unwrap_or(0));
        if fixed_y.is_none() {
            // 以编辑前的最高表面为基准，保证拆除仍落在原来的格子。
            for [x, y, z] in &mut cells {
                *y += base.surface_y(*x, *z);
            }
        }
        let label = format!("{name} {} 第 {frame} 帧 {event}", policy.name());
        if !cells.is_empty() {
            scene.edit(&cells, id);
            layout.invalidate(affected(cells.iter().copied(), HEIGHT));
            pending_since.get_or_insert(frame);
        }
        let mut discarded = 0;
        if job.as_ref().is_some_and(|job| !layout.current(&job.plan)) {
            let old = job.take().unwrap();
            discarded = old.built.len();
            interrupted += usize::from(old.plan.kind() == Kind::Compact);
        }
        if job.is_none() {
            job = policy.next(&layout, can_merge).map(Job::new);
        }
        let kind = job.as_ref().map(|job| job.plan.kind());
        let dirty = layout.dirty().len();
        let mut work = Work::default();
        let mut published = false;
        let mut delay = 0;
        let previous = (arena.writes, arena.bytes);
        if job
            .as_mut()
            .is_some_and(|job| job.advance(&scene, &mut work))
        {
            let (plan, packets) = job.take().unwrap().finish(&mut work);
            let old = layout.published();
            if !arena.submit(&mut layout, &plan, packets, frame) {
                return Err(format!("{label} 提交失败"));
            }
            published = true;
            if plan.kind() == Kind::Compact {
                if old != layout.published() {
                    return Err(format!("{label} 整理改变内容版本"));
                }
                compactions += 1;
            } else {
                delay = frame - pending_since.take().unwrap();
                visible = full(&scene);
            }
        }
        // 即使本帧只完成了部分任务，旧版本也必须完整可绘制。整理前后使用同一参照。
        compare(&observed(&layout), &visible, &label)?;
        let stats = usage(&layout);
        can_merge = stats.ranges > stats.passes;
        let live = stats.live;
        let retired = arena.retired();
        if live + retired != arena.used() || work.tasks > BUDGET {
            return Err(format!("{label} 范围记账或任务预算错误"));
        }
        let v = arena.vertices.stats();
        let i = arena.indices.stats();
        let phase = match kind {
            None => "none",
            Some(Kind::Patch) => "patch",
            Some(Kind::Rebuild) => "rebuild",
            Some(Kind::Compact) => "compact",
        };
        let mut positions = String::new();
        for [x, y, z] in &cells {
            if !positions.is_empty() {
                positions.push('|');
            }
            write!(positions, "{x} {y} {z}").unwrap();
        }
        writeln!(
            csv,
            concat!(
                "{},{},{},{},{},{},{},{},{},{},{},{},",
                "{},{},{:.3},{:.3},{:.3},{},{},{},{},{},",
                "{},{},{},{},{},{},{:.7},{:.7},{},{}"
            ),
            name,
            policy.name(),
            frame,
            event,
            cells.len(),
            layout.revision(),
            layout.published(),
            dirty,
            phase,
            u8::from(published),
            delay,
            discarded,
            work.tasks,
            work.snapshot_bytes,
            micros(work.snapshot_time),
            micros(work.build_time),
            micros(work.pack_time),
            arena.writes - previous.0,
            arena.bytes - previous.1,
            layout.covered().len(),
            stats.ranges,
            stats.passes,
            live,
            stats.hidden,
            stats.padding,
            retired,
            arena.peak,
            v.capacity_bytes + i.capacity_bytes,
            v.fragmentation,
            i.fragmentation,
            id,
            positions
        )
        .unwrap();
    }
    if job.is_some()
        || pending_since.is_some()
        || arena.retired() != 0
        || layout.revision() != layout.published()
        || policy.next(&layout, can_merge).is_some()
    {
        return Err(format!("{name} {} 未在预算内完成发布和回收", policy.name()));
    }
    let expected = match policy {
        Policy::Idle => (1, 2),
        Policy::Ranges if fixed_y.is_some() => (1, 1),
        Policy::Ranges => (1, 2),
        _ => (0, 0),
    };
    if (interrupted, compactions) != expected {
        return Err(format!(
            "{name} {} 整理中断 {interrupted} 次，完成 {compactions} 次，预期 {expected:?}",
            policy.name()
        ));
    }
    compare(&visible, &original, "全部拆除后应恢复初始几何")?;
    arena.retire(layout.into_items(), END);
    arena.reclaim(END + SHARED_RETIRE_DELAY_FRAMES);
    if arena.used() != 0 {
        return Err(format!("{name} 卸载后仍有 {} B", arena.used()));
    }
    Ok(())
}

pub fn run() -> Result<String, String> {
    faults::check()?;
    let mut csv = String::from(concat!(
        "scene,policy,frame,event,cells,revision,visible_revision,dirty,phase,published,delay_frames,discarded_tasks,",
        "tasks,snapshot_bytes,snapshot_us,build_us,pack_us,writes,bytes,covered,draw_ranges,active_passes,",
        "live_bytes,hidden_bytes,padding_bytes,retired_bytes,peak_bytes,capacity_bytes,vertex_fragmentation,index_fragmentation,block,positions\n"
    ));
    let natural = Scene::natural(42);
    for (name, scene, y) in [
        ("flat", &Scene::flat(), None),
        ("seed42", &natural, Some(520)),
        ("ground42", &natural, None),
    ] {
        for policy in [Policy::Cluster, Policy::Local, Policy::Idle, Policy::Ranges] {
            trace(name, scene, y, policy, &mut csv)?;
        }
    }
    Ok(csv)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interrupted_compaction_and_failed_uploads_keep_the_last_complete_geometry() {
        faults::check().unwrap();
        let mut csv = String::new();
        trace("flat", &Scene::flat(), None, Policy::Ranges, &mut csv).unwrap();
        assert_eq!(csv.lines().count(), END as usize + 1);
        let last = csv.lines().last().unwrap().split(',').collect::<Vec<_>>();
        assert_eq!(last[20], "1");
        assert_eq!(last[23], "0");
    }
}
