//! 地表由平原、高原、山脊和谷线共同塑形；稀疏洞室按地貌筛选，空岛单独选址。
//! 默认近远景共用精确区间；生成 LOD 实验以稀疏列保留地面与空岛主体。

use std::sync::OnceLock;

use crate::world::block::{self, BlockId};
use crate::world::chunk::Chunk;
use crate::world::coords::{CHUNK_SIZE_X, CHUNK_SIZE_Y, CHUNK_SIZE_Z, ChunkPos};
use crate::world::noise::Perlin;
use crate::world::surface::{ColumnStep, SolidSpan, SurfaceChunk};
use volume::Volume;

mod density;
mod features;
mod landforms;
mod volume;

const GRID: usize = 4;
pub const WORLD_SEED: u32 = 20261208;
const GRID_X: usize = CHUNK_SIZE_X / GRID + 1;
const GRID_Z: usize = CHUNK_SIZE_Z / GRID + 1;
const ISLAND_GAP: usize = 14;
const ISLAND_DETAIL: f32 = 8.0;
const TREE_GRID: i32 = 9;
const TREE_MARGIN: i32 = 6;

static PERSISTENCE: OnceLock<f32> = OnceLock::new();

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MapKind {
    Natural,
    GenerationLod,
    OcclusionTest,
}

pub(super) struct Terrain {
    kind: MapKind,
    seed: u32,
    noise: Perlin,
    persistence: f32,
}

impl Terrain {
    pub(super) fn new(seed: u32, kind: MapKind) -> Self {
        let persistence = *PERSISTENCE.get_or_init(|| {
            std::env::var("MC_PERSISTENCE")
                .ok()
                .and_then(|value| value.parse::<f32>().ok())
                .filter(|value| value.is_finite())
                .unwrap_or(0.5)
                .clamp(0.1, 0.9)
        });
        Self {
            kind,
            seed,
            noise: Perlin::new(seed),
            persistence,
        }
    }

    fn ground_height(&self, x: f32, z: f32) -> usize {
        self.relief(x, z).0
    }

    fn relief(&self, x: f32, z: f32) -> (usize, bool) {
        let r = landforms::sample(&self.noise, self.persistence, x, z);
        ((r.height.round() as usize).clamp(1, CHUNK_SIZE_Y - 1), r.caves_allowed)
    }

    pub(super) fn generate_chunk(&self, pos: ChunkPos) -> Chunk {
        Chunk::from_surface(self.generate_surface(pos))
    }

    pub(super) fn approximate_far(&self) -> bool {
        self.kind == MapKind::GenerationLod
    }

    pub(super) fn set_generation_lod(&mut self, enabled: bool) {
        if self.kind != MapKind::OcclusionTest {
            self.kind = if enabled { MapKind::GenerationLod } else { MapKind::Natural };
        }
    }

    pub(super) fn generate_far_surface(&self, pos: ChunkPos, step: ColumnStep) -> SurfaceChunk {
        if step == ColumnStep::Exact {
            return self.generate_surface(pos);
        }
        let (ox, oz) = pos.origin();
        let mut surface = SurfaceChunk::at_step(step);
        let step = step as usize;
        if self.kind == MapKind::OcclusionTest {
            let exact = occlusion_test_surface(pos);
            for z in (0..CHUNK_SIZE_Z).step_by(step) {
                for x in (0..CHUNK_SIZE_X).step_by(step) {
                    surface.push_column(exact.column(x + step / 2, z + step / 2));
                }
            }
            return surface;
        }
        let mut spans = Vec::with_capacity(2);
        for z in (0..CHUNK_SIZE_Z).step_by(step) {
            for x in (0..CHUNK_SIZE_X).step_by(step) {
                let wx = (ox + x as i32) as f32 + (step - 1) as f32 * 0.5;
                let wz = (oz + z as i32) as f32 + (step - 1) as f32 * 0.5;
                let height = self.ground_height(wx, wz);
                spans.clear();
                push_span(&mut spans, 0, height, true);
                if let Some((center, thickness)) = self.island_envelope(wx, wz) {
                    let lo =
                        ((center - thickness / 0.72).floor() as usize + 1).max(height + ISLAND_GAP);
                    let hi = ((center + thickness / 1.5).ceil() as usize).min(CHUNK_SIZE_Y);
                    push_span(&mut spans, lo, hi, true);
                }
                surface.push_column(&spans);
            }
        }
        surface
    }

