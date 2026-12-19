//! 渲染层：**逐区块网格 → 聚簇拼装（减少 draw call）+ 顶点压缩**。
//!
//! # 结构
//!
//! ```text
//! 区块网格（16×16，独立的 mesher 结果）
//!     │  每帧按预算烘焙若干个区块，攒进 CPU 侧缓冲区
//!     ▼
//! 聚簇（4×4 区块 = 64×64）：凑满 16 个 → 一次上传 → 一次 draw call
//!     │
//!     ▼
//! 顶点是压缩格式（12 字节），世界坐标 = 局部坐标 + 聚簇原点（group 2 uniform）
//! ```
//!
//! 关键决定：**区块彼此独立**。改一个方块只需要重建它自己（以及相邻一圈），
//! 不会牵动整个 64×64 区域。
//!
//! `cluster` 负责选择 LOD、拼装和上传网格；`frame` 负责逐帧剔除与绘制。

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use glam::Mat4;

use crate::gpu::GpuContext;
pub(crate) mod frontend;
use crate::lod::LodLayout;
use crate::render::hud::Hud;
use crate::render::pipeline::{ChunkPipelines, DEPTH_FORMAT};
use crate::render::uniforms::Globals;
use crate::render_mode::RenderMode;
use crate::settings::Settings;
use crate::texture::MaterialLibrary;

use cluster::{ClusterMesh, ClusterMeshResult, ClusterPos, PartialCluster, PendingUpload};
use mesh::SharedMeshPool;
use tile::TileRenderMesh;

// 以固定世界网格覆盖高云最远采样点。跨过网格边界才刷新，重叠区采样点完全一致。
const MOISTURE_SIZE: u32 = 33;
const MOISTURE_STEP: i32 = 400;

struct CloudClimate {
    texture: wgpu::Texture,
    center: Option<glam::IVec2>,
}

impl CloudClimate {
    fn new(device: &wgpu::Device) -> Self {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("cloud-moisture"),
            size: wgpu::Extent3d {
                width: MOISTURE_SIZE,
                height: MOISTURE_SIZE,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        Self {
            texture,
            center: None,
        }
    }

    fn update(&mut self, queue: &wgpu::Queue, world: &crate::world::World, eye: glam::Vec3) {
        let cell = (glam::Vec2::new(eye.x, eye.z) / MOISTURE_STEP as f32).round();
        let center = (cell * MOISTURE_STEP as f32).as_ivec2();
        if self.center == Some(center) {
            return;
        }
        let mut pixels = [0; (MOISTURE_SIZE * MOISTURE_SIZE) as usize];
        for (index, pixel) in pixels.iter_mut().enumerate() {
            let x = index as u32 % MOISTURE_SIZE;
            let z = index as u32 / MOISTURE_SIZE;
            let offset =
                glam::ivec2(x as i32, z as i32) - glam::IVec2::splat((MOISTURE_SIZE / 2) as i32);
            let position = center.as_vec2() + offset.as_vec2() * MOISTURE_STEP as f32;
            *pixel = (world.cloud_moisture(position.x, position.y) * 255.0).round() as u8;
        }
        queue.write_texture(
            self.texture.as_image_copy(),
            &pixels,
            wgpu::TexelCopyBufferLayout {
                bytes_per_row: Some(MOISTURE_SIZE),
                ..Default::default()
            },
            self.texture.size(),
        );
        self.center = Some(center);
    }
}

struct CloudLayer {
    view: wgpu::TextureView,
    bindings: wgpu::BindGroup,
}

impl CloudLayer {
    fn new(gpu: &GpuContext, pipelines: &ChunkPipelines) -> Self {
        let (width, height) = gpu.size();
        let view = post::create_target(
            &gpu.device,
            "cloud-layer",
            width.div_ceil(3),
            height.div_ceil(3),
        );
        let sampler = gpu.device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let bindings = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("cloud-layer"),
            layout: &pipelines.cloud_composite.get_bind_group_layout(1),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 6,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 7,
                    resource: wgpu::BindingResource::Sampler(&sampler),
                },
            ],
        });
        Self { view, bindings }
    }
}

#[derive(Clone, Copy)]
pub(super) struct VegetationDraw {
    pub start: u32,
    pub count: u32,
    pub vertices: u32,
    pub min_bounds: [f32; 3],
    pub max_bounds: [f32; 3],
}

pub(crate) use clock::DAY_CYCLE_SECONDS;
pub(crate) use shadow::time_at_elevation;

