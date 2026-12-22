use std::collections::VecDeque;

use bytemuck::{Pod, Zeroable};
use glam::Vec3;

/// Prototype envelope in local units (`XZ` horizontal plane, `Y` vertical height axis).
/// Each grid cell in `XZ` is `CELL_XZ = 3.0` units wide (`32 x 24` horizontal cells = `96 x 72` units),
/// while vertical structure is organized into 8 discrete flat horizontal slab tiers (`Y = 0..32`).
pub const NX: usize = 32;
pub const NZ: usize = 24;
pub const TIERS: usize = 8;
pub const CELL_XZ: f32 = 3.0;

pub const ENV_WIDTH: f32 = (NX as f32) * CELL_XZ; // 96.0
pub const ENV_HEIGHT: f32 = 32.0;
pub const ENV_DEPTH: f32 = (NZ as f32) * CELL_XZ; // 72.0

/// One prototype unit maps to `WORLD_METERS_PER_UNIT` meters in the simulated distant sky.
pub const WORLD_METERS_PER_UNIT: f32 = 12.0;
pub const CLOUD_WORLD_SPAN_XZ: f32 = ENV_WIDTH * WORLD_METERS_PER_UNIT; // 1152 m
pub const CLOUD_WORLD_SPAN_Y: f32 = ENV_HEIGHT * WORLD_METERS_PER_UNIT; // 384 m

pub const BASE_HEIGHT: f32 = 22.0;
pub const SPACING: f32 = 108.0;
pub const PROTOTYPE_COUNT: usize = 6;

/// Vertical `[y_bottom, y_top]` bounds of the 8 anisotropic horizontal cloud slab tiers.
/// Every tier is much wider horizontally (`6..90` units) than its thickness (`2.5..4.5` units),
/// producing clean rectangular Minecraft cloud slabs instead of rocky `1:1:1` voxel pyramids.
pub const TIER_BOUNDS: [[f32; 2]; TIERS] = [
    [0.0, 2.5],   // Tier 0: recessed flat under-base pad
    [2.5, 6.0],   // Tier 1: main expansive horizontal cloud deck & companion cloudlets
    [6.0, 10.0],  // Tier 2: broad lower shoulder terrace
    [10.0, 14.5], // Tier 3: mid massif lobes
    [14.5, 19.0], // Tier 4: upper cumulus billow
    [19.0, 23.5], // Tier 5: cumulus flat crown / convective tower waist
    [23.5, 27.8], // Tier 6: high convective shoulder / lower anvil expansion
    [27.8, 31.2], // Tier 7: downwind cantilevered flat anvil canopy
];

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

/// Sun-independent geometric and volumetric-scattering attributes per vertex.
/// When `intrinsic[3] == 0.0`, the vertex belongs to the diagnostic ground plane in `near` mode
/// and `occ_cardinal` stores its linear RGB base color.
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct CloudVertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    /// [local_thickness (0..1), height_norm (0..1), sky_openness (0..1), tier_tag (1..8, or 0 ground)]
    pub intrinsic: [f32; 4],
    /// Soft macro optical shadow along [+X, -X, +Z, -Z] in prototype space.
    pub occ_cardinal: [f32; 4],
}

#[derive(Clone, Debug, PartialEq)]
pub struct SlabCloud {
    pub archetype: CloudArchetype,
    /// Occupancy per `(tier, iz, ix)`.
    occupied: Vec<bool>,
    pub stats: CloudStats,
}

impl SlabCloud {
    fn new(archetype: CloudArchetype) -> Self {
        Self {
            archetype,
            occupied: vec![false; TIERS * NZ * NX],
            stats: CloudStats {
                archetype,
                ..CloudStats::default()
            },
        }
    }

    #[inline]
    fn index(tier: usize, ix: usize, iz: usize) -> usize {
        (tier * NZ + iz) * NX + ix
    }

    #[inline]
    pub fn is_solid(&self, tier: isize, ix: isize, iz: isize) -> bool {
        if tier < 0
            || ix < 0
            || iz < 0
            || tier >= TIERS as isize
            || ix >= NX as isize
            || iz >= NZ as isize
        {
            return false;
        }
        self.occupied[Self::index(tier as usize, ix as usize, iz as usize)]
    }

