//! GPU 上下文层 —— 所有 wgpu 生命周期对象集中在这里，别处不直接 new。
//!
//! ```text
//! Instance  → 选后端（Vulkan / DX12 / Metal / GL）
//!    ↓
//! Surface   → 承接窗口画面（离屏渲染时没有）
//!    ↓
//! Adapter   → 物理 GPU + 能力查询（limits / features / format）
//!    ↓
//! Device    → 逻辑设备：创建 buffer / texture / pipeline（异步构造）
//! Queue     → 命令队列：提交 command buffer、写 buffer
//! ```
//!
//! 两种构造：
//! - [`GpuContext::new`]：普通游戏窗口，带 surface；
//! - [`GpuContext::headless`]：无窗口离屏渲染，只用 device/queue 和一个渲染格式，
//!   供 `minecraft capture` 输出 PNG。

use std::sync::Arc;

use winit::window::Window;

pub mod buffer;

pub struct GpuContext {
    /// 实际渲染适配器，供日志和 F3 面板显示。
    pub adapter_info: wgpu::AdapterInfo,
    /// 窗口画面。离屏渲染时为 `None`。
    pub surface: Option<wgpu::Surface<'static>>,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    /// 渲染目标配置：format / size / present_mode / alpha_mode …
    /// 离屏渲染时 present_mode 等字段只是占位，不驱动交换链。
    pub config: wgpu::SurfaceConfiguration,
    /// 每帧清屏颜色。
    pub clear_color: wgpu::Color,
    /// 设备是否支持线框渲染（`PolygonMode::Line`）
    pub supports_wireframe: bool,
    /// 是否启用通过时间戳测量各 pass 的 GPU 耗时
    pub timestamps: bool,
}

impl GpuContext {
    pub fn new(window: Arc<Window>, vsync: bool) -> Self {
        // wgpu 的初始化接口全是 async；桌面端没有运行时，用 pollster 直接阻塞跑完。
        pollster::block_on(Self::new_async(window, vsync))
    }

    async fn new_async(window: Arc<Window>, vsync: bool) -> Self {
        // ---- 1. Instance：进入后端 ----
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::all(),
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });

        // ---- 2. Surface：把窗口变成可提交画面的目标 ----
        // 传 Arc<Window> 而不是 &Window，因为 surface 活得比这次调用更久（'static）。
        let surface = instance
            .create_surface(window.clone())
            .expect("创建 surface 失败（窗口句柄无效？）");

        // ---- 3. Adapter：挑一块物理 GPU ----
        // compatible_surface 告诉 wgpu「这块卡必须能直接往这个窗口上呈现」。
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                force_fallback_adapter: false,
                compatible_surface: Some(&surface),
                ..Default::default()
            })
            .await
            .expect("没有找到可用的 GPU 适配器");
        log_adapter(&adapter);

        // ---- 4. Device + Queue ----
        let (device, queue, supports_wireframe, timestamps) = device_from_adapter(&adapter).await;

        // ---- 5. Surface 配置（交换链参数）----
        // get_default_config 会选第一个受支持的 format / present_mode，省得手填。
        let size = window.inner_size();
        let mut config = surface
            .get_default_config(&adapter, size.width.max(1), size.height.max(1))
            .expect("surface 不支持任何 texture format");

        // 垂直同步：把提交节奏锁到显示器刷新率（不撕裂，但会限帧）。
        // 想测性能上限时：设环境变量 `MC_NO_VSYNC=1`，或运行时按 V 键切换。
        config.present_mode = if !vsync {
            wgpu::PresentMode::AutoNoVsync
        } else {
            wgpu::PresentMode::AutoVsync
        };

        surface.configure(&device, &config);

        log::info!(
            "surface: {:?} {}x{}  present={:?}  alpha={:?}",
            config.format,
            config.width,
            config.height,
            config.present_mode,
            config.alpha_mode
        );

        Self {
            adapter_info: adapter.get_info(),
            surface: Some(surface),
            device,
            queue,
            config,
            clear_color: linear_sky(),
            supports_wireframe,
            timestamps,
        }
    }

    /// 无窗口离屏渲染。目标格式选 `Rgba8UnormSrgb`，读回后可以直接写成 PNG。
    pub fn headless(width: u32, height: u32) -> Self {
        pollster::block_on(async {
            let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
                backends: wgpu::Backends::all(),
                ..wgpu::InstanceDescriptor::new_without_display_handle()
            });
            let adapter = instance
                .request_adapter(&wgpu::RequestAdapterOptions {
                    power_preference: wgpu::PowerPreference::HighPerformance,
                    force_fallback_adapter: false,
                    compatible_surface: None,
                    ..Default::default()
                })
                .await
                .expect("没有找到可用的 GPU 适配器");
            log_adapter(&adapter);
            let (device, queue, supports_wireframe, timestamps) = device_from_adapter(&adapter).await;
            let config = wgpu::SurfaceConfiguration {
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                format: wgpu::TextureFormat::Rgba8UnormSrgb,
                color_space: wgpu::SurfaceColorSpace::Auto,
                width: width.max(1),
                height: height.max(1),
                present_mode: wgpu::PresentMode::Fifo,
                alpha_mode: wgpu::CompositeAlphaMode::Auto,
                view_formats: Vec::new(),
                desired_maximum_frame_latency: 2,
            };
            log::info!("离屏渲染: {:?} {}x{}", config.format, config.width, config.height);
            Self {
                adapter_info: adapter.get_info(),
                surface: None,
                device,
                queue,
                config,
                clear_color: linear_sky(),
                supports_wireframe,
                timestamps,
            }
        })
    }

    /// 窗口尺寸变化时重建交换链。离屏渲染只更新记录下来的尺寸。
    pub fn resize(&mut self, width: u32, height: u32) {
        // 最小化时 width/height 会是 0，wgpu 不允许 0 尺寸的 surface。
        if width == 0 || height == 0 {
            return;
        }
        self.config.width = width;
        self.config.height = height;
        if let Some(surface) = &self.surface {
            surface.configure(&self.device, &self.config);
        }
        log::debug!("resize -> {width}x{height}");
    }

    /// 用当前 config 重新配置交换链（遇到 Outdated 时调用）。
    pub fn reconfigure(&mut self) {
        if let Some(surface) = &self.surface {
            surface.configure(&self.device, &self.config);
        }
    }

    /// 切换垂直同步（测性能上限时关掉）。
    pub fn toggle_vsync(&mut self) {
        self.config.present_mode = match self.config.present_mode {
            wgpu::PresentMode::AutoVsync => wgpu::PresentMode::AutoNoVsync,
            _ => wgpu::PresentMode::AutoVsync,
        };
        if let Some(surface) = &self.surface {
            surface.configure(&self.device, &self.config);
        }
    }

    pub fn vsync_enabled(&self) -> bool {
        matches!(self.config.present_mode, wgpu::PresentMode::AutoVsync)
    }

    pub fn size(&self) -> (u32, u32) {
        (self.config.width, self.config.height)
    }

    pub fn aspect_ratio(&self) -> f32 {
        self.config.width as f32 / self.config.height.max(1) as f32
    }
}