pub(crate) mod clock;
mod cluster;
pub(crate) use cluster::FrameCoverage;
mod frame;
pub mod frustum;
mod hiz;
pub mod hud;
pub mod mesh;
pub mod pipeline;
mod post;
mod shadow;
pub(crate) mod sky;
mod tile;
pub mod timing;
pub mod uniforms;
pub(crate) mod vegetation;

#[derive(Default, Clone, Copy)]
pub struct RenderStats {
    pub clusters: usize,
    /// 实际绘制的聚簇数
    pub drawn: usize,
    pub far_tiles: usize,
    pub culled: usize,
    /// 视锥内和被 Hi-Z 遮挡的非空剔除单元数
    pub in_view_cells: usize,
    pub occluded_cells: usize,
    /// 本帧逐簇 / 逐单元剔除的 CPU 时间
    pub cull_ms: f32,
    /// 最近一次 Hi-Z 深度判定耗时（后台线程）
    pub hiz_ms: f32,
    /// 本帧贪心合并 + AO 的网格构建时间
    pub mesh_build_ms: f32,
    /// 本帧创建 GPU 缓冲区并上传的时间
    pub upload_ms: f32,
    /// 本帧上传的顶点、索引与聚簇原点字节数
    pub upload_bytes: usize,
    /// 实际提交的顶点数（= 三角形数 × 2）
    pub drawn_vertices: usize,
    /// 各 pass 的 GPU 耗时（毫秒，-1 = 未测量）
    pub gpu_ms: [f32; timing::SPANS],
    pub triangles: usize,
    /// 实际提交的 draw_indexed 次数（按区块分段后可能多于 drawn）
    pub draws: usize,
    /// 主 pass 因按页排序而发生的顶点/索引页绑定次数
    pub binds: usize,
    pub vegetation_instances: usize,
    pub vegetation_draws: usize,
    pub vegetation_upload_bytes: usize,
    pub vegetation_coverage_tiles: usize,
    pub vegetation_macro_tiles: usize,
}

/// 已烘焙几何的统计。`faces` 是贪心合并前的单位面数，`quads` 是合并后的四边形数，
/// 两者之比就是合并收益；顶点/索引由四边形数推出。
#[derive(Default, Clone, Copy, Debug)]
pub struct GeometryTotals {
    pub quads: u64,
    pub faces: u64,
    pub holes: u64,
    pub vertices: u64,
    pub indices: u64,
    pub clusters: usize,
    /// 每个 LOD 步长各有多少个聚簇（下标 = step，0 未用）
    pub by_step: [u32; 17],
}

impl GeometryTotals {
    fn step_count(&mut self, step: i32) {
        if let Some(n) = self.by_step.get_mut(step.clamp(0, 16) as usize) {
            *n += 1;
        }
    }

    /// 形如 `1x12 2x8 4x4`，可直接写进一格 CSV。
    pub fn lod_summary(&self) -> String {
        let mut out = String::new();
        for (step, &count) in self.by_step.iter().enumerate().skip(1) {
            if count > 0 {
                if !out.is_empty() {
                    out.push(' ');
                }
                out.push_str(&format!("{step}x{count}"));
            }
        }
        out
    }
}

/// 渲染器构造选项：把"预览/游戏"和实验开关从 env 读取搬到调用方。
#[derive(Clone, Copy, Debug)]
pub struct RendererOptions {
    /// 地形预览：固定分层、不跑昼夜循环。
    pub preview: bool,
    /// 贪心合并（`MC_NO_GREEDY` 关闭时用于几何对照）。
    pub greedy: bool,
    /// HDR 后处理（曝光/泛光/色调映射）。关闭后只做直通合成。
    pub post: bool,
    /// 地形种子，驱动与生成器一致的宏观材质相位。
    pub terrain_seed: u32,
}

/// 离屏渲染目标：`minecraft capture` 不创建窗口，直接画到这里再读回。
struct CaptureTarget {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    width: u32,
    height: u32,
}

/// 渲染器实际生效的配置快照。
///
/// [`Settings`] 是用户偏好（可持久化、可被菜单改），这里记录的是"已经应用"的值；
/// 两者只在 [`Renderer::apply_settings`] 处单向同步，避免多处字段各存一份。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct RenderSettings {
    atmosphere: crate::settings::Air,
    enhanced_lighting: bool,
    parallax: bool,
    surface_shading: bool,
    shadows: bool,
    mode: RenderMode,
}

impl RenderSettings {
    fn from(settings: &Settings) -> Self {
        Self {
            atmosphere: settings.atmosphere,
            enhanced_lighting: settings.enhanced_lighting,
            parallax: settings.enhanced_lighting && settings.parallax,
            surface_shading: settings.enhanced_lighting && settings.surface_shading,
            shadows: settings.enhanced_lighting && settings.shadows,
            mode: settings.mode,
        }
    }
}

