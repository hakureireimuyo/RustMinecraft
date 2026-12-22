use bytemuck::{Pod, Zeroable};
use glam::Vec3;

/// Coarse anisotropic Minecraft block grid for a single cloud prototype:
/// `16 x 8 x 12` blocks where each block is `6.0` wide x `4.0` tall x `6.0` deep (`96 x 32 x 72`).
/// Every cloud is a direct union of monotonically supported axis-aligned rectangular box spans,
/// eliminating curved staircase teeth and narrow mushroom stems.
pub const BX: usize = 16;
pub const BY: usize = 8;
pub const BZ: usize = 12;

pub const BLOCK_XZ: f32 = 6.0;
pub const BLOCK_Y: f32 = 4.0;

pub const ENV_WIDTH: f32 = (BX as f32) * BLOCK_XZ; // 96.0
pub const ENV_HEIGHT: f32 = (BY as f32) * BLOCK_Y; // 32.0
pub const ENV_DEPTH: f32 = (BZ as f32) * BLOCK_XZ; // 72.0

/// Base physical scale (meters per prototype unit) at `instance.scale == 1.0`.
pub const WORLD_METERS_PER_UNIT: f32 = 14.0;
pub const PROTO_CAPTURE_CENTER_Y: f32 = 14.0;
pub const ORTHO_HALF_W: f32 = 56.0;
pub const ORTHO_HALF_H: f32 = 28.0;
pub const ORTHO_HALF_D: f32 = 68.0;

/// Simulated lifting condensation level (cloud flat base altitude) in world meters.
pub const CLOUD_BASE_WORLD_Y: f32 = 1000.0;
pub const MIN_FIELD_DIST_M: f32 = 4_500.0;
pub const MAX_FIELD_DIST_M: f32 = 92_000.0;

pub const BASE_HEIGHT: f32 = 22.0;
pub const SPACING: f32 = 112.0;
pub const PROTOTYPE_COUNT: usize = 6;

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

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct CloudVertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    /// [local_thickness (0..1), height_norm (0..1), sky_openness (0..1), block_tag (1..8, or 0 ground)]
    pub intrinsic: [f32; 4],
    /// Soft macro optical shadow along [+X, -X, +Z, -Z] in prototype space.
    pub occ_cardinal: [f32; 4],
}

#[derive(Clone, Debug, PartialEq)]
pub struct BoxCloud {
    pub archetype: CloudArchetype,
    occupied: Vec<bool>,
    pub stats: CloudStats,
}

impl BoxCloud {
    fn new(archetype: CloudArchetype) -> Self {
        Self {
            archetype,
            occupied: vec![false; BY * BZ * BX],
            stats: CloudStats {
                archetype,
                ..CloudStats::default()
            },
        }
    }

    #[inline]
    fn index(iy: usize, ix: usize, iz: usize) -> usize {
        (iy * BZ + iz) * BX + ix
    }

    #[inline]
    pub fn is_solid(&self, iy: isize, ix: isize, iz: isize) -> bool {
        if iy < 0 || ix < 0 || iz < 0 || iy >= BY as isize || ix >= BX as isize || iz >= BZ as isize
        {
            return false;
        }
        self.occupied[Self::index(iy as usize, ix as usize, iz as usize)]
    }

    /// Stamps an axis-aligned rectangular box `[x0..x1, y0..y1, z0..z1]` clamped to the grid.
    fn stamp_box(&mut self, x0: i32, x1: i32, y0: i32, y1: i32, z0: i32, z1: i32) {
        let xa = x0.clamp(0, BX as i32) as usize;
        let xb = x1.clamp(0, BX as i32) as usize;
        let ya = y0.clamp(0, BY as i32) as usize;
        let yb = y1.clamp(0, BY as i32) as usize;
        let za = z0.clamp(0, BZ as i32) as usize;
        let zb = z1.clamp(0, BZ as i32) as usize;
        if xa >= xb || ya >= yb || za >= zb {
            return;
        }
        for iy in ya..yb {
            for iz in za..zb {
                for ix in xa..xb {
                    self.occupied[Self::index(iy, ix, iz)] = true;
                }
            }
        }
    }

    /// Enforces downward pyramidal support: every block at `iy > 0` must sit directly on top
    /// of a solid block at `iy - 1`, guaranteeing flat bases and zero mushroom overhangs.
    fn enforce_vertical_support(&mut self) {
        for iy in 1..BY {
            for iz in 0..BZ {
                for ix in 0..BX {
                    if !self.occupied[Self::index(iy - 1, ix, iz)] {
                        self.occupied[Self::index(iy, ix, iz)] = false;
                    }
                }
            }
        }
    }

