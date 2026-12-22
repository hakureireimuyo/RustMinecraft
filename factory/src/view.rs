//! 交互式统一母机窗口：支持多工位热切换、限定空间平移缩放、动态时间推演、实时调参、`Δ` 差值对照与 `F5` 定型落盘。

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use mc_nature::{AirMode, DAY_CYCLE_SECONDS};
use pollster::block_on;
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{KeyCode, ModifiersState, PhysicalKey};
use winit::window::{Window, WindowId};

use crate::canvas::{render_dashboard, screen_to_map_norm};
use crate::workstation::Workbench;

const BLIT_SHADER: &str = r#"
struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) vid: u32) -> VsOut {
    var out: VsOut;
    let x = f32((vid << 1u) & 2u);
    let y = f32(vid & 2u);
    out.pos = vec4<f32>(x * 2.0 - 1.0, 1.0 - y * 2.0, 0.0, 1.0);
    out.uv = vec2<f32>(x, y);
    return out;
}

@group(0) @binding(0) var frame_tex: texture_2d<f32>;
@group(0) @binding(1) var frame_smp: sampler;

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    return textureSample(frame_tex, frame_smp, in.uv);
}
"#;

pub fn run_window(
    bench: Workbench,
    parts_dir: PathBuf,
    width: u32,
    height: u32,
) -> Result<(), String> {
    let event_loop = EventLoop::new().map_err(|e| format!("创建窗口事件循环失败: {e}"))?;
    event_loop.set_control_flow(ControlFlow::Poll);
    let mut app = FactoryApp {
        bench,
        parts_dir,
        init_size: (width, height),
        modifiers: ModifiersState::default(),
        dirty: true,
        last_tick: Instant::now(),
        gpu: None,
        failure: None,
    };
    event_loop
        .run_app(&mut app)
        .map_err(|e| format!("窗口运行异常: {e}"))?;
    if let Some(err) = app.failure {
        Err(err)
    } else {
        Ok(())
    }
}

struct GpuPresenter {
    window: Arc<Window>,
    surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    pipeline: wgpu::RenderPipeline,
    bind_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    tex: wgpu::Texture,
    bind_group: wgpu::BindGroup,
}

impl GpuPresenter {
    fn new(event_loop: &ActiveEventLoop, width: u32, height: u32) -> Result<Self, String> {
        let attrs = Window::default_attributes()
            .with_title("mc-factory | Tab Station | [/] Channel | Arrows Tune | D Diff | Space Play | F5 Stamp")
            .with_inner_size(LogicalSize::new(f64::from(width), f64::from(height)));
        let window = Arc::new(
            event_loop
                .create_window(attrs)
                .map_err(|e| format!("创建工厂窗口失败: {e}"))?,
        );
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::all(),
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let surface = instance
            .create_surface(window.clone())
            .map_err(|e| format!("创建 surface 失败: {e}"))?;
        let adapter = block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: Some(&surface),
            ..Default::default()
        }))
        .map_err(|e| format!("请求 GPU 适配器失败: {e}"))?;
        let (device, queue) = block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("mc-factory-device"),
            ..Default::default()
        }))
        .map_err(|e| format!("创建 wgpu 设备失败: {e}"))?;

        let size = window.inner_size();
        let w = size.width.max(640);
        let h = size.height.max(420);
        let caps = surface.get_capabilities(&adapter);
        let format = caps
            .formats
            .iter()
            .copied()
            .find(wgpu::TextureFormat::is_srgb)
            .unwrap_or(caps.formats[0]);
        let mut config = surface
            .get_default_config(&adapter, w, h)
            .ok_or_else(|| "surface 不支持默认纹理配置".to_string())?;
        config.format = format;
        config.present_mode = wgpu::PresentMode::AutoVsync;
        surface.configure(&device, &config);

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("mc-factory-blit"),
            source: wgpu::ShaderSource::Wgsl(BLIT_SHADER.into()),
        });
        let bind_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("mc-factory-bind-layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let pipe_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("mc-factory-pipe-layout"),
            bind_group_layouts: &[Some(&bind_layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("mc-factory-pipeline"),
            layout: Some(&pipe_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let (tex, bind_group) = Self::alloc_texture(&device, &bind_layout, &sampler, w, h);

        Ok(Self {
            window,
            surface,
            device,
            queue,
            config,
            pipeline,
            bind_layout,
            sampler,
            tex,
            bind_group,
        })
    }

    fn alloc_texture(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        sampler: &wgpu::Sampler,
        w: u32,
        h: u32,
    ) -> (wgpu::Texture, wgpu::BindGroup) {
        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("mc-factory-canvas"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
        let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("mc-factory-bg"),
            layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(sampler),
                },
            ],
        });
        (tex, bg)
    }

    fn resize(&mut self, w: u32, h: u32) {
        let w = w.max(640);
        let h = h.max(420);
        self.config.width = w;
        self.config.height = h;
        self.surface.configure(&self.device, &self.config);
        let (tex, bg) = Self::alloc_texture(&self.device, &self.bind_layout, &self.sampler, w, h);
        self.tex = tex;
        self.bind_group = bg;
    }

    fn upload_and_present(&mut self, pixels: &[u8]) {
        let w = self.config.width;
        let h = self.config.height;
        self.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &self.tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            pixels,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(w * 4),
                rows_per_image: Some(h),
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );
        let frame = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(frame)
            | wgpu::CurrentSurfaceTexture::Suboptimal(frame) => frame,
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                self.surface.configure(&self.device, &self.config);
                return;
            }
            wgpu::CurrentSurfaceTexture::Timeout
            | wgpu::CurrentSurfaceTexture::Occluded
            | wgpu::CurrentSurfaceTexture::Validation => {
                return;
            }
        };
        let view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("mc-factory-present"),
            });
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("mc-factory-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &self.bind_group, &[]);
            pass.draw(0..3, 0..1);
        }
        self.queue.submit(std::iter::once(encoder.finish()));
        self.queue.present(frame);
    }
}