    fn island_envelope(&self, wx: f32, wz: f32) -> Option<(f32, f32)> {
        features::island(self.seed, wx, wz)
    }

    pub(super) fn generate_surface(&self, pos: ChunkPos) -> SurfaceChunk {
        if self.kind == MapKind::OcclusionTest {
            return occlusion_test_surface(pos);
        }
        let (ox, oz) = pos.origin();
        let mut field = DensityGrid::new(&self.noise, ox, oz);
        let mut volume = volume::enabled().then(|| Volume::new(&self.noise, ox, oz));
        let trees = self.trees_for_chunk(volume.as_mut(), ox, oz);
        let mut surface = SurfaceChunk::new();
        let mut spans = Vec::new();
        let mut ranges = Vec::new();
        for z in 0..CHUNK_SIZE_Z {
            for x in 0..CHUNK_SIZE_X {
                let (wx, wz) = ((ox + x as i32) as f32, (oz + z as i32) as f32);
                let (height, caves_allowed) = self.relief(wx, wz);
                spans.clear();

                match volume.as_mut() {
                    // 高度场 ± BAND 之外必然实心/必然空气，只有这个带里按密度逐格判断。
                    Some(volume) => {
                        let lo = height.saturating_sub(volume::BAND);
                        let hi = (height + volume::BAND).min(CHUNK_SIZE_Y);
                        volume.solid_ranges(x, z, height as f32, lo, hi, &mut ranges);
                        push_span(&mut spans, 0, lo, false);
                        let top = ranges.len().saturating_sub(1);
                        for (index, range) in ranges.iter().enumerate() {
                            push_span(&mut spans, range.start, range.end, index == top);
                        }
                    }
                    None => push_span(&mut spans, 0, height, true),
                }

                if let Some(gap) = features::cave(self.seed, wx, wz, height, caves_allowed) {
                    carve(&mut spans, gap);
                }

                if let Some((center, thickness)) = self.island_envelope(wx, wz) {
                    island_spans(
                        &mut field,
                        x,
                        z,
                        height + ISLAND_GAP,
                        center,
                        thickness,
                        &mut spans,
                    );
                }
                self.append_tree_spans(&trees, ox + x as i32, oz + z as i32, &mut spans);
                normalize_spans(&mut spans);
                surface.push_column(&spans);
            }
        }
        surface
    }

    fn trees_for_chunk(&self, mut volume: Option<&mut Volume<'_>>, ox: i32, oz: i32) -> Vec<Tree> {
        let min_x = (ox - TREE_MARGIN).div_euclid(TREE_GRID);
        let max_x = (ox + CHUNK_SIZE_X as i32 - 1 + TREE_MARGIN).div_euclid(TREE_GRID);
        let min_z = (oz - TREE_MARGIN).div_euclid(TREE_GRID);
        let max_z = (oz + CHUNK_SIZE_Z as i32 - 1 + TREE_MARGIN).div_euclid(TREE_GRID);
        let mut trees = Vec::new();

        for grid_z in min_z..=max_z {
            for grid_x in min_x..=max_x {
                let hash = cell_hash(self.seed, grid_x, grid_z);
                if hash % 100 >= 48 {
                    continue;
                }

                let x = grid_x * TREE_GRID + ((hash >> 8) % 5) as i32 - 2;
                let z = grid_z * TREE_GRID + ((hash >> 16) % 5) as i32 - 2;
                let wx = x as f32;
                let wz = z as f32;
                let biome = self.noise.get(wx * 0.006 + 113.0, wz * 0.006 - 75.0);
                if biome < -0.25 {
                    continue;
                }

                let (height, caves_allowed) = self.relief(wx, wz);
                let trunk_height = 4 + ((hash >> 24) % 3) as usize;
                if height < 12 || height + trunk_height + 2 >= CHUNK_SIZE_Y {
                    continue;
                }
                let nearby = [
                    self.ground_height(wx - 2.0, wz - 2.0),
                    self.ground_height(wx + 2.0, wz - 2.0),
                    self.ground_height(wx - 2.0, wz + 2.0),
                    self.ground_height(wx + 2.0, wz + 2.0),
                ];
                let lowest = nearby.iter().copied().chain([height]).min().unwrap();
                let highest = nearby.iter().copied().chain([height]).max().unwrap();
                if highest - lowest > 6 || features::cave(self.seed, wx, wz, height, caves_allowed).is_some_and(|gap| gap.end == height) {
                    continue;
                }

                if self.island_envelope(wx, wz).is_some() {
                    continue;
                }

                // 树要栽在真正的表面上（高度场 + 3D 扰动），否则会浮空或埋进地里。
                let Some(base_y) = self.tree_base(volume.as_deref_mut(), x, z, height) else {
                    continue;
                };
                if base_y + trunk_height + 2 >= CHUNK_SIZE_Y {
                    continue;
                }

                trees.push(Tree {
                    x,
                    z,
                    base_y,
                    trunk_height,
                });
            }
        }
        trees
    }