fn log_adapter(adapter: &wgpu::Adapter) {
    let adapter_info = adapter.get_info();
    log::info!(
        "GPU: {} ({:?})  backend={:?}  driver={} {}",
        adapter_info.name,
        adapter_info.device_type,
        adapter_info.backend,
        adapter_info.driver,
        adapter_info.driver_info
    );
}

async fn device_from_adapter(
    adapter: &wgpu::Adapter,
) -> (wgpu::Device, wgpu::Queue, bool, bool) {
    // 线框调试需要这个特性；不是所有后端都支持（WebGL 就没有），先探测再请求。
    let supports_wireframe = adapter
        .features()
        .contains(wgpu::Features::POLYGON_MODE_LINE);
    // 逐 pass 的 GPU 计时需要时间戳查询；缺任一项就退化为不采集。
    let timestamps = adapter
        .features()
        .contains(wgpu::Features::TIMESTAMP_QUERY | wgpu::Features::TIMESTAMP_QUERY_INSIDE_PASSES);
    let mut required_features = wgpu::Features::empty();
    if supports_wireframe {
        required_features |= wgpu::Features::POLYGON_MODE_LINE;
    }
    if timestamps {
        required_features |=
            wgpu::Features::TIMESTAMP_QUERY | wgpu::Features::TIMESTAMP_QUERY_INSIDE_PASSES;
    }
    let (device, queue) = adapter
        .request_device(&wgpu::DeviceDescriptor {
            label: Some("main-device"),
            required_features,
            ..Default::default()
        })
        .await
        .expect("创建 wgpu::Device 失败");
    (device, queue, supports_wireframe, timestamps)
}

/// 注意：wgpu 的 clear_color 是**线性空间**的值。
/// 若 format 是 sRGB（常见），GPU 写入时会自动做 linear → sRGB 编码，
/// 所以想得到「看起来是天空蓝」的颜色，这里要填它对应的线性值。
fn linear_sky() -> wgpu::Color {
    wgpu::Color {
        r: 0.24,
        g: 0.62,
        b: 0.83,
        a: 1.0,
    }
}