use bytemuck::{Pod, Zeroable};
use glam::Vec3;

/// Fine-grid envelope of one cloud prototype; the three layers share this origin.
pub const GRID_X: usize = 48;
pub const GRID_Y: usize = 28;
pub const GRID_Z: usize = 36;
pub const BASE_HEIGHT: f32 = 22.0;
pub const SPACING: f32 = 68.0;

const WIDTH: f32 = GRID_X as f32;
const DEPTH: f32 = GRID_Z as f32;

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct CloudVertex {
    pub position: [f32; 3],
    pub color: [f32; 4],
}

#[derive(Clone, Debug, PartialEq)]
struct Grid {
    nx: usize,
    ny: usize,
    nz: usize,
    cell: f32,
    solid: Vec<bool>,
}

impl Grid {
    fn new(nx: usize, ny: usize, nz: usize, cell: f32) -> Self {
        Self {
            nx,
            ny,
            nz,
            cell,
            solid: vec![false; nx * ny * nz],
        }
    }

    fn index(&self, ix: usize, iy: usize, iz: usize) -> usize {
        (iy * self.nz + iz) * self.nx + ix
    }

    fn solid(&self, ix: isize, iy: isize, iz: isize) -> bool {
        if ix < 0
            || iy < 0
            || iz < 0
            || ix >= self.nx as isize
            || iy >= self.ny as isize
            || iz >= self.nz as isize
        {
            return false;
        }
        self.solid[self.index(ix as usize, iy as usize, iz as usize)]
    }

