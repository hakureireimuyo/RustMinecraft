//! 空岛以世界候选格选址。精细页和粗采样共享群系裁决、包络与挖洞前的地面基准。
use super::features::candidate_offset;
use super::{
    Biome, GENERATION_PAGE_X, GENERATION_PAGE_Z, Perlin, SolidSpan, Surface, Terrain, climate,
    push_span,
};

pub const ISLAND_CELL: f32 = 768.0;
const ISLAND_SEED: u32 = 0x79d2_1395;

const GRID: usize = 4;
const GRID_X: usize = GENERATION_PAGE_X / GRID + 1;
const GRID_Z: usize = GENERATION_PAGE_Z / GRID + 1;
pub(super) const ISLAND_GAP: usize = 14;
const ISLAND_DETAIL: f32 = 8.0;

#[derive(Clone, Copy)]
pub struct IslandSite {
    pub center_x: f32,
    pub center_z: f32,
    pub center_y: f32,
    pub radius_x: f32,
    pub radius_z: f32,
}

pub fn island_cell(x: f32, z: f32) -> (i32, i32) {
    (
        (x / ISLAND_CELL).floor() as i32,
        (z / ISLAND_CELL).floor() as i32,
    )
}

pub fn island_site(seed: u32, cx: i32, cz: i32) -> Option<IslandSite> {
    let (hash, dx, dz) = candidate_offset(seed ^ ISLAND_SEED, cx, cz, ISLAND_CELL, 8)?;
    Some(IslandSite {
        center_x: cx as f32 * ISLAND_CELL + dx,
        center_z: cz as f32 * ISLAND_CELL + dz,
        center_y: 365.0 + (hash >> 27) as f32,
        radius_x: 40.0,
        radius_z: 30.0,
    })
}

pub fn island(seed: u32, x: f32, z: f32) -> Option<(f32, f32)> {
    let (cx, cz) = island_cell(x, z);
    let site = island_site(seed, cx, cz)?;
    let r2 = ((x - site.center_x) / site.radius_x).powi(2)
        + ((z - site.center_z) / site.radius_z).powi(2);
    (r2 < 1.0).then(|| (site.center_y, 22.0 * (1.0 - r2)))
}

impl Terrain {
    pub(super) fn island_envelope(&self, wx: f32, wz: f32) -> Option<(f32, f32, Surface)> {
        let (cx, cz) = island_cell(wx, wz);
        let surface = {
            let cached = self
                .island_cache
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .get(&(cx, cz))
                .copied();
            match cached {
                Some(value) => value,
                None => {
                    let value = self.compute_island_decision(cx, cz);
                    self.island_cache
                        .lock()
                        .unwrap_or_else(|poison| poison.into_inner())
                        .insert((cx, cz), value);
                    value
                }
            }
        }?;
        let (center, thickness) = island(self.config.seed, wx, wz)?;
        Some((center, thickness, surface))
    }

    fn compute_island_decision(&self, cx: i32, cz: i32) -> Option<Surface> {
        let site = island_site(self.config.seed, cx, cz)?;
        let surface = match climate::sample_with(
            &self.noise,
            &self.config.foundation,
            site.center_x,
            site.center_z,
            self.config.biome,
        )
        .weights
        .dominant()
        .0
        {
            Biome::Alpine => Surface::Snow,
            Biome::Steppe | Biome::Karst => Surface::DryGrass,
            Biome::Plains | Biome::Forest | Biome::Marsh => Surface::Grass,
            Biome::Desert | Biome::Volcanic | Biome::Badlands => return None,
        };
        let min_x = (site.center_x - site.radius_x).floor() as i32;
        let max_x = (site.center_x + site.radius_x).ceil() as i32;
        let min_z = (site.center_z - site.radius_z).floor() as i32;
        let max_z = (site.center_z + site.radius_z).ceil() as i32;
        for z in min_z..=max_z {
            for x in min_x..=max_x {
                let dx = (x as f32 - site.center_x) / site.radius_x;
                let dz = (z as f32 - site.center_z) / site.radius_z;
                if dx * dx + dz * dz >= 1.0 {
                    continue;
                }
                let biome = climate::sample_with(
                    &self.noise,
                    &self.config.foundation,
                    x as f32,
                    z as f32,
                    self.config.biome,
                )
                .weights
                .dominant()
                .0;
                if matches!(biome, Biome::Desert | Biome::Volcanic | Biome::Badlands) {
                    return None;
                }
            }
        }
        Some(surface)
    }

