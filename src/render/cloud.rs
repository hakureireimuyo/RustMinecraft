//! 中层程序云的统一空间模型与 GPU 资源。
//!
//! 这里一次性生成确定性的三维云体列表。天空渲染把同一批云体作为实例化方盒绘制，
//! 地形云影则把同一批云体沿太阳方向投影到低分辨率世界空间缓存。生成、显示和阴影
//! 不再各自执行噪声或候选点搜索；环境只决定配方，距离 LOD 只决定同一批云体的可见权重。

use std::time::Instant;

use bytemuck::{Pod, Zeroable};
use glam::{IVec3, Mat4, Vec2, Vec3};

use crate::gpu::GpuContext;

use super::frustum::Frustum;
use super::sky::Weather;

const CELL_SIZE: f32 = 12.0;
const PERIOD_CELLS: i32 = 480;
const PERIOD: f32 = PERIOD_CELLS as f32 * CELL_SIZE;
const BAND_BASE: f32 = super::sky::MID_CLOUD_BASE;

/// 云影缓存覆盖以相机为中心的 8.192 公里见方区域，每个纹素代表地面 32 米。
pub const SHADOW_SIZE: u32 = 256;
pub const SHADOW_HALF_EXTENT: f32 = 4096.0;
const SHADOW_REBUILD_DISTANCE: f32 = 256.0;

/// 三类云保持独立的空间尺度；数值同时驱动渲染实例和阴影投影。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum CloudKind {
    Fragment = 0,
    Smooth = 1,
    Volume = 2,
}

/// `MC_CLOUD_DEBUG` 的可视化模式：按云类过滤渲染与云影，或只显示云影。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CloudDebug {
    #[default]
    Off,
    Fragments,
    Smooth,
    Volumes,
    ShadowOnly,
}

impl CloudDebug {
    pub fn parse(value: &str) -> Option<Self> {
        match value.to_ascii_lowercase().as_str() {
            "off" | "all" => Some(Self::Off),
            "fragments" | "fragment" => Some(Self::Fragments),
            "smooth" => Some(Self::Smooth),
            "volumes" | "volume" => Some(Self::Volumes),
            "shadow" | "shadows" => Some(Self::ShadowOnly),
            _ => None,
        }
    }

    fn renders(self, kind: CloudKind) -> bool {
        match self {
            Self::Off => true,
            Self::Fragments => kind == CloudKind::Fragment,
            Self::Smooth => kind == CloudKind::Smooth,
            Self::Volumes => kind == CloudKind::Volume,
            Self::ShadowOnly => false,
        }
    }

    fn shadows(self, kind: CloudKind) -> bool {
        match self {
            Self::Off | Self::ShadowOnly => true,
            Self::Fragments => kind == CloudKind::Fragment,
            Self::Smooth => kind == CloudKind::Smooth,
            Self::Volumes => kind == CloudKind::Volume,
        }
    }
}

impl CloudKind {
    fn index(self) -> usize {
        self as usize
    }

    fn max_view_distance(self) -> f32 {
        match self {
            Self::Fragment => 950.0,
            Self::Smooth => 1900.0,
            Self::Volume => 20000.0,
        }
    }

    /// 每米光学消光系数；再乘以各云体的归一化密度，厚云体自然产生更深的投影。
    fn extinction(self) -> f32 {
        match self {
            Self::Fragment => 0.026,
            Self::Smooth => 0.040,
            Self::Volume => 0.016,
        }
    }
}

/// 一个确定性的三维云体部件。体积云由三层密度不同的云盒叠成，平缓云由主片与两片
/// 较薄侧瓣并合；所有部件都是真实三维范围，因此可直接用于射线求交或投影。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CloudPrism {
    pub center: Vec3,
    pub half: Vec3,
    pub kind: CloudKind,
    pub density: f32,
    pub tone: f32,
}

impl CloudPrism {
    pub fn min_y(&self) -> f32 {
        self.center.y - self.half.y
    }

    pub fn max_y(&self) -> f32 {
        self.center.y + self.half.y
    }
}

/// 传给实例化方盒管线的 48 字节数据。
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub struct CloudGpu {
    pub center_half_x: [f32; 4],
    pub half_yz_kind: [f32; 4],
    pub density_tone: [f32; 4],
}

pub fn instance_layout() -> wgpu::VertexBufferLayout<'static> {
    const ATTRIBUTES: [wgpu::VertexAttribute; 3] =
        wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4, 2 => Float32x4];
    wgpu::VertexBufferLayout {
        array_stride: std::mem::size_of::<CloudGpu>() as wgpu::BufferAddress,
        step_mode: wgpu::VertexStepMode::Instance,
        attributes: &ATTRIBUTES,
    }
}

