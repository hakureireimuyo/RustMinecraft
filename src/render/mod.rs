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

use std::collections::HashMap;
use std::time::Instant;

use glam::Mat4;

use crate::gpu::GpuContext;
use crate::lod::LodLayout;
use crate::render::hud::Hud;
use crate::render_mode::RenderMode;
use crate::render::pipeline::{ChunkPipelines, DEPTH_FORMAT};
use crate::render::uniforms::Globals;
use crate::texture::MaterialLibrary;
use crate::settings::Settings;

use cluster::{ClusterMesh, ClusterPos, PartialCluster};

mod cluster;
mod frame;
pub mod frustum;
mod hiz;
pub mod hud;
pub mod mesh;
pub mod pipeline;
mod shadow;
pub mod timing;
pub mod uniforms;

#[derive(Default, Clone, Copy)]
pub struct RenderStats {
    pub clusters: usize,
    /// 实际绘制的聚簇数
    pub drawn: usize,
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
    /// 实际提交的顶点数（= 三角形数 × 2）
    pub drawn_vertices: usize,
    /// 各 pass 的 GPU 耗时（毫秒，-1 = 未测量）
    pub gpu_ms: [f32; timing::SPANS],
    pub triangles: usize,
    /// 实际提交的 draw_indexed 次数（按区块分段后可能多于 drawn）
    pub draws: usize,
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
}

/// 渲染器实际生效的配置快照。
///
/// [`Settings`] 是用户偏好（可持久化、可被菜单改），这里记录的是"已经应用"的值；
/// 两者只在 [`Renderer::apply_settings`] 处单向同步，避免多处字段各存一份。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct RenderSettings {
    parallax: bool,
    surface_shading: bool,
    shadows: bool,
    mode: RenderMode,
}

impl RenderSettings {
    fn from(settings: &Settings) -> Self {
        Self {
            parallax: settings.parallax,
            surface_shading: settings.surface_shading,
            shadows: settings.shadows,
            mode: settings.mode,
        }
    }
}

pub struct Renderer {
    settings: RenderSettings,
    day_cycle_start: Option<Instant>,
    snapshot_time: Option<f32>,
    pipelines: ChunkPipelines,
    greedy: bool,
    /// 地形预览使用固定分层，行为与游戏内设置无关。
    preview: bool,
    layout: LodLayout,
    clusters: HashMap<ClusterPos, Option<ClusterMesh>>,
    partial: HashMap<ClusterPos, PartialCluster>,
    stale_clusters: Vec<ClusterPos>,
    /// 本帧网格构建 / 上传耗时（在 `update` 里重置并累加）
    mesh_build_ms: f32,
    upload_ms: f32,
    /// 进入冻结视角后还要补采几次 Hi-Z，之后完全停止更新
    frozen_captures: u8,
    /// LOD 档位变化后「退休」的旧几何。新几何烘培完成前继续画它，
    /// 否则那片区域会空白几帧（切换时的闪烁）。
    retired: HashMap<ClusterPos, ClusterMesh>,
    globals_buffer: wgpu::Buffer,
    globals_bind_group: wgpu::BindGroup,
    atlas_bind_group: wgpu::BindGroup,
    depth_view: wgpu::TextureView,
    shadow_view: wgpu::TextureView,
    shadow_bind_group: wgpu::BindGroup,
    shadow_matrix: Option<Mat4>,
    shadows_enabled: bool,
    timers: Option<timing::Timers>,
    hiz: Option<hiz::HiZ>,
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
        let atlas_bind_group = materials.bind(&gpu.device, &gpu.queue, &pipelines.atlas_layout);

        let globals_buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("globals-uniform-buffer"),
            size: Globals::SIZE,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let globals_bind_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("globals-bind-group"),
            layout: &pipelines.globals_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: globals_buffer.as_entire_binding(),
            }],
        });


        let (width, height) = gpu.size();
        let depth_view = create_depth_view(&gpu.device, width, height);
        let hiz = settings.hiz.then(|| hiz::HiZ::new(&gpu.device, &depth_view, (width, height)));
        let shadow_view = gpu
            .device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("sun-shadow-map"),
                size: wgpu::Extent3d {
                    width: shadow::SIZE,
                    height: shadow::SIZE,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: DEPTH_FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            })
            .create_view(&wgpu::TextureViewDescriptor::default());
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
                    resource: wgpu::BindingResource::TextureView(&shadow_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&shadow_sampler),
                },
            ],
        });
        let hud = Hud::new(&gpu.device, &gpu.queue, gpu.config.format);

        Self {
            settings: RenderSettings::from(settings),
            day_cycle_start: (!options.preview).then(Instant::now),
            snapshot_time: None,
            pipelines,
            greedy: options.greedy,
            preview: options.preview,
            layout: if options.preview {
                LodLayout::new(8, 128)
            } else {
                LodLayout::new(settings.detail, settings.distance)
            },
            clusters: HashMap::new(),
            partial: HashMap::new(),
            stale_clusters: Vec::with_capacity(64),
            mesh_build_ms: 0.0,
            upload_ms: 0.0,
            frozen_captures: 0,
            retired: HashMap::new(),
            globals_buffer,
            globals_bind_group,
            atlas_bind_group,
            depth_view,
            shadow_view,
            shadow_bind_group,
            shadow_matrix: None,
            shadows_enabled: settings.shadows,
            timers: timing::Timers::new(&gpu.device, &gpu.queue, gpu.timestamps),
            hiz,
            hud,
            stats: RenderStats::default(),
        }
    }

    pub fn resize(&mut self, gpu: &GpuContext) {
        let (width, height) = gpu.size();
        self.depth_view = create_depth_view(&gpu.device, width, height);
        if self.hiz.is_some() {
            self.hiz = Some(hiz::HiZ::new(&gpu.device, &self.depth_view, (width, height)));
        }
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
            let layout = LodLayout::new(settings.detail, settings.distance);
            if layout != self.layout {
                self.layout = layout;
                // Hi-Z 用远裁剪面把深度还原成距离；视距变了，旧快照的容差不再成立。
                if self.hiz.is_some() {
                    self.hiz = Some(hiz::HiZ::new(&gpu.device, &self.depth_view, gpu.size()));
                }
            }
        }
        self.settings = RenderSettings::from(settings);
    }

    /// 当前生效的 LOD 分层（调试面板与相机远裁剪面共用）。
    pub fn layout(&self) -> &LodLayout {
        &self.layout
    }

    /// 进入 F4 冻结视角：允许补采一次 Hi-Z，把当前可见集合定下来。
    pub fn begin_frozen(&mut self) {
        self.frozen_captures = 3;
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
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: DEPTH_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
    texture.create_view(&wgpu::TextureViewDescriptor::default())
}
