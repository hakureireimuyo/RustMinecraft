use pollster::block_on;

pub const HEADLESS_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;

/// The only shared platform object. Spaces receive it to create and submit their own resources.
pub struct Gpu {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub adapter: wgpu::AdapterInfo,
}

pub fn instance() -> wgpu::Instance {
    wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: wgpu::Backends::all(),
        ..wgpu::InstanceDescriptor::new_without_display_handle()
    })
}

pub fn request_adapter(
    instance: &wgpu::Instance,
    surface: Option<&wgpu::Surface<'static>>,
) -> Result<wgpu::Adapter, String> {
    block_on(async {
        for fallback in [false, true] {
            if let Ok(adapter) = instance
                .request_adapter(&wgpu::RequestAdapterOptions {
                    power_preference: wgpu::PowerPreference::HighPerformance,
                    force_fallback_adapter: fallback,
                    compatible_surface: surface,
                    ..Default::default()
                })
                .await
            {
                return Ok(adapter);
            }
        }
        Err("没有找到可用的 GPU 适配器；请确认图形驱动支持 Vulkan、DX12 或 Metal".into())
    })
}

impl Gpu {
    pub fn headless() -> Result<Self, String> {
        let instance = instance();
        let adapter = request_adapter(&instance, None)?;
        Self::from_adapter(&adapter)
    }

    pub fn from_adapter(adapter: &wgpu::Adapter) -> Result<Self, String> {
        let (device, queue) = block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("space-lab-device"),
            ..Default::default()
        }))
        .map_err(|err| format!("创建 wgpu 设备失败: {err}"))?;
        let info = adapter.get_info();
        log::info!(
            "GPU: {} ({:?}) backend={:?} driver={} {}",
            info.name,
            info.device_type,
            info.backend,
            info.driver,
            info.driver_info
        );
        Ok(Self {
            device,
            queue,
            adapter: info,
        })
    }
}
