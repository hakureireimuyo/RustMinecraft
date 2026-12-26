//! 密度场提供首次生成候选和未知区域的远景植被。已生成区块从体素派生单株。
//!
//! 处理 `SurfaceKind::Ground` 上的草地承载面；特征按世界坐标划分的
//! 512×512 区域生成，或由测试夹具显式提供。所有随机量都从稳定键哈希派生，
//! 与遍历顺序、线程数和任务调度无关。

use std::f32::consts::PI;

pub mod scheduler;

pub const VEGETATION_VERSION: u16 = 1;
/// 近景候选植株格边长（方块）。每个候选格最多产生一株草或花。
pub const PLANT_CELL: f32 = 2.0;

const REGION_SIZE: f32 = 512.0;
const REGION_SLOTS: u16 = 2;
const MAX_FEATURE_REACH: f32 = 320.0;
const CROWN_MARGIN: f32 = 4.0;
const WARP_WAVELENGTH: f32 = 96.0;
const DETAIL_WAVELENGTH: f32 = 24.0;
const SUMMARY_SAMPLE_BUDGET: usize = 2_000_000;

const STREAM_PRESENCE: u32 = 1;
const STREAM_DESCRIPTOR: u32 = 2;
const STREAM_WARP: u32 = 3;
const STREAM_DETAIL: u32 = 4;

