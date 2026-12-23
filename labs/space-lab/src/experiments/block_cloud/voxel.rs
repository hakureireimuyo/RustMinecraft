use glam::Vec3;

/// Anisotropic stylized Minecraft block grid inside the fixed `96 x 32 x 72` prototype envelope:
/// `24 x 12 x 18` blocks (`4.0 x 2.667 x 4.0` prototype units per block).
///
/// Generation synthesizes three established procedural cloud morphology mechanisms:
/// 1. **Bouthors & Neyret (Eurographics 2004, "Modeling Clouds Shape")**: flat lifting-condensation
///    base plane (`y = 0`) + multi-plume skeleton topologies (arc, L-hook, branched ridge, twin-core
///    saddle, main body + satellite puff) with recursive child billow spheres sprouting on the
///    upper/leeward hemisphere (`r_child / r_parent ~ 0.55..0.78`).
/// 2. **Webanck et al. (Eurographics 2018, "Procedural Cloudscapes") & Schneider ("Nubis")**:
///    smooth implicit blob union minus 2-octave 3D Euclidean Worley (`F1`) cellular erosion
///    `D(p) = phi(p) - delta(y, erosion) * W(p)` to carve deep cauliflower clefts and bays.
/// 3. **Dobashi et al. (SIGGRAPH 2000) 3D Cellular Automaton & Anchored Cantilever Support**:
///    discrete 3D condensation/extinction smoothing eliminates 1-cell comb teeth while allowing
///    sturdy laterally anchored billow undercuts and wind-sheared anvil shelves (`1..2` cells).
pub const BX: usize = 24;
pub const BY: usize = 12;
pub const BZ: usize = 18;

pub const BLOCK_XZ: f32 = 4.0;
pub const BLOCK_Y: f32 = 32.0 / (BY as f32);

pub const ENV_WIDTH: f32 = (BX as f32) * BLOCK_XZ; // 96.0
pub const ENV_HEIGHT: f32 = (BY as f32) * BLOCK_Y; // 32.0
pub const ENV_DEPTH: f32 = (BZ as f32) * BLOCK_XZ; // 72.0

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

#[derive(Clone, Debug, PartialEq)]
pub struct BoxCloud {
    pub archetype: CloudArchetype,
    pub(super) occupied: Vec<bool>,
    pub stats: CloudStats,
}

