//! 两层云系统：天空盒里的二维远景，以及带屏幕误差 LOD 的近景巨型云团。
//!
//! 近景目录只在天气配方变化时生成。每个云团保存一个世界身份，三档 LOD 都从同一组
//! 云底、云顶与主躯干展开为少量粗方块；CPU 只提交投影尺寸足够大且位于视锥内的实例。
//! 同一批云团的粗档方盒投射出世界空间云影，避免天空、远景与地面阴影各自生成。

use std::time::Instant;

use bytemuck::{Pod, Zeroable};
use glam::{IVec3, Mat4, Vec2, Vec3};

use crate::gpu::GpuContext;

use super::frustum::Frustum;
use super::sky::Weather;

mod generator;
use generator::{boxes_for, generate_clusters, near_coverage, select_lod};

/// 云团目录的周期为 24 × 2 km；它只决定近景大气，不限制地形或玩家活动范围。
pub(super) const CLUSTER_CELL_SIZE: f32 = 2048.0;
pub(super) const CLUSTER_GRID: i32 = 24;
const CLUSTER_PERIOD: f32 = CLUSTER_CELL_SIZE * CLUSTER_GRID as f32;
const DRIFT_STEP: f32 = 12.0;
const DRIFT_STEPS_PER_DAY: f32 = 480.0;

/// 逐项调校天空盒远景期间关闭近景中高度云团；重新启用时恢复整条目录、LOD、实例与云影链。
const NEAR_CLOUD_LOD_ENABLED: bool = false;

/// 近景云团的高度与淡出区间；后者以米计，并由 WGSL 使用同值。
pub(super) const CLOUD_BASE: f32 = 720.0;
pub(super) const CLUSTER_FADE_END: f32 = 12_000.0;

/// 以投影到屏幕上的云团半径选档，避免 1080p 与 540p 共用固定世界距离。
pub(super) const CLUSTER_LOD_DETAIL_UP_PX: f32 = 104.0;
pub(super) const CLUSTER_LOD_DETAIL_DOWN_PX: f32 = 88.0;
pub(super) const CLUSTER_LOD_MERGED_UP_PX: f32 = 40.0;
pub(super) const CLUSTER_LOD_MERGED_DOWN_PX: f32 = 33.0;

/// 云影缓存覆盖以相机为中心的 8.192 公里见方区域，每个纹素代表地面 32 米。
pub const SHADOW_SIZE: u32 = 256;
pub const SHADOW_HALF_EXTENT: f32 = 4096.0;
const SHADOW_REBUILD_DISTANCE: f32 = 256.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClusterKind {
    /// 共同低底、多个凸起和不等高顶块组成的积云型巨团。
    Tower,
    /// 水平延展、层叠较薄的层积云型巨团。
    Bank,
}

impl ClusterKind {
    fn shader_code(self) -> f32 {
        match self {
            Self::Tower => 0.0,
            Self::Bank => 1.0,
        }
    }

    fn extinction(self) -> f32 {
        match self {
            Self::Tower => 0.021,
            Self::Bank => 0.030,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ClusterLod {
    Detailed = 0,
    Merged = 1,
    Coarse = 2,
}

/// `MC_CLOUD_DEBUG` 只改变观察范围，不改变程序云或阴影所依据的天气。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CloudDebug {
    #[default]
    Off,
    /// 只显示近景云团几何与其阴影，隐藏天空盒远景。
    Clusters,
    /// 只显示天空盒里的二维远景，不提交近景云团。
    Backdrop,
    /// 隐藏全部云画面，只保留地面云影。
    ShadowOnly,
}

impl CloudDebug {
    pub fn parse(value: &str) -> Option<Self> {
        match value.to_ascii_lowercase().as_str() {
            "off" | "all" => Some(Self::Off),
            "clusters" | "near" => Some(Self::Clusters),
            "backdrop" | "far" => Some(Self::Backdrop),
            "shadow" | "shadows" => Some(Self::ShadowOnly),
            _ => None,
        }
    }

    pub(super) fn renders_clusters(self) -> bool {
        matches!(self, Self::Off | Self::Clusters)
    }

    pub(super) fn renders_backdrop(self) -> bool {
        matches!(self, Self::Off | Self::Backdrop)
    }

    fn casts_shadows(self) -> bool {
        !matches!(self, Self::Backdrop)
    }
}

/// 一次天气配方生成的云团；LOD 方盒由 `boxes_for` 按需展开，不驻留多套网格。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct CloudCluster {
    pub center: Vec2,
    pub base_y: f32,
    pub half_extent: Vec2,
    pub rise: f32,
    pub apparent_radius: f32,
    pub kind: ClusterKind,
    pub density: f32,
    pub tone: f32,
    pub lean: Vec2,
    pub shape_seed: u32,
}

impl CloudCluster {
    pub fn min_y(&self) -> f32 {
        self.base_y
    }

