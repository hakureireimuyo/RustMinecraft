//! 按近景已提交覆盖、误差和预算选择叶瓦片。只借用摘要，宿主拥有网格、补丁和缓存。
use crate::{
    TILE_MAX_LEVEL, TileDecision, focal_px, projected_error_px, tile_decision,
    tile_level_for_distance, tile_sample_step, tile_width_blocks,
};
use grid::cluster::RENDER_CLUSTER_BLOCKS;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TileKey {
    pub level: u8,
    pub x: i32,
    pub z: i32,
}

impl TileKey {
    pub fn new(level: u8, x: i32, z: i32) -> Self {
        assert!(level <= TILE_MAX_LEVEL, "瓦片层级超出范围: {level}");
        Self { level, x, z }
    }

    pub fn sample_step(self) -> i32 {
        tile_sample_step(self.level)
    }

    pub fn width_blocks(self) -> i32 {
        tile_width_blocks(self.level)
    }

    pub fn origin(self) -> [i32; 2] {
        let width = self.width_blocks();
        [
            self.x.checked_mul(width).expect("瓦片 X 坐标超出 i32 范围"),
            self.z.checked_mul(width).expect("瓦片 Z 坐标超出 i32 范围"),
        ]
    }

    /// 更粗一级的父瓦片（边长翻倍）。
    pub fn parent(self) -> Option<Self> {
        (self.level < TILE_MAX_LEVEL).then(|| Self {
            level: self.level + 1,
            x: self.x.div_euclid(2),
            z: self.z.div_euclid(2),
        })
    }

