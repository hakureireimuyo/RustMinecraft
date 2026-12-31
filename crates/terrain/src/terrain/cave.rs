//! 洞室形状只由世界坐标与地表决定。采样步长限制竖井的表现，不能移动洞室。
use std::ops::Range;

use super::features::{candidate, candidate_offset};
use super::{ChunkPos, ReliefInfo, SolidSpan, Surface, Terrain, Volume, push_span, volume};

const CAVE_CELL: i32 = 160;
const CAVE_SEED: u32 = 0xa317_621b;
pub const ENTRANCE_RADIUS: i32 = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CavePolicy {
    Allowed,
    UndergroundOnly { min_cover: usize },
    Disabled,
}

impl CavePolicy {
    pub fn shafts_allowed(self) -> bool {
        matches!(self, Self::Allowed)
    }
}

pub fn cave(seed: u32, x: f32, z: f32, height: usize, policy: CavePolicy) -> Option<Range<usize>> {
    cave_at_step(seed, x, z, height, policy, 1)
}

pub fn cave_at_step(
    seed: u32,
    x: f32,
    z: f32,
    height: usize,
    policy: CavePolicy,
    step: i32,
) -> Option<Range<usize>> {
    if matches!(policy, CavePolicy::Disabled) {
        return None;
    }
    let (hash, dx, dz) = candidate(seed ^ CAVE_SEED, x, z, CAVE_CELL as f32, 3)?;
    let (u, v) = if hash & 0x8000_0000 == 0 {
        (dx, dz)
    } else {
        (dz, dx)
    };
    let r2 = (u / 34.0).powi(2) + ((v - 4.0 * (u / 10.0).sin()) / 13.0).powi(2);
    if r2 >= 1.0 {
        return None;
    }
    let depth = 38 + ((hash >> 25) & 15) as usize;
    let center = height.checked_sub(depth)?;
    let half = (8.0 * (1.0 - r2).sqrt()).round() as usize;
    if half == 0 || center < half + 6 {
        return None;
    }
    let floor = center - half;
    // A single wider cell would turn a narrow shaft into a square pit.
    let entrance = matches!(policy, CavePolicy::Allowed)
        && step <= 2 * ENTRANCE_RADIUS
        && in_entrance(hash, dx, dz);
    let mut top = if entrance { height } else { center + half };
    if let CavePolicy::UndergroundOnly { min_cover } = policy {
        top = top.min(height.saturating_sub(min_cover));
    }
    (top > floor).then_some(floor..top)
}

fn in_entrance(hash: u32, dx: f32, dz: f32) -> bool {
    hash & 3 == 0 && dx * dx + dz * dz < (ENTRANCE_RADIUS * ENTRANCE_RADIUS) as f32
}

// Visit integer columns in the candidate disks, including partial disks at tile edges.
pub fn any_entrance(
    seed: u32,
    [ox, oz]: [i32; 2],
    width: i32,
    mut matches: impl FnMut(i32, i32) -> bool,
) -> bool {
    let cells = |start: i32| {
        start.div_euclid(CAVE_CELL)..=start.saturating_add(width - 1).div_euclid(CAVE_CELL)
    };
    let bounds = |center: f32, origin: i32| {
        let base = center.floor() as i32;
        let lo = base.saturating_sub(ENTRANCE_RADIUS).max(origin);
        let hi = base
            .saturating_add(ENTRANCE_RADIUS)
            .min(origin.saturating_add(width - 1));
        lo..=hi
    };
    for cz in cells(oz) {
        for cx in cells(ox) {
            let x = cx as f32 * CAVE_CELL as f32;
            let z = cz as f32 * CAVE_CELL as f32;
            let Some((hash, dx, dz)) =
                candidate_offset(seed ^ CAVE_SEED, cx, cz, CAVE_CELL as f32, 3)
            else {
                continue;
            };
            if hash & 3 != 0 {
                continue;
            }
            for pz in bounds(z + dz, oz) {
                for px in bounds(x + dx, ox) {
                    if in_entrance(hash, px as f32 - x - dx, pz as f32 - z - dz) && matches(px, pz)
                    {
                        return true;
                    }
                }
            }
        }
    }
    false
}