#[derive(Default)]
struct OriginSlots {
    values: Vec<[i32; 4]>,
    free: Vec<u32>,
}

impl OriginSlots {
    fn alloc(&mut self, origin: [i32; 3]) -> u32 {
        let value = [origin[0], origin[1], origin[2], 0];
        if let Some(slot) = self.free.pop() {
            self.values[slot as usize] = value;
            slot
        } else {
            self.values.push(value);
            (self.values.len() - 1) as u32
        }
    }

    fn free(&mut self, slot: u32) {
        if let Some(value) = self.values.get_mut(slot as usize) {
            *value = [0; 4];
            self.free.push(slot);
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct MemoryUsage {
    pub partial_clusters: usize,
    pub retired_clusters: usize,
    pub cluster_count: usize,
    pub cpu_partial_bytes: u64,
    pub gpu_cluster_bytes: u64,
    pub gpu_bytes_estimate: u64,
    pub pending_uploads: usize,
    pub pending_upload_bytes: u64,
    pub mesh_in_flight: usize,
    pub mesh_reserved_bytes: u64,
    pub mesh_reserved_peak_bytes: u64,
    pub far_tiles: usize,
    pub gpu_tile_bytes: u64,
}

// F7 切回经典时释放云层目标与整组级联阴影资源。
struct EnhancedLighting {
    clouds: CloudLayer,
    shadow_views: [wgpu::TextureView; shadow::CASCADES],
    shadow_bind_group: wgpu::BindGroup,
    cascade_buffers: [wgpu::Buffer; shadow::CASCADES],
    cascade_bind_groups: [wgpu::BindGroup; shadow::CASCADES],
}

impl EnhancedLighting {
    fn new(gpu: &GpuContext, pipelines: &ChunkPipelines, settings: &Settings) -> Option<Self> {
        if !settings.enhanced_lighting {
            return None;
        }
        // 三级级联共用一张深度纹理数组；每级一个渲染视图，绑定用整张数组。
        let shadow_texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("sun-shadow-map"),
            size: wgpu::Extent3d {
                width: shadow::SIZE,
                height: shadow::SIZE,
                depth_or_array_layers: shadow::CASCADES as u32,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: DEPTH_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let shadow_array_view = shadow_texture.create_view(&wgpu::TextureViewDescriptor::default());
        let shadow_views: [wgpu::TextureView; shadow::CASCADES] = std::array::from_fn(|layer| {
                shadow_texture.create_view(&wgpu::TextureViewDescriptor {
                    label: Some("sun-shadow-layer"),
                    dimension: Some(wgpu::TextureViewDimension::D2),
                    base_array_layer: layer as u32,
                    array_layer_count: Some(1),
                    ..Default::default()
                })
            });
        let shadow_sampler = gpu.device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("sun-shadow-comparison-sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            compare: Some(wgpu::CompareFunction::LessEqual),
            ..Default::default()
        });
        let shadow_bind_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("shadow-map-bind-group"),
            layout: &pipelines.shadow_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&shadow_array_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&shadow_sampler),
                },
            ],
        });
        let cascade_buffers: [wgpu::Buffer; shadow::CASCADES] = std::array::from_fn(|_| {
                gpu.device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("shadow-cascade-uniform"),
                    size: std::mem::size_of::<shadow::CascadeUniform>() as u64,
                    usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                })
            });
        let cascade_bind_groups: [wgpu::BindGroup; shadow::CASCADES] =
            std::array::from_fn(|index| {
                gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("shadow-cascade-bind-group"),
                    layout: &pipelines.cascade_layout,
                    entries: &[wgpu::BindGroupEntry {
                        binding: 0,
                        resource: cascade_buffers[index].as_entire_binding(),
                    }],
                })
            });
        Some(Self {
            clouds: CloudLayer::new(gpu, pipelines),
            shadow_views,
            shadow_bind_group,
            cascade_buffers,
            cascade_bind_groups,
        })
    }
}

