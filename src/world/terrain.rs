//! 地面保留 2D fBm 高度；3D 密度在地下挖出洞穴，在高空形成独立的实心区间。
//! 近景与远景从同一组区间生成，改变 LOD 不会重新定义哪里是空气。

use std::sync::OnceLock;

use crate::world::chunk::Chunk;
use crate::world::coords::{CHUNK_SIZE_X, CHUNK_SIZE_Y, CHUNK_SIZE_Z, ChunkPos};
use crate::world::noise::Perlin;
use crate::world::surface::{SolidSpan, SurfaceChunk};

const GRID: usize = 4;
const GRID_X: usize = CHUNK_SIZE_X / GRID + 1;
const GRID_Z: usize = CHUNK_SIZE_Z / GRID + 1;
const CAVE_FLOOR: usize = 6;
const CAVE_BAND: f32 = 0.17;
const ISLAND_GAP: usize = 14;
const ISLAND_DETAIL: f32 = 8.0;

static PERSISTENCE: OnceLock<f32> = OnceLock::new();

pub(super) struct Terrain {
    noise: Perlin,
    persistence: f32,
}

impl Terrain {
    pub(super) fn new(seed: u32) -> Self {
        let persistence = *PERSISTENCE.get_or_init(|| {
            std::env::var("MC_PERSISTENCE")
                .ok()
                .and_then(|value| value.parse::<f32>().ok())
                .filter(|value| value.is_finite())
                .unwrap_or(0.5)
                .clamp(0.1, 0.9)
        });
        Self {
            noise: Perlin::new(seed),
            persistence,
        }
    }

    fn ground_height(&self, x: f32, z: f32) -> usize {
        let base = self
            .noise
            .fbm(x * 0.0025, z * 0.0025, 5, 2.0, self.persistence);
        ((85.0 + base * 140.0).round() as usize).clamp(1, CHUNK_SIZE_Y - 1)
    }

    pub(super) fn generate_chunk(&self, pos: ChunkPos) -> Chunk {
        Chunk::from_surface(self.generate_surface(pos))
    }

    pub(super) fn generate_surface(&self, pos: ChunkPos) -> SurfaceChunk {
        let (ox, oz) = pos.origin();
        let mut field = DensityGrid::new(&self.noise, ox, oz);
        let mut surface = SurfaceChunk::new();
        let mut spans = Vec::new();
        for z in 0..CHUNK_SIZE_Z {
            for x in 0..CHUNK_SIZE_X {
                let (wx, wz) = ((ox + x as i32) as f32, (oz + z as i32) as f32);
                let height = self.ground_height(wx, wz);
                spans.clear();
                ground_spans(&mut field, x, z, height, &mut spans);

                let mask = self.noise.get(wx * 0.011 + 53.2, wz * 0.011 - 27.6);
                if mask > 0.18 {
                    let center = 178.0 + 24.0 * self.noise.get(wx * 0.004 - 16.5, wz * 0.004 + 7.1);
                    let thickness = ((mask - 0.23) * 57.0).min(23.0);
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
                surface.push_column(&spans);
            }
        }
        surface
    }
}

fn push_span(spans: &mut Vec<SolidSpan>, start: usize, end: usize, grassy: bool) {
    if start < end {
        spans.push(SolidSpan {
            start: start as u16,
            end: end as u16,
            grassy,
        });
    }
}

fn ground_spans(
    field: &mut DensityGrid<'_>,
    x: usize,
    z: usize,
    height: usize,
    spans: &mut Vec<SolidSpan>,
) {
    let mut start = Some(0);
    field.segments(x, z, CAVE_FLOOR, height, |ys, a, b, y0| {
        // 两条零等值带相交得到管状空洞；整段不可能入带时不逐层采样。
        if (0..2).any(|i| a[i].min(b[i]) >= CAVE_BAND || a[i].max(b[i]) <= -CAVE_BAND) {
            start.get_or_insert(ys.start);
            return;
        }
        for y in ys {
            let t = (y - y0) as f32 / GRID as f32;
            let cave = (0..2).all(|i| mix(a[i], b[i], t).abs() < CAVE_BAND);
            if cave {
                if let Some(lo) = start.take() {
                    push_span(spans, lo, y, false);
                }
            } else {
                start.get_or_insert(y);
            }
        }
    });
    if let Some(lo) = start {
        push_span(spans, lo, height, true);
    }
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
    fn terrain_generates_caves_entrances_and_detached_islands() {
        let terrain = Terrain {
            noise: Perlin::new(20261205),
            persistence: 0.5,
        };
        let mut caves = 0;
        let mut entrance_columns = 0;
        let mut islands = 0;
        for cz in -5..=5 {
            for cx in -5..=5 {
                let pos = ChunkPos::new(cx, cz);
                let (ox, oz) = pos.origin();
                let surface = terrain.generate_surface(pos);
                for z in 0..CHUNK_SIZE_Z {
                    for x in 0..CHUNK_SIZE_X {
                        let height =
                            terrain.ground_height((ox + x as i32) as f32, (oz + z as i32) as f32);
                        let spans = surface.column(x, z);
                        assert_eq!(spans[0].start, 0);
                        assert!(spans.windows(2).all(|pair| pair[0].end < pair[1].start));
                        caves += spans
                            .windows(2)
                            .filter(|pair| {
                                (pair[1].start as usize) < height
                                    && pair[1].start - pair[0].end >= 4
                            })
                            .count();
                        entrance_columns +=
                            usize::from(surface.get(x, height - 1, z) == block::AIR);
                        islands += spans
                            .iter()
                            .filter(|span| {
                                span.start as usize >= height + ISLAND_GAP
                                    && span.end - span.start >= 4
                            })
                            .count();
                    }
                }
            }
        }
        assert!(
            caves > 100 && entrance_columns > 100 && islands > 100,
            "caves={caves}, entrances={entrance_columns}, islands={islands}"
        );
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
        let a = Terrain::new(1234);
        let b = Terrain::new(1235);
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