/// 便于 HUD、截图报告和回归测试共用的每帧云系统计数。
#[derive(Clone, Copy, Debug, Default)]
pub struct CloudStats {
    pub canonical_prisms: usize,
    pub canonical_fragments: usize,
    pub canonical_smooth: usize,
    pub canonical_volumes: usize,
    pub draw_instances: usize,
    pub draw_fragments: usize,
    pub draw_smooth: usize,
    pub draw_volumes: usize,
    pub shadow_rebuilds: u32,
    pub shadow_prisms: u32,
    pub shadow_ray_tests: u32,
    pub shadow_ray_hits: u32,
    pub field_rebuild_ms: f32,
    pub shadow_rebuild_ms: f32,
    pub upload_bytes: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct RecipeKey {
    coverage: u32,
    environment: [u32; 4],
}

impl RecipeKey {
    fn from_weather(weather: &Weather) -> Self {
        let quantize = |value: f32| (value.clamp(0.0, 1.0) * 2048.0).round() as u32;
        Self {
            coverage: quantize(weather.clouds[1].coverage),
            environment: weather.cloud_environment.map(quantize),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ShadowKey {
    generation: u64,
    drift: i64,
    sun: [i32; 3],
}

pub struct CloudSystem {
    field: Vec<CloudPrism>,
    recipe: Option<RecipeKey>,
    generation: u64,
    instances: Vec<CloudGpu>,
    instance_buffer: wgpu::Buffer,
    instance_capacity: usize,
    shadow_texture: wgpu::Texture,
    shadow_view: wgpu::TextureView,
    shadow_sampler: wgpu::Sampler,
    shadow_key: Option<ShadowKey>,
    shadow_center: Vec2,
    shadow_bytes: Vec<u8>,
    shadow_uniform: [f32; 4],
    pub stats: CloudStats,
}

impl CloudSystem {
    pub fn new(device: &wgpu::Device) -> Self {
        let instance_capacity = 256;
        let instance_buffer = create_instance_buffer(device, instance_capacity);
        let shadow_texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("mid-cloud-shadow-cache"),
            size: wgpu::Extent3d {
                width: SHADOW_SIZE,
                height: SHADOW_SIZE,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let shadow_view = shadow_texture.create_view(&wgpu::TextureViewDescriptor::default());
        let shadow_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("mid-cloud-shadow-sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        Self {
            field: Vec::new(),
            recipe: None,
            generation: 0,
            instances: Vec::new(),
            instance_buffer,
            instance_capacity,
            shadow_texture,
            shadow_view,
            shadow_sampler,
            shadow_key: None,
            shadow_center: Vec2::ZERO,
            shadow_bytes: vec![255; (SHADOW_SIZE * SHADOW_SIZE) as usize],
            shadow_uniform: [0.0, 0.0, 1.0 / (2.0 * SHADOW_HALF_EXTENT), 0.0],
            stats: CloudStats::default(),
        }
    }

    pub fn instance_buffer(&self) -> &wgpu::Buffer {
        &self.instance_buffer
    }

    pub fn instance_count(&self) -> u32 {
        self.instances.len() as u32
    }

    pub fn shadow_view(&self) -> &wgpu::TextureView {
        &self.shadow_view
    }

    pub fn shadow_sampler(&self) -> &wgpu::Sampler {
        &self.shadow_sampler
    }

    pub fn field(&self) -> &[CloudPrism] {
        &self.field
    }

    pub fn gpu_bytes(&self) -> u64 {
        self.instance_buffer.size() + u64::from(SHADOW_SIZE * SHADOW_SIZE)
    }

    /// 每帧更新可见实例与云影缓存。天气配方、风和太阳方向不变时不会重建云场或阴影。
    pub(super) fn prepare(
        &mut self,
        gpu: &GpuContext,
        weather: &Weather,
        time_seconds: f32,
        anchor: IVec3,
        camera_local: Vec3,
        world_eye: Vec3,
        view_proj: Mat4,
        sun: Vec3,
        reference_height: f32,
        enabled: bool,
        shadows_enabled: bool,
        debug: CloudDebug,
    ) -> [f32; 4] {
        let mut stats = CloudStats {
            canonical_prisms: self.field.len(),
            ..Default::default()
        };
        if !enabled {
            self.instances.clear();
            self.shadow_uniform[3] = 0.0;
            self.stats = stats;
            return self.shadow_uniform;
        }

        let recipe = RecipeKey::from_weather(weather);
        if self.recipe != Some(recipe) {
            let started = Instant::now();
            self.field = generate_field(weather);
            self.recipe = Some(recipe);
            self.generation = self.generation.wrapping_add(1);
            self.shadow_key = None;
            stats.field_rebuild_ms = started.elapsed().as_secs_f32() * 1000.0;
        }
        stats.canonical_prisms = self.field.len();
        for prism in &self.field {
            match prism.kind {
                CloudKind::Fragment => stats.canonical_fragments += 1,
                CloudKind::Smooth => stats.canonical_smooth += 1,
                CloudKind::Volume => stats.canonical_volumes += 1,
            }
        }

        let drift = cloud_drift(time_seconds);
        self.build_instances(anchor, camera_local, view_proj, drift, debug, &mut stats);
        let needed = self.instances.len().max(1);
        if needed > self.instance_capacity {
            self.instance_capacity = needed.next_power_of_two();
            self.instance_buffer = create_instance_buffer(&gpu.device, self.instance_capacity);
        }
        if !self.instances.is_empty() {
            let bytes: &[u8] = bytemuck::cast_slice(&self.instances);
            gpu.queue.write_buffer(&self.instance_buffer, 0, bytes);
            stats.upload_bytes = bytes.len();
        }

        let sun_key = [
            (sun.x * 256.0).round() as i32,
            (sun.y * 256.0).round() as i32,
            (sun.z * 256.0).round() as i32,
        ];
        let key = ShadowKey {
            generation: self.generation,
            drift,
            sun: sun_key,
        };
        let camera_world = Vec2::new(world_eye.x, world_eye.z);
        let moved = camera_world.distance(self.shadow_center) > SHADOW_REBUILD_DISTANCE;
        let active_sun = shadows_enabled && sun.y > 0.035 && sun.dot(Vec3::Y) > 0.0;
        if !active_sun {
            self.shadow_uniform[3] = 0.0;
        } else {
            if self.shadow_key != Some(key) || moved {
                let started = Instant::now();
                self.shadow_center = camera_world;
                let report = build_shadow_cache(
                    &self.field,
                    drift,
                    self.shadow_center,
                    sun,
                    reference_height,
                    debug,
                    &mut self.shadow_bytes,
                );
                gpu.queue.write_texture(
                    wgpu::TexelCopyTextureInfo {
                        texture: &self.shadow_texture,
                        mip_level: 0,
                        origin: wgpu::Origin3d::ZERO,
                        aspect: wgpu::TextureAspect::All,
                    },
                    &self.shadow_bytes,
                    wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(SHADOW_SIZE),
                        rows_per_image: Some(SHADOW_SIZE),
                    },
                    wgpu::Extent3d {
                        width: SHADOW_SIZE,
                        height: SHADOW_SIZE,
                        depth_or_array_layers: 1,
                    },
                );
                self.shadow_key = Some(key);
                self.shadow_uniform[3] = 1.0;
                stats.shadow_rebuilds = 1;
                stats.shadow_prisms = report.prisms;
                stats.shadow_ray_tests = report.ray_tests;
                stats.shadow_ray_hits = report.ray_hits;
                stats.shadow_rebuild_ms = started.elapsed().as_secs_f32() * 1000.0;
            }
            if self.shadow_uniform[3] > 0.0 {
                self.shadow_uniform[0] = self.shadow_center.x - anchor.x as f32;
                self.shadow_uniform[1] = self.shadow_center.y - anchor.z as f32;
            }
        }
        self.stats = stats;
        self.shadow_uniform
    }

    fn build_instances(
        &mut self,
        anchor: IVec3,
        camera_local: Vec3,
        view_proj: Mat4,
        drift: i64,
        debug: CloudDebug,
        stats: &mut CloudStats,
    ) {
        self.instances.clear();
        let frustum = Frustum::from_view_proj(view_proj);
        let drift_m = drift as f32 * CELL_SIZE;
        for prism in &self.field {
            if !debug.renders(prism.kind) {
                continue;
            }
            let range = prism.kind.max_view_distance() + prism.half.length();
            let base_x = (prism.center.x - drift_m - anchor.x as f32).rem_euclid(PERIOD);
            let base_z = (prism.center.z - drift_m - anchor.z as f32).rem_euclid(PERIOD);
            // 近距离只取最近周期副本；体积云的最远可见距离更长，枚举中心附近所有副本。
            let kx0 = ((camera_local.x - range - base_x) / PERIOD).ceil() as i32;
            let kx1 = ((camera_local.x + range - base_x) / PERIOD).floor() as i32;
            let kz0 = ((camera_local.z - range - base_z) / PERIOD).ceil() as i32;
            let kz1 = ((camera_local.z + range - base_z) / PERIOD).floor() as i32;
            let min_y = prism.min_y() - anchor.y as f32;
            let max_y = prism.max_y() - anchor.y as f32;
            for kz in kz0..=kz1 {
                let z = base_z + kz as f32 * PERIOD;
                for kx in kx0..=kx1 {
                    let x = base_x + kx as f32 * PERIOD;
                    let min = Vec3::new(x - prism.half.x, min_y, z - prism.half.z);
                    let max = Vec3::new(x + prism.half.x, max_y, z + prism.half.z);
                    let closest = camera_local.clamp(min, max);
                    let limit = prism.kind.max_view_distance();
                    if camera_local.distance_squared(closest) > limit * limit {
                        continue;
                    }
                    if !frustum.intersects_aabb(min, max) {
                        continue;
                    }
                    let instance = CloudGpu {
                        center_half_x: [x, prism.center.y, z, prism.half.x],
                        half_yz_kind: [prism.half.y, prism.half.z, prism.kind.index() as f32, 0.0],
                        density_tone: [prism.density, prism.tone, 0.0, 0.0],
                    };
                    self.instances.push(instance);
                    match prism.kind {
                        CloudKind::Fragment => stats.draw_fragments += 1,
                        CloudKind::Smooth => stats.draw_smooth += 1,
                        CloudKind::Volume => stats.draw_volumes += 1,
                    }
                }
            }
        }
        // 同屏优先级：先远后近；半透明云体按此顺序预乘混合，重叠侧瓣自然加深核心。
        let anchor_y = anchor.y as f32;
        self.instances.sort_unstable_by(|a, b| {
            let da = (Vec3::new(
                a.center_half_x[0],
                a.center_half_x[1] - anchor_y,
                a.center_half_x[2],
            ) - camera_local)
                .length_squared();
            let db = (Vec3::new(
                b.center_half_x[0],
                b.center_half_x[1] - anchor_y,
                b.center_half_x[2],
            ) - camera_local)
                .length_squared();
            db.total_cmp(&da)
        });
        stats.draw_instances = self.instances.len();
    }
}

fn create_instance_buffer(device: &wgpu::Device, capacity: usize) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("mid-cloud-instances"),
        size: (capacity.max(1) * std::mem::size_of::<CloudGpu>()) as u64,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

fn cloud_drift(time_seconds: f32) -> i64 {
    (time_seconds / super::DAY_CYCLE_SECONDS * PERIOD_CELLS as f32).floor() as i64
}

// ---- 确定性解析云场 ---------------------------------------------------------
// 以下哈希和噪声只在这里执行一次，结果保存为 CloudPrism；WGSL 不再重复生成云。

fn fract(value: f32) -> f32 {
    value - value.floor()
}

/// 与旧 WGSL `hash21` 同为 f32 运算，保留原来的云团位置和大小分布。
fn hash21(p: Vec2) -> f32 {
    let mut p3 = Vec3::new(
        fract(p.x * 0.1031),
        fract(p.y * 0.1030),
        fract(p.x * 0.0973),
    );
    let shifted = Vec3::new(p3.y, p3.z, p3.x) + Vec3::splat(33.33);
    p3 += Vec3::splat(p3.dot(shifted));
    fract((p3.x + p3.y) * p3.z)
}

fn smoothstep(edge0: f32, edge1: f32, value: f32) -> f32 {
    let t = ((value - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn lattice(cell: (i32, i32), cells: i32, seed: Vec2) -> f32 {
    hash21(Vec2::new((cell.0 % cells) as f32, (cell.1 % cells) as f32) + seed)
}

fn periodic_noise(cell: (i32, i32), cells: i32, seed: Vec2) -> f32 {
    let scale = cells as f32 / PERIOD_CELLS as f32;
    let p = Vec2::new(cell.0 as f32, cell.1 as f32) * scale;
    let low = (p.x.floor() as i32, p.y.floor() as i32);
    let mut local = Vec2::new(fract(p.x), fract(p.y));
    local = local * local * (Vec2::splat(3.0) - 2.0 * local);
    let a = lattice(low, cells, seed);
    let b = lattice((low.0 + 1, low.1), cells, seed);
    let c = lattice((low.0, low.1 + 1), cells, seed);
    let d = lattice((low.0 + 1, low.1 + 1), cells, seed);
    let x0 = a + (b - a) * local.x;
    let x1 = c + (d - c) * local.x;
    x0 + (x1 - x0) * local.y
}

fn weather_gate(cell: (i32, i32)) -> f32 {
    let broad = periodic_noise(cell, 7, Vec2::new(63.2, 18.9));
    let medium = periodic_noise(cell, 17, Vec2::new(12.7, 94.1));
    smoothstep(0.16, 0.61, broad * 0.68 + medium * 0.32)
}

fn gentle_gate(cell: (i32, i32)) -> f32 {
    let broad = periodic_noise(cell, 13, Vec2::new(41.2, 77.8));
    let detail = periodic_noise(cell, 31, Vec2::new(9.4, 22.6));
    ((broad * 0.72 + detail * 0.28 - 0.16) / 0.48).clamp(0.0, 1.0)
}

#[derive(Clone, Copy)]
struct Site {
    center_cells: Vec2,
    half_cells: Vec2,
    base_layers: f32,
    thickness: f32,
    tone: f32,
    variant_seed: Vec2,
}

#[allow(clippy::too_many_arguments)]
fn generate_sites(
    probability: f32,
    sites_count: i32,
    half_min: f32,
    half_span: f32,
    base_choices: f32,
    thick_min: f32,
    thick_span: f32,
    gate_power: f32,
    density_scale: f32,
    gentle: bool,
    salt: Vec2,
) -> Vec<Site> {
    let spacing = PERIOD_CELLS as f32 / sites_count as f32;
    let seed = Vec2::new(17.3 + 41.7, 9.4 + 23.9) + salt;
    let mut out = Vec::new();
    for rz in 0..sites_count {
        for rx in 0..sites_count {
            let site = Vec2::new(rx as f32, rz as f32);
            let jitter = Vec2::new(
                hash21(site + seed + Vec2::new(37.1, 19.3)),
                hash21(site + seed + Vec2::new(11.7, 53.9)),
            );
            let extent = Vec2::new(
                hash21(site + seed + Vec2::new(71.3, 5.1)),
                hash21(site + seed + Vec2::new(23.9, 89.7)),
            );
            let center_cells = (site + jitter) * spacing;
            let cell = (center_cells.x.floor() as i32, center_cells.y.floor() as i32);
            let gate = if gentle {
                gentle_gate(cell)
            } else {
                weather_gate(cell)
            };
            let local_probability = probability * density_scale * gate.powf(gate_power);
            if hash21(site + seed) > local_probability {
                continue;
            }
            let base_layers = (hash21(site + seed + Vec2::new(15.3, 73.1)) * base_choices).floor();
            let height_roll = hash21(site + seed + Vec2::new(64.1, 27.7)).sqrt();
            let max_thickness = super::sky::MID_CLOUD_BAND_LAYERS as f32 - base_layers;
            let thickness =
                (thick_min + (height_roll * (thick_span + 1.0)).floor()).min(max_thickness);
            let tone = hash21(site + seed + Vec2::new(92.4, 18.2));
            out.push(Site {
                center_cells,
                half_cells: Vec2::splat(half_min) + extent * Vec2::splat(half_span),
                base_layers,
                thickness,
                tone,
                variant_seed: site + seed,
            });
        }
    }
    out
}

pub(super) fn generate_field(weather: &Weather) -> Vec<CloudPrism> {
    let coverage = weather.clouds[1].coverage.clamp(0.0, 1.0);
    if coverage <= 0.02 {
        return Vec::new();
    }
    let probability = coverage.powf(0.85);
    let local = weather.cloud_environment;
    let mut prisms = Vec::new();

    for site in generate_sites(
        probability,
        48,
        0.55,
        2.3,
        13.0,
        1.0,
        0.0,
        1.0,
        0.90 * local[2],
        false,
        Vec2::new(3.1, 81.7),
    ) {
        let base_y = BAND_BASE + site.base_layers * CELL_SIZE;
        let half_y = site.thickness * CELL_SIZE * 0.5;
        let center = Vec3::new(
            site.center_cells.x * CELL_SIZE,
            base_y + half_y,
            site.center_cells.y * CELL_SIZE,
        );
        prisms.push(CloudPrism {
            center,
            half: Vec3::new(
                site.half_cells.x * CELL_SIZE,
                half_y,
                site.half_cells.y * CELL_SIZE,
            ),
            kind: CloudKind::Fragment,
            density: 0.64,
            tone: site.tone,
        });
    }

    for site in generate_sites(
        probability,
        24,
        2.2,
        5.8,
        13.0,
        2.0,
        1.0,
        0.65,
        0.80 * local[3] * local[3],
        true,
        Vec2::new(29.3, 47.1),
    ) {
        let base_y = BAND_BASE + site.base_layers * CELL_SIZE;
        let half_y = site.thickness * CELL_SIZE * 0.5;
        let center = Vec3::new(
            site.center_cells.x * CELL_SIZE,
            base_y + half_y,
            site.center_cells.y * CELL_SIZE,
        );
        let half_x = site.half_cells.x * CELL_SIZE;
        let half_z = site.half_cells.y * CELL_SIZE;
        prisms.push(CloudPrism {
            center,
            half: Vec3::new(half_x, half_y, half_z),
            kind: CloudKind::Smooth,
            density: 0.82,
            tone: site.tone,
        });
        // 两片较薄侧瓣向外错出，主片边缘不再是单一巨大矩形；重叠处密度自然升高。
        for lobe in 0..2 {
            let offset = Vec2::new(43.7 + lobe as f32 * 17.1, 67.3 + lobe as f32 * 5.7);
            let r = Vec2::new(
                hash21(site.variant_seed + offset),
                hash21(site.variant_seed + offset + Vec2::new(9.3, 21.7)),
            );
            let r2 = Vec2::new(
                hash21(site.variant_seed + offset + Vec2::new(31.1, 44.3)),
                hash21(site.variant_seed + offset + Vec2::new(57.9, 13.7)),
            );
            let sx = if (lobe == 0) == (r.x < 0.5) {
                -1.0
            } else {
                1.0
            };
            let sz = if r.y < 0.5 { -1.0 } else { 1.0 };
            let lobe_hx = half_x * (0.34 + 0.24 * r2.x);
            let lobe_hz = half_z * (0.34 + 0.24 * r2.y);
            let lobe_hy = half_y * (0.72 + 0.20 * r.x);
            prisms.push(CloudPrism {
                center: Vec3::new(
                    center.x + sx * (half_x - lobe_hx * 0.62),
                    base_y + lobe_hy,
                    center.z + sz * (half_z - lobe_hz * 0.62),
                ),
                half: Vec3::new(lobe_hx, lobe_hy, lobe_hz),
                kind: CloudKind::Smooth,
                density: 0.52,
                tone: fract(site.tone + 0.19 + lobe as f32 * 0.23),
            });
        }
    }

    // 对流潜势低于 0.18 时没有足够抬升维持云塔；越过门槛后才逐渐增加高厚体积云。
    let tower_convection = ((local[1] - 0.18) / 0.82).clamp(0.0, 1.0);
    let tower_scale = 0.45 * tower_convection.powf(1.20);
    for site in generate_sites(
        probability,
        6,
        18.0,
        50.0,
        11.0,
        10.0,
        10.0,
        0.90,
        tower_scale,
        false,
        Vec2::new(73.3, 29.9),
    ) {
        let base_y = BAND_BASE + site.base_layers * CELL_SIZE;
        let total_h = site.thickness * CELL_SIZE;
        let half_x = site.half_cells.x * CELL_SIZE;
        let half_z = site.half_cells.y * CELL_SIZE;
        let lean_r = [
            hash21(site.variant_seed + Vec2::new(11.1, 43.7)),
            hash21(site.variant_seed + Vec2::new(27.3, 81.9)),
            hash21(site.variant_seed + Vec2::new(63.5, 19.1)),
            hash21(site.variant_seed + Vec2::new(91.7, 55.3)),
        ];
        let lean = Vec2::new(
            (lean_r[0] - lean_r[1]) * half_x * 0.34,
            (lean_r[2] - lean_r[3]) * half_z * 0.34,
        );
        // 下宽上窄的三级云塔：高度连续相连，密度和宽度逐级变化，形成可读的垂直结构。
        let tiers = [
            (0.46, 1.00, 1.00, 0.0, 0.70),
            (0.32, 0.76, 0.74, 0.48, 0.86),
            (0.22, 0.46, 0.48, 1.00, 0.96),
        ];
        let mut y = base_y;
        for (index, (height_fraction, width_x, width_z, lean_amount, density)) in
            tiers.into_iter().enumerate()
        {
            let tier_h = total_h * height_fraction;
            let half_y = tier_h * 0.5;
            let dx = lean.x * lean_amount;
            let dz = lean.y * lean_amount;
            prisms.push(CloudPrism {
                center: Vec3::new(
                    site.center_cells.x * CELL_SIZE + dx,
                    y + half_y,
                    site.center_cells.y * CELL_SIZE + dz,
                ),
                half: Vec3::new(half_x * width_x, half_y, half_z * width_z),
                kind: CloudKind::Volume,
                density,
                tone: fract(site.tone + index as f32 * 0.17),
            });
            y += tier_h;
        }
    }
    prisms
}

// ---- 低分辨率世界空间云影缓存 ---------------------------------------------

#[derive(Clone, Copy, Debug, Default)]
struct ShadowReport {
    prisms: u32,
    ray_tests: u32,
    ray_hits: u32,
}

fn projected_axis(center: f32, half: f32, low: f32, high: f32, slope: f32) -> (f32, f32) {
    let shift_low = low * slope;
    let shift_high = high * slope;
    if slope >= 0.0 {
        (center - half - shift_high, center + half - shift_low)
    } else {
        (center - half - shift_low, center + half - shift_high)
    }
}

fn ray_box_path(origin: Vec3, direction: Vec3, min: Vec3, max: Vec3) -> Option<f32> {
    let mut near = 0.0f32;
    let mut far = f32::INFINITY;
    for axis in 0..3 {
        let origin = origin[axis];
        let direction = direction[axis];
        if direction.abs() < 1.0e-7 {
            if origin < min[axis] || origin > max[axis] {
                return None;
            }
            continue;
        }
        let a = (min[axis] - origin) / direction;
        let b = (max[axis] - origin) / direction;
        near = near.max(a.min(b));
        far = far.min(a.max(b));
        if near > far {
            return None;
        }
    }
    (far >= near.max(0.0)).then_some((far - near).max(0.0))
}

fn build_shadow_cache(
    field: &[CloudPrism],
    drift: i64,
    center: Vec2,
    sun: Vec3,
    reference_height: f32,
    debug: CloudDebug,
    bytes: &mut [u8],
) -> ShadowReport {
    let size = SHADOW_SIZE as usize;
    let texel = 2.0 * SHADOW_HALF_EXTENT / SHADOW_SIZE as f32;
    let mut optical_depth = vec![0.0f32; size * size];
    let drift_m = drift as f32 * CELL_SIZE;
    let inv_sy = 1.0 / sun.y.max(0.001);
    let sx = sun.x * inv_sy;
    let sz = sun.z * inv_sy;
    let mut report = ShadowReport::default();

    for prism in field {
        if !debug.shadows(prism.kind) {
            continue;
        }
        let base_x = (prism.center.x - drift_m - center.x).rem_euclid(PERIOD);
        let base_z = (prism.center.z - drift_m - center.y).rem_euclid(PERIOD);
        let low = prism.min_y();
        let high = prism.max_y();
        let low_rel = low - reference_height;
        let high_rel = high - reference_height;
        for kz in -3..=3 {
            let z = base_z + kz as f32 * PERIOD;
            let (zmin, zmax) = projected_axis(z, prism.half.z, low_rel, high_rel, sz);
            if zmax < -SHADOW_HALF_EXTENT || zmin > SHADOW_HALF_EXTENT {
                continue;
            }
            for kx in -3..=3 {
                let x = base_x + kx as f32 * PERIOD;
                let (xmin, xmax) = projected_axis(x, prism.half.x, low_rel, high_rel, sx);
                if xmax < -SHADOW_HALF_EXTENT || xmin > SHADOW_HALF_EXTENT {
                    continue;
                }
                let ix0 = (((xmin + SHADOW_HALF_EXTENT) / texel).floor() as i32)
                    .clamp(0, size as i32 - 1) as usize;
                let ix1 = (((xmax + SHADOW_HALF_EXTENT) / texel).ceil() as i32)
                    .clamp(0, size as i32) as usize;
                let iz0 = (((zmin + SHADOW_HALF_EXTENT) / texel).floor() as i32)
                    .clamp(0, size as i32 - 1) as usize;
                let iz1 = (((zmax + SHADOW_HALF_EXTENT) / texel).ceil() as i32)
                    .clamp(0, size as i32) as usize;
                if ix0 >= ix1 || iz0 >= iz1 {
                    continue;
                }
                report.prisms += 1;
                let min = Vec3::new(x - prism.half.x, low - reference_height, z - prism.half.z);
                let max = Vec3::new(x + prism.half.x, high - reference_height, z + prism.half.z);
                let sigma = prism.kind.extinction() * prism.density;
                for iz in iz0..iz1 {
                    let gz = -SHADOW_HALF_EXTENT + (iz as f32 + 0.5) * texel;
                    for ix in ix0..ix1 {
                        let gx = -SHADOW_HALF_EXTENT + (ix as f32 + 0.5) * texel;
                        report.ray_tests += 1;
                        if let Some(path) = ray_box_path(Vec3::new(gx, 0.0, gz), sun, min, max) {
                            optical_depth[iz * size + ix] += sigma * path;
                            report.ray_hits += 1;
                        }
                    }
                }
            }
        }
    }

    let fade_texels = (SHADOW_SIZE / 16).max(1) as f32;
    for iz in 0..size {
        for ix in 0..size {
            let transmission = (-optical_depth[iz * size + ix]).exp();
            let edge = (ix.min(size - 1 - ix).min(iz.min(size - 1 - iz))) as f32;
            let fade = (edge / fade_texels).clamp(0.0, 1.0);
            let visible_transmission = 1.0 + (transmission - 1.0) * fade;
            bytes[iz * size + ix] = (visible_transmission.clamp(0.0, 1.0) * 255.0).round() as u8;
        }
    }
    report
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::sky::CloudDeck;

    fn weather(coverage: f32, environment: [f32; 4]) -> Weather {
        Weather {
            ground: 0.0,
            fog: 0.0,
            overcast: 0.0,
            rain: 0.0,
            clouds: [
                CloudDeck::default(),
                CloudDeck {
                    base: BAND_BASE,
                    coverage,
                    thickness: 360.0,
                },
                CloudDeck::default(),
            ],
            cloud_environment: environment,
        }
    }

    #[test]
    fn field_is_deterministic_and_respects_altitude_and_density_layers() {
        let recipe = weather(0.75, [0.80, 0.68, 0.55, 0.62]);
        let a = generate_field(&recipe);
        let b = generate_field(&recipe);
        assert_eq!(a, b);
        assert!(a.iter().any(|p| p.kind == CloudKind::Fragment));
        assert!(a.iter().any(|p| p.kind == CloudKind::Smooth));
        assert!(a.iter().any(|p| p.kind == CloudKind::Volume));
        for prism in &a {
            assert!(prism.min_y() >= BAND_BASE - 0.01);
            assert!(prism.max_y() <= BAND_BASE + 360.0 + 0.01);
            assert!((0.0..=1.0).contains(&prism.density));
            assert!(prism.half.is_finite() && prism.half.cmpgt(Vec3::ZERO).all());
        }
        let volumes: Vec<_> = a.iter().filter(|p| p.kind == CloudKind::Volume).collect();
        assert!(volumes.len() >= 6, "每朵体积云至少三层");
        assert!(volumes.iter().any(|p| p.density < 0.75));
        assert!(volumes.iter().any(|p| p.density > 0.90));
    }

    #[test]
    fn dry_air_suppresses_towering_clouds_that_moist_air_allows() {
        // 数值取自 seed 42 自然地图的沙漠核心，不能把略湿的土壤误当成强对流。
        let dry = weather(0.22, [0.497, 0.113, 0.687, 0.557]);
        let moist = weather(0.75, [0.95, 0.72, 0.48, 0.68]);
        let dry_field = generate_field(&dry);
        let moist_field = generate_field(&moist);
        assert!(!dry_field.iter().any(|p| p.kind == CloudKind::Volume));
        assert!(moist_field.iter().any(|p| p.kind == CloudKind::Volume));
        let dry_fragments = dry_field
            .iter()
            .filter(|p| p.kind == CloudKind::Fragment)
            .count();
        assert!(dry_fragments > 0);
    }

    #[test]
    fn shadow_cache_uses_actual_height_and_density() {
        let prism = CloudPrism {
            center: Vec3::new(0.0, 900.0, 0.0),
            half: Vec3::new(80.0, 60.0, 60.0),
            kind: CloudKind::Volume,
            density: 0.86,
            tone: 0.5,
        };
        let sun = Vec3::new(0.25, 0.90, 0.0).normalize();
        let size = SHADOW_SIZE as usize;
        let mut bytes = vec![255u8; size * size];
        let report = build_shadow_cache(
            &[prism],
            0,
            Vec2::ZERO,
            sun,
            100.0,
            CloudDebug::Off,
            &mut bytes,
        );
        assert!(report.ray_hits > 0);
        assert!(bytes.iter().any(|value| *value < 250));
        // 太阳从 +X 照来，云体投影应落在 -X 一侧；相同水平位置只改云高会移动投影。
        let mut lower = prism;
        lower.center.y -= 100.0;
        let mut lower_bytes = vec![255u8; size * size];
        build_shadow_cache(
            &[lower],
            0,
            Vec2::ZERO,
            sun,
            100.0,
            CloudDebug::Off,
            &mut lower_bytes,
        );
        assert!(bytes != lower_bytes);
        let mut repeated = vec![255u8; size * size];
        build_shadow_cache(
            &[prism],
            0,
            Vec2::ZERO,
            sun,
            100.0,
            CloudDebug::Off,
            &mut repeated,
        );
        assert_eq!(bytes, repeated);
    }
}
