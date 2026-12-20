use std::time::Instant;

use bytemuck::{Pod, Zeroable};
use mc_terrain::block::{self, BlockId};
use mc_terrain::coords::ChunkPos;
use mc_terrain::surface::ColumnStep;
use mc_terrain::terrain::{Biome, Terrain, TerrainConfig, WORLD_SEED};
use mc_terrain::units::{DEFAULT_WORLD_HEIGHT, GENERATION_PAGE_X};

const CHUNKS_PER_SIZE_UNIT: u32 = 16;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TerrainPreviewSettings {
    pub seed: u32,
    pub world_height: usize,
    pub biome: Option<Biome>,
    pub persistence: f32,
    pub wobble: bool,
    pub size_multiplier: u32,
    pub column_step: ColumnStep,
}

impl Default for TerrainPreviewSettings {
    fn default() -> Self {
        Self {
            seed: WORLD_SEED,
            world_height: DEFAULT_WORLD_HEIGHT,
            biome: None,
            persistence: 0.5,
            wobble: true,
            size_multiplier: 1,
            column_step: ColumnStep::Four,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct TerrainVertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    pub color: [f32; 3],
}

#[derive(Clone, Debug)]
pub struct TerrainPreviewStats {
    pub seed: u32,
    pub world_height: usize,
    pub biome: Option<Biome>,
    pub persistence: f32,
    pub wobble: bool,
    pub blocks_across: u32,
    pub chunks_across: u32,
    pub column_step: u8,
    pub grid_cells: u32,
    pub sampled_columns: usize,
    pub surface_cells: usize,
    pub water_cells: usize,
    pub min_height: u16,
    pub max_height: u16,
    pub mean_height: f32,
    pub vertices: usize,
    pub triangles: usize,
    pub generation_ms: f64,
    pub mesh_ms: f64,
}

impl TerrainPreviewStats {
    pub fn summary(&self) -> String {
        format!(
            "space=terrain generator=mc-terrain seed={} world_height={} biome={} persistence={:.3} wobble={} blocks={} chunks={} step={} grid={} sampled_columns={} surface_cells={} water_cells={} height_range={}..{} mean_height={:.1} vertices={} triangles={} generation_ms={:.2} mesh_ms={:.2}",
            self.seed,
            self.world_height,
            self.biome.map_or("natural", Biome::name),
            self.persistence,
            self.wobble,
            self.blocks_across,
            self.chunks_across,
            self.column_step,
            self.grid_cells,
            self.sampled_columns,
            self.surface_cells,
            self.water_cells,
            self.min_height,
            self.max_height,
            self.mean_height,
            self.vertices,
            self.triangles,
            self.generation_ms,
            self.mesh_ms,
        )
    }
}

pub struct TerrainPreview {
    pub vertices: Vec<TerrainVertex>,
    pub indices: Vec<u32>,
    pub stats: TerrainPreviewStats,
}

#[derive(Clone, Copy, Default)]
struct TopCell {
    height: u16,
    material: BlockId,
}

/// Runs the production generator and turns its actual sampled columns into a display mesh.
/// The output stays on CPU so the same preview can feed wgpu, headless tests or image exporters.
pub fn build_preview(settings: TerrainPreviewSettings) -> TerrainPreview {
    assert!(
        (1..=8).contains(&settings.size_multiplier),
        "preview size must be 1x..=8x"
    );
    let generation_started = Instant::now();
    let terrain = Terrain::new(TerrainConfig {
        seed: settings.seed,
        persistence: settings.persistence,
        wobble: settings.wobble,
        height: settings.world_height,
        biome: settings.biome,
    });
    let chunks_across = settings.size_multiplier * CHUNKS_PER_SIZE_UNIT;
    let half_chunks = (chunks_across / 2) as i32;
    let step = settings.column_step.step() as usize;
    let blocks_across = chunks_across * GENERATION_PAGE_X as u32;
    let origin = -(blocks_across as i32) / 2;
    let grid = blocks_across as usize / step;
    let mut cells = vec![TopCell::default(); grid * grid];
    let mut sampled_columns = 0usize;

    for cz in -half_chunks..half_chunks {
        for cx in -half_chunks..half_chunks {
            let surface = terrain.generate_far_surface(ChunkPos::new(cx, cz), settings.column_step);
            let (ox, oz) = ChunkPos::new(cx, cz).origin();
            for (local_x, local_z, _width, spans) in surface.sampled_columns() {
                sampled_columns += 1;
                let Some(top) = spans.last() else {
                    continue;
                };
                if top.end == 0 {
                    continue;
                }
                let gx = (ox + local_x as i32 - origin) as usize / step;
                let gz = (oz + local_z as i32 - origin) as usize / step;
                debug_assert!(gx < grid && gz < grid);
                cells[gz * grid + gx] = TopCell {
                    height: top.end,
                    material: top.material(top.end - 1),
                };
            }
        }
    }
    let generation_ms = generation_started.elapsed().as_secs_f64() * 1000.0;

    let mesh_started = Instant::now();
    let mut vertices = Vec::new();
    let mut indices = Vec::new();
    let mut surface_cells = 0usize;
    let mut water_cells = 0usize;
    let mut min_height = u16::MAX;
    let mut max_height = 0u16;
    let mut height_sum = 0u64;
    let size = step as f32;
    let face_normal = |direction: (i32, i32)| match direction {
        (1, 0) => [1.0, 0.0, 0.0],
        (-1, 0) => [-1.0, 0.0, 0.0],
        (0, 1) => [0.0, 0.0, 1.0],
        _ => [0.0, 0.0, -1.0],
    };

    for gz in 0..grid {
        for gx in 0..grid {
            let cell = cells[gz * grid + gx];
            if cell.height == 0 {
                continue;
            }
            surface_cells += 1;
            water_cells += usize::from(cell.material == block::WATER);
            min_height = min_height.min(cell.height);
            max_height = max_height.max(cell.height);
            height_sum += u64::from(cell.height);

            let x0 = origin as f32 + (gx * step) as f32;
            let z0 = origin as f32 + (gz * step) as f32;
            let (x1, z1) = (x0 + size, z0 + size);
            let y = cell.height as f32;
            let top_color = linear_rgb(block::info(cell.material).color);
            push_quad(
                &mut vertices,
                &mut indices,
                [[x0, y, z0], [x1, y, z0], [x1, y, z1], [x0, y, z1]],
                [0.0, 1.0, 0.0],
                top_color,
            );

            for direction in [(-1, 0), (1, 0), (0, -1), (0, 1)] {
                let nx = gx as i32 + direction.0;
                let nz = gz as i32 + direction.1;
                let neighbor = if nx < 0 || nz < 0 || nx >= grid as i32 || nz >= grid as i32 {
                    0
                } else {
                    cells[nz as usize * grid + nx as usize].height
                };
                if neighbor >= cell.height {
                    continue;
                }
                let low = neighbor as f32;
                let quad = match direction {
                    (1, 0) => [[x1, low, z0], [x1, y, z0], [x1, y, z1], [x1, low, z1]],
                    (-1, 0) => [[x0, low, z0], [x0, low, z1], [x0, y, z1], [x0, y, z0]],
                    (0, 1) => [[x0, low, z1], [x1, low, z1], [x1, y, z1], [x0, y, z1]],
                    _ => [[x0, low, z0], [x0, y, z0], [x1, y, z0], [x1, low, z0]],
                };
                push_quad(
                    &mut vertices,
                    &mut indices,
                    quad,
                    face_normal(direction),
                    top_color,
                );
            }
        }
    }
    let mesh_ms = mesh_started.elapsed().as_secs_f64() * 1000.0;
    if surface_cells == 0 {
        min_height = 0;
    }
    let mean_height = if surface_cells == 0 {
        0.0
    } else {
        height_sum as f32 / surface_cells as f32
    };
    let stats = TerrainPreviewStats {
        seed: settings.seed,
        world_height: settings.world_height,
        biome: settings.biome,
        persistence: settings.persistence,
        wobble: settings.wobble,
        blocks_across,
        chunks_across,
        column_step: settings.column_step.step(),
        grid_cells: grid as u32,
        sampled_columns,
        surface_cells,
        water_cells,
        min_height,
        max_height,
        mean_height,
        vertices: vertices.len(),
        triangles: indices.len() / 3,
        generation_ms,
        mesh_ms,
    };
    TerrainPreview {
        vertices,
        indices,
        stats,
    }
}

fn push_quad(
    vertices: &mut Vec<TerrainVertex>,
    indices: &mut Vec<u32>,
    positions: [[f32; 3]; 4],
    normal: [f32; 3],
    color: [f32; 3],
) {
    let base = vertices.len() as u32;
    vertices.extend(positions.map(|position| TerrainVertex {
        position,
        normal,
        color,
    }));
    indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
}

fn linear_rgb(rgb: [u8; 3]) -> [f32; 3] {
    rgb.map(|channel| (channel as f32 / 255.0).powf(2.2))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tiny(seed: u32) -> TerrainPreviewSettings {
        TerrainPreviewSettings {
            seed,
            column_step: ColumnStep::Eight,
            ..TerrainPreviewSettings::default()
        }
    }

    #[test]
    fn real_generator_preview_is_deterministic_and_seed_sensitive() {
        let first = build_preview(tiny(42));
        let again = build_preview(tiny(42));
        let other = build_preview(tiny(43));
        assert_eq!(first.stats.sampled_columns, 1024);
        assert_eq!(first.stats.surface_cells, 1024);
        assert_eq!(first.vertices, again.vertices);
        assert_eq!(first.indices, again.indices);
        assert_eq!(first.stats.min_height, again.stats.min_height);
        assert!(first.stats.max_height > first.stats.min_height);
        assert_ne!(first.vertices, other.vertices);
    }

    #[test]
    fn preview_reports_physical_limits_and_valid_geometry() {
        let preview = build_preview(tiny(WORLD_SEED));
        assert_eq!(preview.indices.len() % 6, 0);
        assert_eq!(preview.stats.triangles, preview.indices.len() / 3);
        assert!(preview.stats.water_cells <= preview.stats.surface_cells);
        assert!(preview.stats.max_height as usize <= preview.stats.world_height);
        assert!(preview.vertices.iter().all(|vertex| {
            vertex.position.iter().all(|value| value.is_finite())
                && vertex.color.iter().all(|value| (0.0..=1.0).contains(value))
        }));
        assert!(preview.stats.triangles > preview.stats.surface_cells);
    }
}