struct FactoryApp {
    bench: Workbench,
    parts_dir: PathBuf,
    init_size: (u32, u32),
    modifiers: ModifiersState,
    dirty: bool,
    last_tick: Instant,
    gpu: Option<GpuPresenter>,
    failure: Option<String>,
}

impl FactoryApp {
    fn handle_key(&mut self, code: KeyCode, event_loop: &ActiveEventLoop) {
        let fine = if self.modifiers.shift_key() { 0.2 } else { 1.0 };
        let pan = self.bench.domain.half_extent * 0.20;
        match code {
            KeyCode::Escape => event_loop.exit(),
            KeyCode::Tab => {
                let next = self.bench.station.next();
                self.bench.set_station(next);
                self.dirty = true;
            }
            KeyCode::BracketLeft => {
                let len = self.bench.channels().len();
                self.bench.channel_index = (self.bench.channel_index + len - 1) % len;
                self.dirty = true;
            }
            KeyCode::BracketRight => {
                let len = self.bench.channels().len();
                self.bench.channel_index = (self.bench.channel_index + 1) % len;
                self.dirty = true;
            }
            KeyCode::KeyW => {
                self.bench.domain.center_z -= pan;
                self.dirty = true;
            }
            KeyCode::KeyS => {
                self.bench.domain.center_z += pan;
                self.dirty = true;
            }
            KeyCode::KeyA => {
                self.bench.domain.center_x -= pan;
                self.dirty = true;
            }
            KeyCode::KeyD if self.modifiers.shift_key() => {
                self.bench.domain.center_x += pan;
                self.dirty = true;
            }
            KeyCode::KeyD => {
                self.bench.diff_mode = !self.bench.diff_mode;
                self.bench.status_line = if self.bench.diff_mode {
                    "DELTA MODE ON: SHOWING ACTIVE - BASELINE".into()
                } else {
                    "DELTA MODE OFF: SHOWING ABSOLUTE FIELD".into()
                };
                self.dirty = true;
            }
            KeyCode::KeyL => {
                self.bench.domain.center_x += pan;
                self.dirty = true;
            }
            KeyCode::Minus => {
                self.bench.domain.half_extent = (self.bench.domain.half_extent * 1.4).min(65_536.0);
                self.dirty = true;
            }
            KeyCode::Equal => {
                self.bench.domain.half_extent = (self.bench.domain.half_extent / 1.4).max(512.0);
                self.dirty = true;
            }
            KeyCode::ArrowUp => {
                let len = self.bench.station_knobs().len().max(1);
                self.bench.knob_index = (self.bench.knob_index + len - 1) % len;
                self.dirty = true;
            }
            KeyCode::ArrowDown => {
                let len = self.bench.station_knobs().len().max(1);
                self.bench.knob_index = (self.bench.knob_index + 1) % len;
                self.dirty = true;
            }
            KeyCode::ArrowLeft | KeyCode::ArrowRight => {
                let dir = if code == KeyCode::ArrowRight {
                    1.0
                } else {
                    -1.0
                };
                let knobs = self.bench.station_knobs();
                if !knobs.is_empty() {
                    let knob = knobs[self.bench.knob_index % knobs.len()];
                    let cur = (knob.get)(&self.bench);
                    (knob.set)(&mut self.bench, cur + dir * knob.step * fine);
                    self.dirty = true;
                }
            }
            KeyCode::Space => {
                self.bench.playing = !self.bench.playing;
                self.last_tick = Instant::now();
                self.dirty = true;
            }
            KeyCode::Comma => {
                let delta = if self.modifiers.shift_key() {
                    DAY_CYCLE_SECONDS
                } else {
                    3600.0
                };
                self.bench.elapsed_seconds = (self.bench.elapsed_seconds - delta).max(0.0);
                self.dirty = true;
            }
            KeyCode::Period => {
                let delta = if self.modifiers.shift_key() {
                    DAY_CYCLE_SECONDS
                } else {
                    3600.0
                };
                self.bench.elapsed_seconds += delta;
                self.dirty = true;
            }
            KeyCode::KeyM => {
                let all = AirMode::ALL;
                let pos = all
                    .iter()
                    .position(|&m| m == self.bench.air_mode)
                    .unwrap_or(0);
                self.bench.air_mode = all[(pos + 1) % all.len()];
                self.dirty = true;
            }
            KeyCode::KeyR => {
                self.bench.reset_active();
                self.dirty = true;
            }
            KeyCode::F5 => {
                if let Err(err) = self.bench.stamp_current(&self.parts_dir) {
                    self.bench.status_line = format!("STAMP REJECTED: {err}");
                }
                self.dirty = true;
            }
            _ => {}
        }
    }
}