pub struct Renderer {
    settings: RenderSettings,
    size: (u32, u32),
    material_gpu_bytes: u64,
    clock: clock::DayClock,
    weather: sky::Weather,
    pub(crate) environment: crate::world::terrain::Environment,
    held_time: Option<f32>,
    pipelines: ChunkPipelines,
    enhanced: Option<EnhancedLighting>,
    cloud_climate: CloudClimate,
    greedy: bool,
    /// 地形预览使用固定分层，行为与游戏内设置无关。
    preview: bool,
    terrain_seed: u32,
    layout: LodLayout,
    clusters: HashMap<ClusterPos, Option<ClusterMesh>>,
    partial: HashMap<ClusterPos, PartialCluster>,
    mesh_candidates: cluster::MeshCandidates,
    stale_clusters: Vec<ClusterPos>,
    cluster_pool: SharedMeshPool,
    cluster_frame: u64,
    tile_meshes: HashMap<crate::world::terrain::tile::TileKey, TileRenderMesh>,
    tile_pool: SharedMeshPool,
    tile_keys: Vec<crate::world::terrain::tile::TileKey>,
    tile_revision: u64,
    tile_selection_revision: u64,
    tile_source: Option<(crate::world::terrain::tile::scheduler::TileIdentity, u64)>,
    tile_retry_at: Option<Instant>,
    tile_deferred_neighbors: HashSet<crate::world::terrain::tile::TileKey>,
    tile_frame: u64,
    near_clusters: Arc<HashSet<(i32, i32)>>,
    near_changed: bool,
    near_dirty_clusters: HashSet<(i32, i32)>,
    tile_far_radius: f32,
    /// 每次聚簇/瓦片网格内容变化时递增；Hi-Z 快照只在同一代几何内复用。
    geometry_generation: u64,
    origin_slots: OriginSlots,
    origin_buffer: wgpu::Buffer,
    origin_bind_group: wgpu::BindGroup,
    origin_capacity: usize,
    vegetation_buffer: wgpu::Buffer,
    vegetation_bind_group: wgpu::BindGroup,
    vegetation_capacity: usize,
    vegetation_draws: Vec<VegetationDraw>,
    vegetation_instances: usize,
    vegetation_upload_bytes: usize,
    vegetation_coverage_tiles: usize,
    vegetation_macro_tiles: usize,
    mesh_tx: Sender<ClusterMeshResult>,
    mesh_rx: Mutex<Receiver<ClusterMeshResult>>,
    mesh_reserved_bytes: usize,
    mesh_reserved_peak_bytes: usize,
    mesh_in_flight: usize,
    mesh_upload_belt: wgpu::util::StagingBelt,
    pending_uploads: VecDeque<PendingUpload>,
    next_epoch: u64,
    /// 本帧网格构建 / 上传耗时（在 `update` 里重置并累加）
    mesh_build_ms: f32,
    upload_ms: f32,
    upload_bytes: usize,
    /// LOD 档位变化后「退休」的旧几何。新几何烘培完成前继续画它，
    /// 否则那片区域会空白几帧（切换时的闪烁）。
    retired: HashMap<ClusterPos, ClusterMesh>,
    globals_buffer: wgpu::Buffer,
    globals_bind_group: wgpu::BindGroup,
    atlas_bind_group: wgpu::BindGroup,
    scene_msaa: Option<wgpu::TextureView>,
    depth_view: wgpu::TextureView,
    water_depth: wgpu::BindGroup,
    shadow_matrix: [Option<Mat4>; shadow::CASCADES],
    post: post::Post,
    post_enabled: bool,
    capture: Option<CaptureTarget>,
    timers: Option<timing::Timers>,
    hiz: Option<hiz::HiZ>,
    /// 最近一个实时帧实际提交给 GPU 的几何集合；F4 进入时从这里复制快照。
    live_submission: frame::SubmittedSet,
    /// F4 期间唯一允许绘制的冻结提交集合；None 表示实时渲染。
    snapshot: Option<frame::SubmittedSet>,
    /// 极少数情况下首帧尚未产生提交记录，用一帧当前相机建立快照。
    snapshot_pending: bool,
    hud: Hud,
    pub stats: RenderStats,
}

