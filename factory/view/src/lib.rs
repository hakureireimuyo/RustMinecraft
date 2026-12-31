//! Shared window and RGBA presenter. Each workstation owns its input and clock.

pub mod canvas;
mod capture;
pub mod raster;

pub use capture::{FrameOpts, capture, save_pixels};
pub use winit::event::MouseButton;
pub use winit::keyboard::KeyCode;

use std::sync::Arc;
use std::time::Instant;

use pollster::block_on;
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{ModifiersState, PhysicalKey};
use winit::window::{Window, WindowId};

pub enum Input {
    Key(KeyCode, bool),
    Cursor {
        width: u32,
        height: u32,
        x: f32,
        y: f32,
        /// Pixel movement while the panel's drag button is held.
        drag: Option<(f32, f32)>,
    },
    Scroll(f32),
}

pub trait Panel {
    const TITLE: &'static str;
    const DRAG_BUTTON: MouseButton = MouseButton::Left;
    fn draw(&self, width: u32, height: u32) -> Vec<u8>;
    fn input(&mut self, event: Input) -> Result<bool, String>;
    /// Delivered on press at the latest cursor position, excluding camera drags.
    fn press(&mut self, _button: MouseButton) -> bool {
        false
    }
    fn clear_cursor(&mut self) -> bool {
        false
    }
    /// True requests a redraw and another tick; paused panels sleep until input.
    fn tick(&mut self, dt: f32) -> bool;
}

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

pub fn run_window(panel: impl Panel, width: u32, height: u32) -> Result<(), String> {
    let event_loop = EventLoop::new().map_err(|e| format!("创建窗口事件循环失败: {e}"))?;
    let mut app = PanelApp {
        panel,
        init_size: (width, height),
        modifiers: ModifiersState::default(),
        dragging: false,
        cursor: None,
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
    fn new(
        event_loop: &ActiveEventLoop,
        title: &str,
        width: u32,
        height: u32,
    ) -> Result<Self, String> {
        let attrs = Window::default_attributes()
            .with_title(title)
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
            label: Some("view-device"),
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
            label: Some("view-blit"),
            source: wgpu::ShaderSource::Wgsl(BLIT_SHADER.into()),
        });
        let bind_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("view-bind-layout"),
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
            label: Some("view-pipe-layout"),
            bind_group_layouts: &[Some(&bind_layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("view-pipeline"),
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
            label: Some("view-canvas"),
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
            label: Some("view-bg"),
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
                label: Some("view-present"),
            });
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("view-pass"),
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

struct PanelApp<P> {
    panel: P,
    init_size: (u32, u32),
    modifiers: ModifiersState,
    dragging: bool,
    cursor: Option<(f32, f32)>,
    dirty: bool,
    last_tick: Instant,
    gpu: Option<GpuPresenter>,
    failure: Option<String>,
}

impl<P: Panel> PanelApp<P> {
    fn clear_cursor(&mut self) {
        self.dragging = false;
        self.cursor = None;
        self.dirty |= self.panel.clear_cursor();
    }

    fn handle(&mut self, input: Input, event_loop: &ActiveEventLoop) {
        match self.panel.input(input) {
            Ok(changed) => self.dirty |= changed,
            Err(err) => {
                self.failure = Some(err);
                event_loop.exit();
            }
        }
    }
}

impl<P: Panel> ApplicationHandler for PanelApp<P> {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.gpu.is_none() {
            match GpuPresenter::new(event_loop, P::TITLE, self.init_size.0, self.init_size.1) {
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
                self.clear_cursor();
                if let Some(gpu) = &mut self.gpu {
                    gpu.resize(size.width, size.height);
                    self.dirty = true;
                }
            }
            WindowEvent::MouseInput { button, state, .. } => {
                if button == P::DRAG_BUTTON {
                    self.dragging = state == ElementState::Pressed;
                } else if state == ElementState::Pressed && !self.dragging && self.cursor.is_some()
                {
                    self.dirty |= self.panel.press(button);
                }
            }
            WindowEvent::Focused(false) | WindowEvent::CursorLeft { .. } => {
                self.clear_cursor();
            }
            WindowEvent::CursorMoved { position, .. } => {
                let (x, y) = (position.x as f32, position.y as f32);
                let drag = self
                    .cursor
                    .replace((x, y))
                    .filter(|_| self.dragging)
                    .map(|(px, py)| (x - px, y - py));
                if let Some(gpu) = &self.gpu {
                    self.handle(
                        Input::Cursor {
                            width: gpu.config.width,
                            height: gpu.config.height,
                            x,
                            y,
                            drag,
                        },
                        event_loop,
                    );
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let scroll = match delta {
                    MouseScrollDelta::LineDelta(_, y) => y,
                    MouseScrollDelta::PixelDelta(p) => p.y as f32 / 40.0,
                };
                if scroll.abs() > 0.01 {
                    self.handle(Input::Scroll(scroll), event_loop);
                }
            }
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                if let PhysicalKey::Code(code) = event.physical_key {
                    if code == KeyCode::Escape {
                        event_loop.exit();
                    } else {
                        self.handle(Input::Key(code, self.modifiers.shift_key()), event_loop);
                    }
                }
            }
            WindowEvent::RedrawRequested => {
                if let Some(gpu) = &mut self.gpu {
                    let pixels = self.panel.draw(gpu.config.width, gpu.config.height);
                    gpu.upload_and_present(&pixels);
                }
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let now = Instant::now();
        // Time spent waiting for input is not part of playback.
        let dt = if event_loop.control_flow() == ControlFlow::Wait {
            0.0
        } else {
            now.duration_since(self.last_tick).as_secs_f32()
        };
        self.last_tick = now;
        if self.panel.tick(dt) {
            self.dirty = true;
            event_loop.set_control_flow(ControlFlow::Poll);
        } else {
            event_loop.set_control_flow(ControlFlow::Wait);
        }
        if self.dirty
            && let Some(gpu) = &self.gpu
        {
            self.dirty = false;
            gpu.window.request_redraw();
        }
    }
}