impl ApplicationHandler for FactoryApp {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.gpu.is_none() {
            match GpuPresenter::new(event_loop, self.init_size.0, self.init_size.1) {
                Ok(gpu) => {
                    self.gpu = Some(gpu);
                    self.dirty = true;
                }
                Err(err) => {
                    self.failure = Some(err);
                    event_loop.exit();
                }
            }
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::ModifiersChanged(m) => self.modifiers = m.state(),
            WindowEvent::Resized(size) => {
                if let Some(gpu) = &mut self.gpu {
                    gpu.resize(size.width, size.height);
                    self.dirty = true;
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                if let Some(gpu) = &self.gpu
                    && let Some(norm) = screen_to_map_norm(
                        gpu.config.width,
                        gpu.config.height,
                        position.x as f32,
                        position.y as f32,
                    )
                {
                    self.bench.cursor_norm = norm;
                    self.dirty = true;
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let scroll = match delta {
                    MouseScrollDelta::LineDelta(_, y) => y,
                    MouseScrollDelta::PixelDelta(p) => p.y as f32 / 40.0,
                };
                if scroll.abs() > 0.01 {
                    let factor = if scroll > 0.0 { 1.0 / 1.25 } else { 1.25 };
                    self.bench.domain.half_extent =
                        (self.bench.domain.half_extent * factor).clamp(512.0, 65_536.0);
                    self.dirty = true;
                }
            }
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                if let PhysicalKey::Code(code) = event.physical_key {
                    self.handle_key(code, event_loop);
                }
            }
            WindowEvent::RedrawRequested => {
                if let Some(gpu) = &mut self.gpu {
                    let pixels = render_dashboard(&self.bench, gpu.config.width, gpu.config.height);
                    gpu.upload_and_present(&pixels);
                }
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, _event_loop: &ActiveEventLoop) {
        let now = Instant::now();
        let dt = now.duration_since(self.last_tick).as_secs_f32();
        self.last_tick = now;
        if self.bench.playing {
            self.bench.elapsed_seconds += dt * self.bench.time_speed;
            self.dirty = true;
        }
        if self.dirty
            && let Some(gpu) = &self.gpu
        {
            self.dirty = false;
            gpu.window.request_redraw();
        }
    }
}