    pub fn occupied(&self) -> &[bool] {
        &self.occupied
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CloudStats {
    pub archetype: CloudArchetype,
    pub coarse_blocks: usize,
    pub merged_boxes: usize,
    pub active_layers: usize,
    pub faces: usize,
    pub culled_interior_faces: usize,
    pub top_height: f32,
}

impl Default for CloudStats {
    fn default() -> Self {
        Self {
            archetype: CloudArchetype::Cumulus,
            coarse_blocks: 0,
            merged_boxes: 0,
            active_layers: 0,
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

    fn irange(&mut self, low: i32, high_inclusive: i32) -> i32 {
        if high_inclusive <= low {
            return low;
        }
        let span = (high_inclusive - low + 1) as u32;
        low + (self.next_u32() % span) as i32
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

fn fbm2(x: f32, z: f32, seed: u32, octaves: u32) -> f32 {
    let mut px = x;
    let mut pz = z;
    let mut amp = 0.5f32;
    let mut sum = 0.0f32;
    let mut norm = 0.0f32;
    for oct in 0..octaves {
        sum += value_noise(px, pz, seed.wrapping_add(oct * 7919)) * amp;
        norm += amp;
        px = px * 2.03 + 13.7;
        pz = pz * 2.03 - 9.1;
        amp *= 0.5;
    }
    sum / norm.max(1e-5)
}

/// Erodes corner blocks of upper layers proportionally to `erosion` while keeping clean boxes.
fn apply_box_corner_erosion(cloud: &mut BoxCloud, seed: u32, erosion: f32) {
    if erosion <= 0.02 {
        return;
    }
    for iy in (1..BY).rev() {
        let snap = cloud.occupied.clone();
        for iz in 0..BZ {
            for ix in 0..BX {
                let idx = BoxCloud::index(iy, ix, iz);
                if !snap[idx] {
                    continue;
                }
                // Never erode a block that supports an occupied block above it.
                if iy + 1 < BY && snap[BoxCloud::index(iy + 1, ix, iz)] {
                    continue;
                }
                let neighbors = usize::from(ix > 0 && snap[BoxCloud::index(iy, ix - 1, iz)])
                    + usize::from(ix + 1 < BX && snap[BoxCloud::index(iy, ix + 1, iz)])
                    + usize::from(iz > 0 && snap[BoxCloud::index(iy, ix, iz - 1)])
                    + usize::from(iz + 1 < BZ && snap[BoxCloud::index(iy, ix, iz + 1)]);
                if neighbors <= 2 {
                    let n = lattice(ix as i32 + iy as i32 * 17, iz as i32, seed);
                    if n < erosion * 0.42 {
                        cloud.occupied[idx] = false;
                    }
                }
            }
        }
    }
}

/// Wide, flat 1..2 layer Minecraft cloud slab (`Stratocumulus` / basal sheet).
fn build_stratocumulus_boxes(cloud: &mut BoxCloud, rng: &mut Rng) {
    let cx = rng.irange(7, 9);
    let cz = rng.irange(5, 7);
    let hw = rng.irange(5, 7);
    let hd = rng.irange(3, 4);
    cloud.stamp_box(cx - hw, cx + hw, 0, 1, cz - hd, cz + hd);

    // 3..4 overlapping rectangular wing slabs creating bold right-angle bays.
    for _ in 0..rng.irange(3, 4) {
        let wx = cx + rng.irange(-5, 5);
        let wz = cz + rng.irange(-3, 3);
        let w_hw = rng.irange(2, 4);
        let w_hd = rng.irange(2, 3);
        cloud.stamp_box(wx - w_hw, wx + w_hw, 0, 1, wz - w_hd, wz + w_hd);
    }

    // Low broad dorsal ridge inset on top (`y = 1..2`).
    let rw = (hw - rng.irange(1, 2)).max(2);
    let rd = (hd - 1).max(2);
    let rx = cx + rng.irange(-1, 1);
    cloud.stamp_box(rx - rw, rx + rw, 1, 2, cz - rd, cz + rd);
}

/// Classic 3..5 layer chunky stepped Minecraft cumulus puff.
fn build_cumulus_boxes(cloud: &mut BoxCloud, rng: &mut Rng) {
    let cx = rng.irange(7, 9);
    let cz = rng.irange(5, 7);
    let hw = rng.irange(5, 6);
    let hd = rng.irange(3, 4);

    // Broad flat base (`y = 0..1`) + asymmetric wing boxes.
    cloud.stamp_box(cx - hw, cx + hw, 0, 1, cz - hd, cz + hd);
    for sign in [-1, 1] {
        let ox = cx + sign * rng.irange(2, 4);
        let oz = cz + rng.irange(-2, 2);
        cloud.stamp_box(
            ox - rng.irange(2, 3),
            ox + rng.irange(2, 3),
            0,
            1,
            oz - rng.irange(2, 3),
            oz + rng.irange(2, 3),
        );
    }

    // Second terrace (`y = 1..2`).
    let lean = if rng.unit() > 0.5 { 1 } else { -1 };
    let s1_x = cx + lean;
    cloud.stamp_box(
        s1_x - (hw - 1),
        s1_x + (hw - 1),
        1,
        2,
        cz - (hd - 1).max(2),
        cz + (hd - 1).max(2),
    );
    // Secondary shoulder lobe (`y = 1..3`).
    let sec_x = cx - lean * rng.irange(2, 3);
    let sec_z = cz + rng.irange(-1, 1);
    cloud.stamp_box(sec_x - 2, sec_x + 2, 1, 3, sec_z - 2, sec_z + 2);

    // Primary crown stack (`y = 2..4`, optional `4..5`).
    let peak_x = cx + lean * rng.irange(0, 2);
    let peak_z = cz + rng.irange(-1, 1);
    cloud.stamp_box(peak_x - 3, peak_x + 3, 2, 3, peak_z - 2, peak_z + 2);
    cloud.stamp_box(peak_x - 2, peak_x + 2, 3, 4, peak_z - 2, peak_z + 1);
    if rng.unit() > 0.35 {
        cloud.stamp_box(peak_x - 1, peak_x + 2, 4, 5, peak_z - 1, peak_z + 1);
    }
}

/// Monumental 6..7 layer broad-shouldered pyramidal massif (no narrow waist or mushroom cap!).
fn build_massif_boxes(cloud: &mut BoxCloud, rng: &mut Rng) {
    let lean = if rng.unit() > 0.5 { 1 } else { -1 };
    let cx = 8;
    let cz = 6;

    // Wide sturdy pedestal (`y = 0..2`).
    cloud.stamp_box(cx - 6, cx + 6, 0, 1, cz - 4, cz + 4);
    cloud.stamp_box(cx - 7, cx + 5, 0, 1, cz - 3, cz + 3);
    cloud.stamp_box(cx - 5, cx + 5, 1, 2, cz - 4, cz + 4);

    // Stepped lower shoulders (`y = 2..4`) with a distinct secondary turret on the upwind flank.
    let main_x = cx + lean;
    cloud.stamp_box(main_x - 4, main_x + 4, 2, 3, cz - 3, cz + 3);
    cloud.stamp_box(main_x - 3, main_x + 4, 3, 4, cz - 3, cz + 3);

    let flank_x = cx - lean * 3;
    let flank_z = cz + rng.irange(-1, 1);
    cloud.stamp_box(flank_x - 2, flank_x + 2, 2, 4, flank_z - 2, flank_z + 2);

    // High massif tower climbing smoothly to `y = 6..7` (flush on leeward wall, stepped on windward).
    cloud.stamp_box(main_x - 2, main_x + 3, 4, 5, cz - 2, cz + 2);
    cloud.stamp_box(main_x - 1, main_x + 3, 5, 6, cz - 2, cz + 2);
    let top_layers = rng.irange(6, 7);
    cloud.stamp_box(main_x, main_x + 3, 6, top_layers + 1, cz - 1, cz + 2);
}

fn count_greedy_merged_rectangles(cloud: &BoxCloud) -> usize {
    let mut boxes = 0usize;
    for iy in 0..BY {
        let mut used = [false; BX * BZ];
        for z0 in 0..BZ {
            for x0 in 0..BX {
                if !cloud.is_solid(iy as isize, x0 as isize, z0 as isize) || used[z0 * BX + x0] {
                    continue;
                }
                let mut w = 1usize;
                while x0 + w < BX
                    && cloud.is_solid(iy as isize, (x0 + w) as isize, z0 as isize)
                    && !used[z0 * BX + x0 + w]
                {
                    w += 1;
                }
                let mut d = 1usize;
                'extend_z: while z0 + d < BZ {
                    for dx in 0..w {
                        if !cloud.is_solid(iy as isize, (x0 + dx) as isize, (z0 + d) as isize)
                            || used[(z0 + d) * BX + x0 + dx]
                        {
                            break 'extend_z;
                        }
                    }
                    d += 1;
                }
                for dz in 0..d {
                    for dx in 0..w {
                        used[(z0 + dz) * BX + x0 + dx] = true;
                    }
                }
                boxes += 1;
            }
        }
    }
    boxes
}

pub fn generate_cloud_with_archetype(
    seed: u32,
    erosion: f32,
    archetype: CloudArchetype,
) -> BoxCloud {
    let mut rng = Rng::new(seed ^ ((archetype as u32).wrapping_mul(0x85EB_CA6B)));
    let mut cloud = BoxCloud::new(archetype);
    match archetype {
        CloudArchetype::Stratocumulus => build_stratocumulus_boxes(&mut cloud, &mut rng),
        CloudArchetype::Cumulus => build_cumulus_boxes(&mut cloud, &mut rng),
        CloudArchetype::Tower => build_massif_boxes(&mut cloud, &mut rng),
    }
    apply_box_corner_erosion(&mut cloud, seed, erosion);
    cloud.enforce_vertical_support();

    let coarse_blocks = cloud.occupied.iter().filter(|&&v| v).count();
    let merged_boxes = count_greedy_merged_rectangles(&cloud);
    let mut active_layers = 0usize;
    let mut top_height = 0.0f32;
    for iy in 0..BY {
        let has_any = (0..BZ)
            .any(|iz| (0..BX).any(|ix| cloud.is_solid(iy as isize, ix as isize, iz as isize)));
        if has_any {
            active_layers += 1;
            top_height = ((iy + 1) as f32) * BLOCK_Y;
        }
    }
    let (faces, culled_interior_faces) = count_faces(&cloud);
    cloud.stats = CloudStats {
        archetype,
        coarse_blocks,
        merged_boxes,
        active_layers,
        faces,
        culled_interior_faces,
        top_height,
    };
    cloud
}

pub fn generate_cloud(seed: u32, erosion: f32) -> BoxCloud {
    let kind = CloudArchetype::from_slot((seed as usize) % 3);
    generate_cloud_with_archetype(seed, erosion, kind)
}

fn count_faces(cloud: &BoxCloud) -> (usize, usize) {
    let mut outer = 0usize;
    let mut culled = 0usize;
    for iy in 0..BY as isize {
        for iz in 0..BZ as isize {
            for ix in 0..BX as isize {
                if !cloud.is_solid(iy, ix, iz) {
                    continue;
                }
                for face in BLOCK_FACES {
                    if cloud.is_solid(
                        iy + face.neighbor_step[0],
                        ix + face.neighbor_step[1],
                        iz + face.neighbor_step[2],
                    ) {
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

fn world_point_is_solid(cloud: &BoxCloud, x: f32, y: f32, z: f32) -> bool {
    if !(0.0..ENV_HEIGHT).contains(&y) {
        return false;
    }
    let fx = (x + ENV_WIDTH * 0.5) / BLOCK_XZ;
    let fy = y / BLOCK_Y;
    let fz = (z + ENV_DEPTH * 0.5) / BLOCK_XZ;
    if fx < 0.0 || fy < 0.0 || fz < 0.0 {
        return false;
    }
    cloud.is_solid(
        fy.floor() as isize,
        fx.floor() as isize,
        fz.floor() as isize,
    )
}

fn evaluate_optical_attributes(cloud: &BoxCloud, pos: Vec3) -> (f32, f32, [f32; 4]) {
    let mut mass_hits = 0.0f32;
    let mut mass_total = 0.0f32;
    for dy in [-3.5f32, 0.0, 3.5] {
        for dz in [-5.0f32, 0.0, 5.0] {
            for dx in [-5.0f32, 0.0, 5.0] {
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
    let local_thickness = (mass_hits / mass_total * 1.55).clamp(0.15, 1.0);

    let mut overhead_block = 0.0f32;
    for &(up_y, spread, weight) in &[
        (4.0f32, 2.0f32, 0.24f32),
        (8.5, 4.0, 0.24),
        (14.0, 6.0, 0.20),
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
    let sky_openness = (1.0 - overhead_block).clamp(0.28, 1.0);

    const DIRS: [[f32; 2]; 4] = [[1.0, 0.0], [-1.0, 0.0], [0.0, 1.0], [0.0, -1.0]];
    const STEPS: [(f32, f32); 5] = [
        (5.5, 0.28),
        (11.5, 0.24),
        (18.5, 0.20),
        (26.5, 0.16),
        (36.0, 0.12),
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
                let sy = pos.y + 0.56 * dist;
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

struct BlockFace {
    normal: [i32; 3],
    /// `[dy, dx, dz]`
    neighbor_step: [isize; 3],
    origin: [f32; 3],
    axis_u: [f32; 3],
    axis_v: [f32; 3],
}

/// All 6 faces maintain outward right-handed CCW winding (`axis_u x axis_v == normal`).
const BLOCK_FACES: [BlockFace; 6] = [
    BlockFace {
        normal: [1, 0, 0],
        neighbor_step: [0, 1, 0],
        origin: [1.0, 0.0, 0.0],
        axis_u: [0.0, 1.0, 0.0],
        axis_v: [0.0, 0.0, 1.0],
    },
    BlockFace {
        normal: [-1, 0, 0],
        neighbor_step: [0, -1, 0],
        origin: [0.0, 0.0, 0.0],
        axis_u: [0.0, 0.0, 1.0],
        axis_v: [0.0, 1.0, 0.0],
    },
    BlockFace {
        normal: [0, 1, 0],
        neighbor_step: [1, 0, 0],
        origin: [0.0, 1.0, 0.0],
        axis_u: [0.0, 0.0, 1.0],
        axis_v: [1.0, 0.0, 0.0],
    },
    BlockFace {
        normal: [0, -1, 0],
        neighbor_step: [-1, 0, 0],
        origin: [0.0, 0.0, 0.0],
        axis_u: [1.0, 0.0, 0.0],
        axis_v: [0.0, 0.0, 1.0],
    },
    BlockFace {
        normal: [0, 0, 1],
        neighbor_step: [0, 0, 1],
        origin: [0.0, 0.0, 1.0],
        axis_u: [1.0, 0.0, 0.0],
        axis_v: [0.0, 1.0, 0.0],
    },
    BlockFace {
        normal: [0, 0, -1],
        neighbor_step: [0, 0, -1],
        origin: [0.0, 0.0, 0.0],
        axis_u: [0.0, 1.0, 0.0],
        axis_v: [1.0, 0.0, 0.0],
    },
];

/// Emits the watertight outer shell of `6 x 4 x 6` coarse blocks, subdividing each exposed block
/// face `2 x 2` so smooth macro shading interpolates cleanly across crisp orthogonal faces.
pub fn append_cloud_mesh(
    cloud: &BoxCloud,
    offset: Vec3,
    vertices: &mut Vec<CloudVertex>,
    indices: &mut Vec<u32>,
) {
    let base_x = -ENV_WIDTH * 0.5;
    let base_z = -ENV_DEPTH * 0.5;
    let top_inv = 1.0 / cloud.stats.top_height.max(1.0);
    let scale = Vec3::new(BLOCK_XZ, BLOCK_Y, BLOCK_XZ);

    for iy in 0..BY {
        let y0 = (iy as f32) * BLOCK_Y;
        let block_tag = (iy + 1) as f32;
        for iz in 0..BZ {
            let z0 = base_z + (iz as f32) * BLOCK_XZ;
            for ix in 0..BX {
                if !cloud.is_solid(iy as isize, ix as isize, iz as isize) {
                    continue;
                }
                let x0 = base_x + (ix as f32) * BLOCK_XZ;
                let cell_min = Vec3::new(x0, y0, z0);

                for face in BLOCK_FACES {
                    if cloud.is_solid(
                        iy as isize + face.neighbor_step[0],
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
                    let n_vec = Vec3::from_array(normal_f);
                    let f_origin = Vec3::from_array(face.origin);
                    let f_u = Vec3::from_array(face.axis_u);
                    let f_v = Vec3::from_array(face.axis_v);

                    for sv in 0..2 {
                        let v0 = sv as f32 * 0.5;
                        let v1 = v0 + 0.5;
                        for su in 0..2 {
                            let u0 = su as f32 * 0.5;
                            let u1 = u0 + 0.5;
                            let start = vertices.len() as u32;
                            for [cu, cv] in [[u0, v0], [u1, v0], [u1, v1], [u0, v1]] {
                                let unit_p = f_origin + f_u * cu + f_v * cv;
                                let local_pos = cell_min + unit_p * scale;
                                let (thickness, sky_open, occ_cardinal) =
                                    evaluate_optical_attributes(cloud, local_pos + n_vec * 0.4);
                                let world_pos = local_pos + offset;
                                vertices.push(CloudVertex {
                                    position: [world_pos.x, world_pos.y, world_pos.z],
                                    normal: normal_f,
                                    intrinsic: [
                                        thickness,
                                        (local_pos.y * top_inv).clamp(0.0, 1.0),
                                        sky_open,
                                        block_tag,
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

// ---------------- Continuous 2D XZ Cloud-System Field & Painter's Projection ----------------

/// Four orthogonal block-world orientations in the `XZ` horizontal plane around `+Y`.
/// Non-90° world rotations are unrepresentable so every cloud's block edges stay strictly
/// parallel to the global Minecraft `X` and `Z` axes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CardinalYaw {
    Deg0 = 0,
    Deg90 = 1,
    Deg180 = 2,
    Deg270 = 3,
}

impl CardinalYaw {
    pub const fn from_quarter(quarter: u32) -> Self {
        match quarter & 3 {
            0 => Self::Deg0,
            1 => Self::Deg90,
            2 => Self::Deg180,
            _ => Self::Deg270,
        }
    }

    pub const fn quarter_turns(self) -> u32 {
        self as u32
    }

    pub const fn degrees(self) -> f32 {
        (self as u32 as f32) * 90.0
    }
}

/// One placed cloud instance in world `(X, Y, Z)` coordinates (`XZ` horizontal plane, `Y` altitude),
/// aligned strictly to the 4 cardinal block-world axes and sorted back-to-front by `distance_m`.
#[derive(Clone, Copy, Debug)]
pub struct WorldCloudInstance {
    pub x_m: f32,
    pub base_y_m: f32,
    pub z_m: f32,
    pub cluster_x_m: f32,
    pub cluster_z_m: f32,
    pub distance_m: f32,
    pub scale: f32,
    pub proto_idx: u32,
    pub cardinal_yaw: CardinalYaw,
    /// `1` = ultra-far (> 34 km), `2` = mid (14..34 km), `3` = near (4.5..14 km).
    pub depth_band: u8,
}

/// GPU instance data for one 2D quad splatted onto the equirectangular horizon band.
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct BandQuadInstance {
    /// `[u_center, v_center, u_half, v_half]` in normalized `[0..1]` equirectangular coordinates.
    pub uv_rect: [f32; 4],
    /// `[proto_idx, az_idx, el_idx, distance_km]`
    pub atlas_and_dist: [f32; 4],
    /// `[azimuth_rad, elevation_rad, scale_tint, _pad]`
    pub angles: [f32; 4],
}

fn stretch01(v: f32, gain: f32) -> f32 {
    ((v - 0.5) * gain + 0.5).clamp(0.0, 1.0)
}

fn weather_envelope_xz(x_km: f32, z_km: f32, wind_cos: f32, wind_sin: f32, seed: u32) -> f32 {
    // Regional (~36 km) moist/dry air masses + wind-aligned (~17 km) cloud streets across the
    // 180 km horizon disk, gated by broad azimuthal subsidence corridors so some sightlines stay
    // open all the way to the 90 km horizon while moist sectors stack deep overlapping cloud banks.
    let along = (x_km * wind_cos + z_km * wind_sin) * 0.022;
    let across = (-x_km * wind_sin + z_km * wind_cos) * 0.058;
    let synoptic = stretch01(fbm2(x_km * 0.028 + 13.7, z_km * 0.028 - 9.1, seed, 2), 1.75);
    let street = stretch01(fbm2(along - 4.3, across + 8.1, seed ^ 0xA511_E9B3, 3), 1.65);

    let az = x_km.atan2(-z_km);
    let phase1 = ((seed & 0xFFFF) as f32) * 0.0017;
    let phase2 = ((seed >> 16) as f32) * 0.0023;
    let corridor =
        (0.52 + 0.32 * (2.0 * az + phase1).sin() + 0.25 * (az - phase2).cos()).clamp(0.0, 1.0);

    let local_moisture = 0.55 * synoptic + 0.45 * street;
    local_moisture * (0.36 + 0.84 * corridor)
}

/// Generates a continuous `4.5 km .. 92 km` 2D `XZ` cloudscape organized into overlapping
/// mother-daughter cloud clusters, sorted strictly back-to-front by distance `sqrt(X^2 + Z^2)`.
pub fn build_distant_cloud_field(seed: u32) -> Vec<WorldCloudInstance> {
    let mut rng = Rng::new(seed ^ 0xC10D_F1E1);
    let wind_angle = rng.range(0.0, std::f32::consts::TAU);
    let (wind_sin, wind_cos) = wind_angle.sin_cos();

    // Logarithmically spaced radial rings from 4.8 km continuously out to 90 km (28 continuous ranks)
    // so near, mid and extreme-horizon distances overlap without gaps while keeping quad count ~2,200.
    let radial_ranks = 28usize;
    let r_min = 4_800.0f32;
    let r_max = 90_000.0f32;
    let growth = (r_max / r_min).powf(1.0 / (radial_ranks as f32));

    let mut instances = Vec::with_capacity(2600);

    for rank in 0..radial_ranks {
        let r0 = r_min * growth.powi(rank as i32);
        let r1 = r0 * growth;
        let r_mid = 0.5 * (r0 + r1);
        let dist_t = ((r_mid - r_min) / (r_max - r_min)).clamp(0.0, 1.0);

        // Physical cluster spacing scales gently from ~2.35 km near to ~5.5 km at 90 km.
        let target_cluster_spacing_m = 2_350.0 + 3_150.0 * dist_t;
        let circumference = std::f32::consts::TAU * r_mid;
        let az_cells = ((circumference / target_cluster_spacing_m).round() as usize).max(12);

        for cell in 0..az_cells {
            let cell_seed = seed
                .wrapping_add((rank as u32) * 4099)
                .wrapping_add((cell as u32) * 131);
            let mut local_rng = Rng::new(cell_seed);

            let az = ((cell as f32) + local_rng.range(0.12, 0.88)) * std::f32::consts::TAU
                / (az_cells as f32);
            let radius = local_rng.range(r0, r1);
            let cx = radius * az.sin();
            let cz = -radius * az.cos();

            let env = weather_envelope_xz(cx * 0.001, cz * 0.001, wind_cos, wind_sin, seed);
            // Leave clear-sky horizon corridors where dry air masses / subsidence dominate.
            if env < 0.46 {
                continue;
            }
            let strength = ((env - 0.46) / 0.36).clamp(0.08, 1.0);

            // Shared lifting condensation base altitude for this entire cluster (`~972..1028 m`),
            // quantized to half-block steps so overlapping basal decks form one flush flat bottom.
            let block_grid_m = BLOCK_XZ * WORLD_METERS_PER_UNIT;
            let snap_xz = |v: f32| (v / block_grid_m).round() * block_grid_m;
            let cx = snap_xz(cx);
            let cz = snap_xz(cz);

            let base_wave =
                value_noise(cx * 0.00008 + 5.2, cz * 0.00008 - 3.4, seed ^ 0x1B87_3593) - 0.5;
            let cluster_base_y = CLOUD_BASE_WORLD_Y + (base_wave * 2.0).round() * 28.0;

            // Distant clusters use slightly broader scale so 60..90 km cloud banks coalesce cleanly.
            let dist_scale_boost = 1.0 + 0.55 * dist_t;
            let cluster_radius_m = (1_150.0 + 1_350.0 * strength) * dist_scale_boost;
            // Orthogonal cluster spine aligned strictly with world X or world Z.
            let spine_along_x = (local_rng.next_u32() & 1) == 0;

            let push_member = |list: &mut Vec<WorldCloudInstance>,
                               mx: f32,
                               my: f32,
                               mz: f32,
                               scale: f32,
                               proto_idx: u32,
                               cardinal_yaw: CardinalYaw| {
                let mx = snap_xz(mx);
                let mz = snap_xz(mz);
                let d = mx.hypot(mz);
                if !(MIN_FIELD_DIST_M..=MAX_FIELD_DIST_M).contains(&d) {
                    return;
                }
                let depth_band = depth_band_for_distance(d);
                list.push(WorldCloudInstance {
                    x_m: mx,
                    base_y_m: my,
                    z_m: mz,
                    cluster_x_m: cx,
                    cluster_z_m: cz,
                    distance_m: d,
                    scale,
                    proto_idx,
                    cardinal_yaw,
                    depth_band,
                });
            };

            // 1. Overlapping flat basal decks (`Stratocumulus`, prototype slots 1 or 4):
            //    2..3 wide plates on the exact same `cluster_base_y` and 4-cardinal axes.
            let deck_count = 2 + usize::from(strength > 0.55);
            for i in 0..deck_count {
                let t = if deck_count > 1 {
                    (i as f32 / (deck_count - 1) as f32) - 0.5
                } else {
                    0.0
                };
                let along_off = t * cluster_radius_m * 1.02;
                let side_off = local_rng.range(-0.24, 0.24) * cluster_radius_m;
                let (dx, dz) = if spine_along_x {
                    (along_off, side_off)
                } else {
                    (side_off, along_off)
                };
                let variant = if local_rng.unit() > 0.5 { 4 } else { 1 };
                let yaw = CardinalYaw::from_quarter(local_rng.next_u32());
                push_member(
                    &mut instances,
                    cx + dx,
                    cluster_base_y,
                    cz + dz,
                    local_rng.range(1.10, 1.50) * dist_scale_boost,
                    variant,
                    yaw,
                );
            }

            // 2. Overlapping flanking cumulus puffs (`Cumulus`, prototype slots 0 or 3):
            let puff_count = 2 + ((strength * 3.2) as usize);
            for _ in 0..puff_count {
                let dx = local_rng.range(-0.72, 0.72) * cluster_radius_m;
                let dz = local_rng.range(-0.72, 0.72) * cluster_radius_m;
                let variant = if local_rng.unit() > 0.5 { 3 } else { 0 };
                let yaw = CardinalYaw::from_quarter(local_rng.next_u32());
                push_member(
                    &mut instances,
                    cx + dx,
                    cluster_base_y,
                    cz + dz,
                    local_rng.range(0.84, 1.28) * dist_scale_boost,
                    variant,
                    yaw,
                );
            }

            // 3. Central convective massif peak(s) (`Tower/Massif`, prototype slots 2 or 5)
            //    emerging out of the overlapping shoulders on the shared orthogonal block grid:
            if strength > 0.42 {
                let peak_count = 1 + usize::from(strength > 0.78);
                for _ in 0..peak_count {
                    let dx = local_rng.range(-0.28, 0.28) * cluster_radius_m;
                    let dz = local_rng.range(-0.28, 0.28) * cluster_radius_m;
                    let variant = if local_rng.unit() > 0.5 { 5 } else { 2 };
                    let yaw = CardinalYaw::from_quarter(local_rng.next_u32());
                    push_member(
                        &mut instances,
                        cx + dx,
                        cluster_base_y,
                        cz + dz,
                        local_rng.range(0.96, 1.42) * dist_scale_boost,
                        variant,
                        yaw,
                    );
                }
            }
        }
    }

    // Strict back-to-front Painter's sort: farthest distance drawn first, nearest drawn last!
    instances.sort_by(|a, b| b.distance_m.total_cmp(&a.distance_m));
    instances
}

fn depth_band_for_distance(distance_m: f32) -> u8 {
    if distance_m > 34_000.0 {
        1
    } else if distance_m > 14_000.0 {
        2
    } else {
        3
    }
}

fn wrap_signed_coord(value: f32, half_extent: f32) -> f32 {
    let span = 2.0 * half_extent;
    (value + half_extent).rem_euclid(span) - half_extent
}

pub fn nearest_pitch_row_index(sky_el_deg: f32, pitch_degs: &[f32; 7]) -> u32 {
    let mut best = 0u32;
    let mut best_diff = f32::INFINITY;
    for (idx, &deg) in pitch_degs.iter().enumerate() {
        let diff = (sky_el_deg - deg).abs();
        if diff < best_diff {
            best_diff = diff;
            best = idx as u32;
        }
    }
    best
}

/// Projects the back-to-front sorted 2D `XZ` cloud field onto the equirectangular band for
/// a given `player_y`, world `+X` cardinal wind translation `wind_x_m`, and `layer_mask`
/// (`[far, mid, near]`). `azimuth_views` must be a multiple of 4 so the 4 cardinal `90°`
/// orientations map to exact integer turntable offsets without breaking cluster edge parallelism.
pub fn project_field_to_band_quads(
    field: &[WorldCloudInstance],
    player_y: f32,
    wind_x_m: f32,
    layer_mask: [bool; 3],
    pitch_row_degs: &[f32; 7],
    azimuth_views: u32,
) -> ([f32; 2], Vec<BandQuadInstance>) {
    assert!(
        azimuth_views >= 4 && azimuth_views.is_multiple_of(4),
        "azimuth_views ({azimuth_views}) must be a positive multiple of 4 cardinal directions"
    );
    let quarter_step = azimuth_views / 4;
    let base_tile_w_m = 2.0 * ORTHO_HALF_W * WORLD_METERS_PER_UNIT;
    let capture_center_offset_m = PROTO_CAPTURE_CENTER_Y * WORLD_METERS_PER_UNIT;
    let has_wind_shift = wind_x_m.abs() > 1e-3;

    let mut min_deg = f32::INFINITY;
    let mut max_deg = f32::NEG_INFINITY;

    struct Projected {
        az_deg: f32,
        el_deg: f32,
        ang_w_deg: f32,
        ang_h_deg: f32,
        proto_idx: u32,
        az_idx: u32,
        el_idx: u32,
        dist_km: f32,
        scale_tint: f32,
    }

    let mut temp = Vec::with_capacity(field.len());
    for inst in field {
        let (x_m, z_m, cl_x_m, cl_z_m, distance_m, depth_band) = if has_wind_shift {
            // Translate whole clusters along world +X (Eastward) so the global XZ voxel grid
            // never rotates and clusters never tear across the periodic wrap boundary.
            let cl_x = wrap_signed_coord(inst.cluster_x_m + wind_x_m, MAX_FIELD_DIST_M);
            let x = cl_x + (inst.x_m - inst.cluster_x_m);
            let z = inst.z_m;
            let d = x.hypot(z);
            if !(MIN_FIELD_DIST_M..=MAX_FIELD_DIST_M).contains(&d) {
                continue;
            }
            (x, z, cl_x, inst.cluster_z_m, d, depth_band_for_distance(d))
        } else {
            (
                inst.x_m,
                inst.z_m,
                inst.cluster_x_m,
                inst.cluster_z_m,
                inst.distance_m,
                inst.depth_band,
            )
        };

        let mask_idx = (depth_band.saturating_sub(1) as usize).min(2);
        if !layer_mask[mask_idx] {
            continue;
        }

        // Orthographic tile center in world Y sits `scale * capture_center_offset_m` above `base_y_m`,
        // so flat cloud bottoms (`y = 0` in prototype space) align on the shared condensation base!
        let center_y_m = inst.base_y_m + inst.scale * capture_center_offset_m;
        let el_rad = (center_y_m - player_y).atan2(distance_m);
        let el_deg = el_rad.to_degrees();

        // Constant orthographic angular size at distance `D` (no internal perspective foreshortening).
        let ang_w_deg = ((base_tile_w_m * inst.scale) / distance_m).to_degrees();
        let ang_h_deg = ang_w_deg * 0.5;

        min_deg = min_deg.min(el_deg - ang_h_deg * 0.5 - 0.35);
        max_deg = max_deg.max(el_deg + ang_h_deg * 0.5 + 0.35);

        let az_deg = x_m.atan2(-z_m).to_degrees();

        // Sightline observation angle of the world XZ grid is shared across each cluster so
        // overlapping clouds in a massif have 100% parallel block edges, while each member's
        // own world rotation only shifts by exact 90° quarter-turns `{0, 1, 2, 3} * quarter_step`.
        let cluster_az_deg = cl_x_m.atan2(-cl_z_m).to_degrees();
        let cluster_turntable_deg = (-cluster_az_deg).rem_euclid(360.0);
        let base_az_idx = ((cluster_turntable_deg / 360.0 * (azimuth_views as f32)).round() as u32)
            % azimuth_views;
        let yaw_shift = inst.cardinal_yaw.quarter_turns() * quarter_step;
        let az_idx = (base_az_idx + azimuth_views - yaw_shift) % azimuth_views;
        let el_idx = nearest_pitch_row_index(el_deg, pitch_row_degs);

        temp.push(Projected {
            az_deg,
            el_deg,
            ang_w_deg,
            ang_h_deg,
            proto_idx: inst.proto_idx,
            az_idx,
            el_idx,
            dist_km: distance_m * 0.001,
            scale_tint: inst.scale.clamp(0.6, 2.2),
        });
    }

    if has_wind_shift {
        temp.sort_by(|a, b| b.dist_km.total_cmp(&a.dist_km));
    }

    let window = if min_deg.is_finite() && max_deg.is_finite() {
        let bottom = min_deg.clamp(-45.0, 42.0);
        let top = max_deg.clamp(bottom + 2.0, 45.0);
        [bottom, top]
    } else {
        [0.5, 10.5]
    };
    let band_span = (window[1] - window[0]).max(0.5);

    let mut quads = Vec::with_capacity(temp.len() + 64);
    for p in temp {
        let u_center = (p.az_deg + 180.0) / 360.0;
        let v_center = (window[1] - p.el_deg) / band_span;
        let u_half = (p.ang_w_deg / 360.0) * 0.5;
        let v_half = (p.ang_h_deg / band_span) * 0.5;

        let make_quad = |uc: f32| BandQuadInstance {
            uv_rect: [uc, v_center, u_half, v_half],
            atlas_and_dist: [
                p.proto_idx as f32,
                p.az_idx as f32,
                p.el_idx as f32,
                p.dist_km,
            ],
            angles: [
                p.az_deg.to_radians(),
                p.el_deg.to_radians(),
                p.scale_tint,
                0.0,
            ],
        };

        quads.push(make_quad(u_center));
        // Duplicate seam-straddling quads at `u ± 1.0` at the exact same Painter's depth index!
        if u_center - u_half < 0.0 {
            quads.push(make_quad(u_center + 1.0));
        } else if u_center + u_half > 1.0 {
            quads.push(make_quad(u_center - 1.0));
        }
    }

    (window, quads)
}
