//! S5 水平瓦片摘要：直接采样共享地貌函数，生成可缓存的层级表示。
//!
//! 每块瓦片有 `33 × 33` 个共享边顶点，中央与边中点作为误差探针。
//! 瓦片坐标使用全局整数格点，因此同级相邻瓦片在公共边上得到相同高度。

mod cache;
pub mod mesh;
mod forest;
mod progressive;
pub mod scheduler;

use std::collections::{HashMap, HashSet};
use std::mem::size_of;
use std::sync::Arc;

use crate::lod::{
    TILE_SAMPLE_CELLS, TILE_MAX_LEVEL, TileDecision, focal_px, projected_error_px,
    tile_decision, tile_level_for_distance, tile_sample_step, tile_width_blocks,
};
use crate::units::RENDER_CLUSTER_BLOCKS;
use crate::world::block::{self, BlockId};
use crate::world::scene::Scene;
use crate::world::surface::SolidSpan;

use super::{Terrain, features};

const GRID: usize = TILE_SAMPLE_CELLS + 1;
pub(in crate::world) const MAX_GRID_LAYERS: usize = 4;
pub const TILE_SUMMARY_VERSION: u16 = 22;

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
            self.x
                .checked_mul(width)
                .expect("瓦片 X 坐标超出 i32 范围"),
            self.z
                .checked_mul(width)
                .expect("瓦片 Z 坐标超出 i32 范围"),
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
                Self { level, x: x + 1, z: z + 1 },
            ]
        })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TileError {
    /// 阶梯列与子级采样点的最大高度误差，内部空隙的贡献以格宽为限。
    pub max_height_delta: u16,
    /// 粗格遗漏的竖井入口宽度上界，单位为方块。
    pub entrance_error: u16,
    /// 探针与当前阶梯列在有无实体上判断相反的样本数。
    pub missing_solid_samples: u16,
    pub probes: u16,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TileSolidBand {
    pub start: u16,
    pub end: u16,
    /// 采样列中与该纵向带相交的比例。
    pub coverage: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TileLayerGrid {
    /// 33×33 该层顶面高度；0 表示该顶点没有这一层。
    pub top: Vec<u16>,
    /// 33×33 该层底面高度。
    pub bottom: Vec<u16>,
    /// 单一材质只保存一项，混合材质按采样列索引。
    pub materials: Vec<BlockId>,
}

impl TileLayerGrid {
    fn material(&self, index: usize) -> BlockId {
        self.materials[if self.materials.len() == 1 { 0 } else { index }]
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct TileSummary {
    pub key: TileKey,
    forest: forest::Forest,
    patches: Vec<crate::world::database::Patch>,
    /// 33×33 顶点的最高实心面高度（空列为 0）。
    pub height_grid: Vec<u16>,
    /// 按高度自下而上的简化实体层；最多保留 `MAX_GRID_LAYERS` 层。
    pub layers: Vec<TileLayerGrid>,
    pub min_height: u16,
    pub max_height: u16,
    pub min_solid: u16,
    pub max_solid: u16,
    pub solid_bands: Vec<TileSolidBand>,
    /// 非空列最高方块材质占比，按方块 ID 排序。
    pub material_weights: Vec<(BlockId, f32)>,
    pub error: TileError,
}

impl TileSummary {
    pub fn byte_size(&self) -> usize {
        self.forest.byte_size()
            + self.patches.capacity() * size_of::<crate::world::database::Patch>()
            + self.height_grid.capacity() * size_of::<u16>()
            + self.solid_bands.capacity() * size_of::<TileSolidBand>()
            + self.material_weights.capacity() * size_of::<(BlockId, f32)>()
            + self
                .layers
                .iter()
                .map(|layer| {
                    layer.top.capacity() * size_of::<u16>()
                        + layer.bottom.capacity() * size_of::<u16>()
                        + layer.materials.capacity() * size_of::<BlockId>()
                })
                .sum::<usize>()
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
    distance_blocks
        .saturating_mul(2)
        .clamp(4096, 8192) as f32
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

fn covered_by_near(config: &TileSelectionConfig, key: TileKey) -> bool {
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

pub(crate) fn tile_aabb_distance(camera: [f32; 3], key: TileKey, summary: &TileSummary) -> f32 {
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

fn refinement_error(key: TileKey, summary: &TileSummary) -> f32 {
    // A tall cliff can move by half a cell along each axis in one subdivision.
    // Keep the full vertical discrepancy for diagnostics, but project the smaller
    // of that discrepancy and the child-origin displacement for selection.
    let displacement = key.sample_step() as f32 * std::f32::consts::FRAC_1_SQRT_2;
    let profile_error = f32::from(summary.error.max_height_delta).min(displacement);
    profile_error.max(f32::from(summary.error.entrance_error))
}

pub(crate) fn tile_needs_refine(
    config: &TileSelectionConfig,
    focal: f32,
    key: TileKey,
    summary: &TileSummary,
) -> bool {
    let distance = tile_aabb_distance(config.camera, key, summary);
    let target_level = tile_level_for_distance(distance);
    let error_px = projected_error_px(
        refinement_error(key, summary),
        focal,
        distance,
        config.near_plane_blocks,
    );
    key.level > target_level
        || tile_decision(error_px, false) == TileDecision::Refine
}

fn root_bounds(config: &TileSelectionConfig) -> [i32; 4] {
    let width = tile_width_blocks(tile_level_for_distance(config.view_radius_blocks)) as f32;
    let radius = config.view_radius_blocks.max(0.0);
    let min_x = ((config.camera[0] - radius) / width).floor() as i32;
    let max_x = ((config.camera[0] + radius) / width).floor() as i32;
    let min_z = ((config.camera[2] - radius) / width).floor() as i32;
    let max_z = ((config.camera[2] + radius) / width).floor() as i32;
    [min_x, max_x, min_z, max_z]
}

pub(crate) fn root_tile_keys(config: &TileSelectionConfig) -> Vec<TileKey> {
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
    summaries: &HashMap<TileKey, TileSummary>,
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

/// 纯函数：从距离带建立有界根瓦片集合，按误差、距离和预算选出可绘制叶瓦片。
pub fn select_visible_tiles(
    config: &TileSelectionConfig,
    summaries: &HashMap<TileKey, TileSummary>,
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

trait TileColumnSampler {
    fn height_limit(&self) -> usize;
    fn sample(&self, wx: f32, wz: f32, out: &mut Vec<SolidSpan>);
}

struct SavedSampler<'a, S> {
    fallback: S,
    pages: &'a crate::world::database::TileInput,
}

impl<S: TileColumnSampler> TileColumnSampler for SavedSampler<'_, S> {
    fn height_limit(&self) -> usize {
        self.fallback.height_limit()
    }
    fn sample(&self, wx: f32, wz: f32, out: &mut Vec<SolidSpan>) {
        if !self.pages.sample(wx.floor() as i32, wz.floor() as i32, out) {
            self.fallback.sample(wx, wz, out);
        }
    }
}

pub(in crate::world) fn saved_summary(
    source: &crate::world::TerrainSource,
    key: TileKey,
    db: Option<&crate::world::database::ReaderHandle>,
) -> Result<TileSummary, String> {
    let Some(db) = db else {
        return Ok(source.tile_summary(key));
    };
    let pages = db.tile(key).map_err(|e| e.to_string())?;
    Ok(summary_from_input(source, key, pages, db))
}

fn summary_from_input(
    source: &crate::world::TerrainSource,
    key: TileKey,
    pages: crate::world::database::TileInput,
    db: &crate::world::database::ReaderHandle,
) -> TileSummary {
    use crate::world::TerrainSource;
    // The world query includes shared edges. Never consult algorithm tiles for mixed input.
    if pages.known.is_empty() {
        if !matches!(source, TerrainSource::Generated { .. }) {
            return source.tile_summary(key);
        }
        if let Some(summary) = db.generated_tile(key, source.height()) {
            crate::runtime_log::TILE_HIT.hit();
            return summary;
        }
        let summary = {
            #[cfg(test)]
            let _timer = db.time_summary(true);
            let _runtime = crate::runtime_log::TILE_GEN.start();
            source.tile_summary(key)
        };
        db.store_generated(&summary);
        return summary;
    }
    #[cfg(test)]
    let _timer = db.time_summary(false);
    let _runtime = crate::runtime_log::TILE_MIXED.start();
    let mut summary = match source {
        TerrainSource::Generated { terrain, .. } => {
            let step = key.sample_step();
            let mut summary = summarize(
                &SavedSampler {
                    fallback: GeneratedSampler { terrain, step },
                    pages: &pages,
                },
                key,
            );
            summary.sample_unknown_forest(terrain, |x, z| {
                !pages
                    .known
                    .contains(&crate::world::ChunkPos::from_block(x, z))
            });
            if step > 1 && terrain.misses_entrance(key) {
                summary.error.entrance_error = step.min(2 * features::ENTRANCE_RADIUS) as u16;
            }
            summary
        }
        TerrainSource::Superflat { height } => summarize(
            &SavedSampler {
                fallback: FlatSampler(*height),
                pages: &pages,
            },
            key,
        ),
        TerrainSource::Stored { scene, height } => summarize(
            &SavedSampler {
                fallback: SceneSampler {
                    scene,
                    height: *height,
                },
                pages: &pages,
            },
            key,
        ),
    };
    summary.patches = pages.patches;
    summary
}

struct GeneratedSampler<'a> {
    terrain: &'a Terrain,
    step: i32,
}

impl TileColumnSampler for GeneratedSampler<'_> {
    fn height_limit(&self) -> usize {
        self.terrain.config.height
    }

    fn sample(&self, wx: f32, wz: f32, out: &mut Vec<SolidSpan>) {
        self.terrain.sample_far_column(wx, wz, self.step, out);
    }
}

struct FlatSampler(usize);

impl TileColumnSampler for FlatSampler {
    fn height_limit(&self) -> usize {
        self.0
    }
    fn sample(&self, _: f32, _: f32, out: &mut Vec<SolidSpan>) {
        out.clear();
        out.push(crate::world::source::FLAT);
    }
}

pub(crate) fn summarize_flat(height: usize, key: TileKey) -> TileSummary {
    summarize(&FlatSampler(height), key)
}

struct SceneSampler<'a> {
    scene: &'a Scene,
    height: usize,
}

impl TileColumnSampler for SceneSampler<'_> {
    fn height_limit(&self) -> usize {
        self.height
    }

    fn sample(&self, wx: f32, wz: f32, out: &mut Vec<SolidSpan>) {
        out.clear();
        out.extend_from_slice(self.scene.column(wx.floor() as i32, wz.floor() as i32));
    }
}

struct Accum {
    min_height: u16,
    max_height: u16,
    min_solid: u16,
    max_solid: u16,
    material_counts: Vec<u32>,
    samples: u32,
    solid_samples: u32,
    all_spans: Vec<(u16, u16)>,
}

impl Accum {
    fn new() -> Self {
        Self {
            min_height: u16::MAX,
            max_height: 0,
            min_solid: u16::MAX,
            max_solid: 0,
            material_counts: vec![0; block::INFO.len()],
            samples: 0,
            solid_samples: 0,
            all_spans: Vec::new(),
        }
    }

    fn sample(
        &mut self,
        sampler: &impl TileColumnSampler,
        wx: f32,
        wz: f32,
        spans: &mut Vec<SolidSpan>,
    ) -> u16 {
        sampler.sample(wx, wz, spans);
        let height_limit = sampler.height_limit() as u16;
        let mut top = 0u16;
        for span in spans.iter() {
            debug_assert!(span.end <= height_limit);
            top = top.max(span.end);
            self.all_spans.push((span.start, span.end));
        }
        self.samples += 1;
        self.min_height = self.min_height.min(top);
        self.max_height = self.max_height.max(top);
        if top > 0 {
            self.solid_samples += 1;
            if let Some(span) = spans.iter().rev().find(|span| span.end == top) {
                let material = span.material(top - 1) as usize;
                if let Some(count) = self.material_counts.get_mut(material) {
                    *count += 1;
                }
            }
            for span in spans.iter() {
                self.min_solid = self.min_solid.min(span.start);
                self.max_solid = self.max_solid.max(span.end);
            }
        }
        top
    }
}

// Compare spans by height, since a missing roof shifts the island's layer index.
fn exposed_depth(solid: &[SolidSpan], other: &[SolidSpan]) -> u16 {
    let mut largest = 0;
    for span in solid {
        let mut start = span.start;
        for neighbor in other {
            if neighbor.start >= span.end {
                break;
            }
            largest = largest.max(neighbor.start.saturating_sub(start));
            start = start.max(neighbor.end);
            if start >= span.end {
                break;
            }
        }
        largest = largest.max(span.end.saturating_sub(start));
    }
    largest
}

impl TileError {
    fn max_blocks(&self) -> u16 {
        self.max_height_delta.max(self.entrance_error)
    }

    fn compare_column(&mut self, drawn: &[SolidSpan], probe: &[SolidSpan], step: u16) {
        self.probes += 1;
        self.missing_solid_samples += u16::from(drawn.is_empty() != probe.is_empty());
        let top = |column: &[SolidSpan]| column.last().map_or(0, |span| span.end);
        let height_delta = top(drawn).abs_diff(top(probe));
        // Bound the contribution of buried gaps by the width of the cell.
        let gap = exposed_depth(drawn, probe).max(exposed_depth(probe, drawn));
        self.max_height_delta = self.max_height_delta.max(height_delta).max(gap.min(step));
    }
}

/// 游戏渲染层对共享生成器追加的瓦片摘要能力。
///
/// `Terrain` 定义在 `mc-terrain`，Rust 不允许外部 crate 再为它写固有 impl；
/// 因而不是把 LOD/渲染概念塞回基础库，而是在调用侧显式引入这个扩展。
pub(crate) trait TerrainTileExt {
    fn tile_summary(&self, key: TileKey) -> TileSummary;
    fn misses_entrance(&self, key: TileKey) -> bool;
}

impl TerrainTileExt for Terrain {
    fn tile_summary(&self, key: TileKey) -> TileSummary {
        let step = key.sample_step();
        let mut summary = summarize(&GeneratedSampler { terrain: self, step }, key);
        summary.sample_forest(self);
        if step > 1 && self.misses_entrance(key) {
            summary.error.entrance_error = step.min(2 * features::ENTRANCE_RADIUS) as u16;
        }
        summary
    }

    fn misses_entrance(&self, key: TileKey) -> bool {
        let step = key.sample_step();
        let mut spans = Vec::with_capacity(3);
        features::any_entrance(self.config.seed, key.origin(), key.width_blocks(), |x, z| {
            if !self
                .relief_info(x as f32, z as f32)
                .cave_policy
                .shafts_allowed()
            {
                return false;
            }
            if !self.sample_far_column(x as f32, z as f32, 1, &mut spans) {
                return false;
            }
            let sx = x.div_euclid(step) * step;
            let sz = z.div_euclid(step) * step;
            !self.sample_far_column(sx as f32, sz as f32, step, &mut spans)
        })
    }
}

pub(crate) fn summarize_scene(scene: &Scene, height: usize, key: TileKey) -> TileSummary {
    summarize(&SceneSampler { scene, height }, key)
}

fn summarize(sampler: &impl TileColumnSampler, key: TileKey) -> TileSummary {
    let [ox, oz] = key.origin();
    let step = key.sample_step();
    let mut accum = Accum::new();
    let mut spans = Vec::with_capacity(4);
    let mut height_grid = vec![0u16; GRID * GRID];
    let mut vertex_columns = Vec::with_capacity(GRID * GRID);

    for iz in 0..GRID {
        for ix in 0..GRID {
            let wx = (ox + ix as i32 * step) as f32;
            let wz = (oz + iz as i32 * step) as f32;
            height_grid[iz * GRID + ix] = accum.sample(sampler, wx, wz, &mut spans);
            vertex_columns.push(spans.clone());
        }
    }
    let layer_count = vertex_columns
        .iter()
        .map(Vec::len)
        .max()
        .unwrap_or(0)
        .min(MAX_GRID_LAYERS);
    let mut layers = Vec::with_capacity(layer_count);
    for layer_index in 0..layer_count {
        let mut top = vec![0u16; GRID * GRID];
        let mut bottom = vec![0u16; GRID * GRID];
        let mut materials = Vec::new();
        for (vertex, column) in vertex_columns.iter().enumerate() {
            if let Some(span) = column.get(layer_index) {
                bottom[vertex] = span.start;
                top[vertex] = span.end;
                let material = span.material(span.end - 1);
                if materials.is_empty() {
                    materials.push(material);
                } else if materials.len() == 1 && materials[0] != material {
                    materials.resize(GRID * GRID, materials[0]);
                }
                if materials.len() > 1 {
                    materials[vertex] = material;
                }
            }
        }
        layers.push(TileLayerGrid { top, bottom, materials });
    }

    let mut error = TileError::default();
    // Each step uses the column at its minimum X/Z. Probe the three other
    // child origins that subdivision would introduce inside this cell.
    if step > 1 {
        let half = step / 2;
        for iz in 0..TILE_SAMPLE_CELLS {
            for ix in 0..TILE_SAMPLE_CELLS {
                let column = &vertex_columns[iz * GRID + ix];
                let drawn = &column[..column.len().min(MAX_GRID_LAYERS)];
                let x = ox + ix as i32 * step;
                let z = oz + iz as i32 * step;
                for (dx, dz) in [(half, half), (0, half), (half, 0)] {
                    accum.sample(sampler, (x + dx) as f32, (z + dz) as f32, &mut spans);
                    error.compare_column(drawn, &spans, step as u16);
                }
            }
        }
    }

    let mut intervals = accum.all_spans.clone();
    intervals.sort_unstable();
    let mut merged: Vec<(u16, u16)> = Vec::new();
    for (start, end) in intervals {
        if let Some(last) = merged.last_mut()
            && start <= last.1
        {
            last.1 = last.1.max(end);
        } else {
            merged.push((start, end));
        }
    }
    let total_samples = accum.samples.max(1);
    let solid_bands = merged
        .into_iter()
        .map(|(start, end)| {
            let count = accum
                .all_spans
                .iter()
                .filter(|(s, e)| *s < end && *e > start)
                .count()
                .min(total_samples as usize);
            TileSolidBand {
                start,
                end,
                coverage: count as f32 / total_samples as f32,
            }
        })
        .collect();
    if accum.solid_samples == 0 {
        accum.material_counts.fill(0);
    }
    let material_weights = accum
        .material_counts
        .iter()
        .enumerate()
        .filter(|(_, count)| **count > 0)
        .map(|(id, count)| {
            (
                id as BlockId,
                *count as f32 / accum.solid_samples.max(1) as f32,
            )
        })
        .collect();
    let min_height = if accum.min_height == u16::MAX {
        0
    } else {
        accum.min_height
    };
    let min_solid = if accum.min_solid == u16::MAX {
        0
    } else {
        accum.min_solid
    };
    TileSummary {
        key,
        forest: Default::default(),
        patches: Vec::new(),
        height_grid,
        layers,
        min_height,
        max_height: accum.max_height,
        min_solid,
        max_solid: accum.max_solid,
        solid_bands,
        material_weights,
        error,
    }
}

#[cfg(test)]
mod tests;
