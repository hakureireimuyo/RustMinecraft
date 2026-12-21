//! 地表由平原、高原、山脊和谷线共同塑形；稀疏洞室按地貌筛选，空岛单独选址。
//! 粗生成页与远景瓦片共享地面、洞穴减法和空岛包络。

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use crate::block::{self, BlockId};
use crate::coords::{ChunkPos, GENERATION_PAGE_X, GENERATION_PAGE_Z};
use crate::noise::Perlin;
use crate::surface::{ColumnStep, SolidSpan, Surface, SurfaceChunk};
use crate::units::DEFAULT_WORLD_HEIGHT;
pub use biomes::Habitat;
pub use climate::Biome;
pub use features::CavePolicy;
use volume::Volume;

mod biomes;
mod cave;
mod climate;
mod density;
pub mod features;
mod island;
mod volume;
mod water;

pub const WORLD_SEED: u32 = 20261208;
/// 地表连续岩层向三维密度扰动过渡的上下带宽（方块）。
pub const DISTURBANCE_BAND: usize = volume::BAND;
pub const TREE_GRID: i32 = 9;
pub const TREE_MARGIN: i32 = 6;

/// 决定自然地形的参数；相同参数生成相同地形。
#[derive(Clone, Copy)]
pub struct TerrainConfig {
    pub seed: u32,
    pub persistence: f32,
    pub wobble: bool,
    pub height: usize,
    /// 强制单一群系地貌；`None` 按气候权重自然分布。
    pub biome: Option<Biome>,
}

impl TerrainConfig {
    pub fn from_seed(seed: u32) -> Self {
        Self {
            seed,
            persistence: 0.5,
            wobble: true,
            height: DEFAULT_WORLD_HEIGHT,
            biome: None,
        }
    }

    pub fn with_biome(mut self, biome: Option<Biome>) -> Self {
        self.biome = biome;
        self
    }

    pub fn with_height(mut self, height: usize) -> Self {
        assert!(
            crate::units::valid_world_height(height),
            "不支持的世界高度: {height}"
        );
        self.height = height;
        self
    }
}

#[derive(Clone)]
pub struct Terrain {
    pub config: TerrainConfig,
    noise: Perlin,
    /// 空岛候选格的群系判定缓存；结果只由种子和候选格决定，与调用顺序无关。
    island_cache: Arc<Mutex<HashMap<(i32, i32), Option<Surface>>>>,
}

pub struct ReliefInfo {
    pub water_level: usize,
    pub height: usize,
    pub cave_policy: CavePolicy,
    pub surface: Surface,
    pub biome: Biome,
    pub habitat: Habitat,
}

/// 地表局地气候，供天气和调试面板共用。雨量为长期值，雨带随时间移动。
#[derive(Clone, Copy, Default)]
pub struct Environment {
    pub elevation: f32,
    pub temperature_c: f32,
    pub humidity: f32,
    pub rainfall: f32,
    pub front: f32,
}