impl Renderer {
    pub fn new(
        gpu: &GpuContext,
        materials: MaterialLibrary,
        settings: &Settings,
        options: RendererOptions,
    ) -> Self {
        let pipelines = pipeline::create_chunk_pipelines(gpu);
        let material_gpu_bytes = materials.gpu_bytes_estimate();
        let atlas_bind_group = materials.bind(&gpu.device, &gpu.queue, &pipelines.atlas_layout);

        let globals_buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("globals-uniform-buffer"),
            size: Globals::SIZE,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let cloud_climate = CloudClimate::new(&gpu.device);
        let moisture_view = cloud_climate.texture.create_view(&Default::default());
        let moisture_sampler = gpu.device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let globals_bind_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("globals-bind-group"),
            layout: &pipelines.globals_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: globals_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&moisture_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&moisture_sampler),
                },
            ],
        });
        let origin_capacity = 64usize;
        let origin_buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("shared-origin-storage"),
            size: (origin_capacity * std::mem::size_of::<[i32; 4]>()) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let origin_bind_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("shared-origin-bind-group"),
            layout: &pipelines.cluster_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: origin_buffer.as_entire_binding(),
            }],
        });
        let vegetation_capacity = 64usize;
        let vegetation_buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("vegetation-instances"),
            size: (vegetation_capacity * std::mem::size_of::<vegetation::PlantGpu>()) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let vegetation_bind_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("vegetation-instances-bind-group"),
            layout: &pipelines.vegetation_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: vegetation_buffer.as_entire_binding(),
            }],
        });

        let (width, height) = gpu.size();
        let depth_view = create_depth_view(&gpu.device, width, height);
        let water_depth = bind_water_depth(&gpu.device, &pipelines.water_depth_layout, &depth_view);
        let hiz = settings
            .hiz
            .then(|| hiz::HiZ::new(&gpu.device, &depth_view, (width, height)));

        let post = post::Post::new(
            &gpu.device,
            &gpu.queue,
            gpu.config.format,
            (width, height),
            &depth_view,
        );
        let hud = Hud::new(&gpu.device, &gpu.queue, gpu.config.format);
        let (mesh_tx, mesh_rx) = std::sync::mpsc::channel();
        let mesh_upload_belt = wgpu::util::StagingBelt::new(gpu.device.clone(), 4 * 1024 * 1024);

        Self {
            settings: RenderSettings::from(settings),
            size: (width, height),
            material_gpu_bytes,
            clock: {
                let mut clock = clock::DayClock::new((!options.preview).then(Instant::now));
                if options.preview {
                    clock.set(clock::PREVIEW_TIME_SECONDS);
                }
                clock
            },
            held_time: None,
            weather: sky::Weather::default(),
            environment: Default::default(),
            cloud_climate,
            enhanced: EnhancedLighting::new(gpu, &pipelines, settings),
            pipelines,
            greedy: options.greedy,
            preview: options.preview,
            terrain_seed: options.terrain_seed,
            layout: if options.preview {
                LodLayout::from_chunk_radii(8, 128)
            } else {
                settings.layout()
            },
            clusters: HashMap::new(),
            partial: HashMap::new(),
            mesh_candidates: Default::default(),
            stale_clusters: Vec::with_capacity(64),
            cluster_pool: SharedMeshPool::new(),
            cluster_frame: 0,
            tile_meshes: HashMap::new(),
            tile_pool: SharedMeshPool::new(),
            tile_keys: Vec::new(),
            tile_revision: u64::MAX,
            tile_selection_revision: u64::MAX,
            tile_source: None,
            tile_retry_at: None,
            tile_deferred_neighbors: HashSet::new(),
            tile_frame: 0,
            near_clusters: Default::default(),
            near_changed: false,
            near_dirty_clusters: HashSet::new(),
            tile_far_radius: 0.0,
            geometry_generation: 0,
            origin_slots: OriginSlots::default(),
            origin_buffer,
            origin_bind_group,
            origin_capacity,
            vegetation_buffer,
            vegetation_bind_group,
            vegetation_capacity,
            vegetation_draws: Vec::new(),
            vegetation_instances: 0,
            vegetation_upload_bytes: 0,
            vegetation_coverage_tiles: 0,
            vegetation_macro_tiles: 0,
            mesh_tx,
            mesh_rx: Mutex::new(mesh_rx),
            mesh_reserved_bytes: 0,
            mesh_reserved_peak_bytes: 0,
            mesh_in_flight: 0,
            mesh_upload_belt,
            pending_uploads: VecDeque::new(),
            next_epoch: 0,
            mesh_build_ms: 0.0,
            upload_ms: 0.0,
            upload_bytes: 0,
            retired: HashMap::new(),
            globals_buffer,
            globals_bind_group,
            atlas_bind_group,
            scene_msaa: create_msaa_color(&gpu.device, width, height),
            depth_view,
            water_depth,
            shadow_matrix: [None; shadow::CASCADES],
            post,
            post_enabled: options.post,
            capture: None,
            timers: timing::Timers::new(&gpu.device, &gpu.queue, gpu.timestamps),
            hiz,
            live_submission: Default::default(),
            snapshot: None,
            snapshot_pending: false,
            hud,
            stats: RenderStats::default(),
        }
    }

    pub(super) fn retire_all_cluster_meshes(&mut self) {
        self.mesh_candidates = Default::default();
        let cleared = !self.clusters.is_empty() || !self.retired.is_empty();
        for cluster in self.clusters.drain().filter_map(|(_, mesh)| mesh) {
            self.cluster_pool
                .retire_mesh(cluster.mesh, self.cluster_frame);
            self.origin_slots.free(cluster.origin_slot);
        }
        for (_, cluster) in self.retired.drain() {
            self.cluster_pool
                .retire_mesh(cluster.mesh, self.cluster_frame);
            self.origin_slots.free(cluster.origin_slot);
        }
        if cleared {
            self.near_dirty_clusters
                .extend(self.near_clusters.iter().copied());
            self.near_dirty_clusters
                .extend(self.clusters.keys().map(|cp| cp.coords()));
            self.near_dirty_clusters
                .extend(self.retired.keys().map(|cp| cp.coords()));
            self.near_clusters = Default::default();
            self.near_changed = true;
            self.mark_geometry_changed();
        }
    }

    pub(super) fn mark_geometry_changed(&mut self) {
        self.geometry_generation = self.geometry_generation.wrapping_add(1);
    }

    fn prepare_origin_buffer(&mut self, gpu: &GpuContext) {
        let needed = self.origin_slots.values.len().max(1);
        if needed > self.origin_capacity {
            self.origin_capacity = needed.next_power_of_two().max(64);
            self.origin_buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("shared-origin-storage"),
                size: (self.origin_capacity * std::mem::size_of::<[i32; 4]>()) as u64,
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            self.origin_bind_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("shared-origin-bind-group"),
                layout: &self.pipelines.cluster_layout,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.origin_buffer.as_entire_binding(),
                }],
            });
        }
        if !self.origin_slots.values.is_empty() {
            gpu.queue.write_buffer(
                &self.origin_buffer,
                0,
                bytemuck::cast_slice(&self.origin_slots.values),
            );
        }
    }

    pub fn resize(&mut self, gpu: &GpuContext) {
        let (width, height) = gpu.size();
        self.size = (width, height);
        if let Some(enhanced) = &mut self.enhanced {
            enhanced.clouds = CloudLayer::new(gpu, &self.pipelines);
        }
        self.scene_msaa = create_msaa_color(&gpu.device, width, height);
        self.depth_view = create_depth_view(&gpu.device, width, height);
        self.water_depth = bind_water_depth(
            &gpu.device,
            &self.pipelines.water_depth_layout,
            &self.depth_view,
        );
        self.post
            .rebuild(&gpu.device, &gpu.queue, (width, height), &self.depth_view);
        if self.hiz.is_some() {
            self.hiz = Some(hiz::HiZ::new(
                &gpu.device,
                &self.depth_view,
                (width, height),
            ));
        }
    }

    /// 几何集合变了：下一帧必须重画所有级联。
    fn invalidate_shadows(&mut self) {
        self.shadow_matrix = [None; shadow::CASCADES];
    }

    /// 切到离屏渲染：之后的帧画进内部纹理，不再碰交换链。
    pub fn enable_capture(&mut self, gpu: &GpuContext, width: u32, height: u32) {
        // 截图要可复现：固定从默认上午时刻开始，不随流式加载等待时间漂移。
        self.clock = clock::DayClock::new(None);
        self.clock.set(clock::PREVIEW_TIME_SECONDS);
        let width = width.max(1);
        let height = height.max(1);
        let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("capture-target"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: gpu.config.format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        self.capture = Some(CaptureTarget {
            texture,
            view,
            width,
            height,
        });
    }

    /// 把最近一帧的离屏结果读回成 RGBA8 像素。
    pub fn read_capture(&self, gpu: &GpuContext) -> Result<(u32, u32, Vec<u8>), String> {
        let Some(target) = &self.capture else {
            return Err("没有启用离屏渲染".into());
        };
        let (width, height) = (target.width, target.height);
        let unpadded = width * 4;
        let padded = unpadded.div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT)
            * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("capture-readback"),
            size: u64::from(padded) * u64::from(height),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = gpu
            .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("capture-encoder"),
                });
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &target.texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded),
                    rows_per_image: Some(height),
                },
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        gpu.queue.submit(std::iter::once(encoder.finish()));
        let slice = buffer.slice(..);
        let (sender, receiver) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |result| {
            let _ = sender.send(result);
        });
        gpu.device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|err| format!("等待 GPU 读回失败: {err}"))?;
        receiver
            .recv()
            .map_err(|_| "GPU 读回回调丢失".to_string())?
            .map_err(|err| format!("映射读回缓冲失败: {err}"))?;
        let data = slice
            .get_mapped_range()
            .map_err(|err| format!("读取映射缓冲失败: {err}"))?;
        let bgra = matches!(
            gpu.config.format,
            wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Bgra8UnormSrgb
        );
        let mut pixels = Vec::with_capacity((width * height * 4) as usize);
        for row in 0..height {
            let start = (row * padded) as usize;
            for pixel in data[start..start + unpadded as usize].chunks_exact(4) {
                if bgra {
                    pixels.extend_from_slice(&[pixel[2], pixel[1], pixel[0], pixel[3]]);
                } else {
                    pixels.extend_from_slice(pixel);
                }
            }
        }
        drop(data);
        buffer.unmap();
        Ok((width, height, pixels))
    }

    pub fn cycle_mode(&mut self) -> RenderMode {
        self.settings.mode = self.settings.mode.next();
        self.settings.mode
    }

    pub fn apply_settings(&mut self, gpu: &GpuContext, settings: &Settings) {
        if self.hiz.is_some() != settings.hiz {
            self.hiz = settings
                .hiz
                .then(|| hiz::HiZ::new(&gpu.device, &self.depth_view, gpu.size()));
        }
        if !self.preview {
            let layout = settings.layout();
            if layout != self.layout {
                self.layout = layout;
                // Hi-Z 用远裁剪面把深度还原成距离；视距变了，旧快照的容差不再成立。
                if self.hiz.is_some() {
                    self.hiz = Some(hiz::HiZ::new(&gpu.device, &self.depth_view, gpu.size()));
                }
            }
        }
        if self.settings.enhanced_lighting != settings.enhanced_lighting {
            self.enhanced = EnhancedLighting::new(gpu, &self.pipelines, settings);
            self.invalidate_shadows();
            self.weather = sky::Weather::default();
        }
        self.settings = RenderSettings::from(settings);
    }

    /// 当前生效的 LOD 分层（调试面板与相机远裁剪面共用）。
    pub fn layout(&self) -> &LodLayout {
        &self.layout
    }

    /// CPU 侧未完成聚簇与 GPU 资源的当前占用。
    ///
    /// wgpu 不提供全局显存分配统计，因此 `gpu_bytes_estimate` 是按本渲染器
    /// 创建的主纹理、阴影图、后处理目标和聚簇缓冲大小累计的估算值。
    pub fn memory_usage(&self) -> MemoryUsage {
        let partial_clusters = self.partial.len();
        let retired_clusters = self.retired.len();
        let cluster_count = self.clusters.values().filter(|c| c.is_some()).count();
        let cpu_partial_bytes: u64 = self.partial.values().map(|p| p.byte_size() as u64).sum();
        let pending_upload_bytes: u64 = self
            .pending_uploads
            .iter()
            .map(|upload| upload.partial.byte_size() as u64)
            .sum();
        let mut gpu_cluster_bytes = 0u64;
        for cluster in self
            .clusters
            .values()
            .flatten()
            .chain(self.retired.values())
        {
            gpu_cluster_bytes += cluster.mesh.byte_size + 16;
        }
        let gpu_tile_bytes: u64 = self
            .tile_meshes
            .values()
            .map(|tile| tile.mesh.byte_size + 16)
            .sum();
        let (width, height) = (u64::from(self.size.0.max(1)), u64::from(self.size.1.max(1)));
        let shadow_bytes =
            u64::from(shadow::SIZE) * u64::from(shadow::SIZE) * shadow::CASCADES as u64 * 4;
        let samples = u64::from(pipeline::scene_samples());
        let depth_bytes = width * height * 4 * samples;
        let msaa_bytes = if self.scene_msaa.is_some() {
            width * height * 8 * samples
        } else {
            0
        };
        let bloom_bytes = (width / 4).max(1) * (height / 4).max(1) * 8 * 2;
        let post_bytes = width * height * 8 + bloom_bytes;
        let cloud_bytes = width.div_ceil(3) * height.div_ceil(3) * 8;
        let enhanced_bytes = if self.enhanced.is_some() {
            shadow_bytes
                + cloud_bytes
                + shadow::CASCADES as u64 * std::mem::size_of::<shadow::CascadeUniform>() as u64
        } else {
            0
        };
        let fixed_bytes = enhanced_bytes
            + u64::from(MOISTURE_SIZE * MOISTURE_SIZE)
            + depth_bytes
            + msaa_bytes
            + post_bytes
            + self.hud.byte_size() as u64
            + self.globals_buffer.size();
        MemoryUsage {
            partial_clusters,
            retired_clusters,
            cluster_count,
            cpu_partial_bytes,
            gpu_cluster_bytes,
            gpu_bytes_estimate: self.material_gpu_bytes + gpu_cluster_bytes + fixed_bytes,
            pending_uploads: self.pending_uploads.len(),
            pending_upload_bytes,
            mesh_in_flight: self.mesh_in_flight,
            mesh_reserved_bytes: self.mesh_reserved_bytes as u64,
            mesh_reserved_peak_bytes: self.mesh_reserved_peak_bytes as u64,
            far_tiles: self.tile_meshes.len(),
            gpu_tile_bytes,
        }
    }

    pub fn pool_stats(&self) -> (mesh::SharedMeshPoolStats, mesh::SharedMeshPoolStats) {
        (self.cluster_pool.stats(), self.tile_pool.stats())
    }

    /// 进入 F4：锁存上一帧实时渲染实际提交的几何集合。
    pub fn begin_snapshot(&mut self) {
        if self.live_submission.ready {
            self.snapshot = Some(self.live_submission.clone());
            self.snapshot_pending = false;
        } else {
            self.snapshot = None;
            self.snapshot_pending = true;
        }
    }

    /// 退出 F4：丢弃冻结快照，下一帧恢复实时剔除。
    pub fn end_snapshot(&mut self) {
        self.snapshot = None;
        self.snapshot_pending = false;
    }

    pub fn prev_mode(&mut self) -> RenderMode {
        self.settings.mode = self.settings.mode.prev();
        self.settings.mode
    }

    pub fn mode(&self) -> RenderMode {
        self.settings.mode
    }

    pub fn set_mode(&mut self, mode: RenderMode) {
        self.settings.mode = mode;
    }

    pub fn time(&self) -> f32 {
        self.clock.now()
    }

    pub(crate) fn update_weather(
        &mut self,
        queue: &wgpu::Queue,
        world: &crate::world::World,
        eye: glam::Vec3,
    ) {
        let elapsed = self.clock.elapsed();
        self.environment = world.environment(eye.x, eye.z, elapsed);
        if self.enhanced.is_some() {
            self.cloud_climate.update(queue, world, eye);
            self.weather = sky::weather(self.settings.atmosphere, elapsed, self.environment);
        }
    }

    pub(crate) fn visibility_blocks(&self, seconds: f32) -> f32 {
        if self.enhanced.is_some() && self.settings.mode == RenderMode::Textured {
            let clear = sky::visibility(self.settings.atmosphere, seconds);
            if self.settings.atmosphere == crate::settings::Air::Auto {
                // 按消光系数叠加雨幕和浓雾，短视距本身不会生成雾。
                (clear.recip() + self.weather.rain / 1350.0 + self.weather.fog / 620.0).recip()
            } else {
                clear
            }
        } else {
            f32::INFINITY
        }
    }

    /// 当前时刻的天空与光照结果（指令反馈、调试面板复用同一份推导）。
    pub fn atmosphere(&self) -> sky::Atmosphere {
        sky::Atmosphere::from_time(self.clock.now())
    }

    pub fn time_frozen(&self) -> bool {
        self.clock.frozen()
    }

    pub fn set_time(&mut self, seconds: f32) {
        self.clock.set(seconds);
    }

    pub fn add_time(&mut self, seconds: f32) {
        self.clock.add(seconds);
    }

    pub fn freeze_time(&mut self, frozen: bool) {
        self.clock.freeze(frozen);
    }
}

fn bind_water_depth(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    depth: &wgpu::TextureView,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("water-depth"),
        layout,
        entries: &[wgpu::BindGroupEntry {
            binding: 2,
            resource: wgpu::BindingResource::TextureView(depth),
        }],
    })
}

fn create_msaa_color(device: &wgpu::Device, width: u32, height: u32) -> Option<wgpu::TextureView> {
    if pipeline::scene_samples() == 1 {
        return None;
    }
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("scene-msaa"),
        size: wgpu::Extent3d {
            width: width.max(1),
            height: height.max(1),
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: pipeline::scene_samples(),
        dimension: wgpu::TextureDimension::D2,
        format: pipeline::SCENE_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    Some(texture.create_view(&Default::default()))
}

fn create_depth_view(device: &wgpu::Device, width: u32, height: u32) -> wgpu::TextureView {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("depth-texture"),
        size: wgpu::Extent3d {
            width: width.max(1),
            height: height.max(1),
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: pipeline::scene_samples(),
        dimension: wgpu::TextureDimension::D2,
        format: DEPTH_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
    texture.create_view(&wgpu::TextureViewDescriptor::default())
}
