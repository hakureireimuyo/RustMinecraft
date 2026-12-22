use std::collections::VecDeque;

use bytemuck::{Pod, Zeroable};
use glam::Vec3;

/// Unified 1-unit voxel envelope of one stylized Minecraft cloud prototype.
/// Coarse (4), medium (2) and fine (1) blocks are dyadically aligned inside this volume
/// so touching faces across scales cancel cleanly with zero interior geometry.
pub const GRID_X: usize = 64;
pub const GRID_Y: usize = 36;
pub const GRID_Z: usize = 48;
pub const BASE_HEIGHT: f32 = 22.0;
pub const SPACING: f32 = 76.0;
pub const PROTOTYPE_COUNT: usize = 6;

const WIDTH: f32 = GRID_X as f32;
const DEPTH: f32 = GRID_Z as f32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloudArchetype {
    Cumulus,
    Stratocumulus,
    Tower,
}

impl CloudArchetype {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Cumulus => "cumulus",
            Self::Stratocumulus => "stratocumulus",
            Self::Tower => "tower",
        }
    }

    pub const fn from_slot(index: usize) -> Self {
        match index % 3 {
            0 => Self::Cumulus,
            1 => Self::Stratocumulus,
            _ => Self::Tower,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ArchetypeChoice {
    #[default]
    Auto,
    Fixed(CloudArchetype),
}

impl ArchetypeChoice {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Fixed(kind) => kind.name(),
        }
    }

    pub const fn resolve(self, index: usize) -> CloudArchetype {
        match self {
            Self::Auto => CloudArchetype::from_slot(index),
            Self::Fixed(kind) => kind,
        }
    }
}

/// Sun-independent geometric and occlusion attributes per vertex.
/// When `intrinsic[3] == 0.0`, the vertex belongs to the diagnostic ground plane and
/// `occ_cardinal` stores its linear RGB base color.
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct CloudVertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    /// [voxel_ao, height_norm, sky_openness, scale_tag (4, 2, 1, or 0 for ground)]
    pub intrinsic: [f32; 4],
    /// Slanted voxel ray self-occlusion along [+X, -X, +Z, -Z] in prototype space.
    pub occ_cardinal: [f32; 4],
}

#[derive(Clone, Debug, PartialEq)]
pub struct VoxelCloud {
    pub archetype: CloudArchetype,
    cells: Vec<u8>,
    pub stats: CloudStats,
}

impl VoxelCloud {
    fn new(archetype: CloudArchetype) -> Self {
        Self {
            archetype,
            cells: vec![0; GRID_X * GRID_Y * GRID_Z],
            stats: CloudStats {
                archetype,
                ..CloudStats::default()
            },
        }
    }

    #[inline]
    fn index(ix: usize, iy: usize, iz: usize) -> usize {
        (iy * GRID_Z + iz) * GRID_X + ix
    }

    #[inline]
    pub fn cell(&self, ix: isize, iy: isize, iz: isize) -> u8 {
        if ix < 0
            || iy < 0
            || iz < 0
            || ix >= GRID_X as isize
            || iy >= GRID_Y as isize
            || iz >= GRID_Z as isize
        {
            return 0;
        }
        self.cells[Self::index(ix as usize, iy as usize, iz as usize)]
    }

    #[inline]
    pub fn is_solid(&self, ix: isize, iy: isize, iz: isize) -> bool {
        self.cell(ix, iy, iz) != 0
    }

    /// Stamps an aligned `step x step x step` cube (`step` in {4, 2, 1}) without overwriting
    /// coarser structural cells already occupying that location.
    fn stamp_cube(&mut self, x0: usize, y0: usize, z0: usize, step: usize, scale_tag: u8) {
        let x_end = (x0 + step).min(GRID_X);
        let y_end = (y0 + step).min(GRID_Y);
        let z_end = (z0 + step).min(GRID_Z);
        for iy in y0..y_end {
            for iz in z0..z_end {
                for ix in x0..x_end {
                    let idx = Self::index(ix, iy, iz);
                    if self.cells[idx] == 0 {
                        self.cells[idx] = scale_tag;
                    }
                }
            }
        }
    }