    fn blocks(&self) -> usize {
        self.solid.iter().filter(|&&value| value).count()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct CloudModel {
    layers: Vec<Grid>,
    pub stats: CloudStats,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CloudStats {
    pub blocks: usize,
    pub coarse_blocks: usize,
    pub medium_blocks: usize,
    pub fine_blocks: usize,
    pub faces: usize,
    pub top_height: f32,
}

pub struct SceneMesh {
    pub vertices: Vec<CloudVertex>,
    pub indices: Vec<u32>,
    pub clouds: Vec<CloudStats>,
}

#[derive(Clone, Copy, Debug)]
struct Dome {
    cx: f32,
    cz: f32,
    rx: f32,
    rz: f32,
    ry: f32,
}

#[derive(Clone, Copy, Debug)]
struct Blob {
    x: f32,
    y: f32,
    z: f32,
    rx: f32,
    ry: f32,
    rz: f32,
}

struct Rng(u64);

impl Rng {
    fn new(seed: u32) -> Self {
        Self(u64::from(seed).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0xD1B5_4A32_D192_ED03)
    }

    fn next_u32(&mut self) -> u32 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut value = self.0;
        value = (value ^ (value >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        value = (value ^ (value >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        ((value ^ (value >> 31)) >> 32) as u32
    }

    fn unit(&mut self) -> f32 {
        (self.next_u32() >> 8) as f32 / 16_777_216.0
    }

    fn range(&mut self, low: f32, high: f32) -> f32 {
        low + (high - low) * self.unit()
    }
}

fn lattice(ix: i32, iz: i32, seed: u32) -> f32 {
    let mut value = u64::from(seed)
        ^ (ix as i64 as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
        ^ (iz as i64 as u64).wrapping_mul(0xD1B5_4A32_D192_ED03);
    value = (value ^ (value >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    value = (value ^ (value >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    (((value ^ (value >> 31)) >> 40) as f32) / 16_777_216.0
}

fn value_noise(x: f32, z: f32, seed: u32) -> f32 {
    let ix = x.floor() as i32;
    let iz = z.floor() as i32;
    let fx = x - x.floor();
    let fz = z - z.floor();
    let ux = fx * fx * (3.0 - 2.0 * fx);
    let uz = fz * fz * (3.0 - 2.0 * fz);
    let a = lattice(ix, iz, seed);
    let b = lattice(ix + 1, iz, seed);
    let c = lattice(ix, iz + 1, seed);
    let d = lattice(ix + 1, iz + 1, seed);
    let top = a + (b - a) * ux;
    let bottom = c + (d - c) * ux;
    top + (bottom - top) * uz
}

fn dome_height(domes: &[Dome], x: f32, z: f32) -> f32 {
    let mut height = 0.0f32;
    for dome in domes {
        let dx = (x - dome.cx) / dome.rx;
        let dz = (z - dome.cz) / dome.rz;
        let q = dx * dx + dz * dz;
        if q < 1.0 {
            height = height.max(dome.ry * (1.0 - q).sqrt());
        }
    }
    height
}

fn eroded_height(domes: &[Dome], x: f32, z: f32, seed: u32, erosion: f32) -> f32 {
    let height = dome_height(domes, x, z);
    if height <= 0.0 || erosion <= 0.0 {
        return height;
    }
    let rough = 0.65 * value_noise(x * 0.11 + 11.3, z * 0.11 - 4.7, seed)
        + 0.35 * value_noise(x * 0.27 - 2.1, z * 0.27 + 8.9, seed ^ 0x9E37_79B9);
    (height - erosion * (0.2 + 0.8 * rough) * 4.0).max(0.0)
}

fn cell_center(index: usize, count: usize, cell: f32) -> f32 {
    (index as f32 + 0.5) * cell - count as f32 * cell * 0.5
}

fn rasterize_domes(domes: &[Dome], cell: f32, seed: u32, erosion: f32) -> Grid {
    let nx = (GRID_X as f32 / cell) as usize;
    let ny = (GRID_Y as f32 / cell) as usize;
    let nz = (GRID_Z as f32 / cell) as usize;
    let mut grid = Grid::new(nx, ny, nz, cell);
    for iz in 0..nz {
        let z = cell_center(iz, nz, cell);
        for ix in 0..nx {
            let x = cell_center(ix, nx, cell);
            let height = eroded_height(domes, x, z, seed, erosion);
            for iy in 0..ny {
                let y = (iy as f32 + 0.5) * cell;
                if y < height {
                    let index = grid.index(ix, iy, iz);
                    grid.solid[index] = true;
                }
            }
        }
    }
    grid
}

fn rasterize_blobs(blobs: &[Blob], cell: f32) -> Grid {
    let nx = (GRID_X as f32 / cell) as usize;
    let ny = (GRID_Y as f32 / cell) as usize;
    let nz = (GRID_Z as f32 / cell) as usize;
    let mut grid = Grid::new(nx, ny, nz, cell);
    for iy in 0..ny {
        let y = (iy as f32 + 0.5) * cell;
        for iz in 0..nz {
            let z = cell_center(iz, nz, cell);
            for ix in 0..nx {
                let x = cell_center(ix, nx, cell);
                if blobs.iter().any(|blob| {
                    let dx = (x - blob.x) / blob.rx;
                    let dy = (y - blob.y) / blob.ry;
                    let dz = (z - blob.z) / blob.rz;
                    dx * dx + dy * dy + dz * dz < 1.0
                }) {
                    let index = grid.index(ix, iy, iz);
                    grid.solid[index] = true;
                }
            }
        }
    }
    grid
}

fn top_of(grid: &Grid) -> f32 {
    let mut top = 0.0f32;
    for iy in 0..grid.ny {
        if grid.solid[iy * grid.nz * grid.nx..(iy + 1) * grid.nz * grid.nx]
            .iter()
            .any(|&value| value)
        {
            top = (iy + 1) as f32 * grid.cell;
        }
    }
    top
}

fn count_faces(grid: &Grid) -> usize {
    let mut faces = 0;
    for iy in 0..grid.ny {
        for iz in 0..grid.nz {
            for ix in 0..grid.nx {
                if !grid.solid[grid.index(ix, iy, iz)] {
                    continue;
                }
                for (normal, _) in FACES {
                    if !grid.solid(
                        ix as isize + normal[0] as isize,
                        iy as isize + normal[1] as isize,
                        iz as isize + normal[2] as isize,
                    ) {
                        faces += 1;
                    }
                }
            }
        }
    }
    faces
}

/// One cloud is made of three nested block scales:
/// - 4-unit blocks: the broad dome body and shoulder;
/// - 2-unit blocks: puffs seated on the dome surfaces;
/// - 1-unit blocks: fine bumps on the crest and rim.
pub fn generate_cloud(seed: u32, erosion: f32) -> CloudModel {
    let mut rng = Rng::new(seed);
    let main_rx = rng.range(12.0, 15.0);
    let main_rz = rng.range(9.0, 11.5);
    let main_ry = rng.range(14.0, 17.0);
    let main_cx = rng.range(-1.5, 1.5);
    let main_cz = rng.range(-1.0, 1.0);
    let main = Dome {
        cx: main_cx,
        cz: main_cz,
        rx: main_rx,
        rz: main_rz,
        ry: main_ry,
    };
    let mut domes = vec![main];

    let side_count = 4 + rng.next_u32() % 2;
    for index in 0..side_count {
        let angle =
            (index as f32 + rng.range(-0.3, 0.3)) * std::f32::consts::TAU / side_count as f32;
        let reach = rng.range(0.55, 0.85);
        let rx = rng.range(5.5, 8.0);
        let rz = rng.range(4.5, 6.5);
        let ry = main.ry * rng.range(0.62, 0.92);
        let cx =
            (main.cx + angle.cos() * main.rx * reach).clamp(-(WIDTH * 0.5 - rx), WIDTH * 0.5 - rx);
        let cz =
            (main.cz + angle.sin() * main.rz * reach).clamp(-(DEPTH * 0.5 - rz), DEPTH * 0.5 - rz);
        domes.push(Dome { cx, cz, rx, rz, ry });
    }

    let tower_count = 2 + rng.next_u32() % 2;
    for _ in 0..tower_count {
        let angle = rng.range(0.0, std::f32::consts::TAU);
        let reach = rng.range(0.10, 0.55);
        let rx = rng.range(4.0, 6.5);
        let rz = rng.range(3.2, 5.2);
        let ry = rng.range(15.5, 21.0);
        let cx = main.cx + angle.cos() * main.rx * reach;
        let cz = main.cz + angle.sin() * main.rz * reach;
        domes.push(Dome { cx, cz, rx, rz, ry });
    }

    let mut medium_blobs = Vec::new();
    let medium_count = 6 + rng.next_u32() % 3;
    for _ in 0..medium_count {
        let angle = rng.range(0.0, std::f32::consts::TAU);
        let radial = rng.range(0.42, 0.92);
        let x = main.cx + angle.cos() * main.rx * radial;
        let z = main.cz + angle.sin() * main.rz * radial;
        let height = eroded_height(&domes, x, z, seed, erosion);
        if height < 4.0 {
            continue;
        }
        let rx = rng.range(3.0, 5.0);
        let rz = rng.range(2.6, 4.2);
        let ry = rng.range(2.4, 4.0);
        let lift = rng.range(0.8, ry * 0.8 + 0.4);
        medium_blobs.push(Blob {
            x,
            y: height - ry + lift,
            z,
            rx,
            ry,
            rz,
        });
    }
    for _ in 0..(1 + rng.next_u32() % 2) {
        let angle = rng.range(0.0, std::f32::consts::TAU);
        let rx = rng.range(2.6, 4.2);
        let rz = rng.range(2.2, 3.6);
        let ry = rng.range(2.4, 4.4);
        let reach = main.rx * rng.range(0.86, 1.02);
        let x = (main.cx + angle.cos() * reach).clamp(-(WIDTH * 0.5 - rx), WIDTH * 0.5 - rx);
        let z = (main.cz + angle.sin() * main.rz * rng.range(0.82, 1.0))
            .clamp(-(DEPTH * 0.5 - rz), DEPTH * 0.5 - rz);
        medium_blobs.push(Blob {
            x,
            y: ry * 0.65,
            z,
            rx,
            ry,
            rz,
        });
    }

    let mut fine_blobs = Vec::new();
    let fine_count = 12 + rng.next_u32() % 6;
    for _ in 0..fine_count {
        let angle = rng.range(0.0, std::f32::consts::TAU);
        let radial = rng.range(0.30, 0.98);
        let mut x = main.cx + angle.cos() * main.rx * radial;
        let mut z = main.cz + angle.sin() * main.rz * radial;
        let mut height = eroded_height(&domes, x, z, seed, erosion);
        if height < 5.0 {
            continue;
        }
        if !medium_blobs.is_empty() && rng.unit() < 0.45 {
            let source = medium_blobs[rng.next_u32() as usize % medium_blobs.len()];
            let local_angle = rng.range(0.0, std::f32::consts::TAU);
            let radial = rng.range(0.0, 0.65);
            let sx = source.x + local_angle.cos() * source.rx * radial;
            let sz = source.z + local_angle.sin() * source.rz * radial;
            let q = ((sx - source.x) / source.rx).powi(2) + ((sz - source.z) / source.rz).powi(2);
            let surface = source.y + source.ry * (1.0 - q).max(0.0).sqrt();
            if surface > height {
                height = surface;
                x = sx;
                z = sz;
            }
        }
        let rx = rng.range(1.4, 2.6);
        let rz = rng.range(1.2, 2.3);
        let ry = rng.range(1.2, 2.4);
        let lift = rng.range(0.4, ry * 0.7 + 0.3);
        fine_blobs.push(Blob {
            x,
            y: height - ry + lift,
            z,
            rx,
            ry,
            rz,
        });
    }

    let coarse = rasterize_domes(&domes, 4.0, seed, erosion);
    let medium = rasterize_blobs(&medium_blobs, 2.0);
    let fine = rasterize_blobs(&fine_blobs, 1.0);
    let stats = CloudStats {
        blocks: coarse.blocks() + medium.blocks() + fine.blocks(),
        coarse_blocks: coarse.blocks(),
        medium_blocks: medium.blocks(),
        fine_blocks: fine.blocks(),
        faces: count_faces(&coarse) + count_faces(&medium) + count_faces(&fine),
        top_height: top_of(&coarse).max(top_of(&medium)).max(top_of(&fine)),
    };
    CloudModel {
        layers: vec![coarse, medium, fine],
        stats,
    }
}

const FACES: [([i32; 3], [[f32; 3]; 4]); 6] = [
    (
        [1, 0, 0],
        [[1., 0., 0.], [1., 1., 0.], [1., 1., 1.], [1., 0., 1.]],
    ),
    (
        [-1, 0, 0],
        [[0., 0., 0.], [0., 0., 1.], [0., 1., 1.], [0., 1., 0.]],
    ),
    (
        [0, 1, 0],
        [[0., 1., 0.], [0., 1., 1.], [1., 1., 1.], [1., 1., 0.]],
    ),
    (
        [0, -1, 0],
        [[0., 0., 0.], [1., 0., 0.], [1., 0., 1.], [0., 0., 1.]],
    ),
    (
        [0, 0, 1],
        [[0., 0., 1.], [1., 0., 1.], [1., 1., 1.], [0., 1., 1.]],
    ),
    (
        [0, 0, -1],
        [[0., 0., 0.], [0., 1., 0.], [1., 1., 0.], [1., 0., 0.]],
    ),
];

fn shaded_color(normal: [i32; 3]) -> [f32; 4] {
    let normal = Vec3::new(normal[0] as f32, normal[1] as f32, normal[2] as f32);
    let sun = Vec3::new(-0.45, 0.78, 0.43).normalize();
    let ambient = 0.23 + 0.09 * (normal.y * 0.5 + 0.5);
    let direct = sun.dot(normal).max(0.0) * 0.86;
    let albedo = Vec3::new(0.82, 0.86, 0.93);
    let color = albedo * (ambient + direct);
    [color.x, color.y, color.z, 1.0]
}

fn append_layer(
    grid: &Grid,
    offset_x: f32,
    vertices: &mut Vec<CloudVertex>,
    indices: &mut Vec<u32>,
) {
    let base_x = -WIDTH * 0.5 + offset_x;
    let base_z = -DEPTH * 0.5;
    for iy in 0..grid.ny {
        for iz in 0..grid.nz {
            for ix in 0..grid.nx {
                if !grid.solid[grid.index(ix, iy, iz)] {
                    continue;
                }
                for (normal, corners) in FACES {
                    if grid.solid(
                        ix as isize + normal[0] as isize,
                        iy as isize + normal[1] as isize,
                        iz as isize + normal[2] as isize,
                    ) {
                        continue;
                    }
                    let color = shaded_color(normal);
                    let start = vertices.len() as u32;
                    for corner in corners {
                        vertices.push(CloudVertex {
                            position: [
                                base_x + ix as f32 * grid.cell + corner[0] * grid.cell,
                                BASE_HEIGHT + iy as f32 * grid.cell + corner[1] * grid.cell,
                                base_z + iz as f32 * grid.cell + corner[2] * grid.cell,
                            ],
                            color,
                        });
                    }
                    indices.extend_from_slice(&[
                        start,
                        start + 1,
                        start + 2,
                        start,
                        start + 2,
                        start + 3,
                    ]);
                }
            }
        }
    }
}

pub fn build_scene(seed: u32, count: u32, erosion: f32) -> SceneMesh {
    let mut vertices = Vec::new();
    let mut indices = Vec::new();
    let mut clouds = Vec::new();
    let count = count.max(1);
    for cloud_index in 0..count {
        let cloud = generate_cloud(seed.wrapping_add(cloud_index), erosion);
        clouds.push(cloud.stats);
        let offset_x = (cloud_index as f32 - (count - 1) as f32 * 0.5) * SPACING;
        for layer in &cloud.layers {
            append_layer(layer, offset_x, &mut vertices, &mut indices);
        }
    }
    append_ground(&mut vertices, &mut indices);
    SceneMesh {
        vertices,
        indices,
        clouds,
    }
}

#[allow(clippy::manual_is_multiple_of)]
fn append_ground(vertices: &mut Vec<CloudVertex>, indices: &mut Vec<u32>) {
    let tile = 8.0f32;
    let half = 320.0f32;
    let count = (half * 2.0 / tile) as i32;
    for iz in 0..count {
        for ix in 0..count {
            let x0 = -half + ix as f32 * tile;
            let z0 = -half + iz as f32 * tile;
            let x1 = x0 + tile;
            let z1 = z0 + tile;
            let center = ((x0 + x1) * 0.5).hypot((z0 + z1) * 0.5);
            let mix = ((center - 60.0) / 280.0).clamp(0.0, 1.0);
            let near = if (ix + iz) % 2 == 0 {
                Vec3::new(0.105, 0.145, 0.195)
            } else {
                Vec3::new(0.090, 0.128, 0.176)
            };
            let far = Vec3::new(0.24, 0.34, 0.45);
            let color = near.lerp(far, mix);
            let color = [color.x, color.y, color.z, 1.0];
            let start = vertices.len() as u32;
            for (x, z) in [(x0, z0), (x0, z1), (x1, z1), (x1, z0)] {
                vertices.push(CloudVertex {
                    position: [x, 0.0, z],
                    color,
                });
            }
            indices.extend_from_slice(&[start, start + 1, start + 2, start, start + 2, start + 3]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generation_is_reproducible_and_seed_sensitive() {
        let first = generate_cloud(7, 0.35);
        let again = generate_cloud(7, 0.35);
        let other = generate_cloud(8, 0.35);
        assert_eq!(first.layers, again.layers);
        assert_eq!(first.stats, again.stats);
        assert_ne!(first.layers, other.layers);
    }

    #[test]
    fn every_scale_contributes_visible_blocks_and_the_finest_covers_most() {
        let cloud = generate_cloud(7, 0.35);
        assert!(cloud.stats.coarse_blocks > 40, "{:?}", cloud.stats);
        assert!(cloud.stats.medium_blocks > 100, "{:?}", cloud.stats);
        assert!(cloud.stats.fine_blocks > 100, "{:?}", cloud.stats);
        assert!(cloud.stats.fine_blocks > cloud.stats.coarse_blocks);
        assert!(cloud.stats.top_height > 12.0, "{:?}", cloud.stats);
        assert!(cloud.stats.faces > 500, "{:?}", cloud.stats);
    }

    #[test]
    fn erosion_changes_the_coarse_structure() {
        let smooth = generate_cloud(7, 0.0);
        let rough = generate_cloud(7, 0.9);
        assert_ne!(smooth.layers[0].solid, rough.layers[0].solid);
        assert!(rough.stats.coarse_blocks <= smooth.stats.coarse_blocks);
    }

    #[test]
    fn scene_places_one_mesh_set_per_cloud_and_remains_inside_its_bounds() {
        let one = build_scene(7, 1, 0.35);
        let three = build_scene(7, 3, 0.35);
        assert_eq!(one.clouds.len(), 1);
        assert_eq!(three.clouds.len(), 3);
        assert!(three.vertices.len() > one.vertices.len());
        assert_eq!(one.indices.len() / 3 * 3, one.indices.len());
        assert!(
            one.vertices
                .iter()
                .all(|v| v.position.iter().all(|x| x.is_finite()))
        );
        let xs: Vec<f32> = three
            .vertices
            .iter()
            .filter(|v| v.position[1] > BASE_HEIGHT)
            .map(|v| v.position[0])
            .collect();
        let min = xs.iter().copied().fold(f32::INFINITY, f32::min);
        let max = xs.iter().copied().fold(f32::NEG_INFINITY, f32::max);
        assert!(max - min > SPACING);
    }
}