impl BoxCloud {
    pub(super) fn new(archetype: CloudArchetype) -> Self {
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
    pub(super) fn index(iy: usize, ix: usize, iz: usize) -> usize {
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

    pub fn occupied(&self) -> &[bool] {
        &self.occupied
    }
}

pub(super) struct BlockFace {
    pub normal: [i32; 3],
    /// `[dy, dx, dz]`
    pub neighbor_step: [isize; 3],
    pub origin: [f32; 3],
    pub axis_u: [f32; 3],
    pub axis_v: [f32; 3],
}

/// All 6 faces maintain outward right-handed CCW winding (`axis_u x axis_v == normal`).
pub(super) const BLOCK_FACES: [BlockFace; 6] = [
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

pub(super) struct Rng(u64);

impl Rng {
    pub(super) fn new(seed: u32) -> Self {
        Self(u64::from(seed).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0xD1B5_4A32_D192_ED03)
    }

    pub(super) fn next_u32(&mut self) -> u32 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut value = self.0;
        value = (value ^ (value >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        value = (value ^ (value >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        ((value ^ (value >> 31)) >> 32) as u32
    }

    pub(super) fn unit(&mut self) -> f32 {
        (self.next_u32() >> 8) as f32 / 16_777_216.0
    }

    pub(super) fn range(&mut self, low: f32, high: f32) -> f32 {
        low + (high - low) * self.unit()
    }

    pub(super) fn irange(&mut self, low: i32, high_inclusive: i32) -> i32 {
        if high_inclusive <= low {
            return low;
        }
        let span = (high_inclusive - low + 1) as u32;
        low + (self.next_u32() % span) as i32
    }
}

pub(super) fn lattice(ix: i32, iz: i32, seed: u32) -> f32 {
    let mut value = u64::from(seed)
        ^ (ix as i64 as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
        ^ (iz as i64 as u64).wrapping_mul(0xD1B5_4A32_D192_ED03);
    value = (value ^ (value >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    value = (value ^ (value >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    (((value ^ (value >> 31)) >> 40) as f32) / 16_777_216.0
}

pub(super) fn value_noise(x: f32, z: f32, seed: u32) -> f32 {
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

pub(super) fn fbm2(x: f32, z: f32, seed: u32, octaves: u32) -> f32 {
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

// ---------------- 3D Euclidean Worley (Cellular) Noise & Implicit Plume Primitives ----------------

#[inline]
fn hash3(ix: i32, iy: i32, iz: i32, seed: u32) -> u64 {
    let mut v = u64::from(seed)
        ^ (ix as i64 as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
        ^ (iy as i64 as u64).wrapping_mul(0xBF58_476D_1CE4_E5B9)
        ^ (iz as i64 as u64).wrapping_mul(0x94D0_49BB_1331_11EB);
    v = (v ^ (v >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    v = (v ^ (v >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    v ^ (v >> 31)
}

/// 3D Euclidean Worley `F1` distance clamped to `[0, 1]`: `0` at cell centers (billow cores),
/// `1` along inter-cell ridges (carving cauliflower creases when subtracted from macro density).
fn worley_f1_3d(p: Vec3, seed: u32) -> f32 {
    let base_x = p.x.floor() as i32;
    let base_y = p.y.floor() as i32;
    let base_z = p.z.floor() as i32;
    let mut min_dist_sq = f32::INFINITY;

    for dz in -1..=1 {
        for dy in -1..=1 {
            for dx in -1..=1 {
                let cx = base_x + dx;
                let cy = base_y + dy;
                let cz = base_z + dz;
                let h = hash3(cx, cy, cz, seed);
                let jx = ((h & 0xFFFF) as f32) / 65535.0;
                let jy = (((h >> 16) & 0xFFFF) as f32) / 65535.0;
                let jz = (((h >> 32) & 0xFFFF) as f32) / 65535.0;
                let feat = Vec3::new(cx as f32 + jx, cy as f32 + jy, cz as f32 + jz);
                let d2 = (p - feat).length_squared();
                if d2 < min_dist_sq {
                    min_dist_sq = d2;
                }
            }
        }
    }
    min_dist_sq.sqrt().clamp(0.0, 1.0)
}

/// Multi-octave 3D Worley erosion field `delta(p) in [0, 1]`.
fn worley_erosion_fbm(p: Vec3, seed: u32) -> f32 {
    let f1 = worley_f1_3d(p, seed);
    let f2 = worley_f1_3d(p * 1.93 + Vec3::new(7.3, -4.1, 11.7), seed ^ 0x51F2_A93D);
    (0.66 * f1 + 0.34 * f2).clamp(0.0, 1.0)
}

/// Anisotropic convective blob / thermal parcel (Bouthors & Neyret 2004).
#[derive(Clone, Copy)]
struct PlumeBlob {
    center: Vec3,
    radii: Vec3,
    weight: f32,
}

impl PlumeBlob {
    /// Positive inside the ellipsoid (`weight` at center, `0` on surface, negative outside).
    #[inline]
    fn potential(self, p: Vec3) -> f32 {
        let q = (p - self.center) / self.radii;
        // Blend between Euclidean ellipsoid and super-ellipsoid (`L4` norm) so blobs naturally
        // favor bold blocky shoulders rather than overly round spheres.
        let r2 = q.length_squared();
        let r4 = (q.x.powi(4) + q.y.powi(4) + q.z.powi(4)).sqrt();
        let dist = (0.68 * r2.sqrt() + 0.32 * r4.sqrt()).max(0.0);
        self.weight * (1.0 - dist)
    }
}

/// Polynomial smooth maximum (`C1` implicit metaball blend between neighboring thermal lobes).
#[inline]
fn smooth_max(a: f32, b: f32, k: f32) -> f32 {
    if k <= 1e-4 {
        return a.max(b);
    }
    let h = (0.5 + 0.5 * (b - a) / k).clamp(0.0, 1.0);
    a * (1.0 - h) + b * h + k * h * (1.0 - h)
}

/// Five distinct planform skeleton topologies so clouds never degenerate into identical centered rectangles.
#[derive(Clone, Copy)]
enum PlanformKind {
    /// Curved crescent / bow enclosing a concave clear-sky bay on one side.
    CrescentArc,
    /// Right-angle L-hook / dogleg ridge with an asymmetric corner turret.
    LHook,
    /// Diagonal or crooked wind-sheared ridge with uneven multi-peak spine.
    CrookedRidge,
    /// Bifurcated Y-fork / twin-lobe saddle with a deep notch between two massifs.
    TwinSaddle,
    /// Asymmetric main body accompanied by a detached or semi-detached leeward satellite cloudlet.
    MainWithSatellite,
}

impl PlanformKind {
    fn pick(rng: &mut Rng) -> Self {
        match rng.irange(0, 4) {
            0 => Self::CrescentArc,
            1 => Self::LHook,
            2 => Self::CrookedRidge,
            3 => Self::TwinSaddle,
            _ => Self::MainWithSatellite,
        }
    }
}

/// Generates 2D anchor points `(x, z)` inside prototype space `[-34..34] x [-24..24]` along a
/// distinct non-centered skeleton topology, returning `(anchors, is_satellite_flag)`.
fn build_planform_anchors(
    kind: PlanformKind,
    rng: &mut Rng,
    span_x: f32,
    span_z: f32,
) -> Vec<(f32, f32, f32)> {
    let flip_x = if rng.unit() > 0.5 { 1.0 } else { -1.0 };
    let flip_z = if rng.unit() > 0.5 { 1.0 } else { -1.0 };
    let ox = rng.range(-4.5, 4.5);
    let oz = rng.range(-3.5, 3.5);

    match kind {
        PlanformKind::CrescentArc => {
            let bend = rng.range(0.45, 0.80) * span_z * flip_z;
            (-2..=2)
                .map(|i| {
                    let t = i as f32 * 0.5; // -1..1
                    let x = ox + t * span_x * flip_x;
                    let z = oz + (1.0 - t * t) * bend - 0.35 * bend;
                    let scale = 1.05 - 0.22 * t.abs() + rng.range(-0.10, 0.12);
                    (x, z, scale)
                })
                .collect()
        }
        PlanformKind::LHook => {
            // Long arm along X + perpendicular hook arm along Z, meeting at an off-center elbow.
            let elbow_x = ox - 0.32 * span_x * flip_x;
            let elbow_z = oz - 0.28 * span_z * flip_z;
            vec![
                (elbow_x, elbow_z, 1.15),
                (
                    elbow_x + 0.55 * span_x * flip_x,
                    elbow_z + rng.range(-2.5, 2.5),
                    0.96,
                ),
                (
                    elbow_x + 1.08 * span_x * flip_x,
                    elbow_z + rng.range(-3.0, 3.0),
                    0.78,
                ),
                (
                    elbow_x + rng.range(-2.5, 2.5),
                    elbow_z + 0.62 * span_z * flip_z,
                    0.92,
                ),
                (
                    elbow_x + rng.range(-2.5, 2.5),
                    elbow_z + 1.12 * span_z * flip_z,
                    0.74,
                ),
            ]
        }
        PlanformKind::CrookedRidge => {
            let skew = rng.range(0.28, 0.68) * flip_z;
            let kink = rng.range(-6.0, 6.0);
            vec![
                (ox - 0.92 * span_x * flip_x, oz - 0.75 * span_z * skew, 0.78),
                (
                    ox - 0.38 * span_x * flip_x,
                    oz - 0.20 * span_z * skew + kink,
                    1.12,
                ),
                (
                    ox + 0.18 * span_x * flip_x,
                    oz + 0.25 * span_z * skew - kink * 0.5,
                    1.02,
                ),
                (ox + 0.78 * span_x * flip_x, oz + 0.72 * span_z * skew, 0.84),
            ]
        }
        PlanformKind::TwinSaddle => {
            // Two well-separated convective cores bridged by a low offset apron + side spur.
            let sep_x = rng.range(0.68, 0.92) * span_x;
            let sep_z = rng.range(0.20, 0.55) * span_z * flip_z;
            vec![
                (ox - sep_x * flip_x, oz - sep_z, 1.16),
                (ox + sep_x * 0.88 * flip_x, oz + sep_z * 0.85, 1.02),
                (
                    ox - 0.08 * sep_x * flip_x,
                    oz + 0.45 * span_z * flip_z,
                    0.66,
                ),
                (
                    ox - 0.55 * sep_x * flip_x,
                    oz + 0.58 * span_z * flip_z,
                    0.74,
                ),
            ]
        }
        PlanformKind::MainWithSatellite => {
            // Asymmetric main cluster offset to one side + distinct detached companion puff.
            let main_x = ox - 0.36 * span_x * flip_x;
            let main_z = oz - 0.18 * span_z * flip_z;
            let sat_x = ox + 0.92 * span_x * flip_x;
            let sat_z = oz + 0.52 * span_z * flip_z;
            vec![
                (main_x, main_z, 1.18),
                (
                    main_x - 0.42 * span_x * flip_x,
                    main_z + 0.38 * span_z * flip_z,
                    0.90,
                ),
                (
                    main_x + 0.32 * span_x * flip_x,
                    main_z - 0.42 * span_z * flip_z,
                    0.84,
                ),
                (sat_x, sat_z, 0.62),
            ]
        }
    }
}

/// Spawns recursive child billow blobs on the upper/leeward hemisphere of a parent thermal blob
/// (Bouthors & Neyret 2004 hierarchical cumulus growth).
fn sprout_child_billows(
    blobs: &mut Vec<PlumeBlob>,
    parent: PlumeBlob,
    rng: &mut Rng,
    wind_xz: [f32; 2],
    child_count: i32,
    height_scale: f32,
    max_top: f32,
) {
    for i in 0..child_count {
        let ratio = rng.range(0.54, 0.78);
        let az = (i as f32) * 2.399_963 + rng.range(-0.65, 0.65); // Golden-angle spread + jitter
        let polar = rng.range(0.24, 1.02); // ~14°..58° from vertical
        let sin_p = polar.sin();
        let cos_p = polar.cos();

        let dir_x = az.cos() * sin_p + wind_xz[0] * 0.32;
        let dir_z = az.sin() * sin_p + wind_xz[1] * 0.32;
        let child_rx = (parent.radii.x * ratio).max(5.2);
        let child_rz = (parent.radii.z * ratio).max(5.0);
        let child_ry = (parent.radii.y * ratio * height_scale).max(3.6);

        let cy = (parent.center.y + parent.radii.y * cos_p * 0.64).min(max_top - child_ry * 0.72);
        let cx = (parent.center.x + dir_x * parent.radii.x * 0.66).clamp(-38.0, 38.0);
        let cz = (parent.center.z + dir_z * parent.radii.z * 0.66).clamp(-27.0, 27.0);

        blobs.push(PlumeBlob {
            center: Vec3::new(cx, cy, cz),
            radii: Vec3::new(child_rx, child_ry, child_rz),
            weight: parent.weight * rng.range(0.86, 1.04),
        });
    }
}

fn build_stratocumulus_plumes(rng: &mut Rng) -> (Vec<PlumeBlob>, Vec<PlumeBlob>, f32) {
    let kind = PlanformKind::pick(rng);
    let span_x = rng.range(22.0, 30.0);
    let span_z = rng.range(13.0, 19.0);
    let anchors = build_planform_anchors(kind, rng, span_x, span_z);
    let mut blobs = Vec::with_capacity(14);

    // Wide, flat condensation pads (`2..4` layers tall) with irregular bays, rifts, and 1..2 dorsal humps.
    for (idx, &(ax, az, scale)) in anchors.iter().enumerate() {
        let rx = rng.range(11.5, 17.5) * scale;
        let rz = rng.range(9.0, 14.5) * scale;
        let ry = rng.range(4.2, 6.8) * scale.clamp(0.75, 1.15);
        let base_lift = if scale < 0.68 { 1.6 } else { 0.8 };
        let parent = PlumeBlob {
            center: Vec3::new(ax, base_lift + ry * 0.35, az),
            radii: Vec3::new(rx, ry, rz),
            weight: 1.05,
        };
        blobs.push(parent);

        // Occasional low dorsal roll ridge on selected pads (`layers 2..4`, never a centered block).
        if idx == 0 || (idx == 2 && rng.unit() > 0.35) {
            blobs.push(PlumeBlob {
                center: Vec3::new(
                    (ax + rng.range(-4.5, 4.5)).clamp(-36.0, 36.0),
                    ry * 0.78 + rng.range(1.6, 3.2),
                    (az + rng.range(-3.5, 3.5)).clamp(-25.0, 25.0),
                ),
                radii: Vec3::new(rx * 0.68, rng.range(3.6, 5.2), rz * 0.66),
                weight: 0.96,
            });
        }
    }

    // Carve 1..2 negative-space dry notches / rifts so stratocumulus sheets have bold bays and gaps.
    let mut carvers = Vec::with_capacity(2);
    let rift_count = rng.irange(1, 2);
    for _ in 0..rift_count {
        let angle = rng.range(0.0, std::f32::consts::TAU);
        let rad = rng.range(14.0, 24.0);
        carvers.push(PlumeBlob {
            center: Vec3::new(angle.cos() * rad, 4.5, angle.sin() * rad * 0.75),
            radii: Vec3::new(rng.range(7.5, 11.5), 9.0, rng.range(6.5, 10.5)),
            weight: 0.78,
        });
    }

    (blobs, carvers, 0.24)
}

fn build_cumulus_plumes(rng: &mut Rng) -> (Vec<PlumeBlob>, Vec<PlumeBlob>, f32) {
    let kind = PlanformKind::pick(rng);
    let span_x = rng.range(20.0, 27.0);
    let span_z = rng.range(12.0, 17.5);
    let anchors = build_planform_anchors(kind, rng, span_x, span_z);
    let wind_angle = rng.range(0.0, std::f32::consts::TAU);
    let wind_xz = [wind_angle.cos(), wind_angle.sin()];

    let mut blobs = Vec::with_capacity(22);
    // Pick which anchor hosts the primary convective turret vs secondary competing turret(s).
    let primary_idx = if matches!(kind, PlanformKind::TwinSaddle) {
        0
    } else {
        rng.irange(0, (anchors.len() as i32 - 2).max(0)) as usize
    };

    for (idx, &(ax, az, scale)) in anchors.iter().enumerate() {
        let is_primary = idx == primary_idx;
        let is_satellite = scale < 0.65;
        let rx = rng.range(10.5, 15.0) * scale;
        let rz = rng.range(9.0, 13.5) * scale;
        let ry = if is_primary {
            rng.range(8.5, 11.0)
        } else if is_satellite {
            rng.range(4.2, 6.0)
        } else {
            rng.range(6.2, 8.8) * scale
        };

        let base = PlumeBlob {
            center: Vec3::new(ax, ry * 0.42 + if is_satellite { 1.8 } else { 0.6 }, az),
            radii: Vec3::new(rx, ry, rz),
            weight: if is_primary { 1.14 } else { 1.02 },
        };
        blobs.push(base);

        if is_primary {
            // Main rising cumulus turret climbing to layers 6..9 (`16..24` units) with wind lean.
            let lean_x = (ax + wind_xz[0] * rng.range(3.5, 7.5)).clamp(-34.0, 34.0);
            let lean_z = (az + wind_xz[1] * rng.range(2.5, 6.0)).clamp(-24.0, 24.0);
            let crown_ry = rng.range(7.2, 9.8);
            let crown_y = rng.range(11.0, 14.8);
            let crown = PlumeBlob {
                center: Vec3::new(lean_x, crown_y, lean_z),
                radii: Vec3::new(rx * 0.78, crown_ry, rz * 0.78),
                weight: 1.10,
            };
            blobs.push(crown);
            let child_n = rng.irange(2, 3);
            sprout_child_billows(&mut blobs, crown, rng, wind_xz, child_n, 1.05, 24.5);
        } else if !is_satellite && rng.unit() > 0.22 {
            // Secondary shoulder turret reaching an asymmetric intermediate height (`10..17` units).
            let child_n = rng.irange(1, 2);
            sprout_child_billows(&mut blobs, base, rng, wind_xz, child_n, 1.12, 18.5);
        }
    }

    // Carve an upwind or inter-lobe bay so the footprint has crisp concave pockets.
    let mut carvers = Vec::with_capacity(1);
    if rng.unit() > 0.30 {
        let bay_x = -wind_xz[0] * rng.range(13.0, 21.0) + rng.range(-5.0, 5.0);
        let bay_z = -wind_xz[1] * rng.range(10.0, 16.0) + rng.range(-4.0, 4.0);
        carvers.push(PlumeBlob {
            center: Vec3::new(bay_x, 7.5, bay_z),
            radii: Vec3::new(rng.range(7.0, 10.5), 11.0, rng.range(6.5, 9.5)),
            weight: 0.62,
        });
    }

    (blobs, carvers, 0.32)
}

fn build_tower_plumes(rng: &mut Rng) -> (Vec<PlumeBlob>, Vec<PlumeBlob>, f32) {
    let kind = PlanformKind::pick(rng);
    let span_x = rng.range(22.0, 29.0);
    let span_z = rng.range(14.0, 19.5);
    let anchors = build_planform_anchors(kind, rng, span_x, span_z);
    let wind_angle = rng.range(0.0, std::f32::consts::TAU);
    let wind_xz = [wind_angle.cos(), wind_angle.sin()];
    // Sub-style: 0 = wind-sheared cumulonimbus incus (cantilevered anvil shelf),
    //            1 = twin-spire congestus massif,
    //            2 = asymmetrical leaning calvus tower + flanking staircase ridge.
    let tower_style = rng.irange(0, 2);

    let mut blobs = Vec::with_capacity(28);
    let primary_idx = 0usize;
    let secondary_idx = if anchors.len() > 2 { 1 } else { 0 };

    // 1. Broad multi-lobed convective pedestal on the flat condensation level.
    for (idx, &(ax, az, scale)) in anchors.iter().enumerate() {
        let rx = rng.range(12.0, 17.5) * scale.clamp(0.70, 1.18);
        let rz = rng.range(10.5, 15.5) * scale.clamp(0.70, 1.18);
        let ry = rng.range(7.5, 11.0) * scale.clamp(0.75, 1.15);
        let base = PlumeBlob {
            center: Vec3::new(ax, ry * 0.45 + 0.5, az),
            radii: Vec3::new(rx, ry, rz),
            weight: 1.12,
        };
        blobs.push(base);
        if idx != primary_idx && rng.unit() > 0.30 {
            let n = rng.irange(1, 2);
            sprout_child_billows(&mut blobs, base, rng, wind_xz, n, 1.15, 21.0);
        }
    }

    // 2. Main ascending convective chimney (`y = 8..31`, leaning downwind with side cauliflower knuckles).
    let (p0x, p0z, _) = anchors[primary_idx];
    let shear_step_x = wind_xz[0] * rng.range(3.2, 6.2);
    let shear_step_z = wind_xz[1] * rng.range(2.4, 5.0);

    let mid_trunk = PlumeBlob {
        center: Vec3::new(
            (p0x + shear_step_x * 0.7).clamp(-32.0, 32.0),
            rng.range(13.5, 16.0),
            (p0z + shear_step_z * 0.7).clamp(-22.0, 22.0),
        ),
        radii: Vec3::new(
            rng.range(12.5, 15.5),
            rng.range(8.5, 10.5),
            rng.range(11.0, 13.8),
        ),
        weight: 1.15,
    };
    blobs.push(mid_trunk);
    sprout_child_billows(&mut blobs, mid_trunk, rng, wind_xz, 3, 1.05, 28.0);

    let upper_x = (p0x + shear_step_x * 1.45).clamp(-30.0, 30.0);
    let upper_z = (p0z + shear_step_z * 1.45).clamp(-20.0, 20.0);
    let upper_turret = PlumeBlob {
        center: Vec3::new(upper_x, rng.range(21.5, 24.5), upper_z),
        radii: Vec3::new(
            rng.range(10.0, 13.2),
            rng.range(7.5, 9.5),
            rng.range(9.2, 12.0),
        ),
        weight: 1.14,
    };
    blobs.push(upper_turret);

    match tower_style {
        0 => {
            // Wind-sheared anvil shelf (`incus`) spreading downwind near layers 9..12 + overshooting dome!
            let anvil_x = (upper_x + shear_step_x * 1.15).clamp(-29.0, 29.0);
            let anvil_z = (upper_z + shear_step_z * 1.15).clamp(-19.0, 19.0);
            blobs.push(PlumeBlob {
                center: Vec3::new(anvil_x, rng.range(25.5, 27.8), anvil_z),
                radii: Vec3::new(
                    rng.range(14.5, 18.5),
                    rng.range(4.2, 5.6),
                    rng.range(12.0, 15.5),
                ),
                weight: 1.08,
            });
            // Overshooting convective dome above the anvil deck:
            blobs.push(PlumeBlob {
                center: Vec3::new(upper_x, rng.range(27.5, 29.6), upper_z),
                radii: Vec3::new(
                    rng.range(7.5, 9.8),
                    rng.range(4.2, 5.4),
                    rng.range(7.0, 9.2),
                ),
                weight: 1.06,
            });
        }
        1 => {
            // Twin-spire congestus massif: high primary spire + distinct secondary spire across a saddle!
            sprout_child_billows(&mut blobs, upper_turret, rng, wind_xz, 2, 1.0, 31.5);
            let (s0x, s0z, _) = anchors[secondary_idx];
            let sec_spire = PlumeBlob {
                center: Vec3::new(
                    (s0x - shear_step_x * 0.4).clamp(-32.0, 32.0),
                    rng.range(17.5, 21.5),
                    (s0z - shear_step_z * 0.4).clamp(-22.0, 22.0),
                ),
                radii: Vec3::new(
                    rng.range(9.5, 12.2),
                    rng.range(7.5, 9.6),
                    rng.range(8.8, 11.2),
                ),
                weight: 1.10,
            };
            blobs.push(sec_spire);
            sprout_child_billows(&mut blobs, sec_spire, rng, wind_xz, 2, 1.0, 27.5);
        }
        _ => {
            // Steep windward cliff + cascading leeward billow turrets climbing to `30..32`.
            blobs.push(PlumeBlob {
                center: Vec3::new(upper_x, rng.range(26.5, 28.8), upper_z),
                radii: Vec3::new(
                    rng.range(8.8, 11.6),
                    rng.range(5.2, 6.8),
                    rng.range(8.2, 10.8),
                ),
                weight: 1.12,
            });
            sprout_child_billows(&mut blobs, upper_turret, rng, wind_xz, 3, 1.08, 31.5);
        }
    }

    let mut carvers = Vec::with_capacity(1);
    if rng.unit() > 0.35 {
        carvers.push(PlumeBlob {
            center: Vec3::new(
                (-wind_xz[0] * 17.0 + rng.range(-5.0, 5.0)).clamp(-36.0, 36.0),
                11.0,
                (-wind_xz[1] * 13.0 + rng.range(-4.0, 4.0)).clamp(-25.0, 25.0),
            ),
            radii: Vec3::new(rng.range(7.5, 10.5), 13.0, rng.range(7.0, 9.5)),
            weight: 0.56,
        });
    }

    (blobs, carvers, 0.30)
}

/// Evaluates the continuous 3D density field across the `BX x BY x BZ` voxel grid, then applies
/// Dobashi-inspired 3D cellular automaton condensation/extinction and anchored cantilever support.
fn sample_and_crystallize_voxels(
    cloud: &mut BoxCloud,
    blobs: &[PlumeBlob],
    carvers: &[PlumeBlob],
    base_erosion_gain: f32,
    erosion: f32,
    seed: u32,
) {
    let total = BY * BZ * BX;
    let mut potential = vec![-1.0f32; total];
    let base_x = -ENV_WIDTH * 0.5;
    let base_z = -ENV_DEPTH * 0.5;

    // Anisotropic Worley frequency: broader horizontally than vertically for flat-bottomed cumulus puffs.
    let worley_freq = Vec3::new(0.062, 0.082, 0.062);
    let worley_offset = Vec3::new(
        ((seed & 0xFF) as f32) * 0.17,
        (((seed >> 8) & 0xFF) as f32) * 0.13,
        (((seed >> 16) & 0xFF) as f32) * 0.19,
    );
    let eff_erosion = base_erosion_gain * (0.45 + 0.95 * erosion.clamp(0.0, 1.0));

    for iy in 0..BY {
        let y = ((iy as f32) + 0.5) * BLOCK_Y;
        let h_frac = (y / ENV_HEIGHT).clamp(0.0, 1.0);
        // Flat lifting condensation base boost at `iy == 0` so primary cloud bottoms form crisp flat decks,
        // while peripheral thin skirts can lift by 1 block (`iy == 1`).
        let lcl_flat_boost = if iy == 0 { 0.06 } else { 0.0 };
        // Height-dependent Worley erosion: lighter on the condensation base, strongest on cauliflower flanks.
        let height_erosion_scale = if iy == 0 {
            0.52
        } else {
            0.78 + 0.42 * h_frac.sqrt()
        };

        for iz in 0..BZ {
            let z = base_z + ((iz as f32) + 0.5) * BLOCK_XZ;
            for ix in 0..BX {
                let x = base_x + ((ix as f32) + 0.5) * BLOCK_XZ;
                let p = Vec3::new(x, y, z);

                let mut phi = -1.0f32;
                for blob in blobs {
                    phi = smooth_max(phi, blob.potential(p), 0.16);
                }
                for carver in carvers {
                    let cut = carver.potential(p).max(0.0);
                    phi -= cut * 0.85;
                }

                if phi > -0.35 {
                    let w = worley_erosion_fbm(p * worley_freq + worley_offset, seed ^ 0xC10D_77A3);
                    // Deepen Worley carving on outer shells (`phi < 0.38`), preserve dense interior core!
                    let shell_exposure = (1.0 - (phi / 0.45).clamp(0.0, 1.0)) * 0.65 + 0.35;
                    let d = phi + lcl_flat_boost
                        - eff_erosion * height_erosion_scale * shell_exposure * w;
                    let idx = BoxCloud::index(iy, ix, iz);
                    potential[idx] = d;
                    cloud.occupied[idx] = d > 0.04;
                }
            }
        }
    }

    // Fallback safety: guarantee non-empty core even under extreme `--erosion 1.0`.
    if !cloud.occupied.iter().any(|&v| v)
        && let Some(first) = blobs.first()
    {
        let ix = (((first.center.x - base_x) / BLOCK_XZ).round() as isize).clamp(2, BX as isize - 3)
            as usize;
        let iz = (((first.center.z - base_z) / BLOCK_XZ).round() as isize).clamp(2, BZ as isize - 3)
            as usize;
        for dz in 0..2 {
            for dx in 0..2 {
                cloud.occupied[BoxCloud::index(0, ix + dx, iz + dz)] = true;
            }
        }
    }

    // Stage C1: Dobashi-inspired 3D Cellular Automaton condensation & orthogonal block regularization.
    // Eliminates 1-block comb teeth and fills tiny diagonal pinholes into crisp Minecraft block spans.
    run_cellular_block_regularization(cloud, &potential);

    // Stage C2: Grounded 3D connectivity & bounded lateral cantilever support (allows sturdy `1..2`
    // block billow undercuts and wind-sheared anvil ledges while eliminating floating fragments
    // and narrow 1-block mushroom stems).
    enforce_anchored_cantilever_support(cloud);
}

fn count_cardinal_xz(occ: &[bool], iy: usize, ix: usize, iz: usize) -> usize {
    usize::from(ix > 0 && occ[BoxCloud::index(iy, ix - 1, iz)])
        + usize::from(ix + 1 < BX && occ[BoxCloud::index(iy, ix + 1, iz)])
        + usize::from(iz > 0 && occ[BoxCloud::index(iy, ix, iz - 1)])
        + usize::from(iz + 1 < BZ && occ[BoxCloud::index(iy, ix, iz + 1)])
}

fn count_moore_3d(occ: &[bool], iy: usize, ix: usize, iz: usize) -> usize {
    let mut n = 0usize;
    for dy in -1isize..=1 {
        let ny = iy as isize + dy;
        if ny < 0 || ny >= BY as isize {
            continue;
        }
        for dz in -1isize..=1 {
            let nz = iz as isize + dz;
            if nz < 0 || nz >= BZ as isize {
                continue;
            }
            for dx in -1isize..=1 {
                if dx == 0 && dy == 0 && dz == 0 {
                    continue;
                }
                let nx = ix as isize + dx;
                if nx >= 0
                    && nx < BX as isize
                    && occ[BoxCloud::index(ny as usize, nx as usize, nz as usize)]
                {
                    n += 1;
                }
            }
        }
    }
    n
}

fn run_cellular_block_regularization(cloud: &mut BoxCloud, potential: &[f32]) {
    // Pass 1: 3D CA phase-condensation & isolated-whisker extinction.
    let snap = cloud.occupied.clone();
    for iy in 0..BY {
        for iz in 0..BZ {
            for ix in 0..BX {
                let idx = BoxCloud::index(iy, ix, iz);
                let card_xz = count_cardinal_xz(&snap, iy, ix, iz);
                let moore = count_moore_3d(&snap, iy, ix, iz);

                if snap[idx] {
                    // Extinguish thin 1-cell protruding needles/teeth so edges form chunky steps.
                    if card_xz == 0 || (card_xz == 1 && moore < 5) {
                        cloud.occupied[idx] = false;
                    }
                } else {
                    // Condense vapor inside concave 3D pockets or orthogonal corner notches.
                    let opp_x = ix > 0
                        && ix + 1 < BX
                        && snap[BoxCloud::index(iy, ix - 1, iz)]
                        && snap[BoxCloud::index(iy, ix + 1, iz)];
                    let opp_z = iz > 0
                        && iz + 1 < BZ
                        && snap[BoxCloud::index(iy, ix, iz - 1)]
                        && snap[BoxCloud::index(iy, ix, iz + 1)];
                    if opp_x
                        || opp_z
                        || (card_xz >= 3 && potential[idx] > -0.10)
                        || (moore >= 13 && potential[idx] > -0.06)
                    {
                        cloud.occupied[idx] = true;
                    }
                }
            }
        }
    }

    // Pass 2: Prune any remaining 1-cell horizontal bristles created after hole-closing.
    let snap2 = cloud.occupied.clone();
    for iy in 0..BY {
        for iz in 0..BZ {
            for ix in 0..BX {
                let idx = BoxCloud::index(iy, ix, iz);
                if !snap2[idx] {
                    continue;
                }
                let card_xz = count_cardinal_xz(&snap2, iy, ix, iz);
                let has_below = iy > 0 && snap2[BoxCloud::index(iy - 1, ix, iz)];
                if card_xz == 0 || (card_xz == 1 && !has_below) {
                    cloud.occupied[idx] = false;
                }
            }
        }
    }
}

/// Replaces strict pyramidal `enforce_vertical_support` with **anchored cantilever support**:
/// - Every solid column rooted on the condensation base (`iy == 0`, or a sturdy `>= 4`-cell basal
///   skirt at `iy == 1`) has cantilever distance `0` as long as it continues continuously upward,
///   provided any vertical trunk above `iy >= 2` is at least `2` blocks thick horizontally (preventing
///   narrow 1-block mushroom stems).
/// - Lateral overhangs without direct vertical support beneath them are permitted up to `1` cell
///   on lower/mid layers (`iy = 1..6`, puffy cumulus undercuts) and up to `2` cells on upper anvil
///   layers (`iy >= 7`, wind-sheared cumulonimbus shelves), provided they have `>= 2` horizontal
///   neighbors in their layer.
fn enforce_anchored_cantilever_support(cloud: &mut BoxCloud) {
    const UNSUPPORTED: u8 = u8::MAX;
    let mut support_dist = vec![UNSUPPORTED; BY * BZ * BX];

    // Layer 0: flat condensation base is directly grounded (`dist = 0`).
    for iz in 0..BZ {
        for ix in 0..BX {
            let idx = BoxCloud::index(0, ix, iz);
            if cloud.occupied[idx] {
                support_dist[idx] = 0;
            }
        }
    }

    // Layer 1..BY: propagate vertical trunk support (`dist = 0`) + bounded lateral cantilever ledges.
    for iy in 1..BY {
        let max_cantilever: u8 = if iy >= 7 { 2 } else { 1 };

        // 1. Direct vertical support from `iy - 1`:
        //    To forbid narrow 1-block mushroom stems, a block at `iy >= 2` only counts as a primary
        //    load-bearing trunk (`dist = 0`) if `iy - 1` had `dist == 0` AND has at least 2 horizontal
        //    neighbors; otherwise it inherits `below_dist + 1` if within budget.
        for iz in 0..BZ {
            for ix in 0..BX {
                let idx = BoxCloud::index(iy, ix, iz);
                if !cloud.occupied[idx] {
                    continue;
                }
                let below_idx = BoxCloud::index(iy - 1, ix, iz);
                let below_d = support_dist[below_idx];
                if below_d == 0 {
                    let sturdy_trunk =
                        iy < 2 || count_cardinal_xz(&cloud.occupied, iy - 1, ix, iz) >= 2;
                    support_dist[idx] = if sturdy_trunk { 0 } else { 1 };
                } else if below_d < max_cantilever {
                    support_dist[idx] = below_d + 1;
                } else if iy == 1 && count_cardinal_xz(&cloud.occupied, 1, ix, iz) >= 2 {
                    // Allow lifted 1-layer satellite puff / lens-edged skirt on `iy == 1` when chunky!
                    support_dist[idx] = 1;
                }
            }
        }

        // 2. Lateral cantilever propagation within layer `iy` up to `max_cantilever`:
        for step in 0..max_cantilever {
            for iz in 0..BZ {
                for ix in 0..BX {
                    let idx = BoxCloud::index(iy, ix, iz);
                    if !cloud.occupied[idx] || support_dist[idx] <= step + 1 {
                        continue;
                    }
                    // Overhanging ledges must be chunky (`>= 2` horizontal neighbors), never 1-cell spikes.
                    if count_cardinal_xz(&cloud.occupied, iy, ix, iz) < 2 {
                        continue;
                    }
                    let anchored = (ix > 0
                        && support_dist[BoxCloud::index(iy, ix - 1, iz)] == step)
                        || (ix + 1 < BX && support_dist[BoxCloud::index(iy, ix + 1, iz)] == step)
                        || (iz > 0 && support_dist[BoxCloud::index(iy, ix, iz - 1)] == step)
                        || (iz + 1 < BZ && support_dist[BoxCloud::index(iy, ix, iz + 1)] == step);
                    if anchored {
                        support_dist[idx] = step + 1;
                    }
                }
            }
        }

        // Clear any unanchored blocks on layer `iy` and iteratively trim any newly exposed
        // 1-cell spikes or 1-cell overhanging bristles so every surviving ledge stays chunky.
        for iz in 0..BZ {
            for ix in 0..BX {
                let idx = BoxCloud::index(iy, ix, iz);
                if support_dist[idx] == UNSUPPORTED {
                    cloud.occupied[idx] = false;
                }
            }
        }
        loop {
            let mut trimmed = false;
            for iz in 0..BZ {
                for ix in 0..BX {
                    let idx = BoxCloud::index(iy, ix, iz);
                    if !cloud.occupied[idx] {
                        continue;
                    }
                    let card = count_cardinal_xz(&cloud.occupied, iy, ix, iz);
                    let has_below = cloud.occupied[BoxCloud::index(iy - 1, ix, iz)];
                    if card == 0 || (!has_below && card < 2) {
                        cloud.occupied[idx] = false;
                        support_dist[idx] = UNSUPPORTED;
                        trimmed = true;
                    }
                }
            }
            if !trimmed {
                break;
            }
        }
    }

    // Also ensure layer 0 has no isolated 1x1 vertical pins without horizontal neighbors.
    loop {
        let mut trimmed = false;
        for iz in 0..BZ {
            for ix in 0..BX {
                let idx = BoxCloud::index(0, ix, iz);
                if cloud.occupied[idx] && count_cardinal_xz(&cloud.occupied, 0, ix, iz) == 0 {
                    cloud.occupied[idx] = false;
                    trimmed = true;
                }
            }
        }
        if !trimmed {
            break;
        }
    }

    // Remove tiny disconnected basal/satellite crumbs (< 6 blocks) while keeping genuine companion cloudlets.
    prune_small_components(cloud, 6);
}

fn prune_small_components(cloud: &mut BoxCloud, min_blocks: usize) {
    let total = BY * BZ * BX;
    let mut visited = vec![false; total];
    let mut queue = Vec::with_capacity(128);

    for start in 0..total {
        if !cloud.occupied[start] || visited[start] {
            continue;
        }
        queue.clear();
        queue.push(start);
        visited[start] = true;
        let mut head = 0usize;

        while head < queue.len() {
            let curr = queue[head];
            head += 1;
            let ix = curr % BX;
            let rem = curr / BX;
            let iz = rem % BZ;
            let iy = rem / BZ;

            for face in BLOCK_FACES {
                let ny = iy as isize + face.neighbor_step[0];
                let nx = ix as isize + face.neighbor_step[1];
                let nz = iz as isize + face.neighbor_step[2];
                if ny < 0
                    || ny >= BY as isize
                    || nx < 0
                    || nx >= BX as isize
                    || nz < 0
                    || nz >= BZ as isize
                {
                    continue;
                }
                let n_idx = BoxCloud::index(ny as usize, nx as usize, nz as usize);
                if cloud.occupied[n_idx] && !visited[n_idx] {
                    visited[n_idx] = true;
                    queue.push(n_idx);
                }
            }
        }

        if queue.len() < min_blocks {
            for &idx in &queue {
                cloud.occupied[idx] = false;
            }
        }
    }
}

pub(super) fn count_greedy_merged_rectangles(cloud: &BoxCloud) -> usize {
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

pub(super) fn count_faces(cloud: &BoxCloud) -> (usize, usize) {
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

pub(super) fn refresh_cloud_stats(cloud: &mut BoxCloud) {
    let coarse_blocks = cloud.occupied.iter().filter(|&&v| v).count();
    let merged_boxes = count_greedy_merged_rectangles(cloud);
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
    let (faces, culled_interior_faces) = count_faces(cloud);
    cloud.stats = CloudStats {
        archetype: cloud.archetype,
        coarse_blocks,
        merged_boxes,
        active_layers,
        faces,
        culled_interior_faces,
        top_height,
    };
}

pub fn generate_cloud_with_archetype(
    seed: u32,
    erosion: f32,
    archetype: CloudArchetype,
) -> BoxCloud {
    let mut rng = Rng::new(seed ^ ((archetype as u32).wrapping_mul(0x85EB_CA6B)));
    let mut cloud = BoxCloud::new(archetype);
    let (blobs, carvers, base_erosion_gain) = match archetype {
        CloudArchetype::Stratocumulus => build_stratocumulus_plumes(&mut rng),
        CloudArchetype::Cumulus => build_cumulus_plumes(&mut rng),
        CloudArchetype::Tower => build_tower_plumes(&mut rng),
    };
    sample_and_crystallize_voxels(
        &mut cloud,
        &blobs,
        &carvers,
        base_erosion_gain,
        erosion,
        seed,
    );
    refresh_cloud_stats(&mut cloud);
    cloud
}

pub fn generate_cloud(seed: u32, erosion: f32) -> BoxCloud {
    let kind = CloudArchetype::from_slot((seed as usize) % 3);
    generate_cloud_with_archetype(seed, erosion, kind)
}