    pub fn cells(&self) -> &[u8] {
        &self.cells
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CloudStats {
    pub archetype: CloudArchetype,
    /// Occupied 1-unit cells across the unified grid.
    pub voxels: usize,
    /// Equivalent block counts at each structural scale (4^3, 2^3, 1^3).
    pub blocks: usize,
    pub coarse_blocks: usize,
    pub medium_blocks: usize,
    pub fine_blocks: usize,
    /// Outer hull faces after cross-scale interior culling.
    pub faces: usize,
    /// Faces eliminated by unifying 4/2/1 scales vs separate per-layer meshes.
    pub culled_interior_faces: usize,
    pub top_height: f32,
}

impl Default for CloudStats {
    fn default() -> Self {
        Self {
            archetype: CloudArchetype::Cumulus,
            voxels: 0,
            blocks: 0,
            coarse_blocks: 0,
            medium_blocks: 0,
            fine_blocks: 0,
            faces: 0,
            culled_interior_faces: 0,
            top_height: 0.0,
        }
    }
}

pub struct PrototypeMesh {
    pub archetype: CloudArchetype,
    pub stats: CloudStats,
    pub vertices: Vec<CloudVertex>,
    pub indices: Vec<u32>,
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
    base_y: f32,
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

fn erosion_offset(x: f32, z: f32, seed: u32, erosion: f32, scale: f32) -> f32 {
    if erosion <= 0.0 {
        return 0.0;
    }
    let rough = 0.65 * value_noise(x * 0.10 + 11.3, z * 0.10 - 4.7, seed)
        + 0.35 * value_noise(x * 0.24 - 2.1, z * 0.24 + 8.9, seed ^ 0x9E37_79B9);
    erosion * (0.18 + 0.82 * rough) * scale
}

/// Evaluates `[bottom, top]` interval of a dome deck at `(x, z)`, lifting thin outer
/// margins slightly so cloud undersides keep a broad flat core with stepped lensed rims.
fn dome_column(
    domes: &[Dome],
    x: f32,
    z: f32,
    seed: u32,
    erosion: f32,
    lens_rim: f32,
) -> (f32, f32) {
    let mut top = 0.0f32;
    let mut bottom = f32::INFINITY;
    let mut max_profile = 0.0f32;
    for dome in domes {
        let dx = (x - dome.cx) / dome.rx;
        let dz = (z - dome.cz) / dome.rz;
        let q = dx * dx + dz * dz;
        if q < 1.0 {
            let profile = (1.0 - q).sqrt();
            max_profile = max_profile.max(profile);
            top = top.max(dome.base_y + dome.ry * profile);
            bottom = bottom.min(dome.base_y);
        }
    }
    if top <= bottom {
        return (0.0, 0.0);
    }
    let cut = erosion_offset(x, z, seed, erosion, 5.2);
    let rim_lift = if max_profile < 0.42 {
        (1.0 - max_profile / 0.42) * lens_rim
    } else {
        0.0
    };
    let final_bottom = bottom + rim_lift;
    let final_top = (top - cut).max(0.0);
    if final_top <= final_bottom + 1.5 {
        (0.0, 0.0)
    } else {
        (final_bottom, final_top)
    }
}

fn cell_center(origin: usize, step: usize, total: usize) -> f32 {
    origin as f32 + step as f32 * 0.5 - total as f32 * 0.5
}

fn stamp_domes_and_blobs_coarse(
    cloud: &mut VoxelCloud,
    domes: &[Dome],
    overhangs: &[Blob],
    seed: u32,
    erosion: f32,
    lens_rim: f32,
) -> usize {
    let step = 4usize;
    let mut stamped = 0usize;
    for z0 in (0..GRID_Z).step_by(step) {
        let z = cell_center(z0, step, GRID_Z);
        for x0 in (0..GRID_X).step_by(step) {
            let x = cell_center(x0, step, GRID_X);
            let (bottom, top) = dome_column(domes, x, z, seed, erosion, lens_rim);
            let erode_3d = erosion_offset(x + 19.7, z - 13.1, seed ^ 0x517C_C1B7, erosion, 0.22);
            for y0 in (0..GRID_Y).step_by(step) {
                let y = y0 as f32 + 2.0;
                let in_dome = top > bottom && y >= bottom && y < top;
                let in_overhang = overhangs.iter().any(|blob| {
                    let dx = (x - blob.x) / blob.rx;
                    let dy = (y - blob.y) / blob.ry;
                    let dz = (z - blob.z) / blob.rz;
                    dx * dx + dy * dy + dz * dz < (1.0 - erode_3d).max(0.55)
                });
                if in_dome || in_overhang {
                    cloud.stamp_cube(x0, y0, z0, step, 4);
                    stamped += 1;
                }
            }
        }
    }
    stamped
}

fn stamp_blobs(cloud: &mut VoxelCloud, blobs: &[Blob], step: usize, scale_tag: u8) {
    let half = step as f32 * 0.5;
    for y0 in (0..GRID_Y).step_by(step) {
        let y = y0 as f32 + half;
        for z0 in (0..GRID_Z).step_by(step) {
            let z = cell_center(z0, step, GRID_Z);
            for x0 in (0..GRID_X).step_by(step) {
                let x = cell_center(x0, step, GRID_X);
                if blobs.iter().any(|blob| {
                    let dx = (x - blob.x) / blob.rx;
                    let dy = (y - blob.y) / blob.ry;
                    let dz = (z - blob.z) / blob.rz;
                    dx * dx + dy * dy + dz * dz < 1.0
                }) {
                    cloud.stamp_cube(x0, y0, z0, step, scale_tag);
                }
            }
        }
    }
}

/// Retains only the primary 6-connected voxel body so erosion or peripheral blobs never
/// leave detached single-voxel debris floating beside a cloud.
fn prune_disconnected_debris(cloud: &mut VoxelCloud) {
    let total = GRID_X * GRID_Y * GRID_Z;
    let mut visited = vec![false; total];
    let mut best_component = Vec::new();
    let mut queue = VecDeque::new();
    let neighbors = [
        [1isize, 0, 0],
        [-1, 0, 0],
        [0, 1, 0],
        [0, -1, 0],
        [0, 0, 1],
        [0, 0, -1],
    ];

    for iy in 0..GRID_Y {
        for iz in 0..GRID_Z {
            for ix in 0..GRID_X {
                let start = VoxelCloud::index(ix, iy, iz);
                if cloud.cells[start] == 0 || visited[start] {
                    continue;
                }
                let mut component = Vec::new();
                visited[start] = true;
                queue.push_back((ix, iy, iz));
                while let Some((cx, cy, cz)) = queue.pop_front() {
                    let idx = VoxelCloud::index(cx, cy, cz);
                    component.push(idx);
                    for [dx, dy, dz] in neighbors {
                        let nx = cx as isize + dx;
                        let ny = cy as isize + dy;
                        let nz = cz as isize + dz;
                        if nx < 0
                            || ny < 0
                            || nz < 0
                            || nx >= GRID_X as isize
                            || ny >= GRID_Y as isize
                            || nz >= GRID_Z as isize
                        {
                            continue;
                        }
                        let n_idx = VoxelCloud::index(nx as usize, ny as usize, nz as usize);
                        if cloud.cells[n_idx] != 0 && !visited[n_idx] {
                            visited[n_idx] = true;
                            queue.push_back((nx as usize, ny as usize, nz as usize));
                        }
                    }
                }
                if component.len() > best_component.len() {
                    best_component = component;
                }
            }
        }
    }

    let mut keep = vec![false; total];
    for idx in best_component {
        keep[idx] = true;
    }
    for (idx, cell) in cloud.cells.iter_mut().enumerate() {
        if !keep[idx] {
            *cell = 0;
        }
    }
}

struct DetailSpec {
    seed: u32,
    erosion: f32,
    medium_count: usize,
    fine_count: usize,
    span_x: f32,
    span_z: f32,
}

fn spawn_surface_details(
    rng: &mut Rng,
    domes: &[Dome],
    overhangs: &[Blob],
    spec: DetailSpec,
) -> (Vec<Blob>, Vec<Blob>) {
    let DetailSpec {
        seed,
        erosion,
        medium_count,
        fine_count,
        span_x,
        span_z,
    } = spec;
    let mut medium_blobs = Vec::new();
    for _ in 0..medium_count {
        let pick_overhang = !overhangs.is_empty() && rng.unit() < 0.42;
        if pick_overhang {
            let parent = overhangs[rng.next_u32() as usize % overhangs.len()];
            let angle = rng.range(0.0, std::f32::consts::TAU);
            let radial = rng.range(0.45, 0.98);
            let rx = rng.range(2.6, 4.6);
            let rz = rng.range(2.4, 4.0);
            let ry = rng.range(2.0, 3.6);
            let x = (parent.x + angle.cos() * parent.rx * radial)
                .clamp(-(WIDTH * 0.5 - rx), WIDTH * 0.5 - rx);
            let z = (parent.z + angle.sin() * parent.rz * radial)
                .clamp(-(DEPTH * 0.5 - rz), DEPTH * 0.5 - rz);
            let y = (parent.y + rng.range(-0.35, 0.55) * parent.ry).clamp(2.0, GRID_Y as f32 - ry);
            medium_blobs.push(Blob {
                x,
                y,
                z,
                rx,
                ry,
                rz,
            });
            continue;
        }

        let parent = domes[rng.next_u32() as usize % domes.len()];
        let angle = rng.range(0.0, std::f32::consts::TAU);
        let radial = rng.range(0.35, 0.96);
        let x = (parent.cx + angle.cos() * parent.rx * radial).clamp(-span_x, span_x);
        let z = (parent.cz + angle.sin() * parent.rz * radial).clamp(-span_z, span_z);
        let (_, top) = dome_column(domes, x, z, seed, erosion, 2.5);
        if top < 3.5 {
            continue;
        }
        let rx = rng.range(2.8, 5.2);
        let rz = rng.range(2.4, 4.4);
        let ry = rng.range(2.2, 4.0);
        let lift = rng.range(0.5, ry * 0.72 + 0.4);
        medium_blobs.push(Blob {
            x,
            y: (top - ry + lift).clamp(2.0, GRID_Y as f32 - ry),
            z,
            rx,
            ry,
            rz,
        });
    }

    // Add 2..3 low basal skirt extensions in 2-unit blocks so the flat base steps outward cleanly.
    for _ in 0..(2 + rng.next_u32() % 2) {
        let parent = domes[rng.next_u32() as usize % domes.len()];
        let angle = rng.range(0.0, std::f32::consts::TAU);
        let rx = rng.range(3.0, 5.4);
        let rz = rng.range(2.6, 4.6);
        let ry = rng.range(2.0, 3.2);
        let x = (parent.cx + angle.cos() * parent.rx * rng.range(0.75, 0.98))
            .clamp(-(WIDTH * 0.5 - rx), WIDTH * 0.5 - rx);
        let z = (parent.cz + angle.sin() * parent.rz * rng.range(0.75, 0.98))
            .clamp(-(DEPTH * 0.5 - rz), DEPTH * 0.5 - rz);
        medium_blobs.push(Blob {
            x,
            y: parent.base_y + ry * 0.75,
            z,
            rx,
            ry,
            rz,
        });
    }

    let mut fine_blobs = Vec::new();
    for _ in 0..fine_count {
        if !medium_blobs.is_empty() && rng.unit() < 0.55 {
            let source = medium_blobs[rng.next_u32() as usize % medium_blobs.len()];
            let angle = rng.range(0.0, std::f32::consts::TAU);
            let radial = rng.range(0.15, 0.82);
            let sx = (source.x + angle.cos() * source.rx * radial)
                .clamp(-(WIDTH * 0.5 - 2.0), WIDTH * 0.5 - 2.0);
            let sz = (source.z + angle.sin() * source.rz * radial)
                .clamp(-(DEPTH * 0.5 - 2.0), DEPTH * 0.5 - 2.0);
            let q = ((sx - source.x) / source.rx).powi(2) + ((sz - source.z) / source.rz).powi(2);
            let surface = source.y + source.ry * (1.0 - q).max(0.0).sqrt();
            let rx = rng.range(1.4, 2.7);
            let rz = rng.range(1.3, 2.4);
            let ry = rng.range(1.2, 2.3);
            fine_blobs.push(Blob {
                x: sx,
                y: (surface - ry * 0.45).clamp(2.0, GRID_Y as f32 - 1.5),
                z: sz,
                rx,
                ry,
                rz,
            });
            continue;
        }

        let parent = domes[rng.next_u32() as usize % domes.len()];
        let angle = rng.range(0.0, std::f32::consts::TAU);
        let radial = rng.range(0.25, 0.94);
        let x = (parent.cx + angle.cos() * parent.rx * radial).clamp(-span_x, span_x);
        let z = (parent.cz + angle.sin() * parent.rz * radial).clamp(-span_z, span_z);
        let (_, top) = dome_column(domes, x, z, seed, erosion, 2.0);
        if top < 4.5 {
            continue;
        }
        let rx = rng.range(1.4, 2.6);
        let rz = rng.range(1.2, 2.4);
        let ry = rng.range(1.2, 2.4);
        fine_blobs.push(Blob {
            x,
            y: (top - ry * 0.45).clamp(3.0, GRID_Y as f32 - 1.5),
            z,
            rx,
            ry,
            rz,
        });
    }

    (medium_blobs, fine_blobs)
}

fn build_cumulus(
    rng: &mut Rng,
    seed: u32,
    erosion: f32,
) -> (Vec<Dome>, Vec<Blob>, Vec<Blob>, Vec<Blob>, f32) {
    let main = Dome {
        cx: rng.range(-2.0, 2.0),
        cz: rng.range(-1.5, 1.5),
        rx: rng.range(13.5, 16.5),
        rz: rng.range(10.0, 13.0),
        base_y: 0.0,
        ry: rng.range(15.0, 18.5),
    };
    let mut domes = vec![main];
    let side_count = 4 + rng.next_u32() % 3;
    for index in 0..side_count {
        let angle =
            (index as f32 + rng.range(-0.32, 0.32)) * std::f32::consts::TAU / side_count as f32;
        let reach = rng.range(0.56, 0.92);
        let rx = rng.range(6.2, 9.6);
        let rz = rng.range(5.2, 7.8);
        let ry = main.ry * rng.range(0.58, 0.88);
        let cx = (main.cx + angle.cos() * main.rx * reach)
            .clamp(-(WIDTH * 0.5 - rx - 2.0), WIDTH * 0.5 - rx - 2.0);
        let cz = (main.cz + angle.sin() * main.rz * reach)
            .clamp(-(DEPTH * 0.5 - rz - 2.0), DEPTH * 0.5 - rz - 2.0);
        domes.push(Dome {
            cx,
            cz,
            rx,
            rz,
            base_y: 0.0,
            ry,
        });
    }
    for _ in 0..(2 + rng.next_u32() % 2) {
        let angle = rng.range(0.0, std::f32::consts::TAU);
        let reach = rng.range(0.12, 0.55);
        domes.push(Dome {
            cx: main.cx + angle.cos() * main.rx * reach,
            cz: main.cz + angle.sin() * main.rz * reach,
            rx: rng.range(5.0, 7.5),
            rz: rng.range(4.2, 6.4),
            base_y: 0.0,
            ry: rng.range(17.5, 23.5),
        });
    }
    let overhangs = Vec::new();
    let medium_count = 10 + (rng.next_u32() % 4) as usize;
    let fine_count = 18 + (rng.next_u32() % 6) as usize;
    let (medium, fine) = spawn_surface_details(
        rng,
        &domes,
        &overhangs,
        DetailSpec {
            seed,
            erosion,
            medium_count,
            fine_count,
            span_x: WIDTH * 0.5 - 3.0,
            span_z: DEPTH * 0.5 - 3.0,
        },
    );
    (domes, overhangs, medium, fine, 3.2)
}

fn build_stratocumulus(
    rng: &mut Rng,
    seed: u32,
    erosion: f32,
) -> (Vec<Dome>, Vec<Blob>, Vec<Blob>, Vec<Blob>, f32) {
    let mut domes = Vec::new();
    let lobe_count = 5 + (rng.next_u32() % 3) as usize;
    let tilt = rng.range(-0.32, 0.32);
    let span = rng.range(17.0, 21.0);
    for i in 0..lobe_count {
        let t = if lobe_count > 1 {
            i as f32 / (lobe_count - 1) as f32 * 2.0 - 1.0
        } else {
            0.0
        };
        let envelope = (1.0 - 0.35 * t * t).sqrt();
        let rx = rng.range(8.5, 12.5) * envelope;
        let rz = rng.range(6.8, 10.5) * envelope;
        let cx = (t * span + rng.range(-2.2, 2.2))
            .clamp(-(WIDTH * 0.5 - rx - 1.5), WIDTH * 0.5 - rx - 1.5);
        let cz = (t * span * tilt + rng.range(-4.2, 4.2))
            .clamp(-(DEPTH * 0.5 - rz - 1.5), DEPTH * 0.5 - rz - 1.5);
        domes.push(Dome {
            cx,
            cz,
            rx,
            rz,
            base_y: 0.0,
            ry: rng.range(7.8, 12.2) * envelope + 1.5,
        });
    }
    let overhangs = Vec::new();
    let medium_count = 13 + (rng.next_u32() % 4) as usize;
    let fine_count = 18 + (rng.next_u32() % 5) as usize;
    let (medium, fine) = spawn_surface_details(
        rng,
        &domes,
        &overhangs,
        DetailSpec {
            seed,
            erosion,
            medium_count,
            fine_count,
            span_x: WIDTH * 0.5 - 2.0,
            span_z: DEPTH * 0.5 - 2.0,
        },
    );
    (domes, overhangs, medium, fine, 2.2)
}

fn build_tower(
    rng: &mut Rng,
    seed: u32,
    erosion: f32,
) -> (Vec<Dome>, Vec<Blob>, Vec<Blob>, Vec<Blob>, f32) {
    let base = Dome {
        cx: rng.range(-2.0, 2.0),
        cz: rng.range(-1.5, 1.5),
        rx: rng.range(10.5, 13.0),
        rz: rng.range(8.5, 11.0),
        base_y: 0.0,
        ry: rng.range(11.0, 14.0),
    };
    let mut domes = vec![base];
    for index in 0..3 {
        let angle = index as f32 * std::f32::consts::TAU / 3.0 + rng.range(-0.4, 0.4);
        let rx = rng.range(5.2, 7.5);
        let rz = rng.range(4.6, 6.6);
        domes.push(Dome {
            cx: base.cx + angle.cos() * base.rx * 0.68,
            cz: base.cz + angle.sin() * base.rz * 0.68,
            rx,
            rz,
            base_y: 0.0,
            ry: rng.range(8.0, 11.5),
        });
    }

    // Narrow rising convective shaft.
    let wind_angle = rng.range(0.0, std::f32::consts::TAU);
    let lean_x = wind_angle.cos() * rng.range(2.2, 4.5);
    let lean_z = wind_angle.sin() * rng.range(1.8, 3.6);
    let tower_top = rng.range(28.5, 33.5);
    domes.push(Dome {
        cx: base.cx + lean_x * 0.45,
        cz: base.cz + lean_z * 0.45,
        rx: rng.range(6.4, 8.2),
        rz: rng.range(5.6, 7.4),
        base_y: 0.0,
        ry: tower_top,
    });

    // True overhanging anvil shelf high above an empty air gap underneath.
    let anvil_y = tower_top * rng.range(0.70, 0.78);
    let anvil_rx = rng.range(14.5, 18.5);
    let anvil_rz = rng.range(10.5, 14.0);
    let anvil_cx = (base.cx + lean_x * 1.35).clamp(
        -(WIDTH * 0.5 - anvil_rx - 1.5),
        WIDTH * 0.5 - anvil_rx - 1.5,
    );
    let anvil_cz = (base.cz + lean_z * 1.35).clamp(
        -(DEPTH * 0.5 - anvil_rz - 1.5),
        DEPTH * 0.5 - anvil_rz - 1.5,
    );
    let mut overhangs = vec![
        Blob {
            x: anvil_cx,
            y: anvil_y,
            z: anvil_cz,
            rx: anvil_rx,
            ry: rng.range(4.2, 5.8),
            rz: anvil_rz,
        },
        // Mid-tower shoulder knuckle so the shaft steps outward as it rises.
        Blob {
            x: base.cx + lean_x * 0.75,
            y: anvil_y * 0.64,
            z: base.cz + lean_z * 0.75,
            rx: rng.range(8.5, 11.0),
            ry: rng.range(3.8, 5.2),
            rz: rng.range(7.2, 9.5),
        },
    ];
    // Overshooting crown turret above the anvil center.
    overhangs.push(Blob {
        x: anvil_cx - lean_x * 0.25,
        y: (anvil_y + rng.range(3.6, 5.2)).min(GRID_Y as f32 - 2.8),
        z: anvil_cz - lean_z * 0.25,
        rx: rng.range(6.0, 8.6),
        ry: rng.range(2.8, 4.0),
        rz: rng.range(5.2, 7.4),
    });

    let medium_count = 12 + (rng.next_u32() % 4) as usize;
    let fine_count = 20 + (rng.next_u32() % 6) as usize;
    let (medium, fine) = spawn_surface_details(
        rng,
        &domes,
        &overhangs,
        DetailSpec {
            seed,
            erosion,
            medium_count,
            fine_count,
            span_x: WIDTH * 0.5 - 2.5,
            span_z: DEPTH * 0.5 - 2.5,
        },
    );
    (domes, overhangs, medium, fine, 3.0)
}

pub fn generate_cloud_with_archetype(
    seed: u32,
    erosion: f32,
    archetype: CloudArchetype,
) -> VoxelCloud {
    let mut rng = Rng::new(seed ^ ((archetype as u32).wrapping_mul(0x85EB_CA6B)));
    let (domes, overhangs, medium_blobs, fine_blobs, lens_rim) = match archetype {
        CloudArchetype::Cumulus => build_cumulus(&mut rng, seed, erosion),
        CloudArchetype::Stratocumulus => build_stratocumulus(&mut rng, seed, erosion),
        CloudArchetype::Tower => build_tower(&mut rng, seed, erosion),
    };

    let mut cloud = VoxelCloud::new(archetype);
    stamp_domes_and_blobs_coarse(&mut cloud, &domes, &overhangs, seed, erosion, lens_rim);
    stamp_blobs(&mut cloud, &medium_blobs, 2, 2);
    stamp_blobs(&mut cloud, &fine_blobs, 1, 1);
    prune_disconnected_debris(&mut cloud);

    let mut coarse_voxels = 0usize;
    let mut medium_voxels = 0usize;
    let mut fine_voxels = 0usize;
    let mut top_y = 0usize;
    for iy in 0..GRID_Y {
        for iz in 0..GRID_Z {
            for ix in 0..GRID_X {
                match cloud.cells[VoxelCloud::index(ix, iy, iz)] {
                    4 => {
                        coarse_voxels += 1;
                        top_y = top_y.max(iy + 1);
                    }
                    2 => {
                        medium_voxels += 1;
                        top_y = top_y.max(iy + 1);
                    }
                    1 => {
                        fine_voxels += 1;
                        top_y = top_y.max(iy + 1);
                    }
                    _ => {}
                }
            }
        }
    }

    let (faces, culled_interior_faces) = count_hull_and_culled_faces(&cloud);
    let coarse_blocks = coarse_voxels.div_ceil(64);
    let medium_blocks = medium_voxels.div_ceil(8);
    let fine_blocks = fine_voxels;
    cloud.stats = CloudStats {
        archetype,
        voxels: coarse_voxels + medium_voxels + fine_voxels,
        blocks: coarse_blocks + medium_blocks + fine_blocks,
        coarse_blocks,
        medium_blocks,
        fine_blocks,
        faces,
        culled_interior_faces,
        top_height: top_y as f32,
    };
    cloud
}

pub fn generate_cloud(seed: u32, erosion: f32) -> VoxelCloud {
    let kind = CloudArchetype::from_slot((seed as usize) % 3);
    generate_cloud_with_archetype(seed, erosion, kind)
}

fn count_hull_and_culled_faces(cloud: &VoxelCloud) -> (usize, usize) {
    let mut outer_faces = 0usize;
    let mut cross_scale_contacts = 0usize;
    for iy in 0..GRID_Y {
        for iz in 0..GRID_Z {
            for ix in 0..GRID_X {
                let tag = cloud.cells[VoxelCloud::index(ix, iy, iz)];
                if tag == 0 {
                    continue;
                }
                for (normal, _) in FACES {
                    let neighbor = cloud.cell(
                        ix as isize + normal[0] as isize,
                        iy as isize + normal[1] as isize,
                        iz as isize + normal[2] as isize,
                    );
                    if neighbor == 0 {
                        outer_faces += 1;
                    } else if neighbor != tag {
                        cross_scale_contacts += 1;
                    }
                }
            }
        }
    }
    (outer_faces, cross_scale_contacts)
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

/// Four-state Minecraft corner ambient occlusion on the exterior plane `cell + normal`.
fn vertex_ao(cloud: &VoxelCloud, cell: [isize; 3], normal: [i32; 3], corner: [f32; 3]) -> f32 {
    let exterior = [
        cell[0] + normal[0] as isize,
        cell[1] + normal[1] as isize,
        cell[2] + normal[2] as isize,
    ];
    let mut tangent_axes = [0usize; 2];
    let mut count = 0;
    for (axis, &n) in normal.iter().enumerate() {
        if n == 0 {
            tangent_axes[count] = axis;
            count += 1;
        }
    }
    let a = tangent_axes[0];
    let b = tangent_axes[1];
    let step_a = if corner[a] > 0.5 { 1isize } else { -1isize };
    let step_b = if corner[b] > 0.5 { 1isize } else { -1isize };

    let mut s1 = exterior;
    s1[a] += step_a;
    let mut s2 = exterior;
    s2[b] += step_b;
    let mut diag = s1;
    diag[b] += step_b;

    let b1 = cloud.is_solid(s1[0], s1[1], s1[2]);
    let b2 = cloud.is_solid(s2[0], s2[1], s2[2]);
    let bd = cloud.is_solid(diag[0], diag[1], diag[2]);
    let level = if b1 && b2 {
        3
    } else {
        usize::from(b1) + usize::from(b2) + usize::from(bd)
    };
    [1.00, 0.79, 0.60, 0.43][level]
}

fn sample_solid_world(cloud: &VoxelCloud, x: f32, y: f32, z: f32) -> bool {
    let ix = x.floor() as isize;
    let iy = y.floor() as isize;
    let iz = z.floor() as isize;
    cloud.is_solid(ix, iy, iz)
}

/// Traces slanted shadow rays along [+X, -X, +Z, -Z] (+34 deg elevation) plus straight-up
/// sky openness from an exposed face center so self-shadows rotate accurately with any view.
fn trace_face_occlusion(cloud: &VoxelCloud, origin: [f32; 3]) -> ([f32; 4], f32) {
    const DISTANCES: [f32; 8] = [1.1, 2.3, 3.8, 5.6, 7.8, 10.5, 13.8, 17.8];
    const WEIGHTS: [f32; 8] = [0.24, 0.20, 0.17, 0.14, 0.11, 0.09, 0.07, 0.05];
    const DIRS: [[f32; 2]; 4] = [[1.0, 0.0], [-1.0, 0.0], [0.0, 1.0], [0.0, -1.0]];

    let mut cardinal = [0.0f32; 4];
    for (dir_idx, [dx, dz]) in DIRS.iter().enumerate() {
        let mut occ = 0.0f32;
        for (&dist, &weight) in DISTANCES.iter().zip(WEIGHTS.iter()) {
            let sx = origin[0] + dx * dist;
            let sy = origin[1] + 0.68 * dist;
            let sz = origin[2] + dz * dist;
            if sample_solid_world(cloud, sx, sy, sz) {
                occ += weight;
            }
        }
        cardinal[dir_idx] = occ.clamp(0.0, 1.0);
    }

    let mut vertical_block = 0.0f32;
    for (&dist, &weight) in [1.0f32, 2.5, 4.5, 7.0, 10.0, 14.0]
        .iter()
        .zip([0.28f32, 0.23, 0.18, 0.14, 0.10, 0.07].iter())
    {
        if sample_solid_world(cloud, origin[0], origin[1] + dist, origin[2]) {
            vertical_block += weight;
        }
    }
    let sky_openness = (1.0 - vertical_block).clamp(0.0, 1.0);
    (cardinal, sky_openness)
}

pub fn append_cloud_mesh(
    cloud: &VoxelCloud,
    offset: Vec3,
    vertices: &mut Vec<CloudVertex>,
    indices: &mut Vec<u32>,
) {
    let base_x = -WIDTH * 0.5 + offset.x;
    let base_y = offset.y;
    let base_z = -DEPTH * 0.5 + offset.z;
    let top_inv = 1.0 / cloud.stats.top_height.max(1.0);

    for iy in 0..GRID_Y {
        for iz in 0..GRID_Z {
            for ix in 0..GRID_X {
                let tag = cloud.cells[VoxelCloud::index(ix, iy, iz)];
                if tag == 0 {
                    continue;
                }
                let cell = [ix as isize, iy as isize, iz as isize];
                for (normal, corners) in FACES {
                    if cloud.is_solid(
                        cell[0] + normal[0] as isize,
                        cell[1] + normal[1] as isize,
                        cell[2] + normal[2] as isize,
                    ) {
                        continue;
                    }
                    let face_origin = [
                        ix as f32 + 0.5 + normal[0] as f32 * 0.62,
                        iy as f32 + 0.5 + normal[1] as f32 * 0.62,
                        iz as f32 + 0.5 + normal[2] as f32 * 0.62,
                    ];
                    let (occ_cardinal, sky_openness) = trace_face_occlusion(cloud, face_origin);
                    let normal_f = [normal[0] as f32, normal[1] as f32, normal[2] as f32];
                    let start = vertices.len() as u32;
                    let mut aos = [1.0f32; 4];

                    for (corner_idx, corner) in corners.iter().copied().enumerate() {
                        let ao = vertex_ao(cloud, cell, normal, corner);
                        aos[corner_idx] = ao;
                        let local_y = iy as f32 + corner[1];
                        vertices.push(CloudVertex {
                            position: [
                                base_x + ix as f32 + corner[0],
                                base_y + local_y,
                                base_z + iz as f32 + corner[2],
                            ],
                            normal: normal_f,
                            intrinsic: [
                                ao,
                                (local_y * top_inv).clamp(0.0, 1.0),
                                sky_openness,
                                tag as f32,
                            ],
                            occ_cardinal,
                        });
                    }

                    // Anisotropy-free Minecraft quad triangulation flip based on vertex AO.
                    if aos[0] + aos[2] < aos[1] + aos[3] {
                        indices.extend_from_slice(&[
                            start + 1,
                            start + 2,
                            start + 3,
                            start + 1,
                            start + 3,
                            start,
                        ]);
                    } else {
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
}

/// Builds the 6 deterministic prototypes used by the pre-generated multi-view atlas.
pub fn build_prototype_library(
    seed: u32,
    erosion: f32,
    choice: ArchetypeChoice,
) -> Vec<PrototypeMesh> {
    (0..PROTOTYPE_COUNT)
        .map(|slot| {
            let archetype = choice.resolve(slot);
            let proto_seed =
                seed.wrapping_add((slot as u32).wrapping_mul(0x9E37_79B9)) ^ (slot as u32 * 7919);
            let cloud = generate_cloud_with_archetype(proto_seed, erosion, archetype);
            let mut vertices = Vec::new();
            let mut indices = Vec::new();
            append_cloud_mesh(&cloud, Vec3::ZERO, &mut vertices, &mut indices);
            PrototypeMesh {
                archetype,
                stats: cloud.stats,
                vertices,
                indices,
            }
        })
        .collect()
}

/// Builds the close-up 3D observation world (`--mode near`).
pub fn build_near_scene(seed: u32, count: u32, erosion: f32, choice: ArchetypeChoice) -> SceneMesh {
    let mut vertices = Vec::new();
    let mut indices = Vec::new();
    let mut clouds = Vec::new();
    let count = count.max(1);
    for cloud_index in 0..count {
        let archetype = match choice {
            ArchetypeChoice::Auto if count == 1 => CloudArchetype::from_slot((seed as usize) % 3),
            other => other.resolve(cloud_index as usize),
        };
        let cloud =
            generate_cloud_with_archetype(seed.wrapping_add(cloud_index), erosion, archetype);
        clouds.push(cloud.stats);
        let offset_x = (cloud_index as f32 - (count - 1) as f32 * 0.5) * SPACING;
        append_cloud_mesh(
            &cloud,
            Vec3::new(offset_x, BASE_HEIGHT, 0.0),
            &mut vertices,
            &mut indices,
        );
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
    let half = 360.0f32;
    let count = (half * 2.0 / tile) as i32;
    for iz in 0..count {
        for ix in 0..count {
            let x0 = -half + ix as f32 * tile;
            let z0 = -half + iz as f32 * tile;
            let x1 = x0 + tile;
            let z1 = z0 + tile;
            let center = ((x0 + x1) * 0.5).hypot((z0 + z1) * 0.5);
            let mix = ((center - 68.0) / 290.0).clamp(0.0, 1.0);
            let near = if (ix + iz) % 2 == 0 {
                Vec3::new(0.105, 0.145, 0.195)
            } else {
                Vec3::new(0.090, 0.128, 0.176)
            };
            let far = Vec3::new(0.24, 0.34, 0.45);
            let color = near.lerp(far, mix);
            let start = vertices.len() as u32;
            for (x, z) in [(x0, z0), (x0, z1), (x1, z1), (x1, z0)] {
                vertices.push(CloudVertex {
                    position: [x, 0.0, z],
                    normal: [0.0, 1.0, 0.0],
                    intrinsic: [1.0, 0.0, 1.0, 0.0],
                    occ_cardinal: [color.x, color.y, color.z, 1.0],
                });
            }
            indices.extend_from_slice(&[start, start + 1, start + 2, start, start + 2, start + 3]);
        }
    }
}