    pub(super) fn append_sampled_island(
        &self,
        wx: f32,
        wz: f32,
        height: usize,
        spans: &mut Vec<SolidSpan>,
    ) {
        // 岛底间距以挖洞前的基准高度计算，避免岛体随洞底下沉。
        if let Some((center, thickness, surface)) = self.island_envelope(wx, wz) {
            let lo = ((center - thickness / 0.72).floor() as usize + 1)
                .max(height + ISLAND_GAP)
                .max(spans.last().unwrap().end as usize);
            let hi = ((center + thickness / 1.5).ceil() as usize).min(self.config.height);
            push_span(spans, lo, hi, surface);
        }
    }

    pub(super) fn append_exact_island(
        &self,
        field: &mut DensityGrid<'_>,
        x: usize,
        z: usize,
        height: usize,
        spans: &mut Vec<SolidSpan>,
    ) {
        let wx = (field.origin.0 + x as i32) as f32;
        let wz = (field.origin.1 + z as i32) as f32;
        let Some((center, thickness, surface)) = self.island_envelope(wx, wz) else {
            return;
        };
        let min_y = height + ISLAND_GAP;
        let world_height = self.config.height;
        // 上缘平缓、下缘向中心收拢；只采样密度可能为正的高度带。
        let reach = thickness + ISLAND_DETAIL;
        let lo = min_y.max((center - reach / 0.72).floor() as usize);
        let hi = world_height.min((center + reach / 1.5).ceil() as usize + 1);
        let mut start = None;
        field.segments(x, z, lo, hi, |ys, a, b, y0| {
            for y in ys {
                let dy = y as f32 - center;
                let taper = (dy * 1.5).max(-dy * 0.72);
                let detail = mix(a, b, (y - y0) as f32 / GRID as f32);
                if thickness + detail * ISLAND_DETAIL > taper {
                    start.get_or_insert(y);
                } else if let Some(lo) = start.take() {
                    push_span(spans, lo, y, surface);
                }
            }
        });
        if let Some(lo) = start {
            push_span(spans, lo, hi, surface);
        }
    }
}

type Layer = [[f32; GRID_X]; GRID_Z];

pub(super) struct DensityGrid<'a> {
    noise: &'a Perlin,
    origin: (i32, i32),
    layers: Vec<Option<Layer>>,
}

impl<'a> DensityGrid<'a> {
    pub(super) fn new(noise: &'a Perlin, ox: i32, oz: i32, height: usize) -> Self {
        Self {
            noise,
            origin: (ox, oz),
            layers: vec![None; height / GRID + 1],
        }
    }

    fn sample(&mut self, x: usize, z: usize, level: usize) -> f32 {
        // 网格对齐到世界坐标，相邻区块会独立算出相同的边缘网格点。
        let layer = self.layers[level].get_or_insert_with(|| {
            let y = (level * GRID) as f32;
            std::array::from_fn(|z| {
                std::array::from_fn(|x| {
                    let wx = (self.origin.0 + (x * GRID) as i32) as f32;
                    let wz = (self.origin.1 + (z * GRID) as i32) as f32;
                    self.noise.get3(wx * 0.025 + 11.3, y * 0.031 - 21.8, wz * 0.025 + 38.4)
                })
            })
        });
        let (gx, gz) = (x / GRID, z / GRID);
        let (tx, tz) = (
            (x % GRID) as f32 / GRID as f32,
            (z % GRID) as f32 / GRID as f32,
        );
        let (nx, nz) = ((gx + 1).min(GRID_X - 1), (gz + 1).min(GRID_Z - 1));
        mix(
            mix(layer[gz][gx], layer[gz][nx], tx),
            mix(layer[nz][gx], layer[nz][nx], tx),
            tz,
        )
    }

    fn segments(
        &mut self,
        x: usize,
        z: usize,
        lo: usize,
        hi: usize,
        mut visit: impl FnMut(std::ops::Range<usize>, f32, f32, usize),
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

    #[test]
    fn density_grid_agrees_at_negative_chunk_border() {
        let noise = Perlin::new(19);
        let mut left = DensityGrid::new(&noise, -16, -32, crate::units::DEFAULT_WORLD_HEIGHT);
        let mut right = DensityGrid::new(&noise, 0, -32, crate::units::DEFAULT_WORLD_HEIGHT);
        for level in [0, 7, 26, 45, 64] {
            for z in 0..GENERATION_PAGE_Z {
                assert_eq!(
                    left.sample(GENERATION_PAGE_X, z, level),
                    right.sample(0, z, level)
                );
            }
        }
    }
}
