use std::time::Instant;

use bytemuck::{Pod, Zeroable};

use super::TerrainConfig;

const GRADIENTS: [(f32, f32); 8] = [
    (1.0, 0.0),
    (-1.0, 0.0),
    (0.0, 1.0),
    (0.0, -1.0),
    (0.707_106_77, 0.707_106_77),
    (-0.707_106_77, 0.707_106_77),
    (0.707_106_77, -0.707_106_77),
    (-0.707_106_77, -0.707_106_77),
];

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct TerrainVertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
}

#[derive(Clone, Debug)]
pub struct TerrainStats {
    pub seed: u32,
    pub cells: u32,
    pub extent: f32,
    pub relief: f32,
    pub frequency: f32,
    pub octaves: u32,
    pub persistence: f32,
    pub lacunarity: f32,
    pub ridge: f32,
    pub warp: f32,
    pub min_height: f32,
    pub max_height: f32,
    pub mean_height: f32,
    pub vertices: usize,
    pub triangles: usize,
    pub sampling_ms: f64,
    pub mesh_ms: f64,
}

impl TerrainStats {
    pub fn summary(&self) -> String {
        format!(
            "experiment=terrain hypothesis=seeded_heightfield seed={} cells={} extent={:.1} relief={:.1} frequency={:.3} octaves={} persistence={:.3} lacunarity={:.3} ridge={:.3} warp={:.3} height_range={:.1}..{:.1} mean_height={:.1} vertices={} triangles={} sampling_ms={:.2} mesh_ms={:.2}",
            self.seed,
            self.cells,
            self.extent,
            self.relief,
            self.frequency,
            self.octaves,
            self.persistence,
            self.lacunarity,
            self.ridge,
            self.warp,
            self.min_height,
            self.max_height,
            self.mean_height,
            self.vertices,
            self.triangles,
            self.sampling_ms,
            self.mesh_ms,
        )
    }
}

pub struct TerrainField {
    pub vertices: Vec<TerrainVertex>,
    pub indices: Vec<u32>,
    pub stats: TerrainStats,
}

/// Pure experimental height model. No world format, biomes, climate, water or block table.
pub fn build_field(config: &TerrainConfig) -> TerrainField {
    let started = Instant::now();
    let noise = HeightNoise::new(config.seed);
    let cells = config.cells as usize;
    let stride = cells + 1;
    let spacing = config.extent / config.cells as f32;
    let mut heights = Vec::with_capacity(stride * stride);
    let mut min_height = f32::INFINITY;
    let mut max_height = f32::NEG_INFINITY;
    let mut height_sum = 0.0f64;
    for iz in 0..=cells {
        let z = (iz as f32 - config.cells as f32 * 0.5) * spacing;
        for ix in 0..=cells {
            let x = (ix as f32 - config.cells as f32 * 0.5) * spacing;
            let height = noise.height(config, x, z);
            min_height = min_height.min(height);
            max_height = max_height.max(height);
            height_sum += f64::from(height);
            heights.push(height);
        }
    }
    let sampling_ms = started.elapsed().as_secs_f64() * 1000.0;

    let mesh_started = Instant::now();
    let mut vertices = Vec::with_capacity(stride * stride);
    for iz in 0..=cells {
        let z = (iz as f32 - config.cells as f32 * 0.5) * spacing;
        let z_before = iz.saturating_sub(1);
        let z_after = (iz + 1).min(cells);
        for ix in 0..=cells {
            let x = (ix as f32 - config.cells as f32 * 0.5) * spacing;
            let x_before = ix.saturating_sub(1);
            let x_after = (ix + 1).min(cells);
            let dx = (heights[iz * stride + x_after] - heights[iz * stride + x_before])
                / ((x_after - x_before) as f32 * spacing);
            let dz = (heights[z_after * stride + ix] - heights[z_before * stride + ix])
                / ((z_after - z_before) as f32 * spacing);
            let inv_length = 1.0 / (dx * dx + 1.0 + dz * dz).sqrt();
            vertices.push(TerrainVertex {
                position: [x, heights[iz * stride + ix], z],
                normal: [-dx * inv_length, inv_length, -dz * inv_length],
            });
        }
    }
    let mut indices = Vec::with_capacity(cells * cells * 6);
    for iz in 0..cells {
        for ix in 0..cells {
            let a = (iz * stride + ix) as u32;
            let b = ((iz + 1) * stride + ix) as u32;
            let c = ((iz + 1) * stride + ix + 1) as u32;
            let d = (iz * stride + ix + 1) as u32;
            indices.extend_from_slice(&[a, b, c, a, c, d]);
        }
    }
    let mesh_ms = mesh_started.elapsed().as_secs_f64() * 1000.0;
    let stats = TerrainStats {
        seed: config.seed,
        cells: config.cells,
        extent: config.extent,
        relief: config.relief,
        frequency: config.frequency,
        octaves: config.octaves,
        persistence: config.persistence,
        lacunarity: config.lacunarity,
        ridge: config.ridge,
        warp: config.warp,
        min_height,
        max_height,
        mean_height: (height_sum / heights.len() as f64) as f32,
        vertices: vertices.len(),
        triangles: indices.len() / 3,
        sampling_ms,
        mesh_ms,
    };
    TerrainField {
        vertices,
        indices,
        stats,
    }
}

struct HeightNoise {
    perm: [u8; 256],
}