    /// 该列最高实心方块之上的高度，用与本区块相同的插值，所以跨区块时树冠不会错位。
    fn tree_base(
        &self,
        volume: Option<&mut Volume<'_>>,
        wx: i32,
        wz: i32,
        height: usize,
    ) -> Option<usize> {
        let Some(volume) = volume else {
            return Some(height);
        };
        let lo = height.saturating_sub(volume::BAND);
        let hi = (height + volume::BAND).min(CHUNK_SIZE_Y);
        let (ox, oz) = volume.origin();
        let (lx, lz) = (wx - ox, wz - oz);
        if (0..CHUNK_SIZE_X as i32).contains(&lx) && (0..CHUNK_SIZE_Z as i32).contains(&lz) {
            return volume.top_solid(lx as usize, lz as usize, height as f32, lo, hi);
        }
        // 树冠会伸进邻区块，那些树干按它自己所在区块的网格求值。
        let pos = ChunkPos::from_block(wx, wz);
        let (ox, oz) = pos.origin();
        let mut neighbor = Volume::new(&self.noise, ox, oz);
        neighbor.top_solid(
            (wx - ox) as usize,
            (wz - oz) as usize,
            height as f32,
            lo,
            hi,
        )
    }

    fn append_tree_spans(&self, trees: &[Tree], x: i32, z: i32, spans: &mut Vec<SolidSpan>) {
        for tree in trees {
            let dx = x - tree.x;
            let dz = z - tree.z;
            if dx == 0 && dz == 0 {
                push_material_span(
                    spans,
                    tree.base_y,
                    tree.base_y + tree.trunk_height,
                    block::JUNGLE_LOG,
                    false,
                );
            }

            let crown = tree.base_y + tree.trunk_height - 1;
            for (dy, radius) in [(-2i32, 1i32), (-1, 2), (0, 1), (1, 0)] {
                if dx.abs() > radius
                    || dz.abs() > radius
                    || (radius == 2 && dx.abs() + dz.abs() > 3)
                    || (dx == 0 && dz == 0)
                {
                    continue;
                }
                let y = crown as i32 + dy;
                if y >= tree.base_y as i32
                    && !spans
                        .iter()
                        .any(|span| span.start as i32 <= y && y < span.end as i32)
                {
                    push_material_span(spans, y as usize, y as usize + 1, block::OAK_LEAVES, false);
                }
            }
        }
    }
}

#[derive(Clone, Copy)]
struct Tree {
    x: i32,
    z: i32,
    base_y: usize,
    trunk_height: usize,
}

/// Repeating wall, inspection window, open lane and staggered rows of target towers.
/// World coordinates keep the fixtures identical across chunk and LOD boundaries.
fn occlusion_test_surface(pos: ChunkPos) -> SurfaceChunk {
    let (ox, oz) = pos.origin();
    let mut surface = SurfaceChunk::new();
    let mut spans = Vec::with_capacity(2);
    for z in oz..oz + CHUNK_SIZE_Z as i32 {
        let z = z.rem_euclid(128);
        for x in ox..ox + CHUNK_SIZE_X as i32 {
            let x = x.rem_euclid(128);
            spans.clear();
            if z < 8 && !(64..96).contains(&x) {
                if (32..48).contains(&x) {
                    push_span(&mut spans, 0, 32, false);
                    push_span(&mut spans, 48, 64, false);
                } else {
                    push_span(&mut spans, 0, 64, false);
                }
            } else if ((96..112).contains(&z) && x % 32 < 16)
                || ((64..80).contains(&z) && x % 32 >= 16)
            {
                push_material_span(&mut spans, 0, 112, block::DIRT, true);
            } else {
                push_span(&mut spans, 0, 4, true);
            }
            surface.push_column(&spans);
        }
    }
    surface
}