    pub fn max_y(&self) -> f32 {
        self.base_y + self.rise
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct CloudBlock {
    pub center: Vec3,
    pub half: Vec3,
    pub tone: f32,
}

/// 传给实例化粗方盒管线的 48 字节数据。
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
pub struct CloudGpu {
    /// xyz = 方盒中心的世界坐标，w = x 半尺寸。
    pub center_half_x: [f32; 4],
    /// x = y 半尺寸，y = z 半尺寸，z = 云团类别，w 保留。
    pub half_yz_kind: [f32; 4],
    /// x = 密度，y = 色调，z = LOD 档位，w 保留。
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

/// `capture clouds` 与回归测试共用的每帧云系统观测值。
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CloudStats {
    pub clusters: usize,
    pub tower_clusters: usize,
    pub bank_clusters: usize,
    pub draw_clusters: usize,
    pub draw_boxes: usize,
    pub draw_detailed: usize,
    pub draw_merged: usize,
    pub draw_coarse: usize,
    pub backdrop_enabled: bool,
    pub shadow_rebuilds: u32,
    pub shadow_boxes: u32,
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
            coverage: quantize(near_coverage(weather)),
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
    world_seed: u32,
    clusters: Vec<CloudCluster>,
    recipe: Option<RecipeKey>,
    generation: u64,
    previous_lod: Vec<Option<ClusterLod>>,
    next_lod: Vec<Option<ClusterLod>>,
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
    pub fn new(device: &wgpu::Device, world_seed: u32) -> Self {
        let instance_capacity = 512;
        let instance_buffer = create_instance_buffer(device, instance_capacity);
        let shadow_texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("cloud-shadow-cache"),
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
            label: Some("cloud-shadow-sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        Self {
            world_seed,
            clusters: Vec::new(),
            recipe: None,
            generation: 0,
            previous_lod: Vec::new(),
            next_lod: Vec::new(),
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

    #[cfg(test)]
    pub(super) fn clusters(&self) -> &[CloudCluster] {
        &self.clusters
    }

    pub fn gpu_bytes(&self) -> u64 {
        self.instance_buffer.size() + u64::from(SHADOW_SIZE * SHADOW_SIZE)
    }

    /// 每帧只重建受天气、风或太阳影响的缓存；相机移动时仅重新选可见实例与 LOD。
    #[allow(clippy::too_many_arguments)]
    pub(super) fn prepare(
        &mut self,
        gpu: &GpuContext,
        weather: &Weather,
        time_seconds: f32,
        anchor: IVec3,
        camera_local: Vec3,
        world_eye: Vec3,
        view_proj: Mat4,
        focal_px: f32,
        sun: Vec3,
        reference_height: f32,
        enabled: bool,
        shadows_enabled: bool,
        debug: CloudDebug,
    ) -> [f32; 4] {
        let mut stats = CloudStats {
            clusters: self.clusters.len(),
            ..Default::default()
        };
        if !enabled || !NEAR_CLOUD_LOD_ENABLED {
            self.clusters.clear();
            self.recipe = None;
            self.shadow_key = None;
            self.instances.clear();
            self.previous_lod.clear();
            self.next_lod.clear();
            self.shadow_uniform[3] = 0.0;
            stats.clusters = 0;
            stats.backdrop_enabled = enabled && debug.renders_backdrop();
            self.stats = stats;
            return self.shadow_uniform;
        }

        let recipe = RecipeKey::from_weather(weather);
        if self.recipe != Some(recipe) {
            let started = Instant::now();
            self.clusters = generate_clusters(weather, self.world_seed);
            self.recipe = Some(recipe);
            self.generation = self.generation.wrapping_add(1);
            self.previous_lod = vec![None; self.clusters.len()];
            self.next_lod = vec![None; self.clusters.len()];
            self.shadow_key = None;
            stats.field_rebuild_ms = started.elapsed().as_secs_f32() * 1000.0;
        }
        stats.clusters = self.clusters.len();
        stats.tower_clusters = self
            .clusters
            .iter()
            .filter(|cluster| cluster.kind == ClusterKind::Tower)
            .count();
        stats.bank_clusters = stats.clusters - stats.tower_clusters;
        stats.backdrop_enabled = debug.renders_backdrop();

        let drift = cloud_drift(time_seconds);
        if debug.renders_clusters() {
            self.build_instances(anchor, camera_local, view_proj, focal_px, drift, &mut stats);
        } else {
            self.instances.clear();
            self.previous_lod.fill(None);
        }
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
        let active_sun = shadows_enabled
            && debug.casts_shadows()
            && !self.clusters.is_empty()
            && sun.y > 0.035
            && sun.dot(Vec3::Y) > 0.0;
        if !active_sun {
            self.shadow_uniform[3] = 0.0;
        } else {
            if self.shadow_key != Some(key) || moved {
                let started = Instant::now();
                self.shadow_center = camera_world;
                let report = build_shadow_cache(
                    &self.clusters,
                    drift,
                    self.shadow_center,
                    sun,
                    reference_height,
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
                stats.shadow_boxes = report.boxes;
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
        focal_px: f32,
        drift: i64,
        stats: &mut CloudStats,
    ) {
        self.instances.clear();
        self.next_lod.fill(None);
        let frustum = Frustum::from_view_proj(view_proj);
        let drift_m = drift as f32 * DRIFT_STEP;
        let anchor_y = anchor.y as f32;
        let mut pending: Vec<(f32, CloudGpu)> = Vec::new();
        let mut blocks = Vec::new();

        for (index, cluster) in self.clusters.iter().enumerate() {
            let base_x = (cluster.center.x - drift_m - anchor.x as f32).rem_euclid(CLUSTER_PERIOD);
            let base_z = (cluster.center.y - drift_m - anchor.z as f32).rem_euclid(CLUSTER_PERIOD);
            let range = CLUSTER_FADE_END + cluster.apparent_radius;
            let kx0 = ((camera_local.x - range - base_x) / CLUSTER_PERIOD).ceil() as i32;
            let kx1 = ((camera_local.x + range - base_x) / CLUSTER_PERIOD).floor() as i32;
            let kz0 = ((camera_local.z - range - base_z) / CLUSTER_PERIOD).ceil() as i32;
            let kz1 = ((camera_local.z + range - base_z) / CLUSTER_PERIOD).floor() as i32;
            let center_y = cluster.base_y + cluster.rise * 0.5 - anchor_y;
            for kz in kz0..=kz1 {
                let z = base_z + kz as f32 * CLUSTER_PERIOD;
                for kx in kx0..=kx1 {
                    let x = base_x + kx as f32 * CLUSTER_PERIOD;
                    let center = Vec3::new(x, center_y, z);
                    let half = Vec3::new(
                        cluster.half_extent.x,
                        cluster.rise * 0.5,
                        cluster.half_extent.y,
                    );
                    let min = center - half;
                    let max = center + half;
                    if !frustum.intersects_aabb(min, max) {
                        continue;
                    }
                    let distance = camera_local.distance(center);
                    if distance > range {
                        continue;
                    }
                    let lod = select_lod(
                        cluster.apparent_radius,
                        distance,
                        focal_px,
                        self.previous_lod[index],
                    );
                    self.next_lod[index] = Some(lod);
                    blocks.clear();
                    boxes_for(cluster, lod, |block| blocks.push(block));
                    stats.draw_clusters += 1;
                    match lod {
                        ClusterLod::Detailed => stats.draw_detailed += 1,
                        ClusterLod::Merged => stats.draw_merged += 1,
                        ClusterLod::Coarse => stats.draw_coarse += 1,
                    }
                    stats.draw_boxes += blocks.len();
                    let distance_sq = distance * distance;
                    for block in &blocks {
                        pending.push((
                            distance_sq,
                            CloudGpu {
                                center_half_x: [
                                    x + block.center.x,
                                    block.center.y,
                                    z + block.center.z,
                                    block.half.x,
                                ],
                                half_yz_kind: [
                                    block.half.y,
                                    block.half.z,
                                    cluster.kind.shader_code(),
                                    0.0,
                                ],
                                density_tone: [cluster.density, block.tone, lod as u32 as f32, 0.0],
                            },
                        ));
                    }
                }
            }
        }

        // 无深度缓冲的半透明粗方盒先远后近；排序键取云团中心，避免同一团内相同距离抖动。
        pending.sort_unstable_by(|a, b| b.0.total_cmp(&a.0));
        self.instances
            .extend(pending.into_iter().map(|(_, instance)| instance));
        std::mem::swap(&mut self.previous_lod, &mut self.next_lod);
        debug_assert_eq!(stats.draw_boxes, self.instances.len());
    }
}

fn create_instance_buffer(device: &wgpu::Device, capacity: usize) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("cloud-cluster-instances"),
        size: (capacity.max(1) * std::mem::size_of::<CloudGpu>()) as u64,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

fn cloud_drift(time_seconds: f32) -> i64 {
    (time_seconds / super::DAY_CYCLE_SECONDS * DRIFT_STEPS_PER_DAY).floor() as i64
}

// ---- 低分辨率世界空间云影缓存 ---------------------------------------------

#[derive(Clone, Copy, Debug, Default)]
struct ShadowReport {
    boxes: u32,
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
    clusters: &[CloudCluster],
    drift: i64,
    center: Vec2,
    sun: Vec3,
    reference_height: f32,
    bytes: &mut [u8],
) -> ShadowReport {
    let size = SHADOW_SIZE as usize;
    let texel = 2.0 * SHADOW_HALF_EXTENT / SHADOW_SIZE as f32;
    let mut optical_depth = vec![0.0f32; size * size];
    let drift_m = drift as f32 * DRIFT_STEP;
    let inv_sy = 1.0 / sun.y.max(0.001);
    let sx = sun.x * inv_sy;
    let sz = sun.z * inv_sy;
    let mut report = ShadowReport::default();
    let mut blocks = Vec::new();

    for cluster in clusters {
        let base_x = (cluster.center.x - drift_m - center.x).rem_euclid(CLUSTER_PERIOD);
        let base_z = (cluster.center.y - drift_m - center.y).rem_euclid(CLUSTER_PERIOD);
        blocks.clear();
        boxes_for(cluster, ClusterLod::Coarse, |block| blocks.push(block));
        let sigma = cluster.kind.extinction() * cluster.density;
        for block in &blocks {
            let low = block.center.y - block.half.y;
            let high = block.center.y + block.half.y;
            let low_rel = low - reference_height;
            let high_rel = high - reference_height;
            for kz in -3..=3 {
                let z = base_z + block.center.z + kz as f32 * CLUSTER_PERIOD;
                let (zmin, zmax) = projected_axis(z, block.half.z, low_rel, high_rel, sz);
                if zmax < -SHADOW_HALF_EXTENT || zmin > SHADOW_HALF_EXTENT {
                    continue;
                }
                for kx in -3..=3 {
                    let x = base_x + block.center.x + kx as f32 * CLUSTER_PERIOD;
                    let (xmin, xmax) = projected_axis(x, block.half.x, low_rel, high_rel, sx);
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
                    report.boxes += 1;
                    let min = Vec3::new(x - block.half.x, low_rel, z - block.half.z);
                    let max = Vec3::new(x + block.half.x, high_rel, z + block.half.z);
                    for iz in iz0..iz1 {
                        let gz = -SHADOW_HALF_EXTENT + (iz as f32 + 0.5) * texel;
                        for ix in ix0..ix1 {
                            let gx = -SHADOW_HALF_EXTENT + (ix as f32 + 0.5) * texel;
                            report.ray_tests += 1;
                            if let Some(path) = ray_box_path(Vec3::new(gx, 0.0, gz), sun, min, max)
                            {
                                optical_depth[iz * size + ix] += sigma * path;
                                report.ray_hits += 1;
                            }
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
mod tests;