const PLANT_OFFSET_X: u32 = 11;
const PLANT_OFFSET_Z: u32 = 12;
const PLANT_ACCEPT: u32 = 13;
const PLANT_YAW: u32 = 14;
const PLANT_SCALE: u32 = 15;
const PLANT_VARIANT: u32 = 16;
const PLANT_TONE: u32 = 17;
const PLANT_WIND: u32 = 18;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Species {
    Lavender,
    Grass,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum SurfaceKind {
    Ground,
    FloatingIsland,
    CaveCeiling,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SurfaceKey {
    pub kind: SurfaceKind,
    /// 承载层顶面高度；0 表示由查询点的地形模型决定。
    pub top_y: u16,
}

impl SurfaceKey {
    pub const fn ground() -> Self {
        Self {
            kind: SurfaceKind::Ground,
            top_y: 0,
        }
    }

    pub const fn floating_island(top_y: u16) -> Self {
        Self {
            kind: SurfaceKind::FloatingIsland,
            top_y,
        }
    }

    pub const fn cave_ceiling(top_y: u16) -> Self {
        Self {
            kind: SurfaceKind::CaveCeiling,
            top_y,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FeatureKey {
    pub version: u16,
    pub seed: u32,
    pub species: Species,
    pub region_x: i32,
    pub region_z: i32,
    pub slot: u16,
    pub surface: SurfaceKind,
}

impl FeatureKey {
    pub const fn new(
        version: u16,
        seed: u32,
        species: Species,
        region_x: i32,
        region_z: i32,
        slot: u16,
        surface: SurfaceKind,
    ) -> Self {
        Self {
            version,
            seed,
            species,
            region_x,
            region_z,
            slot,
            surface,
        }
    }

    fn stream(&self, channel: u32) -> u64 {
        let mut hash = 0xcbf2_9ce4_8422_2325u64;
        feed(&mut hash, u64::from(self.version));
        feed(&mut hash, u64::from(self.seed));
        feed(
            &mut hash,
            match self.species {
                Species::Lavender => 1,
                Species::Grass => 2,
            },
        );
        feed(&mut hash, self.region_x as u32 as u64);
        feed(&mut hash, self.region_z as u32 as u64);
        feed(&mut hash, u64::from(self.slot));
        feed(&mut hash, surface_code(self.surface));
        mix64(hash ^ u64::from(channel).wrapping_mul(0x9E37_79B9_7F4A_7C15))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PlantKey {
    pub version: u16,
    pub seed: u32,
    pub species: Species,
    pub surface: SurfaceKey,
    pub cell_x: i32,
    pub cell_z: i32,
    pub slot: u8,
}

impl PlantKey {
    fn stream(&self, channel: u32) -> u64 {
        let mut hash = 0xcbf2_9ce4_8422_2325u64;
        feed(&mut hash, u64::from(self.version));
        feed(&mut hash, u64::from(self.seed));
        feed(
            &mut hash,
            match self.species {
                Species::Lavender => 1,
                Species::Grass => 2,
            },
        );
        feed(&mut hash, surface_code(self.surface.kind));
        feed(&mut hash, u64::from(self.surface.top_y));
        feed(&mut hash, self.cell_x as u32 as u64);
        feed(&mut hash, self.cell_z as u32 as u64);
        feed(&mut hash, u64::from(self.slot));
        mix64(hash ^ u64::from(channel).wrapping_mul(0x9E37_79B9_7F4A_7C15))
    }

    /// 与线程数、分区顺序和批次排序无关的稳定实例 ID。
    pub fn stable_id(&self) -> u64 {
        self.stream(0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WorldXZ {
    pub x: f32,
    pub z: f32,
}

impl WorldXZ {
    pub const fn new(x: f32, z: f32) -> Self {
        Self { x, z }
    }
}

/// 半开世界矩形：`min` 包含，`max` 不包含。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WorldRect {
    pub min_x: f32,
    pub min_z: f32,
    pub max_x: f32,
    pub max_z: f32,
}

impl WorldRect {
    pub fn new(min_x: f32, min_z: f32, max_x: f32, max_z: f32) -> Self {
        assert!(
            min_x.is_finite()
                && min_z.is_finite()
                && max_x.is_finite()
                && max_z.is_finite()
                && max_x >= min_x
                && max_z >= min_z,
            "非法世界矩形: {min_x},{min_z}..{max_x},{max_z}"
        );
        Self {
            min_x,
            min_z,
            max_x,
            max_z,
        }
    }

    pub fn from_center_radius(center: [f32; 2], radius: [f32; 2]) -> Self {
        Self::new(
            center[0] - radius[0],
            center[1] - radius[1],
            center[0] + radius[0],
            center[1] + radius[1],
        )
    }

    pub fn width(self) -> f32 {
        (self.max_x - self.min_x).max(0.0)
    }

    pub fn depth(self) -> f32 {
        (self.max_z - self.min_z).max(0.0)
    }

    pub fn area(self) -> f32 {
        self.width() * self.depth()
    }

    pub fn contains(self, point: WorldXZ) -> bool {
        point.x >= self.min_x
            && point.x < self.max_x
            && point.z >= self.min_z
            && point.z < self.max_z
    }

    pub fn intersects(self, other: Self) -> bool {
        self.min_x < other.max_x
            && self.max_x > other.min_x
            && self.min_z < other.max_z
            && self.max_z > other.min_z
    }

    pub fn intersection(self, other: Self) -> Option<Self> {
        let min_x = self.min_x.max(other.min_x);
        let min_z = self.min_z.max(other.min_z);
        let max_x = self.max_x.min(other.max_x);
        let max_z = self.max_z.min(other.max_z);
        (min_x < max_x && min_z < max_z).then(|| Self {
            min_x,
            min_z,
            max_x,
            max_z,
        })
    }

    pub fn expand(self, margin: f32) -> Self {
        Self {
            min_x: self.min_x - margin,
            min_z: self.min_z - margin,
            max_x: self.max_x + margin,
            max_z: self.max_z + margin,
        }
    }

    pub fn union(self, other: Self) -> Self {
        Self {
            min_x: self.min_x.min(other.min_x),
            min_z: self.min_z.min(other.min_z),
            max_x: self.max_x.max(other.max_x),
            max_z: self.max_z.max(other.max_z),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FeatureShape {
    Ellipse,
    Rect,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FeatureDescriptor {
    pub key: FeatureKey,
    pub center: [f32; 2],
    pub radii: [f32; 2],
    pub rotation_deg: f32,
    pub base_density: f32,
    pub mean_height: f32,
    pub local_variation: f32,
    pub warp_amplitude: f32,
    pub warp_wavelength: f32,
    pub shape: FeatureShape,
    pub color: [f32; 3],
    pub bounds: WorldRect,
}

impl FeatureDescriptor {
    pub fn new(
        key: FeatureKey,
        center: [f32; 2],
        radii: [f32; 2],
        rotation_deg: f32,
        base_density: f32,
    ) -> Self {
        let descriptor = key.stream(STREAM_DESCRIPTOR);
        let tone = noise(descriptor, center[0], center[1], 180.0, 21) * 0.5 + 0.5;
        let mut feature = Self {
            key,
            center,
            radii,
            rotation_deg,
            base_density: base_density.clamp(0.0, 1.0),
            mean_height: 0.45 + 0.14 * hash01(descriptor, 22),
            local_variation: 0.18,
            warp_amplitude: 24.0,
            warp_wavelength: WARP_WAVELENGTH,
            shape: FeatureShape::Ellipse,
            color: [
                0.48 + 0.08 * tone,
                0.31 + 0.07 * (1.0 - tone),
                0.78 + 0.10 * hash01(descriptor, 23),
            ],
            bounds: WorldRect::new(center[0], center[1], center[0], center[1]),
        };
        feature.update_bounds();
        feature
    }

    pub fn update_bounds(&mut self) {
        let (sin, cos) = self.rotation_deg.to_radians().sin_cos();
        let (a, b) = (self.radii[0].max(0.0), self.radii[1].max(0.0));
        let extent_x = ((a * cos).powi(2) + (b * sin).powi(2)).sqrt()
            + self.warp_amplitude * 1.5
            + CROWN_MARGIN;
        let extent_z = ((a * sin).powi(2) + (b * cos).powi(2)).sqrt()
            + self.warp_amplitude * 1.5
            + CROWN_MARGIN;
        self.bounds = WorldRect::new(
            self.center[0] - extent_x,
            self.center[1] - extent_z,
            self.center[0] + extent_x,
            self.center[1] + extent_z,
        );
    }

    fn local(&self, x: f32, z: f32) -> (f32, f32) {
        let (sin, cos) = self.rotation_deg.to_radians().sin_cos();
        let dx = x - self.center[0];
        let dz = z - self.center[1];
        (dx * cos + dz * sin, -dx * sin + dz * cos)
    }

    fn warped_local(&self, x: f32, z: f32) -> (f32, f32) {
        let (u, v) = self.local(x, z);
        if self.warp_amplitude <= 0.0 {
            return (u, v);
        }
        let stream = self.key.stream(STREAM_WARP);
        let wavelength = self.warp_wavelength.max(1.0);
        let wu = noise(stream, x, z, wavelength, 31) * self.warp_amplitude;
        let wv = noise(stream, x, z, wavelength, 47) * self.warp_amplitude;
        (u + wu, v + wv)
    }

    pub fn coverage_at(&self, x: f32, z: f32) -> f32 {
        if self.base_density <= 0.0 || self.radii[0] <= 0.0 || self.radii[1] <= 0.0 {
            return 0.0;
        }
        let (u, v) = self.warped_local(x, z);
        let boundary = match self.shape {
            FeatureShape::Rect => {
                if u.abs() <= self.radii[0] && v.abs() <= self.radii[1] {
                    1.0
                } else {
                    0.0
                }
            }
            FeatureShape::Ellipse => {
                let d = ((u / self.radii[0]).powi(2) + (v / self.radii[1]).powi(2)).sqrt();
                let fade = 1.0 - smoothstep(d, 0.75, 1.0);
                if d >= 1.0 { 0.0 } else { fade }
            }
        };
        if boundary <= 0.0 {
            return 0.0;
        }
        let variation = if self.local_variation > 0.0 {
            let stream = self.key.stream(STREAM_DETAIL);
            1.0 + self.local_variation * noise(stream, x, z, DETAIL_WAVELENGTH, 59)
        } else {
            1.0
        };
        (self.base_density * boundary * variation).clamp(0.0, 1.0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MaskKind {
    Road,
    Water,
    Rock,
    Canopy,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MaskShape {
    Ellipse {
        center: [f32; 2],
        radii: [f32; 2],
        rotation_deg: f32,
    },
    Rect {
        min: [f32; 2],
        max: [f32; 2],
    },
    Segment {
        a: [f32; 2],
        b: [f32; 2],
        half_width: f32,
    },
}

impl MaskShape {
    fn contains(self, x: f32, z: f32) -> bool {
        match self {
            Self::Ellipse {
                center,
                radii,
                rotation_deg,
            } => {
                let (sin, cos) = rotation_deg.to_radians().sin_cos();
                let dx = x - center[0];
                let dz = z - center[1];
                let u = dx * cos + dz * sin;
                let v = -dx * sin + dz * cos;
                (u / radii[0]).powi(2) + (v / radii[1]).powi(2) <= 1.0
            }
            Self::Rect { min, max } => x >= min[0] && x < max[0] && z >= min[1] && z < max[1],
            Self::Segment { a, b, half_width } => {
                let (dx, dz) = (b[0] - a[0], b[1] - a[1]);
                let len2 = dx * dx + dz * dz;
                let t = if len2 > 0.0 {
                    (((x - a[0]) * dx + (z - a[1]) * dz) / len2).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let px = a[0] + dx * t;
                let pz = a[1] + dz * t;
                (x - px).powi(2) + (z - pz).powi(2) <= half_width * half_width
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ExclusionMask {
    pub kind: MaskKind,
    pub shape: MaskShape,
    pub retention: f32,
}

impl ExclusionMask {
    pub fn new(kind: MaskKind, shape: MaskShape, retention: f32) -> Self {
        Self {
            kind,
            shape,
            retention: retention.clamp(0.0, 1.0),
        }
    }

    fn retention_at(self, x: f32, z: f32) -> f32 {
        if self.shape.contains(x, z) {
            self.retention
        } else {
            1.0
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GroundProfile {
    pub origin: [f32; 2],
    pub base_height: f32,
    pub slope_x: f32,
    pub slope_z: f32,
}

impl GroundProfile {
    pub fn flat(base_height: f32) -> Self {
        Self {
            origin: [0.0, 0.0],
            base_height,
            slope_x: 0.0,
            slope_z: 0.0,
        }
    }

    pub fn slanted(origin: [f32; 2], base_height: f32, slope_x: f32, slope_z: f32) -> Self {
        Self {
            origin,
            base_height,
            slope_x,
            slope_z,
        }
    }

    pub fn height(self, x: f32, z: f32) -> f32 {
        self.base_height + self.slope_x * (x - self.origin[0]) + self.slope_z * (z - self.origin[1])
    }

    pub fn slope(self) -> f32 {
        (self.slope_x * self.slope_x + self.slope_z * self.slope_z).sqrt()
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct IslandProfile {
    pub center: [f32; 2],
    pub radii: [f32; 2],
    pub rotation_deg: f32,
    pub top_y: f32,
    pub thickness: f32,
}

impl IslandProfile {
    pub fn surface_y(self, x: f32, z: f32) -> Option<f32> {
        let (sin, cos) = self.rotation_deg.to_radians().sin_cos();
        let dx = x - self.center[0];
        let dz = z - self.center[1];
        let u = dx * cos + dz * sin;
        let v = -dx * sin + dz * cos;
        let d = (u / self.radii[0]).powi(2) + (v / self.radii[1]).powi(2);
        (d <= 1.0).then_some(self.top_y)
    }

    pub fn bottom_y(self) -> f32 {
        self.top_y - self.thickness
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct SupportProfile {
    pub ground: GroundProfile,
    pub islands: Vec<IslandProfile>,
}

impl SupportProfile {
    pub fn flat(base_height: f32) -> Self {
        Self {
            ground: GroundProfile::flat(base_height),
            islands: Vec::new(),
        }
    }

    pub fn with_ground(ground: GroundProfile) -> Self {
        Self {
            ground,
            islands: Vec::new(),
        }
    }

    pub fn with_island(mut self, island: IslandProfile) -> Self {
        self.islands.push(island);
        self
    }

    pub fn ground_height(&self, x: f32, z: f32) -> f32 {
        self.ground.height(x, z)
    }

    pub fn island_surface_y(&self, x: f32, z: f32) -> Option<f32> {
        self.islands
            .iter()
            .filter_map(|island| island.surface_y(x, z))
            .min_by(f32::total_cmp)
    }

    pub fn ground_suitability(&self, x: f32, z: f32) -> f32 {
        let slope_weight = 1.0 - smoothstep(self.ground.slope(), 0.25, 0.65);
        if slope_weight <= 0.0 {
            return 0.0;
        }
        let top = self.ground_height(x, z);
        for island in &self.islands {
            if island.surface_y(x, z).is_some() && island.bottom_y() < top + 2.0 {
                return 0.0;
            }
        }
        slope_weight
    }

    fn placement(&self, surface: SurfaceKey, x: f32, z: f32) -> Option<Placement> {
        if surface.kind != SurfaceKind::Ground {
            return None;
        }
        let top = self.ground_height(x, z);
        if surface.top_y != 0 && (top - f32::from(surface.top_y)).abs() > 1.5 {
            return None;
        }
        let suitability = self.ground_suitability(x, z);
        (suitability > 0.0).then_some(Placement { top, suitability })
    }
}

#[derive(Clone, Copy, Debug)]
struct Placement {
    top: f32,
    suitability: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct VegetationSample {
    flowers: f32,
    flower_color: [f32; 3],
    flower_height: f32,
    grass_color: [f32; 3],
    grass_height: f32,
    /// 单株放置接受概率，同时校准为单位面积可见花冠覆盖率。
    pub density: f32,
    pub coverage: f32,
    pub mean_height: f32,
    pub color: [f32; 3],
    pub feature_count: u16,
    pub feature: Option<FeatureKey>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PlantInstance {
    pub key: PlantKey,
    pub feature: Option<FeatureKey>,
    pub position: [f32; 2],
    pub height: f32,
    pub yaw: f32,
    pub scale: f32,
    pub variant: u8,
    pub color: [f32; 3],
    pub wind_phase: f32,
}

impl PlantInstance {
    pub(crate) fn from_voxel(
        seed: u32,
        pos: super::coords::ChunkPos,
        plant: super::surface::PlantVoxel,
    ) -> Self {
        let (ox, oz) = pos.origin();
        let x = ox + i32::from(plant.x);
        let z = oz + i32::from(plant.z);
        let (species, height) = match plant.id {
            super::block::SHORT_GRASS => (Species::Grass, 0.43),
            super::block::LAVENDER => (Species::Lavender, 0.52),
            _ => unreachable!("expected plant voxel"),
        };
        let key = PlantKey {
            version: VEGETATION_VERSION,
            seed,
            species,
            surface: SurfaceKey {
                top_y: plant.y,
                ..SurfaceKey::ground()
            },
            cell_x: x,
            cell_z: z,
            slot: 0,
        };
        let stream = key.stable_id();
        let scale = 0.8 + 0.4 * hash01(stream, PLANT_SCALE);
        let tone = (hash01(stream, PLANT_TONE) - 0.5) * 0.12;
        Self {
            key,
            feature: None,
            position: [x as f32 + 0.5, z as f32 + 0.5],
            height: height * scale,
            yaw: hash01(stream, PLANT_YAW) * 2.0 * PI,
            scale,
            variant: (hash01(stream, PLANT_VARIANT) * 4.0) as u8,
            color: super::block::info(plant.id)
                .color
                .map(|c| f32::from(c) / 255.0 + tone),
            wind_phase: hash01(stream, PLANT_WIND) * 2.0 * PI,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct VegetationSummary {
    pub bounds: WorldRect,
    pub area: f32,
    pub covered_area: f32,
    pub height_moment: f32,
    pub height_square_moment: f32,
    pub color_moment: [f32; 3],
    pub samples: usize,
    pub refinements: usize,
    pub truncated: bool,
    pub error: f32,
    pub feature_keys: Vec<FeatureKey>,
    pub instance_requests: u64,
    pub chunk_requests: u64,
}

impl VegetationSummary {
    pub fn coverage(&self) -> f32 {
        if self.area > 0.0 {
            (self.covered_area / self.area).clamp(0.0, 1.0)
        } else {
            0.0
        }
    }

    pub fn mean_height(&self) -> f32 {
        if self.covered_area > 0.0 {
            self.height_moment / self.covered_area
        } else {
            0.0
        }
    }

    pub fn height_variance(&self) -> f32 {
        if self.covered_area > 0.0 {
            (self.height_square_moment / self.covered_area - self.mean_height().powi(2)).max(0.0)
        } else {
            0.0
        }
    }

    pub fn mean_color(&self) -> [f32; 3] {
        if self.covered_area > 0.0 {
            self.color_moment.map(|value| value / self.covered_area)
        } else {
            [0.0; 3]
        }
    }

    pub fn merge(parts: &[Self]) -> Self {
        let mut out = Self {
            bounds: WorldRect::new(0.0, 0.0, 0.0, 0.0),
            area: 0.0,
            covered_area: 0.0,
            height_moment: 0.0,
            height_square_moment: 0.0,
            color_moment: [0.0; 3],
            samples: 0,
            refinements: 0,
            truncated: false,
            error: 0.0,
            feature_keys: Vec::new(),
            instance_requests: 0,
            chunk_requests: 0,
        };
        let mut first = true;
        for part in parts {
            if first {
                out.bounds = part.bounds;
                first = false;
            } else {
                out.bounds = out.bounds.union(part.bounds);
            }
            out.area += part.area;
            out.covered_area += part.covered_area;
            out.height_moment += part.height_moment;
            out.height_square_moment += part.height_square_moment;
            for axis in 0..3 {
                out.color_moment[axis] += part.color_moment[axis];
            }
            out.samples += part.samples;
            out.refinements += part.refinements;
            out.truncated |= part.truncated;
            out.error = out.error.max(part.error);
            out.feature_keys.extend_from_slice(&part.feature_keys);
            out.instance_requests += part.instance_requests;
            out.chunk_requests += part.chunk_requests;
        }
        out.feature_keys.sort_unstable();
        out.feature_keys.dedup();
        out
    }
}

pub trait VegetationSource {
    fn features_in(&self, bounds: WorldRect) -> Vec<FeatureDescriptor>;
    fn sample_point(&self, surface: SurfaceKey, point: WorldXZ) -> VegetationSample;
    fn summarize_area(
        &self,
        surface: SurfaceKey,
        bounds: WorldRect,
        footprint: f32,
    ) -> VegetationSummary;
    fn instances_in(&self, surface: SurfaceKey, bounds: WorldRect) -> Vec<PlantInstance>;
}

#[derive(Clone)]
pub struct PlantSource {
    seed: u32,
    version: u16,
    terrain: Option<super::terrain::Terrain>,
    features: Vec<FeatureDescriptor>,
    masks: Vec<ExclusionMask>,
    support: SupportProfile,
}

impl PlantSource {
    pub fn empty(seed: u32) -> Self {
        Self {
            seed,
            version: VEGETATION_VERSION,
            terrain: None,
            features: Vec::new(),
            masks: Vec::new(),
            support: SupportProfile::flat(120.0),
        }
    }

    pub(super) fn on_terrain(seed: u32, terrain: super::terrain::Terrain) -> Self {
        Self { terrain: Some(terrain), ..Self::empty(seed) }
    }

    #[cfg(test)]
    pub fn natural(seed: u32) -> Self {
        Self::on_terrain(seed, super::terrain::Terrain::new(super::terrain::TerrainConfig::from_seed(seed)))
    }

    /// 验收夹具：种子 42、中心 (1024,1024)、半径 240/130、旋转 37°、密度 0.75。
    pub fn fixture(seed: u32) -> Self {
        let feature = fixture_feature(seed);
        let support = SupportProfile::with_ground(GroundProfile::slanted(
            [1024.0, 1024.0],
            120.0,
            0.035,
            -0.020,
        ))
        .with_island(IslandProfile {
            center: [1060.0, 1040.0],
            radii: [70.0, 45.0],
            rotation_deg: -18.0,
            top_y: 300.0,
            thickness: 12.0,
        });
        Self::empty(seed)
            .with_support(support)
            .add_feature(feature)
            .add_mask(ExclusionMask::new(
                MaskKind::Road,
                MaskShape::Segment {
                    a: [880.0, 900.0],
                    b: [1180.0, 1000.0],
                    half_width: 5.0,
                },
                0.0,
            ))
            .add_mask(ExclusionMask::new(
                MaskKind::Water,
                MaskShape::Ellipse {
                    center: [1110.0, 1070.0],
                    radii: [45.0, 30.0],
                    rotation_deg: 0.0,
                },
                0.0,
            ))
            .add_mask(ExclusionMask::new(
                MaskKind::Rock,
                MaskShape::Ellipse {
                    center: [940.0, 1085.0],
                    radii: [32.0, 26.0],
                    rotation_deg: 0.0,
                },
                0.0,
            ))
            .add_mask(ExclusionMask::new(
                MaskKind::Canopy,
                MaskShape::Ellipse {
                    center: [1020.0, 920.0],
                    radii: [60.0, 45.0],
                    rotation_deg: 0.0,
                },
                0.08,
            ))
    }

    pub fn with_support(mut self, support: SupportProfile) -> Self {
        self.support = support;
        self
    }

    pub fn add_feature(mut self, mut feature: FeatureDescriptor) -> Self {
        feature.update_bounds();
        self.features.push(feature);
        self.features.sort_by_key(|feature| feature.key);
        self.features.dedup_by_key(|feature| feature.key);
        self
    }

    pub fn add_mask(mut self, mask: ExclusionMask) -> Self {
        self.masks.push(mask);
        self
    }

    pub fn support(&self) -> &SupportProfile {
        &self.support
    }

    fn masks_retention(&self, x: f32, z: f32) -> f32 {
        self.masks
            .iter()
            .map(|mask| mask.retention_at(x, z))
            .product()
    }

    fn natural_feature(&self, key: FeatureKey) -> Option<FeatureDescriptor> {
        let presence = key.stream(STREAM_PRESENCE);
        if hash01(presence, 1) >= 0.45 {
            return None;
        }
        let descriptor = key.stream(STREAM_DESCRIPTOR);
        let origin_x = key.region_x as f32 * REGION_SIZE;
        let origin_z = key.region_z as f32 * REGION_SIZE;
        let center = [
            origin_x + 80.0 + hash01(descriptor, 2) * (REGION_SIZE - 160.0),
            origin_z + 80.0 + hash01(descriptor, 3) * (REGION_SIZE - 160.0),
        ];
        let radii = [
            80.0 + hash01(descriptor, 4) * 160.0,
            50.0 + hash01(descriptor, 5) * 110.0,
        ];
        let rotation_deg = hash01(descriptor, 6) * 180.0;
        let base_density = 0.55 + hash01(descriptor, 7) * 0.30;
        Some(FeatureDescriptor::new(
            key,
            center,
            radii,
            rotation_deg,
            base_density,
        ))
    }

    fn features_for_point(&self, point: WorldXZ) -> Vec<FeatureDescriptor> {
        let eps = 0.01;
        self.features_in(WorldRect::new(
            point.x - eps,
            point.z - eps,
            point.x + eps,
            point.z + eps,
        ))
    }

    fn sample_point_with(
        &self,
        surface: SurfaceKey,
        point: WorldXZ,
        features: &[FeatureDescriptor],
    ) -> VegetationSample {
        let (suitability, grass, grass_color) = if let Some(terrain) = &self.terrain {
            if surface.kind != SurfaceKind::Ground {
                return VegetationSample::default();
            }
            let Some((height, habitat)) = terrain.plant_site(point.x.floor(), point.z.floor()) else {
                return VegetationSample::default();
            };
            if surface.top_y != 0 && surface.top_y as usize != height {
                return VegetationSample::default();
            }
            (habitat.lavender, habitat.grass, habitat.grass_color)
        } else if let Some(placement) = self.support.placement(surface, point.x, point.z) {
            (placement.suitability, 0.0, [0.0; 3])
        } else {
            return VegetationSample::default();
        };
        let retention = self.masks_retention(point.x, point.z);
        if retention <= 0.0 {
            return VegetationSample::default();
        }
        let mut miss = 1.0f32;
        let mut weight_sum = 0.0f32;
        let mut height_sum = 0.0f32;
        let mut color_sum = [0.0f32; 3];
        let mut feature_count = 0u16;
        let mut best: Option<(f32, FeatureKey)> = None;
        for feature in features {
            if !feature.bounds.contains(point) {
                continue;
            }
            let raw = feature.coverage_at(point.x, point.z) * suitability * retention;
            let p = raw.clamp(0.0, 1.0);
            if p <= 0.0 {
                continue;
            }
            miss *= 1.0 - p;
            weight_sum += p;
            height_sum += p * feature.mean_height;
            for axis in 0..3 {
                color_sum[axis] += p * feature.color[axis];
            }
            feature_count += 1;
            if best.is_none_or(|(best_p, _)| p > best_p) {
                best = Some((p, feature.key));
            }
        }
        // 花优先占据候选格，空余部分按草本覆盖率补齐。摘要按同一概率求期望。
        let flowers = (1.0 - miss).clamp(0.0, 1.0);
        let herbs = miss * grass * retention;
        let density = flowers + herbs;
        if density <= 0.0 {
            return VegetationSample::default();
        }
        let flower_color = color_sum.map(|v| v / weight_sum.max(f32::EPSILON));
        let flower_height = height_sum / weight_sum.max(f32::EPSILON);
        let grass_height = 0.43;
        VegetationSample {
            density, coverage: density,
            mean_height: (flowers * flower_height + herbs * grass_height) / density,
            color: std::array::from_fn(|i| (flowers * flower_color[i] + herbs * grass_color[i]) / density),
            feature_count, feature: best.map(|(_, key)| key),
            flowers, flower_color, flower_height, grass_color, grass_height,
        }
    }

    pub fn summarize_area_with_budget(
        &self,
        surface: SurfaceKey,
        bounds: WorldRect,
        footprint: f32,
        budget: usize,
    ) -> VegetationSummary {
        let area = bounds.area();
        let features = self.features_in(bounds);
        if (features.is_empty() && self.terrain.is_none()) || area <= 0.0 || surface.kind != SurfaceKind::Ground {
            return VegetationSummary {
                bounds,
                area,
                covered_area: 0.0,
                height_moment: 0.0,
                height_square_moment: 0.0,
                color_moment: [0.0; 3],
                samples: 0,
                refinements: 0,
                truncated: false,
                error: 0.0,
                feature_keys: features.iter().map(|feature| feature.key).collect(),
                instance_requests: 0,
                chunk_requests: 0,
            };
        }
        let footprint = footprint.max(0.25);
        let gx0 = (bounds.min_x / footprint).floor() as i64;
        let gx1 = (bounds.max_x / footprint).ceil() as i64;
        let gz0 = (bounds.min_z / footprint).floor() as i64;
        let gz1 = (bounds.max_z / footprint).ceil() as i64;
        let mut covered_area = 0.0f32;
        let mut height_moment = 0.0f32;
        let mut height_square_moment = 0.0f32;
        let mut color_moment = [0.0f32; 3];
        let mut samples = 0usize;
        let mut refinements = 0usize;
        let mut truncated = false;
        let mut error = 0.0f32;
        let mut processed_area = 0.0f32;

        'cells: for gz in gz0..gz1 {
            for gx in gx0..gx1 {
                let cell = WorldRect::new(
                    gx as f32 * footprint,
                    gz as f32 * footprint,
                    (gx + 1) as f32 * footprint,
                    (gz + 1) as f32 * footprint,
                );
                let Some(clipped) = cell.intersection(bounds) else {
                    continue;
                };
                let cell_area = clipped.area();
                if cell_area <= 0.0 {
                    continue;
                }
                processed_area += cell_area;
                let base_samples = 4;
                if samples + base_samples > budget {
                    truncated = true;
                    break 'cells;
                }
                let mut stats = self.sample_cell(surface, clipped, &features, 2);
                samples += stats.samples;
                if stats.spread > 0.02 && samples + 16 <= budget {
                    stats = self.sample_cell(surface, clipped, &features, 4);
                    samples += stats.samples;
                    refinements += 1;
                }
                error = error.max(stats.spread);
                covered_area += cell_area * stats.coverage;
                height_moment += cell_area * stats.height_moment;
                height_square_moment += cell_area * stats.height_square_moment;
                for axis in 0..3 {
                    color_moment[axis] += cell_area * stats.color_moment[axis];
                }
            }
        }
        if truncated && processed_area > 0.0 && processed_area < area {
            let scale = area / processed_area;
            covered_area *= scale;
            height_moment *= scale;
            height_square_moment *= scale;
            color_moment = color_moment.map(|value| value * scale);
            error = error.max(1.0 - processed_area / area);
        }
        VegetationSummary {
            bounds,
            area,
            covered_area,
            height_moment,
            height_square_moment,
            color_moment,
            samples,
            refinements,
            truncated,
            error,
            feature_keys: features.iter().map(|feature| feature.key).collect(),
            instance_requests: 0,
            chunk_requests: 0,
        }
    }

    fn sample_cell(
        &self,
        surface: SurfaceKey,
        rect: WorldRect,
        features: &[FeatureDescriptor],
        divisions: usize,
    ) -> CellStats {
        let mut stats = CellStats::default();
        let inv = 1.0 / divisions as f32;
        for iz in 0..divisions {
            for ix in 0..divisions {
                let fx = (ix as f32 + 0.5) * inv;
                let fz = (iz as f32 + 0.5) * inv;
                let point = WorldXZ::new(
                    rect.min_x + fx * rect.width(),
                    rect.min_z + fz * rect.depth(),
                );
                let sample = self.sample_point_with(surface, point, features);
                stats.samples += 1;
                stats.coverage_sum += sample.coverage;
                stats.height_moment_sum += sample.coverage * sample.mean_height;
                stats.height_square_moment_sum +=
                    sample.flowers * sample.flower_height.powi(2)
                        + (sample.coverage - sample.flowers) * sample.grass_height.powi(2);
                for axis in 0..3 {
                    stats.color_moment_sum[axis] += sample.coverage * sample.color[axis];
                }
                stats.min = stats.min.min(sample.coverage);
                stats.max = stats.max.max(sample.coverage);
            }
        }
        let inv_samples = 1.0 / stats.samples as f32;
        stats.coverage = stats.coverage_sum * inv_samples;
        stats.height_moment = stats.height_moment_sum * inv_samples;
        stats.height_square_moment = stats.height_square_moment_sum * inv_samples;
        stats.color_moment = stats.color_moment_sum.map(|value| value * inv_samples);
        stats.spread = stats.max - stats.min;
        stats
    }
}

#[derive(Clone, Copy, Debug)]
struct CellStats {
    samples: usize,
    coverage_sum: f32,
    height_moment_sum: f32,
    height_square_moment_sum: f32,
    color_moment_sum: [f32; 3],
    coverage: f32,
    height_moment: f32,
    height_square_moment: f32,
    color_moment: [f32; 3],
    min: f32,
    max: f32,
    spread: f32,
}

impl Default for CellStats {
    fn default() -> Self {
        Self {
            samples: 0,
            coverage_sum: 0.0,
            height_moment_sum: 0.0,
            height_square_moment_sum: 0.0,
            color_moment_sum: [0.0; 3],
            coverage: 0.0,
            height_moment: 0.0,
            height_square_moment: 0.0,
            color_moment: [0.0; 3],
            min: f32::INFINITY,
            max: f32::NEG_INFINITY,
            spread: 0.0,
        }
    }
}

impl VegetationSource for PlantSource {
    fn features_in(&self, bounds: WorldRect) -> Vec<FeatureDescriptor> {
        let mut out = Vec::new();
        if bounds.width() <= 0.0 || bounds.depth() <= 0.0 {
            return out;
        }
        for feature in &self.features {
            if feature.bounds.intersects(bounds) {
                out.push(feature.clone());
            }
        }
        if self.terrain.is_some() {
            let min_rx = ((bounds.min_x - MAX_FEATURE_REACH) / REGION_SIZE).floor() as i32;
            let max_rx = ((bounds.max_x + MAX_FEATURE_REACH) / REGION_SIZE).floor() as i32;
            let min_rz = ((bounds.min_z - MAX_FEATURE_REACH) / REGION_SIZE).floor() as i32;
            let max_rz = ((bounds.max_z + MAX_FEATURE_REACH) / REGION_SIZE).floor() as i32;
            for rz in min_rz..=max_rz {
                for rx in min_rx..=max_rx {
                    for slot in 0..REGION_SLOTS {
                        let key = FeatureKey::new(
                            self.version,
                            self.seed,
                            Species::Lavender,
                            rx,
                            rz,
                            slot,
                            SurfaceKind::Ground,
                        );
                        if let Some(feature) = self.natural_feature(key)
                            && feature.bounds.intersects(bounds)
                        {
                            out.push(feature);
                        }
                    }
                }
            }
        }
        out.sort_by_key(|feature| feature.key);
        out.dedup_by_key(|feature| feature.key);
        out
    }

    fn sample_point(&self, surface: SurfaceKey, point: WorldXZ) -> VegetationSample {
        let features = self.features_for_point(point);
        self.sample_point_with(surface, point, &features)
    }

    fn summarize_area(
        &self,
        surface: SurfaceKey,
        bounds: WorldRect,
        footprint: f32,
    ) -> VegetationSummary {
        self.summarize_area_with_budget(surface, bounds, footprint, SUMMARY_SAMPLE_BUDGET)
    }

    fn instances_in(&self, surface: SurfaceKey, bounds: WorldRect) -> Vec<PlantInstance> {
        let features = self.features_in(bounds);
        if (features.is_empty() && self.terrain.is_none())
            || bounds.width() <= 0.0
            || bounds.depth() <= 0.0
            || surface.kind != SurfaceKind::Ground
        {
            return Vec::new();
        }
        let gx0 = (bounds.min_x / PLANT_CELL).floor() as i64;
        let gx1 = (bounds.max_x / PLANT_CELL).ceil() as i64;
        let gz0 = (bounds.min_z / PLANT_CELL).floor() as i64;
        let gz1 = (bounds.max_z / PLANT_CELL).ceil() as i64;
        let mut out = Vec::new();
        for gz in gz0..gz1 {
            for gx in gx0..gx1 {
                let (Ok(cell_x), Ok(cell_z)) = (i32::try_from(gx), i32::try_from(gz)) else {
                    continue;
                };
                let key = PlantKey {
                    version: self.version,
                    seed: self.seed,
                    species: Species::Lavender,
                    surface,
                    cell_x,
                    cell_z,
                    slot: 0,
                };
                let stream = key.stream(0);
                let px = gx as f32 * PLANT_CELL + hash01(stream, PLANT_OFFSET_X) * PLANT_CELL;
                let pz = gz as f32 * PLANT_CELL + hash01(stream, PLANT_OFFSET_Z) * PLANT_CELL;
                let point = WorldXZ::new(px, pz);
                if !bounds.contains(point) {
                    continue;
                }
                let sample = self.sample_point_with(surface, point, &features);
                let roll = hash01(stream, PLANT_ACCEPT);
                if roll >= sample.density {
                    continue;
                }
                let (species, feature, height, color) = if roll < sample.flowers {
                    (Species::Lavender, sample.feature, sample.flower_height, sample.flower_color)
                } else {
                    (Species::Grass, None, sample.grass_height, sample.grass_color)
                };
                let key = PlantKey { species, ..key };
                let scale = 0.8 + 0.4 * hash01(stream, PLANT_SCALE);
                let tone = (hash01(stream, PLANT_TONE) - 0.5) * 0.12;
                out.push(PlantInstance {
                    key,
                    feature,
                    position: [px, pz],
                    height: height * scale,
                    yaw: hash01(stream, PLANT_YAW) * 2.0 * PI,
                    scale,
                    variant: (hash01(stream, PLANT_VARIANT) * 4.0) as u8,
                    color: [
                        (color[0] + tone).clamp(0.0, 1.0),
                        (color[1] + tone * 0.6).clamp(0.0, 1.0),
                        (color[2] - tone * 0.4).clamp(0.0, 1.0),
                    ],
                    wind_phase: hash01(stream, PLANT_WIND) * 2.0 * PI,
                });
            }
        }
        out.sort_by_key(|instance| instance.key);
        out
    }
}

/// 测试夹具使用的主花田描述。
pub fn fixture_feature(seed: u32) -> FeatureDescriptor {
    FeatureDescriptor::new(
        FeatureKey::new(
            VEGETATION_VERSION,
            seed,
            Species::Lavender,
            2,
            2,
            0,
            SurfaceKind::Ground,
        ),
        [1024.0, 1024.0],
        [240.0, 130.0],
        37.0,
        0.75,
    )
}

fn surface_code(surface: SurfaceKind) -> u64 {
    match surface {
        SurfaceKind::Ground => 1,
        SurfaceKind::FloatingIsland => 2,
        SurfaceKind::CaveCeiling => 3,
    }
}

fn feed(hash: &mut u64, value: u64) {
    *hash ^= value;
    *hash = mix64(*hash);
}

fn mix64(mut value: u64) -> u64 {
    value = value.wrapping_add(0x9E37_79B9_7F4A_7C15);
    value = (value ^ (value >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    value = (value ^ (value >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    value ^ (value >> 31)
}

fn hash01(seed: u64, channel: u32) -> f32 {
    let value = mix64(seed ^ u64::from(channel).wrapping_mul(0xD6E8_FEB8_6659_FD93));
    ((value >> 40) as u32) as f32 / 16_777_216.0
}

fn lattice(seed: u64, x: i32, z: i32, channel: u32) -> f32 {
    let mut hash = seed;
    feed(&mut hash, x as u32 as u64);
    feed(&mut hash, z as u32 as u64);
    feed(&mut hash, u64::from(channel));
    hash01(hash, 97) * 2.0 - 1.0
}

fn noise(seed: u64, x: f32, z: f32, wavelength: f32, channel: u32) -> f32 {
    let x = x / wavelength;
    let z = z / wavelength;
    let x0 = x.floor() as i32;
    let z0 = z.floor() as i32;
    let tx = smoothstep(x - x0 as f32, 0.0, 1.0);
    let tz = smoothstep(z - z0 as f32, 0.0, 1.0);
    let v00 = lattice(seed, x0, z0, channel);
    let v10 = lattice(seed, x0 + 1, z0, channel);
    let v01 = lattice(seed, x0, z0 + 1, channel);
    let v11 = lattice(seed, x0 + 1, z0 + 1, channel);
    let near = v00 + (v10 - v00) * tx;
    let far = v01 + (v11 - v01) * tx;
    near + (far - near) * tz
}

fn smoothstep(value: f32, lo: f32, hi: f32) -> f32 {
    let t = ((value - lo) / (hi - lo)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[cfg(test)]
mod tests;