fn cell_hash(seed: u32, x: i32, z: i32) -> u32 {
    let mut hash =
        seed ^ (x as u32).wrapping_mul(0x9E37_79B9) ^ (z as u32).wrapping_mul(0x85EB_CA6B);
    hash ^= hash >> 16;
    hash = hash.wrapping_mul(0x7FEB_352D);
    hash ^= hash >> 15;
    hash = hash.wrapping_mul(0x846C_A68B);
    hash ^ (hash >> 16)
}

fn push_span(spans: &mut Vec<SolidSpan>, start: usize, end: usize, grassy: bool) {
    push_material_span(spans, start, end, block::STONE, grassy);
}

fn push_material_span(
    spans: &mut Vec<SolidSpan>,
    start: usize,
    end: usize,
    base: BlockId,
    grassy: bool,
) {
    if start < end {
        spans.push(SolidSpan {
            start: start as u16,
            end: end as u16,
            base,
            grassy,
        });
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
                grassy: false,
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

fn normalize_spans(spans: &mut Vec<SolidSpan>) {
    spans.sort_unstable_by_key(|span| (span.start, span.end, span.base, span.grassy));
    let mut write = 0;
    for read in 0..spans.len() {
        let span = spans[read];
        if write > 0 {
            let last = &mut spans[write - 1];
            // 相邻的同材质区间要并起来：区间之间只允许是空气。
            // 草地标记取两者的或，草只会长在合并后区间的顶端。
            if span.start <= last.end && span.base == last.base {
                last.end = last.end.max(span.end);
                last.grassy |= span.grassy;
                continue;
            }
        }
        spans[write] = span;
        write += 1;
    }
    spans.truncate(write);
}

fn island_spans(
    field: &mut DensityGrid<'_>,
    x: usize,
    z: usize,
    min_y: usize,
    center: f32,
    thickness: f32,
    spans: &mut Vec<SolidSpan>,
) {
    // 上缘平缓、下缘向中心收拢；只采样密度可能为正的高度带。
    let reach = thickness + ISLAND_DETAIL;
    let lo = min_y.max((center - reach / 0.72).floor() as usize);
    let hi = CHUNK_SIZE_Y.min((center + reach / 1.5).ceil() as usize + 1);
    let mut start = None;
    field.segments(x, z, lo, hi, |ys, a, b, y0| {
        for y in ys {
            let dy = y as f32 - center;
            let taper = (dy * 1.5).max(-dy * 0.72);
            let detail = mix(a[0], b[0], (y - y0) as f32 / GRID as f32);
            if thickness + detail * ISLAND_DETAIL > taper {
                start.get_or_insert(y);
            } else if let Some(lo) = start.take() {
                push_span(spans, lo, y, true);
            }
        }
    });
    if let Some(lo) = start {
        push_span(spans, lo, hi, true);
    }
}

type Layer = [[[f32; 2]; GRID_X]; GRID_Z];

struct DensityGrid<'a> {
    noise: &'a Perlin,
    origin: (i32, i32),
    layers: [Option<Layer>; CHUNK_SIZE_Y / GRID + 1],
}

impl<'a> DensityGrid<'a> {
    fn new(noise: &'a Perlin, ox: i32, oz: i32) -> Self {
        Self {
            noise,
            origin: (ox, oz),
            layers: [None; CHUNK_SIZE_Y / GRID + 1],
        }
    }

    fn sample(&mut self, x: usize, z: usize, level: usize) -> [f32; 2] {
        // 网格对齐到世界坐标，相邻区块会独立算出相同的边缘网格点。
        let layer = self.layers[level].get_or_insert_with(|| {
            let y = (level * GRID) as f32;
            std::array::from_fn(|z| {
                std::array::from_fn(|x| {
                    let wx = (self.origin.0 + (x * GRID) as i32) as f32;
                    let wz = (self.origin.1 + (z * GRID) as i32) as f32;
                    [
                        self.noise
                            .get3(wx * 0.025 + 11.3, y * 0.031 - 21.8, wz * 0.025 + 38.4),
                        self.noise
                            .get3(wx * 0.021 - 47.1, y * 0.037 + 63.7, wz * 0.021 - 14.2),
                    ]
                })
            })
        });
        let (gx, gz) = (x / GRID, z / GRID);
        let (tx, tz) = (
            (x % GRID) as f32 / GRID as f32,
            (z % GRID) as f32 / GRID as f32,
        );
        let (nx, nz) = ((gx + 1).min(GRID_X - 1), (gz + 1).min(GRID_Z - 1));
        std::array::from_fn(|i| {
            mix(
                mix(layer[gz][gx][i], layer[gz][nx][i], tx),
                mix(layer[nz][gx][i], layer[nz][nx][i], tx),
                tz,
            )
        })
    }

    fn segments(
        &mut self,
        x: usize,
        z: usize,
        lo: usize,
        hi: usize,
        mut visit: impl FnMut(std::ops::Range<usize>, [f32; 2], [f32; 2], usize),
    ) {
        if lo >= hi {
            return;
        }
        let mut a = self.sample(x, z, lo / GRID);
        for y0 in (lo / GRID * GRID..hi).step_by(GRID) {
            let b = self.sample(x, z, y0 / GRID + 1);
            visit(lo.max(y0)..hi.min(y0 + GRID), a, b, y0);
            a = b;
        }
    }
}

#[inline]
fn mix(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::block;

    #[test]
    #[ignore = "release-mode CPU generation experiment"]
    fn generation_lod_benchmark() {
        let terrain = Terrain {
            kind: MapKind::GenerationLod,
            seed: 20261205,
            noise: Perlin::new(20261205),
            persistence: 0.5,
        };
        let mut positions: Vec<_> = (-8..=8)
            .flat_map(|z| (-8..=8).map(move |x| ChunkPos::new(x * 23, z * 23)))
            .collect();
        // Include an actual island and its edges; uniform sampling can now miss every island.
        let island = (-4096..4096).step_by(16).find_map(|z| {
            (-4096..4096).step_by(16).find(|&x| terrain.island_envelope(x as f32, z as f32).is_some())
                .map(|x| ChunkPos::from_block(x, z))
        }).unwrap();
        for dz in -3..=3 { for dx in -3..=3 { positions.push(ChunkPos::new(island.x + dx, island.z + dz)); } }
        let measure = |step| {
            let start = std::time::Instant::now();
            for &pos in &positions {
                std::hint::black_box(terrain.generate_far_surface(pos, step));
            }
            start.elapsed().as_secs_f64() * 1000.0
        };
        let steps = [
            ColumnStep::Exact,
            ColumnStep::Two,
            ColumnStep::Four,
            ColumnStep::Eight,
        ];
        let mut times = [[0.0; 5]; 4];
        for round in 0..5 {
            for i in 0..4 {
                let level = (i + round) % 4;
                times[level][round] = measure(steps[level]);
            }
        }
        for row in &mut times {
            row.sort_by(f64::total_cmp);
        }
        println!("{} chunks, exact {:.2} ms", positions.len(), times[0][2]);
        for level in 1..4 {
            let step = steps[level];
            let (mut total, mut worst) = (0, 0);
            let (mut island_union, mut island_intersection) = (0, 0);
            for &pos in &positions {
                let far = terrain.generate_far_surface(pos, step);
                let exact = terrain.generate_surface(pos);
                let (ox, oz) = pos.origin();
                for z in 0..CHUNK_SIZE_Z {
                    for x in 0..CHUNK_SIZE_X {
                        let h =
                            terrain.ground_height((ox + x as i32) as f32, (oz + z as i32) as f32);
                        let error = h.abs_diff(far.column(x, z)[0].end as usize);
                        let has_island = |surface: &SurfaceChunk| {
                            surface.column(x, z).iter().any(|s| {
                                s.base == block::STONE && s.start as usize >= h + ISLAND_GAP
                            })
                        };
                        let (a, b) = (has_island(&exact), far.column(x, z).len() == 2);
                        island_union += usize::from(a || b);
                        island_intersection += usize::from(a && b);
                        total += error;
                        worst = worst.max(error);
                    }
                }
            }
            let mae = total as f64 / (positions.len() * CHUNK_SIZE_X * CHUNK_SIZE_Z) as f64;
            let speedup = times[0][2] / times[level][2];
            let island_iou = island_intersection as f64 / island_union as f64;
            println!(
                "step {step:?}: {:.2} ms, {speedup:.1}x; ground MAE {mae:.2}, max {worst} blocks; island footprint IoU {island_iou:.3}",
                times[level][2]
            );
            assert!(island_iou > 0.70);
            assert!(mae < 3.0 && worst <= 24);
            assert!(speedup > 2.0);
        }
    }

    #[test]
    fn natural_columns_are_ordered_and_trees_are_reproducible() {
        let terrain = Terrain {
            kind: MapKind::Natural,
            seed: WORLD_SEED,
            noise: Perlin::new(WORLD_SEED),
            persistence: 0.5,
        };
        let mut tree_logs = 0;
        let mut tree_leaves = 0;
        let mut verified_tree_determinism = false;
        for cz in -5..=5 {
            for cx in -5..=5 {
                let pos = ChunkPos::new(cx, cz);
                let surface = terrain.generate_surface(pos);
                for z in 0..CHUNK_SIZE_Z {
                    for x in 0..CHUNK_SIZE_X {
                        let spans = surface.column(x, z);
                        assert_eq!(spans[0].start, 0);
                        assert!(
                            spans.windows(2).all(|pair| pair[0].end <= pair[1].start),
                            "overlapping spans at chunk {pos:?}, column ({x}, {z}): {spans:?}"
                        );
                        tree_logs += spans
                            .iter()
                            .filter(|span| span.base == block::JUNGLE_LOG)
                            .count();
                        tree_leaves += spans
                            .iter()
                            .filter(|span| span.base == block::OAK_LEAVES)
                            .count();
                    }
                }
                if !verified_tree_determinism
                    && (0..CHUNK_SIZE_Z).any(|z| {
                        (0..CHUNK_SIZE_X).any(|x| {
                            surface.column(x, z).iter().any(|span| {
                                matches!(span.base, block::JUNGLE_LOG | block::OAK_LEAVES)
                            })
                        })
                    })
                {
                    let repeated = terrain.generate_surface(pos);
                    for z in 0..CHUNK_SIZE_Z {
                        for x in 0..CHUNK_SIZE_X {
                            assert_eq!(surface.column(x, z), repeated.column(x, z));
                        }
                    }
                    verified_tree_determinism = true;
                }
            }
        }
        assert!(tree_logs > 10 && tree_leaves > 100 && verified_tree_determinism);
    }

    #[test]
    fn natural_terrain_folds_above_and_below_the_heightfield() {
        let terrain = Terrain::new(WORLD_SEED, MapKind::Natural);
        let (mut raised, mut lowered, mut columns) = (0, 0, 0);
        for chunk_z in -2..=2 {
            for chunk_x in -2..=2 {
                let pos = ChunkPos::new(chunk_x * 7, chunk_z * 5);
                let surface = terrain.generate_surface(pos);
                let (ox, oz) = pos.origin();
                for z in 0..CHUNK_SIZE_Z {
                    for x in 0..CHUNK_SIZE_X {
                        let h =
                            terrain.ground_height((ox + x as i32) as f32, (oz + z as i32) as f32);
                        let spans = surface.column(x, z);
                        let top = spans.last().map_or(0, |span| span.end as usize);
                        // 扰动只是折出少量悬垂，不应该把每列切成很多段。
                        assert!(spans.len() <= 6, "{spans:?}");
                        columns += 1;
                        raised += usize::from(top > h + 2);
                        lowered += usize::from(top + 2 < h);
                    }
                }
            }
        }
        // 3D 扰动让表面在两个方向上都偏离高度场；抬高的列更多，因为最高实心
        // 取的是整个扫描带里的局部极值，这是这种「表面位移」写法的固有偏置。
        assert!(
            raised + lowered > columns / 3,
            "只有 {} / {columns} 列被扰动",
            raised + lowered
        );
        assert!(
            lowered > columns / 10,
            "只有 {lowered}/{columns} 列被扰动压低"
        );
        assert!(
            raised > columns / 10,
            "只有 {raised}/{columns} 列被扰动抬高"
        );
    }

    #[test]
    fn sparse_caves_have_deep_roofs_and_rare_connected_openings() {
        let terrain = Terrain::new(42, MapKind::Natural);
        let mut caves = 0;
        let mut entrances = 0;
        let mut connected = false;
        let mut checked_protected = 0;
        let mut samples = 0;
        let mut islands = 0;
        for z in (-2048..2048).step_by(4) {
            for x in (-2048..2048).step_by(4) {
                let (wx, wz) = (x as f32, z as f32);
                samples += 1;
                islands += usize::from(terrain.island_envelope(wx, wz).is_some());
                if features::cave(42, wx, wz, 160, true).is_none() { continue; }
                let (h, allowed) = terrain.relief(wx, wz);
                if !allowed {
                    if checked_protected < 32 {
                        // 3D 扰动让整张地形都可能出现小空腔，但只发生在 height ± BAND 以内；
                        // 带以下仍然必然实心，这条不变量必须一直成立。
                        let s = terrain.generate_surface(ChunkPos::from_block(x, z));
                        let floor = h.saturating_sub(volume::BAND);
                        let column = |y| s.get(ChunkPos::local_x(x), y, ChunkPos::local_z(z));
                        assert!((0..floor).all(|y| column(y) != block::AIR));
                        checked_protected += 1;
                    }
                    continue;
                }
                let gap = features::cave(42, wx, wz, h, true).unwrap();
                caves += 1;
                if gap.end < h {
                    assert!(h - gap.end >= 30);
                    continue;
                }
                entrances += 1;
                if connected { continue; }
                let pos = ChunkPos::from_block(x, z);
                let surface = terrain.generate_surface(pos);
                let column = |y| surface.get(ChunkPos::local_x(x), y, ChunkPos::local_z(z));
                assert!((gap.start..h).all(|y| column(y) == block::AIR));
                // Follow the shaft sideways into a column with an intact roof.
                for (dx, dz) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                    let y = gap.start + 6;
                    for i in 1..=6 {
                        let (px, pz) = (x + dx*i, z + dz*i);
                        let s = terrain.generate_surface(ChunkPos::from_block(px, pz));
                        let at = |y| s.get(ChunkPos::local_x(px), y, ChunkPos::local_z(pz));
                        if at(y) != block::AIR { break; }
                        if at(y+20) != block::AIR { connected = true; break; }
                    }
                }
            }
        }
        assert!(connected && entrances > 0 && entrances * 50 < caves);
        assert_eq!(checked_protected, 32);
        assert!(caves * 50 < samples);
        assert!(islands > 0 && islands * 500 < samples);
    }

    #[test]
    fn density_grid_agrees_at_negative_chunk_border() {
        let noise = Perlin::new(19);
        let mut left = DensityGrid::new(&noise, -16, -32);
        let mut right = DensityGrid::new(&noise, 0, -32);
        for level in [0, 7, 26, 45, 64] {
            for z in 0..CHUNK_SIZE_Z {
                assert_eq!(
                    left.sample(CHUNK_SIZE_X, z, level),
                    right.sample(0, z, level)
                );
            }
        }
    }

    #[test]
    fn surface_matches_full_and_world_seeds_are_independent() {
        let pos = ChunkPos::new(-2, 1);
        let a = Terrain::new(1234, MapKind::Natural);
        let b = Terrain::new(1235, MapKind::Natural);
        let surface = a.generate_surface(pos);
        let other = b.generate_surface(pos);
        let full = a.generate_chunk(pos);
        assert!(
            (0..CHUNK_SIZE_Z)
                .any(|z| (0..CHUNK_SIZE_X).any(|x| surface.column(x, z) != other.column(x, z)))
        );
        assert!(surface.byte_size() < full.byte_size() / 8);
        assert_eq!(surface.max_y(), full.max_y());
        for y in 0..CHUNK_SIZE_Y {
            for z in 0..CHUNK_SIZE_Z {
                for x in 0..CHUNK_SIZE_X {
                    assert_eq!(surface.get(x, y, z), full.get(x, y, z));
                }
            }
        }
    }
}