impl Terrain {
    pub fn new(config: TerrainConfig) -> Self {
        assert!(
            crate::units::valid_world_height(config.height),
            "不支持的世界高度: {}",
            config.height
        );
        Self {
            config,
            noise: Perlin::new(config.seed),
            island_cache: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub fn height(&self) -> usize {
        self.config.height
    }

    pub fn ground_height(&self, x: f32, z: f32) -> usize {
        self.relief(x, z).0
    }

    pub fn cloud_moisture(&self, x: f32, z: f32) -> f32 {
        let climate = climate::sample(&self.noise, x, z, self.config.biome);
        let weights = climate.weights;
        let dry = weights.get(Biome::Desert)
            + weights.get(Biome::Badlands)
            + weights.get(Biome::Volcanic);
        let marine = climate::marine_exposure(&self.noise, x, z, weights);
        let inland = 0.20 + 0.50 * climate.rainfall + 0.20 * climate.soil;
        let land_vapor = inland * (1.0 - 0.96 * dry);
        land_vapor + (1.0 - land_vapor) * marine
    }

    pub fn environment(&self, x: f32, z: f32, seconds: f32) -> Environment {
        let climate = climate::sample(&self.noise, x, z, self.config.biome);
        let site = self.relief_info(x, z);
        let elevation = site.height.max(site.water_level) as f32;
        let mut temperature_c =
            42.0 * climate.temperature - 6.0 - 0.018 * (elevation - 210.0).max(0.0);
        let mut humidity = 0.65 * climate.soil + 0.35 * climate.rainfall;
        if site.biome == Biome::Volcanic {
            let heat = match site.surface {
                Surface::SolidMagma => 28.0,
                Surface::Obsidian => 12.0,
                _ => 0.0,
            };
            temperature_c = 42.0 + 0.021 * elevation + heat;
            humidity *= 0.18;
        }
        // 旧版 30 分钟一天时锋面每 240 秒漂移一格；24 小时一天保持相同昼夜比例，
        // 因此改为每 11,520 秒漂移一格，避免天气系统仍按现实秒快速变化。
        let front = self
            .noise
            .get(x / 2800.0 - seconds / 11_520.0, z / 3300.0 + 14.3);
        Environment {
            elevation,
            temperature_c,
            humidity,
            rainfall: climate.rainfall,
            front,
        }
    }

    pub fn relief(&self, x: f32, z: f32) -> (usize, CavePolicy) {
        let r = self.relief_info(x, z);
        (r.height, r.cave_policy)
    }

    pub fn relief_info(&self, x: f32, z: f32) -> ReliefInfo {
        let b = biomes::sample(
            self.config.seed,
            &self.noise,
            self.config.persistence,
            self.config.biome,
            x,
            z,
        );
        water::shape(&self.noise, b, self.config.height)
    }

    pub fn generate_far_surface(&self, pos: ChunkPos, step: ColumnStep) -> SurfaceChunk {
        if step == ColumnStep::Exact {
            return self.generate_surface(pos);
        }
        let (ox, oz) = pos.origin();
        let mut surface = SurfaceChunk::at_step(step);
        let step = step as usize;
        let mut spans = Vec::with_capacity(3);
        for z in (0..GENERATION_PAGE_Z).step_by(step) {
            for x in (0..GENERATION_PAGE_X).step_by(step) {
                let wx = (ox + x as i32) as f32 + (step - 1) as f32 * 0.5;
                let wz = (oz + z as i32) as f32 + (step - 1) as f32 * 0.5;
                self.sample_far_column(wx, wz, step as i32, &mut spans);
                surface.push_column(&spans);
            }
        }
        surface
    }

    /// 粗生成页与远景瓦片共用的简化列。调用方决定采样位置，步长 1 也不展开完整密度场。
    /// 返回竖井是否穿过地面及扰动岩层。空岛单独叠加。
    pub fn sample_far_column(
        &self,
        wx: f32,
        wz: f32,
        step: i32,
        spans: &mut Vec<SolidSpan>,
    ) -> bool {
        let info = self.relief_info(wx, wz);
        let height = info.height;
        spans.clear();
        push_span(spans, 0, height, info.surface);
        let open = self.carve_sampled_cave(wx, wz, step, &info, spans);
        water::fill(spans, &info);
        self.append_sampled_island(wx, wz, height, spans);
        open
    }

    pub fn generate_surface(&self, pos: ChunkPos) -> SurfaceChunk {
        let (ox, oz) = pos.origin();
        let mut field = island::DensityGrid::new(&self.noise, ox, oz, self.config.height);
        let mut volume = self
            .config
            .wobble
            .then(|| Volume::new(&self.noise, ox, oz, self.config.height));
        let trees = self.trees_for_chunk(volume.as_mut(), ox, oz);
        let mut surface = SurfaceChunk::new();
        let mut spans = Vec::new();
        let mut ranges = Vec::new();
        for z in 0..GENERATION_PAGE_Z {
            for x in 0..GENERATION_PAGE_X {
                let (wx, wz) = ((ox + x as i32) as f32, (oz + z as i32) as f32);
                let info = self.relief_info(wx, wz);
                let height = info.height;
                spans.clear();

                // 有水的列沿用水床高度，保证两条生成路径共用同一岸线。
                if let Some(volume) = volume.as_mut().filter(|_| info.water_level == 0) {
                    volume.append_ground([x, z], &info, self.config.height, &mut ranges, &mut spans);
                } else {
                    push_span(&mut spans, 0, height, info.surface);
                }
                self.carve_exact_cave(wx, wz, &info, &mut spans);
                water::fill(&mut spans, &info);
                self.append_exact_island(&mut field, x, z, height, &mut spans);
                self.append_tree_spans(&trees, ox + x as i32, oz + z as i32, &mut spans);
                normalize_spans(&mut spans);
                surface.push_column(&spans);
            }
        }
        surface
    }

    fn trees_for_chunk(&self, mut volume: Option<&mut Volume<'_>>, ox: i32, oz: i32) -> Vec<Tree> {
        let min_x = (ox - TREE_MARGIN).div_euclid(TREE_GRID);
        let max_x = (ox + GENERATION_PAGE_X as i32 - 1 + TREE_MARGIN).div_euclid(TREE_GRID);
        let min_z = (oz - TREE_MARGIN).div_euclid(TREE_GRID);
        let max_z = (oz + GENERATION_PAGE_Z as i32 - 1 + TREE_MARGIN).div_euclid(TREE_GRID);
        let mut trees = Vec::new();

        for grid_z in min_z..=max_z {
            for grid_x in min_x..=max_x {
                let Some(mut tree) = self.tree_site(grid_x, grid_z) else {
                    continue;
                };
                let Some(base_y) =
                    self.tree_base(volume.as_deref_mut(), tree.x, tree.z, tree.base_y)
                else {
                    continue;
                };
                if base_y + tree.trunk_height + 2 < self.config.height {
                    tree.base_y = base_y;
                    trees.push(tree);
                }
            }
        }
        trees
    }

    // Shared deterministic placement. Each representation supplies its own support height.
    pub fn tree_site(&self, grid_x: i32, grid_z: i32) -> Option<Tree> {
        let hash = cell_hash(self.config.seed, grid_x, grid_z);
        if hash % 100 >= 48 {
            return None;
        }

        let x = grid_x * TREE_GRID + ((hash >> 8) % 5) as i32 - 2;
        let z = grid_z * TREE_GRID + ((hash >> 16) % 5) as i32 - 2;
        let wx = x as f32;
        let wz = z as f32;
        let (height, habitat) = self.plant_site(wx, wz)?;
        let threshold = (habitat.trees * 48.0).round() as u32;
        let trunk_height = 4 + ((hash >> 24) % 3) as usize;
        if hash % 100 >= threshold || height < 12 || height + trunk_height + 2 >= self.config.height
        {
            return None;
        }
        Some(Tree {
            x,
            z,
            base_y: height,
            trunk_height,
        })
    }

    /// 树干、草本和花田共用真实地表与坡度，独立于生成页的加载顺序。
    pub fn plant_site(&self, wx: f32, wz: f32) -> Option<(usize, Habitat)> {
        let info = self.relief_info(wx, wz);
        if !info.surface.supports_grass() || info.habitat.grass <= 0.0 {
            return None;
        }
        let height = info.height;
        let nearby = [
            self.ground_height(wx - 2.0, wz - 2.0),
            self.ground_height(wx + 2.0, wz - 2.0),
            self.ground_height(wx - 2.0, wz + 2.0),
            self.ground_height(wx + 2.0, wz + 2.0),
        ];
        let lowest = nearby.iter().copied().chain([height]).min().unwrap();
        let highest = nearby.iter().copied().chain([height]).max().unwrap();
        if highest - lowest > 6
            || features::cave(self.config.seed, wx, wz, height, info.cave_policy)
                .is_some_and(|gap| gap.end == height)
        {
            return None;
        }

        if self.island_envelope(wx, wz).is_some() {
            return None;
        }
        let mut habitat = info.habitat;
        let stable = 1.0 - density::smoothstep((highest - lowest) as f32, 1.0, 7.0);
        habitat.trees *= stable;
        habitat.lavender *= stable;
        habitat.grass *= stable.sqrt();
        Some((height, habitat))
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
        let hi = (height + volume::BAND).min(self.config.height);
        let (ox, oz) = volume.origin();
        let (lx, lz) = (wx - ox, wz - oz);
        if (0..GENERATION_PAGE_X as i32).contains(&lx)
            && (0..GENERATION_PAGE_Z as i32).contains(&lz)
        {
            return volume.top_solid(lx as usize, lz as usize, height as f32, lo, hi);
        }
        // 树冠会伸进邻区块，那些树干按它自己所在区块的网格求值。
        let pos = ChunkPos::from_block(wx, wz);
        let (ox, oz) = pos.origin();
        let mut neighbor = Volume::new(&self.noise, ox, oz, self.config.height);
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
                    Surface::Bare,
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
                    push_material_span(
                        spans,
                        y as usize,
                        y as usize + 1,
                        block::OAK_LEAVES,
                        Surface::Bare,
                    );
                }
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tree {
    pub x: i32,
    pub z: i32,
    pub base_y: usize,
    pub trunk_height: usize,
}

pub fn cell_hash(seed: u32, x: i32, z: i32) -> u32 {
    let mut hash =
        seed ^ (x as u32).wrapping_mul(0x9E37_79B9) ^ (z as u32).wrapping_mul(0x85EB_CA6B);
    hash ^= hash >> 16;
    hash = hash.wrapping_mul(0x7FEB_352D);
    hash ^= hash >> 15;
    hash = hash.wrapping_mul(0x846C_A68B);
    hash ^ (hash >> 16)
}

pub fn push_span(spans: &mut Vec<SolidSpan>, start: usize, end: usize, surface: Surface) {
    push_material_span(spans, start, end, block::STONE, surface);
}

fn push_material_span(
    spans: &mut Vec<SolidSpan>,
    start: usize,
    end: usize,
    base: BlockId,
    surface: Surface,
) {
    if start < end {
        spans.push(SolidSpan {
            start: u16::try_from(start).expect("世界高度不超过 u16"),
            end: u16::try_from(end).expect("世界高度不超过 u16"),
            base,
            surface,
        });
    }
}

fn normalize_spans(spans: &mut Vec<SolidSpan>) {
    spans.sort_unstable_by_key(|span| (span.start, span.end, span.base, span.surface));
    let mut write = 0;
    for read in 0..spans.len() {
        let span = spans[read];
        if write > 0 {
            let last = &mut spans[write - 1];
            // 相邻的同材质区间要并起来：区间之间只允许是空气。
            if span.start <= last.end && span.base == last.base {
                if span.end > last.end {
                    last.end = span.end;
                    last.surface = span.surface;
                } else {
                    last.end = last.end.max(span.end);
                    if last.surface == Surface::Bare {
                        last.surface = span.surface;
                    }
                }
                continue;
            }
        }
        spans[write] = span;
        write += 1;
    }
    spans.truncate(write);
}

#[cfg(test)]
mod tests;