impl HeightNoise {
    fn new(seed: u32) -> Self {
        let mut values: [u8; 256] = std::array::from_fn(|index| index as u8);
        let mut state = u64::from(seed).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0xD1B5_4A32_D192_ED03;
        for index in (1..256).rev() {
            state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut scrambled = state;
            scrambled = (scrambled ^ (scrambled >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            scrambled = (scrambled ^ (scrambled >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            scrambled ^= scrambled >> 31;
            values.swap(index, scrambled as usize % (index + 1));
        }
        Self { perm: values }
    }

    fn gradient_noise(&self, x: f32, y: f32) -> f32 {
        let x0 = x.floor() as i32;
        let y0 = y.floor() as i32;
        let xf = x - x.floor();
        let yf = y - y.floor();
        let xi = (x0 & 255) as usize;
        let yi = (y0 & 255) as usize;
        let x1 = (xi + 1) & 255;
        let y1 = (yi + 1) & 255;
        let corner = |ix: usize, iy: usize, dx: f32, dy: f32| {
            let hash = self.perm[(usize::from(self.perm[ix]) + iy) & 255];
            let (gx, gy) = GRADIENTS[usize::from(hash) & 7];
            dx * gx + dy * gy
        };
        let n00 = corner(xi, yi, xf, yf);
        let n10 = corner(x1, yi, xf - 1.0, yf);
        let n01 = corner(xi, y1, xf, yf - 1.0);
        let n11 = corner(x1, y1, xf - 1.0, yf - 1.0);
        let u = fade(xf);
        let v = fade(yf);
        (lerp(lerp(n00, n10, u), lerp(n01, n11, u), v) * std::f32::consts::SQRT_2).clamp(-1.0, 1.0)
    }

    fn height(&self, config: &TerrainConfig, x: f32, z: f32) -> f32 {
        let mut u = x / config.extent * config.frequency;
        let mut v = z / config.extent * config.frequency;
        if config.warp > 0.0 {
            let warp_x = self.gradient_noise(u * 0.67 + 17.3, v * 0.67 - 9.1);
            let warp_z = self.gradient_noise(u * 0.67 - 4.7, v * 0.67 + 13.6);
            u += warp_x * config.warp;
            v += warp_z * config.warp;
        }
        let smooth = self.fbm(u, v, config) * 0.5 + 0.5;
        let ridged = self.ridged(u, v, config);
        let shape = (smooth * (1.0 - config.ridge) + ridged * config.ridge).clamp(0.0, 1.0);
        let baseline = 4.0;
        baseline + shape.powf(1.35) * config.relief
    }

    fn fbm(&self, u: f32, v: f32, config: &TerrainConfig) -> f32 {
        let mut frequency = 1.0;
        let mut amplitude = 1.0;
        let mut sum = 0.0;
        let mut amplitude_sum = 0.0;
        for octave in 0..config.octaves {
            let offset = octave as f32;
            sum += self
                .gradient_noise(u * frequency + 31.7 * offset, v * frequency - 17.9 * offset)
                * amplitude;
            amplitude_sum += amplitude;
            frequency *= config.lacunarity;
            amplitude *= config.persistence;
        }
        sum / amplitude_sum
    }

    fn ridged(&self, u: f32, v: f32, config: &TerrainConfig) -> f32 {
        let mut frequency = 1.0;
        let mut amplitude = 1.0;
        let mut weight = 1.0f32;
        let mut sum = 0.0;
        let mut amplitude_sum = 0.0;
        for octave in 0..config.octaves {
            let offset = octave as f32;
            let n = self.gradient_noise(
                u * frequency + 11.2 * offset + 5.4,
                v * frequency + 7.3 * offset - 8.8,
            );
            let ridge = (1.0 - n.abs()).powi(2) * weight;
            weight = (ridge * 1.8).clamp(0.0, 1.0);
            sum += ridge * amplitude;
            amplitude_sum += amplitude;
            frequency *= config.lacunarity;
            amplitude *= config.persistence;
        }
        (sum / amplitude_sum).clamp(0.0, 1.0)
    }
}

fn fade(t: f32) -> f32 {
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

#[cfg(test)]
mod tests {
    use super::*;

    fn small(seed: u32) -> TerrainConfig {
        TerrainConfig {
            seed,
            cells: 32,
            octaves: 4,
            ..TerrainConfig::default()
        }
    }

    #[test]
    fn fixed_hypothesis_is_deterministic_and_seed_sensitive() {
        let config = small(42);
        let first = build_field(&config);
        let again = build_field(&config);
        let other = build_field(&small(43));
        assert_eq!(first.vertices, again.vertices);
        assert_eq!(first.indices, again.indices);
        assert_eq!(first.stats.min_height, again.stats.min_height);
        assert_ne!(first.vertices, other.vertices);
    }

    #[test]
    fn mesh_covers_the_grid_and_stays_inside_the_declared_relief() {
        let field = build_field(&small(42));
        assert_eq!(field.stats.vertices, 33 * 33);
        assert_eq!(field.stats.triangles, 32 * 32 * 2);
        assert_eq!(field.indices.len(), field.stats.triangles * 3);
        assert!(
            field
                .indices
                .iter()
                .all(|&index| (index as usize) < field.stats.vertices)
        );
        assert!(field.vertices.iter().all(|vertex| {
            vertex.position.iter().all(|value| value.is_finite())
                && (vertex.normal[1] > 0.0 && vertex.normal[1] <= 1.000_001)
        }));
        assert!(field.stats.min_height >= 4.0);
        assert!(field.stats.max_height <= field.stats.relief + 4.0);
        assert!(field.stats.max_height - field.stats.min_height > 1.0);
    }

    #[test]
    fn ridge_and_warp_are_real_controlled_variables() {
        let base = small(7);
        let ridged = TerrainConfig { ridge: 1.0, ..base };
        let warped = TerrainConfig { warp: 0.8, ..base };
        assert_ne!(build_field(&base).vertices, build_field(&ridged).vertices);
        assert_ne!(build_field(&base).vertices, build_field(&warped).vertices);
    }
}