    pub fn occupied(&self) -> &[bool] {
        &self.occupied
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CloudStats {
    pub archetype: CloudArchetype,
    /// Occupied anisotropic slab cells across all 8 horizontal tiers.
    pub slab_cells: usize,
    /// Merged horizontal rectangular slabs across all active tiers.
    pub merged_boxes: usize,
    pub active_tiers: usize,
    /// Outer hull quads after cross-tier interior face elimination.
    pub faces: usize,
    pub culled_interior_faces: usize,
    pub top_height: f32,
}

impl Default for CloudStats {
    fn default() -> Self {
        Self {
            archetype: CloudArchetype::Cumulus,
            slab_cells: 0,
            merged_boxes: 0,
            active_tiers: 0,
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
struct Lobe2D {
    cx: f32,
    cz: f32,
    rx: f32,
    rz: f32,
    cos_a: f32,
    sin_a: f32,
    weight: f32,
}

impl Lobe2D {
    fn new(cx: f32, cz: f32, rx: f32, rz: f32, angle: f32, weight: f32) -> Self {
        let (sin_a, cos_a) = angle.sin_cos();
        Self {
            cx,
            cz,
            rx: rx.max(1.0),
            rz: rz.max(1.0),
            cos_a,
            sin_a,
            weight,
        }
    }

    fn eval(&self, x: f32, z: f32) -> f32 {
        let dx = x - self.cx;
        let dz = z - self.cz;
        let lx = (dx * self.cos_a + dz * self.sin_a) / self.rx;
        let lz = (-dx * self.sin_a + dz * self.cos_a) / self.rz;
        let q = lx * lx + lz * lz;
        if q >= 1.0 {
            0.0
        } else {
            self.weight * (1.0 - q)
        }
    }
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

fn smooth_max(a: f32, b: f32, k: f32) -> f32 {
    let h = (k - (a - b).abs()).max(0.0) / k;
    a.max(b) + h * h * k * 0.25
}

fn eval_lobes(lobes: &[Lobe2D], x: f32, z: f32, seed: u32, erosion: f32) -> f32 {
    let wx = x + (value_noise(x * 0.055 + 4.1, z * 0.055 - 7.3, seed) - 0.5) * 7.5;
    let wz = z + (value_noise(x * 0.055 - 9.4, z * 0.055 + 3.8, seed ^ 0x517C_C1B7) - 0.5) * 6.5;
    let mut field = 0.0f32;
    for lobe in lobes {
        field = smooth_max(field, lobe.eval(wx, wz), 0.16);
    }
    if field <= 0.0 || erosion <= 0.0 {
        return field;
    }
    let bay_carve = value_noise(wx * 0.095 + 13.7, wz * 0.095 - 5.9, seed ^ 0x9E37_79B9);
    (field - erosion * 0.26 * bay_carve).max(0.0)
}

fn cell_center_xz(ix: usize, nz_or_nx: usize) -> f32 {
    (ix as f32 + 0.5) * CELL_XZ - (nz_or_nx as f32) * CELL_XZ * 0.5
}

/// 2D morphological smoothing on a horizontal slab slice:
/// fills 1-cell pinholes and strips 1-cell jagged pimples so every tier forms
/// broad, architectural Minecraft rectangular terraces (`>= 6` units across).
fn clean_horizontal_slice(slice: &mut [bool; NX * NZ]) {
    let get = |grid: &[bool; NX * NZ], x: isize, z: isize| -> bool {
        if x < 0 || z < 0 || x >= NX as isize || z >= NZ as isize {
            false
        } else {
            grid[(z as usize) * NX + (x as usize)]
        }
    };
    let cardinal_neighbors = |grid: &[bool; NX * NZ], x: isize, z: isize| -> usize {
        usize::from(get(grid, x + 1, z))
            + usize::from(get(grid, x - 1, z))
            + usize::from(get(grid, x, z + 1))
            + usize::from(get(grid, x, z - 1))
    };

    // Pass 1: fill narrow 1-cell interior notches/holes surrounded by >= 3 solid neighbors.
    let prev = *slice;
    for z in 0..NZ as isize {
        for x in 0..NX as isize {
            let idx = (z as usize) * NX + (x as usize);
            if !prev[idx] && cardinal_neighbors(&prev, x, z) >= 3 {
                slice[idx] = true;
            }
        }
    }

    // Pass 2 & 3: strip single-cell teeth/spikes protruding with <= 1 cardinal neighbor.
    for _ in 0..2 {
        let snap = *slice;
        for z in 0..NZ as isize {
            for x in 0..NX as isize {
                let idx = (z as usize) * NX + (x as usize);
                if snap[idx] && cardinal_neighbors(&snap, x, z) <= 1 {
                    slice[idx] = false;
                }
            }
        }
    }
}

fn rasterize_tier_slice(
    cloud: &mut SlabCloud,
    tier: usize,
    lobes: &[Lobe2D],
    threshold: f32,
    seed: u32,
    erosion: f32,
) {
    let mut slice = [false; NX * NZ];
    for iz in 0..NZ {
        let z = cell_center_xz(iz, NZ);
        for ix in 0..NX {
            let x = cell_center_xz(ix, NX);
            let value = eval_lobes(lobes, x, z, seed.wrapping_add(tier as u32 * 31), erosion);
            if value > threshold {
                slice[iz * NX + ix] = true;
            }
        }
    }
    clean_horizontal_slice(&mut slice);
    for iz in 0..NZ {
        for ix in 0..NX {
            cloud.occupied[SlabCloud::index(tier, ix, iz)] = slice[iz * NX + ix];
        }
    }
}

/// Counts how many 2D greedy merged rectangles describe all horizontal tiers (diagnostic metric
/// confirming the cloud decomposes into a small number of broad rectangular slabs).
fn count_greedy_merged_rectangles(cloud: &SlabCloud) -> usize {
    let mut boxes = 0usize;
    for tier in 0..TIERS {
        let mut used = [false; NX * NZ];
        for z0 in 0..NZ {
            for x0 in 0..NX {
                if !cloud.is_solid(tier as isize, x0 as isize, z0 as isize) || used[z0 * NX + x0] {
                    continue;
                }
                let mut w = 1usize;
                while x0 + w < NX
                    && cloud.is_solid(tier as isize, (x0 + w) as isize, z0 as isize)
                    && !used[z0 * NX + x0 + w]
                {
                    w += 1;
                }
                let mut d = 1usize;
                'extend_z: while z0 + d < NZ {
                    for dx in 0..w {
                        if !cloud.is_solid(tier as isize, (x0 + dx) as isize, (z0 + d) as isize)
                            || used[(z0 + d) * NX + x0 + dx]
                        {
                            break 'extend_z;
                        }
                    }
                    d += 1;
                }
                for dz in 0..d {
                    for dx in 0..w {
                        used[(z0 + dz) * NX + x0 + dx] = true;
                    }
                }
                boxes += 1;
            }
        }
    }
    boxes
}

/// Prunes any upper floating fragments not supported by (or connected to) the Tier 1 main deck,
/// while preserving intentional Tier 1 flat companion cloudlets beside the main skirt.
fn prune_unsupported_upper_fragments(cloud: &mut SlabCloud) {
    let total = TIERS * NZ * NX;
    let mut supported = vec![false; total];
    let mut queue = VecDeque::new();

    // Seed flood-fill from every occupied cell in Tier 1 (the main cloud deck & companion cloudlets).
    for iz in 0..NZ {
        for ix in 0..NX {
            let idx = SlabCloud::index(1, ix, iz);
            if cloud.occupied[idx] {
                supported[idx] = true;
                queue.push_back((1isize, ix as isize, iz as isize));
            }
        }
    }

    while let Some((t, x, z)) = queue.pop_front() {
        for [dt, dx, dz] in [
            [1, 0, 0],
            [-1, 0, 0],
            [0, 1, 0],
            [0, -1, 0],
            [0, 0, 1],
            [0, 0, -1],
        ] {
            let (nt, nx, nz) = (t + dt, x + dx, z + dz);
            if !cloud.is_solid(nt, nx, nz) {
                continue;
            }
            let n_idx = SlabCloud::index(nt as usize, nx as usize, nz as usize);
            if !supported[n_idx] {
                supported[n_idx] = true;
                queue.push_back((nt, nx, nz));
            }
        }
    }

    for (idx, cell) in cloud.occupied.iter_mut().enumerate() {
        if !supported[idx] {
            *cell = false;
        }
    }
}

fn generate_cumulus_slabs(cloud: &mut SlabCloud, rng: &mut Rng, seed: u32, erosion: f32) {
    let drift_angle = rng.range(-0.45, 0.45);
    // Broad multi-lobe base deck + 1..2 detached companion cloudlets on Tier 1.
    let mut base_lobes = vec![Lobe2D::new(
        rng.range(-3.0, 3.0),
        rng.range(-2.0, 2.0),
        rng.range(25.0, 31.0),
        rng.range(17.5, 22.5),
        drift_angle,
        1.0,
    )];
    for i in 0..4 {
        let a = (i as f32) * std::f32::consts::TAU / 4.0 + rng.range(-0.4, 0.4);
        base_lobes.push(Lobe2D::new(
            a.cos() * rng.range(14.0, 22.0),
            a.sin() * rng.range(10.0, 15.5),
            rng.range(14.0, 21.0),
            rng.range(11.0, 16.0),
            drift_angle + rng.range(-0.3, 0.3),
            rng.range(0.76, 0.95),
        ));
    }
    // Companion flat drift slab near one flank of Tier 1.
    let comp_side = if rng.unit() > 0.5 { 1.0 } else { -1.0 };
    let mut tier1_lobes = base_lobes.clone();
    tier1_lobes.push(Lobe2D::new(
        comp_side * rng.range(31.0, 37.5),
        rng.range(-12.0, 12.0),
        rng.range(8.5, 11.5),
        rng.range(6.5, 8.8),
        drift_angle,
        0.72,
    ));

    // Asymmetric primary & secondary cumulus peaks seated on the wide deck.
    let peak_main = Lobe2D::new(
        rng.range(-6.0, 7.0),
        rng.range(-3.5, 3.5),
        rng.range(17.5, 22.0),
        rng.range(13.5, 17.0),
        drift_angle,
        1.05,
    );
    let peak_sec = Lobe2D::new(
        peak_main.cx + if peak_main.cx > 0.0 { -16.5 } else { 16.5 },
        rng.range(-6.0, 6.0),
        rng.range(13.0, 16.5),
        rng.range(10.5, 13.5),
        drift_angle - 0.2,
        0.86,
    );
    let peak_third = Lobe2D::new(
        rng.range(-10.0, 10.0),
        if peak_main.cz > 0.0 { -9.5 } else { 9.5 },
        rng.range(11.0, 14.5),
        rng.range(9.5, 12.5),
        drift_angle + 0.25,
        0.76,
    );
    let body_lobes = vec![peak_main, peak_sec, peak_third];
    let crown_lobes = vec![peak_main, peak_sec];

    rasterize_tier_slice(cloud, 0, &base_lobes, 0.44, seed, erosion * 0.7);
    rasterize_tier_slice(cloud, 1, &tier1_lobes, 0.18, seed, erosion);
    rasterize_tier_slice(cloud, 2, &base_lobes, 0.34, seed, erosion);
    rasterize_tier_slice(cloud, 3, &body_lobes, 0.28, seed, erosion);
    rasterize_tier_slice(cloud, 4, &crown_lobes, 0.45, seed, erosion * 0.8);
    rasterize_tier_slice(cloud, 5, &[peak_main], 0.64, seed, erosion * 0.6);
}

fn generate_stratocumulus_slabs(cloud: &mut SlabCloud, rng: &mut Rng, seed: u32, erosion: f32) {
    let axis_tilt = rng.range(-0.28, 0.28);
    let mut deck_lobes = Vec::new();
    for i in 0..5 {
        let t = (i as f32 / 4.0) * 2.0 - 1.0;
        let cx = t * rng.range(24.0, 29.0) + rng.range(-3.0, 3.0);
        let cz = t * 14.0 * axis_tilt + rng.range(-6.5, 6.5);
        deck_lobes.push(Lobe2D::new(
            cx,
            cz,
            rng.range(15.5, 22.0),
            rng.range(12.5, 18.0),
            axis_tilt + rng.range(-0.2, 0.2),
            rng.range(0.82, 1.02),
        ));
    }
    let mut tier1_lobes = deck_lobes.clone();
    // Thin outlying shelf pads on both ends so stratocumulus banks link across the horizon.
    for sign in [-1.0f32, 1.0] {
        tier1_lobes.push(Lobe2D::new(
            sign * rng.range(33.0, 39.0),
            rng.range(-9.0, 9.0),
            rng.range(8.0, 11.0),
            rng.range(6.5, 9.0),
            axis_tilt,
            0.68,
        ));
    }

    let ridge_a = deck_lobes[1];
    let ridge_b = deck_lobes[3];

    rasterize_tier_slice(cloud, 0, &deck_lobes, 0.48, seed, erosion * 0.6);
    rasterize_tier_slice(cloud, 1, &tier1_lobes, 0.17, seed, erosion);
    rasterize_tier_slice(cloud, 2, &deck_lobes, 0.36, seed, erosion);
    rasterize_tier_slice(cloud, 3, &[ridge_a, ridge_b], 0.56, seed, erosion * 0.8);
}

fn generate_tower_slabs(cloud: &mut SlabCloud, rng: &mut Rng, seed: u32, erosion: f32) {
    // Wind shear direction along which the upper anvil cantilevers smoothly.
    let wind_dir = if rng.unit() > 0.5 { 1.0f32 } else { -1.0 };
    let wind_z = rng.range(-0.35, 0.35);

    // Wide, muscular pyramidal base deck (NEVER a skinny mushroom stem!).
    let mut base_lobes = vec![
        Lobe2D::new(
            -wind_dir * 5.0,
            0.0,
            rng.range(24.0, 29.0),
            rng.range(18.0, 22.0),
            0.15 * wind_dir,
            1.02,
        ),
        Lobe2D::new(
            wind_dir * 11.0,
            wind_z * 6.0,
            rng.range(17.0, 22.0),
            rng.range(14.0, 17.5),
            -0.12 * wind_dir,
            0.88,
        ),
        Lobe2D::new(
            -wind_dir * 17.0,
            -wind_z * 7.0,
            rng.range(14.0, 18.5),
            rng.range(12.0, 15.5),
            0.2,
            0.82,
        ),
    ];
    let mut tier1_lobes = base_lobes.clone();
    tier1_lobes.push(Lobe2D::new(
        -wind_dir * rng.range(32.0, 38.0),
        rng.range(-10.0, 10.0),
        rng.range(8.5, 11.0),
        rng.range(6.5, 8.5),
        0.0,
        0.70,
    ));

    // Broad stepped convective shoulders rising toward the main updraft core.
    let updraft_core = Lobe2D::new(
        -wind_dir * 2.5,
        wind_z * 2.0,
        rng.range(16.0, 19.5),
        rng.range(13.0, 16.5),
        0.1 * wind_dir,
        1.06,
    );
    let flank_tower = Lobe2D::new(
        -wind_dir * 13.5,
        -wind_z * 4.5,
        rng.range(12.5, 15.5),
        rng.range(10.5, 13.5),
        0.0,
        0.86,
    );
    base_lobes.push(updraft_core);

    // Upper convective column & downwind-swept flat anvil canopy (Tiers 6 & 7).
    let upper_column = Lobe2D::new(
        wind_dir * 1.5,
        wind_z * 3.0,
        rng.range(14.0, 17.0),
        rng.range(11.5, 14.5),
        0.08 * wind_dir,
        1.0,
    );
    let anvil_neck = Lobe2D::new(
        wind_dir * 8.5,
        wind_z * 5.0,
        rng.range(19.0, 23.5),
        rng.range(14.0, 18.0),
        0.08 * wind_dir,
        0.96,
    );
    let anvil_canopy = [
        Lobe2D::new(
            wind_dir * 13.5,
            wind_z * 6.5,
            rng.range(24.0, 30.0),
            rng.range(16.5, 21.0),
            0.10 * wind_dir,
            1.02,
        ),
        Lobe2D::new(
            -wind_dir * 1.5,
            wind_z * 2.0,
            rng.range(14.5, 18.0),
            rng.range(12.5, 15.5),
            0.0,
            0.90,
        ),
    ];

    rasterize_tier_slice(cloud, 0, &base_lobes, 0.44, seed, erosion * 0.7);
    rasterize_tier_slice(cloud, 1, &tier1_lobes, 0.18, seed, erosion);
    rasterize_tier_slice(cloud, 2, &base_lobes, 0.34, seed, erosion);
    rasterize_tier_slice(cloud, 3, &[updraft_core, flank_tower], 0.28, seed, erosion);
    rasterize_tier_slice(
        cloud,
        4,
        &[updraft_core, flank_tower],
        0.42,
        seed,
        erosion * 0.8,
    );
    rasterize_tier_slice(cloud, 5, &[upper_column], 0.36, seed, erosion * 0.7);
    rasterize_tier_slice(
        cloud,
        6,
        &[upper_column, anvil_neck],
        0.32,
        seed,
        erosion * 0.75,
    );
    rasterize_tier_slice(cloud, 7, &anvil_canopy, 0.28, seed, erosion * 0.85);
}

pub fn generate_cloud_with_archetype(
    seed: u32,
    erosion: f32,
    archetype: CloudArchetype,
) -> SlabCloud {
    let mut rng = Rng::new(seed ^ ((archetype as u32).wrapping_mul(0x85EB_CA6B)));
    let mut cloud = SlabCloud::new(archetype);
    match archetype {
        CloudArchetype::Cumulus => generate_cumulus_slabs(&mut cloud, &mut rng, seed, erosion),
        CloudArchetype::Stratocumulus => {
            generate_stratocumulus_slabs(&mut cloud, &mut rng, seed, erosion)
        }
        CloudArchetype::Tower => generate_tower_slabs(&mut cloud, &mut rng, seed, erosion),
    }
    prune_unsupported_upper_fragments(&mut cloud);

    let slab_cells = cloud.occupied.iter().filter(|&&v| v).count();
    let merged_boxes = count_greedy_merged_rectangles(&cloud);
    let mut active_tiers = 0usize;
    let mut top_height = 0.0f32;
    for (tier, &[_, y_top]) in TIER_BOUNDS.iter().enumerate() {
        let tier_has_any = (0..NZ)
            .any(|iz| (0..NX).any(|ix| cloud.is_solid(tier as isize, ix as isize, iz as isize)));
        if tier_has_any {
            active_tiers += 1;
            top_height = top_height.max(y_top);
        }
    }
    let (faces, culled_interior_faces) = count_faces(&cloud);
    cloud.stats = CloudStats {
        archetype,
        slab_cells,
        merged_boxes,
        active_tiers,
        faces,
        culled_interior_faces,
        top_height,
    };
    cloud
}

pub fn generate_cloud(seed: u32, erosion: f32) -> SlabCloud {
    let kind = CloudArchetype::from_slot((seed as usize) % 3);
    generate_cloud_with_archetype(seed, erosion, kind)
}

fn count_faces(cloud: &SlabCloud) -> (usize, usize) {
    let mut outer = 0usize;
    let mut culled = 0usize;
    for tier in 0..TIERS as isize {
        for iz in 0..NZ as isize {
            for ix in 0..NX as isize {
                if !cloud.is_solid(tier, ix, iz) {
                    continue;
                }
                for [dt, dx, dz] in [
                    [0, 1, 0],
                    [0, -1, 0],
                    [1, 0, 0],
                    [-1, 0, 0],
                    [0, 0, 1],
                    [0, 0, -1],
                ] {
                    if cloud.is_solid(tier + dt, ix + dx, iz + dz) {
                        culled += 1;
                    } else {
                        outer += 1;
                    }
                }
            }
        }
    }
    (outer, culled)
}

fn world_point_is_solid(cloud: &SlabCloud, x: f32, y: f32, z: f32) -> bool {
    if !(0.0..ENV_HEIGHT).contains(&y) {
        return false;
    }
    let fx = (x + ENV_WIDTH * 0.5) / CELL_XZ;
    let fz = (z + ENV_DEPTH * 0.5) / CELL_XZ;
    if fx < 0.0 || fz < 0.0 {
        return false;
    }
    let ix = fx.floor() as isize;
    let iz = fz.floor() as isize;
    for (tier, &[y0, y1]) in TIER_BOUNDS.iter().enumerate() {
        if y >= y0 && y < y1 {
            return cloud.is_solid(tier as isize, ix, iz);
        }
    }
    false
}

/// Computes smooth volumetric optical thickness, soft sky bounce (without harsh black corner
/// creases!), and wide-cone 4-cardinal macro self-shadow at an outer slab point.
fn evaluate_optical_attributes(cloud: &SlabCloud, pos: Vec3) -> (f32, f32, [f32; 4]) {
    // 1. Local neighborhood mass / optical thickness in a 9-unit 3D kernel:
    // thin single-tier skirts and companion cloudlets get ~0.22..0.48, deep cores approach 1.0.
    let mut mass_hits = 0.0f32;
    let mut mass_total = 0.0f32;
    for dy in [-3.2f32, 0.0, 3.2] {
        for dz in [-4.0f32, 0.0, 4.0] {
            for dx in [-4.0f32, 0.0, 4.0] {
                let w = if dx == 0.0 && dy == 0.0 && dz == 0.0 {
                    2.0
                } else {
                    1.0
                };
                mass_total += w;
                if world_point_is_solid(cloud, pos.x + dx, pos.y + dy, pos.z + dz) {
                    mass_hits += w;
                }
            }
        }
    }
    let local_thickness = (mass_hits / mass_total * 1.55).clamp(0.14, 1.0);

    // 2. Soft sky openness: wide upward cone check so broad anvil overhangs cast soft shade
    // underneath without painting black grid lines inside sunlit step corners.
    let mut overhead_block = 0.0f32;
    for &(up_y, spread, weight) in &[
        (3.5f32, 1.5f32, 0.22f32),
        (7.5, 3.0, 0.24),
        (12.5, 4.5, 0.22),
        (18.0, 6.0, 0.18),
    ] {
        let mut hits = 0.0f32;
        for [ox, oz] in [
            [0.0f32, 0.0],
            [spread, 0.0],
            [-spread, 0.0],
            [0.0, spread],
            [0.0, -spread],
        ] {
            if world_point_is_solid(cloud, pos.x + ox, pos.y + up_y, pos.z + oz) {
                hits += 0.2;
            }
        }
        overhead_block += hits * weight;
    }
    let sky_openness = (1.0 - overhead_block).clamp(0.22, 1.0);

    // 3. Soft 4-cardinal macro slanted optical shadow [+X, -X, +Z, -Z].
    const DIRS: [[f32; 2]; 4] = [[1.0, 0.0], [-1.0, 0.0], [0.0, 1.0], [0.0, -1.0]];
    const STEPS: [(f32, f32); 6] = [
        (4.0, 0.24),
        (8.5, 0.22),
        (14.0, 0.19),
        (21.0, 0.15),
        (29.0, 0.12),
        (38.0, 0.08),
    ];
    let mut cardinal = [0.0f32; 4];
    for (dir_idx, &[dx, dz]) in DIRS.iter().enumerate() {
        let perp = [-dz, dx];
        let mut occ = 0.0f32;
        for &(dist, weight) in &STEPS {
            let spread = dist * 0.18;
            let mut sub = 0.0f32;
            for s in [-1.0f32, 0.0, 1.0] {
                let sx = pos.x + dx * dist + perp[0] * spread * s;
                let sy = pos.y + 0.58 * dist;
                let sz = pos.z + dz * dist + perp[1] * spread * s;
                if world_point_is_solid(cloud, sx, sy, sz) {
                    sub += 1.0 / 3.0;
                }
            }
            occ += sub * weight;
        }
        cardinal[dir_idx] = occ.clamp(0.0, 1.0);
    }

    (local_thickness, sky_openness, cardinal)
}

struct SlabFace {
    normal: [i32; 3],
    neighbor_step: [isize; 3],
    corners: [[f32; 3]; 4],
}

const SLAB_FACES: [SlabFace; 6] = [
    SlabFace {
        normal: [1, 0, 0],
        neighbor_step: [0, 1, 0],
        corners: [[1., 0., 0.], [1., 1., 0.], [1., 1., 1.], [1., 0., 1.]],
    },
    SlabFace {
        normal: [-1, 0, 0],
        neighbor_step: [0, -1, 0],
        corners: [[0., 0., 0.], [0., 0., 1.], [0., 1., 1.], [0., 1., 0.]],
    },
    SlabFace {
        normal: [0, 1, 0],
        neighbor_step: [1, 0, 0],
        corners: [[0., 1., 0.], [0., 1., 1.], [1., 1., 1.], [1., 1., 0.]],
    },
    SlabFace {
        normal: [0, -1, 0],
        neighbor_step: [-1, 0, 0],
        corners: [[0., 0., 0.], [1., 0., 0.], [1., 0., 1.], [0., 0., 1.]],
    },
    SlabFace {
        normal: [0, 0, 1],
        neighbor_step: [0, 0, 1],
        corners: [[0., 0., 1.], [1., 0., 1.], [1., 1., 1.], [0., 1., 1.]],
    },
    SlabFace {
        normal: [0, 0, -1],
        neighbor_step: [0, 0, -1],
        corners: [[0., 0., 0.], [0., 1., 0.], [1., 1., 0.], [1., 0., 0.]],
    },
];

pub fn append_cloud_mesh(
    cloud: &SlabCloud,
    offset: Vec3,
    vertices: &mut Vec<CloudVertex>,
    indices: &mut Vec<u32>,
) {
    let base_x = -ENV_WIDTH * 0.5;
    let base_z = -ENV_DEPTH * 0.5;
    let top_inv = 1.0 / cloud.stats.top_height.max(1.0);

    for (tier, &[y0, y1]) in TIER_BOUNDS.iter().enumerate() {
        let dy = y1 - y0;
        let tier_tag = (tier + 1) as f32;
        for iz in 0..NZ {
            let z0 = base_z + (iz as f32) * CELL_XZ;
            for ix in 0..NX {
                if !cloud.is_solid(tier as isize, ix as isize, iz as isize) {
                    continue;
                }
                let x0 = base_x + (ix as f32) * CELL_XZ;
                for face in SLAB_FACES {
                    if cloud.is_solid(
                        tier as isize + face.neighbor_step[0],
                        ix as isize + face.neighbor_step[1],
                        iz as isize + face.neighbor_step[2],
                    ) {
                        continue;
                    }
                    let normal_f = [
                        face.normal[0] as f32,
                        face.normal[1] as f32,
                        face.normal[2] as f32,
                    ];
                    let start = vertices.len() as u32;
                    for corner in face.corners {
                        let local_pos = Vec3::new(
                            x0 + corner[0] * CELL_XZ,
                            y0 + corner[1] * dy,
                            z0 + corner[2] * CELL_XZ,
                        );
                        let sample_pos =
                            local_pos + Vec3::new(normal_f[0], normal_f[1], normal_f[2]) * 0.35;
                        let (thickness, sky_openness, occ_cardinal) =
                            evaluate_optical_attributes(cloud, sample_pos);
                        let world_pos = local_pos + offset;
                        vertices.push(CloudVertex {
                            position: [world_pos.x, world_pos.y, world_pos.z],
                            normal: normal_f,
                            intrinsic: [
                                thickness,
                                (local_pos.y * top_inv).clamp(0.0, 1.0),
                                sky_openness,
                                tier_tag,
                            ],
                            occ_cardinal,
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
    let half = 420.0f32;
    let count = (half * 2.0 / tile) as i32;
    for iz in 0..count {
        for ix in 0..count {
            let x0 = -half + ix as f32 * tile;
            let z0 = -half + iz as f32 * tile;
            let x1 = x0 + tile;
            let z1 = z0 + tile;
            let center = ((x0 + x1) * 0.5).hypot((z0 + z1) * 0.5);
            let mix = ((center - 80.0) / 340.0).clamp(0.0, 1.0);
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