impl Terrain {
    // 精细页已有真实岩层，保护水床时必须按扰动后的连续岩层核对覆土厚度。
    pub(super) fn carve_exact_cave(
        &self,
        wx: f32,
        wz: f32,
        info: &ReliefInfo,
        spans: &mut Vec<SolidSpan>,
    ) {
        let gap =
            cave(self.config.seed, wx, wz, info.height, info.cave_policy).and_then(
                |gap| match info.cave_policy {
                    CavePolicy::UndergroundOnly { min_cover } => {
                        fit_underground_gap(spans, gap, min_cover)
                    }
                    _ => Some(gap),
                },
            );
        if let Some(gap) = gap {
            carve(spans, gap);
        }
    }

    // 瓦片的步长也可以为 1，仍只在竖井处补采样顶盖，供上层判断是否遗漏入口。
    pub(super) fn carve_sampled_cave(
        &self,
        wx: f32,
        wz: f32,
        step: i32,
        info: &ReliefInfo,
        spans: &mut Vec<SolidSpan>,
    ) -> bool {
        let Some(gap) = cave_at_step(
            self.config.seed,
            wx,
            wz,
            info.height,
            info.cave_policy,
            step,
        ) else {
            return false;
        };
        let shaft = gap.end == info.height;
        carve(spans, gap);
        if shaft && self.config.wobble {
            self.append_shaft_roof(wx, wz, info.height, info.surface, spans);
        }
        shaft && spans.len() == 1
    }

    // 竖井只挖到基准高度。上方的扰动仍可能封住入口，按同一采样坐标检查。
    fn append_shaft_roof(
        &self,
        wx: f32,
        wz: f32,
        height: usize,
        surface: Surface,
        spans: &mut Vec<SolidSpan>,
    ) {
        let (ox, oz) = ChunkPos::from_block(wx.floor() as i32, wz.floor() as i32).origin();
        let mut volume = Volume::new(&self.noise, ox, oz, self.config.height);
        let mut ranges = Vec::new();
        volume.solid_ranges(
            wx - ox as f32,
            wz - oz as f32,
            height as f32,
            height,
            (height + volume::BAND).min(self.config.height),
            &mut ranges,
        );
        // 岩层只占一个摘要层，保留最低底面和最高顶面。
        if let (Some(first), Some(last)) = (ranges.first(), ranges.last()) {
            push_span(spans, first.start, last.end, surface);
        }
    }
}

/// 从列区间里减掉一段（洞穴），上半段保留原来的材质与草地标记，下半段只是石头。
fn carve(spans: &mut Vec<SolidSpan>, gap: std::ops::Range<usize>) {
    let mut carved = Vec::with_capacity(spans.len() + 1);
    for span in spans.iter().copied() {
        let (start, end) = (span.start as usize, span.end as usize);
        if end <= gap.start || start >= gap.end {
            carved.push(span);
            continue;
        }
        if start < gap.start {
            carved.push(SolidSpan {
                end: gap.start as u16,
                surface: Surface::Bare,
                ..span
            });
        }
        if end > gap.end {
            carved.push(SolidSpan {
                start: gap.end as u16,
                ..span
            });
        }
    }
    *spans = carved;
}

fn fit_underground_gap(
    spans: &[SolidSpan],
    mut gap: Range<usize>,
    min_cover: usize,
) -> Option<Range<usize>> {
    let roof = spans
        .iter()
        .find(|span| span.start as usize <= gap.end && span.end as usize > gap.end)?;
    let roof_end = roof.end as usize;
    if roof_end.saturating_sub(gap.end) < min_cover {
        gap.end = roof_end.saturating_sub(min_cover);
    }
    (gap.end > gap.start && gap.end >= roof.start as usize).then_some(gap)
}