    /// 更细一级的四个子瓦片（边长减半）。
    pub fn children(self) -> Option<[Self; 4]> {
        (self.level > 0).then(|| {
            let level = self.level - 1;
            let x = self.x * 2;
            let z = self.z * 2;
            [
                Self { level, x, z },
                Self { level, x: x + 1, z },
                Self { level, x, z: z + 1 },
                Self {
                    level,
                    x: x + 1,
                    z: z + 1,
                },
            ]
        })
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct TileMetrics {
    pub min_solid: u16,
    pub max_solid: u16,
    pub max_height_delta: u16,
    pub entrance_error: u16,
}

pub trait TileInfo {
    fn metrics(&self) -> TileMetrics;
}

impl TileInfo for TileMetrics {
    fn metrics(&self) -> TileMetrics {
        *self
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct TileSelectionConfig {
    pub camera: [f32; 3],
    pub viewport_height_px: f32,
    pub vertical_fov_rad: f32,
    pub view_radius_blocks: f32,
    /// 本帧可绘制的近景聚簇，包括等待替换的旧网格。
    pub near_clusters: Arc<HashSet<(i32, i32)>>,
    pub world_height: usize,
    pub max_tiles: usize,
    pub near_plane_blocks: f32,
}

/// 默认远景覆盖半径：至少 4096 方块，随近景距离扩大，封顶 8192。
pub fn far_view_radius_blocks(distance_blocks: i32) -> f32 {
    distance_blocks.saturating_mul(2).clamp(4096, 8192) as f32
}

pub fn far_zfar_blocks(far_radius_blocks: f32, world_height: usize) -> f32 {
    far_radius_blocks.hypot(world_height as f32) + 64.0
}

impl TileSelectionConfig {
    pub fn for_view(
        camera: [f32; 3],
        viewport_height_px: f32,
        vertical_fov_rad: f32,
        view_radius_blocks: f32,
        world_height: usize,
        max_tiles: usize,
    ) -> Self {
        Self {
            camera,
            viewport_height_px,
            vertical_fov_rad,
            view_radius_blocks,
            near_clusters: Default::default(),
            world_height,
            max_tiles,
            near_plane_blocks: 0.5,
        }
    }
}

pub fn covered_by_near(config: &TileSelectionConfig, key: TileKey) -> bool {
    if config.near_clusters.is_empty() {
        return false;
    }
    // 半开区间，负坐标向下取整。跨聚簇瓦片需要所有相交聚簇就绪。
    let [x, z] = key.origin();
    let last = key.width_blocks() - 1;
    let size = RENDER_CLUSTER_BLOCKS as i32;
    (z.div_euclid(size)..=(z + last).div_euclid(size)).all(|cz| {
        (x.div_euclid(size)..=(x + last).div_euclid(size))
            .all(|cx| config.near_clusters.contains(&(cx, cz)))
    })
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TileSelection {
    pub leaves: Vec<TileKey>,
    pub missing_summary: usize,
    pub missing_children: usize,
    pub rejected_budget: usize,
}

pub fn tile_aabb_distance(camera: [f32; 3], key: TileKey, summary: &impl TileInfo) -> f32 {
    let summary = summary.metrics();
    let [ox, oz] = key.origin();
    let width = key.width_blocks() as f32;
    let min = [ox as f32, f32::from(summary.min_solid), oz as f32];
    let max = [
        ox as f32 + width,
        f32::from(summary.max_solid).max(min[1]),
        oz as f32 + width,
    ];
    let mut sum = 0.0f32;
    for axis in 0..3 {
        let delta = if camera[axis] < min[axis] {
            min[axis] - camera[axis]
        } else if camera[axis] > max[axis] {
            camera[axis] - max[axis]
        } else {
            0.0
        };
        sum += delta * delta;
    }
    sum.sqrt()
}

pub fn refinement_error(key: TileKey, summary: &impl TileInfo) -> f32 {
    // A tall cliff can move by half a cell along each axis in one subdivision.
    // Keep the full vertical discrepancy for diagnostics, but project the smaller
    // of that discrepancy and the child-origin displacement for selection.
    let summary = summary.metrics();
    let displacement = key.sample_step() as f32 * std::f32::consts::FRAC_1_SQRT_2;
    let profile_error = f32::from(summary.max_height_delta).min(displacement);
    profile_error.max(f32::from(summary.entrance_error))
}

pub fn tile_needs_refine(
    config: &TileSelectionConfig,
    focal: f32,
    key: TileKey,
    summary: &impl TileInfo,
) -> bool {
    let distance = tile_aabb_distance(config.camera, key, summary);
    let target_level = tile_level_for_distance(distance);
    let error_px = projected_error_px(
        refinement_error(key, summary),
        focal,
        distance,
        config.near_plane_blocks,
    );
    key.level > target_level || tile_decision(error_px, false) == TileDecision::Refine
}

pub fn root_bounds(config: &TileSelectionConfig) -> [i32; 4] {
    let width = tile_width_blocks(tile_level_for_distance(config.view_radius_blocks)) as f32;
    let radius = config.view_radius_blocks.max(0.0);
    let min_x = ((config.camera[0] - radius) / width).floor() as i32;
    let max_x = ((config.camera[0] + radius) / width).floor() as i32;
    let min_z = ((config.camera[2] - radius) / width).floor() as i32;
    let max_z = ((config.camera[2] + radius) / width).floor() as i32;
    [min_x, max_x, min_z, max_z]
}

pub fn root_tile_keys(config: &TileSelectionConfig) -> Vec<TileKey> {
    if config.view_radius_blocks <= 0.0 {
        return Vec::new();
    }
    let root_level = tile_level_for_distance(config.view_radius_blocks);
    let width = tile_width_blocks(root_level) as f32;
    let [min_x, max_x, min_z, max_z] = root_bounds(config);
    let mut roots = Vec::new();
    for z in min_z..=max_z {
        for x in min_x..=max_x {
            let key = TileKey::new(root_level, x, z);
            // 保留根摘要，近景卸载时可以立即回退。
            let [ox, oz] = key.origin();
            let cx = ox as f32 + width * 0.5;
            let cz = oz as f32 + width * 0.5;
            let dx = cx - config.camera[0];
            let dz = cz - config.camera[2];
            roots.push((dx * dx + dz * dz, key));
        }
    }
    roots.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    roots.into_iter().map(|(_, key)| key).collect()
}

fn visit_tile<const PRIORITIZE: bool>(
    key: TileKey,
    config: &TileSelectionConfig,
    focal: f32,
    summaries: &HashMap<TileKey, impl TileInfo>,
    out: &mut TileSelection,
    budget: &mut usize,
    reserved: usize,
) {
    if covered_by_near(config, key) {
        return;
    }
    let Some(summary) = summaries.get(&key) else {
        out.missing_summary += 1;
        return;
    };
    let available = budget.saturating_sub(reserved);
    if key.level > 0
        && tile_needs_refine(config, focal, key, summary)
        && let Some(mut children) = key.children()
    {
        let mut count = 0;
        for child in children {
            if !covered_by_near(config, child) {
                children[count] = child;
                count += 1;
            }
        }
        let active_children = &mut children[..count];
        if active_children.is_empty() {
            return;
        }
        if active_children
            .iter()
            .all(|child| summaries.contains_key(child))
        {
            if available >= active_children.len() {
                // A partial selection is discarded on any budget rejection, so
                // distance priority is only needed on the full selection path.
                if PRIORITIZE {
                    active_children.sort_unstable_by(|a, b| {
                        let da = tile_aabb_distance(config.camera, *a, &summaries[a]);
                        let db = tile_aabb_distance(config.camera, *b, &summaries[b]);
                        da.total_cmp(&db).then_with(|| a.cmp(b))
                    });
                }
                for (index, &child) in active_children.iter().enumerate() {
                    let later_siblings = count - 1 - index;
                    visit_tile::<PRIORITIZE>(
                        child,
                        config,
                        focal,
                        summaries,
                        out,
                        budget,
                        reserved + later_siblings,
                    );
                }
                return;
            }
            out.rejected_budget += 1;
        } else {
            out.missing_children += 1;
        }
    }
    if available >= 1 {
        out.leaves.push(key);
        *budget = budget.saturating_sub(1);
    } else {
        out.rejected_budget += 1;
    }
}

/// 单根增量选档。预算不足时由调用方回退到全量选档。
pub fn select_subtree(
    root: TileKey,
    config: &TileSelectionConfig,
    focal: f32,
    summaries: &HashMap<TileKey, impl TileInfo>,
) -> TileSelection {
    let mut selection = TileSelection::default();
    let mut budget = config.max_tiles;
    visit_tile::<false>(
        root,
        config,
        focal,
        summaries,
        &mut selection,
        &mut budget,
        0,
    );
    selection
}

/// 纯函数：从距离带建立有界根瓦片集合，按误差、距离和预算选出可绘制叶瓦片。
pub fn select_visible_tiles(
    config: &TileSelectionConfig,
    summaries: &HashMap<TileKey, impl TileInfo>,
) -> TileSelection {
    let mut out = TileSelection::default();
    if config.max_tiles == 0 || config.view_radius_blocks <= 0.0 {
        return out;
    }
    let focal = focal_px(config.viewport_height_px, config.vertical_fov_rad);
    let roots: Vec<_> = root_tile_keys(config)
        .into_iter()
        .filter(|key| !covered_by_near(config, *key))
        .collect();
    let drawable_roots = roots
        .iter()
        .filter(|key| summaries.contains_key(key))
        .count();
    let mut budget = config.max_tiles.max(drawable_roots);
    let mut remaining_drawable = drawable_roots;
    for key in roots {
        if !summaries.contains_key(&key) {
            out.missing_summary += 1;
            continue;
        }
        remaining_drawable = remaining_drawable.saturating_sub(1);
        visit_tile::<true>(
            key,
            config,
            focal,
            summaries,
            &mut out,
            &mut budget,
            remaining_drawable,
        );
    }
    out
}
