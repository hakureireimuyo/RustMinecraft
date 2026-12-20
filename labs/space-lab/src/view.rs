use std::sync::Arc;
use std::time::Instant;

use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalPosition};
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::window::{Window, WindowId};

use crate::camera::OrbitCamera;
use crate::cli::Invocation;
use crate::gpu::{self, Gpu};
use crate::space::{Space, SpaceFrame};

pub fn view(invocation: &Invocation) -> Result<(), String> {
    let event_loop = EventLoop::new().map_err(|err| format!("创建窗口事件循环失败: {err}"))?;
    event_loop.set_control_flow(ControlFlow::Poll);
    let mut app = ViewApp::new(invocation.clone());
    event_loop
        .run_app(&mut app)
        .map_err(|err| format!("窗口事件循环异常退出: {err}"))?;
    if let Some(error) = app.failure {
        Err(error)
    } else {
        Ok(())
    }
}

struct ViewApp {
    invocation: Invocation,
    state: Option<RunningView>,
    failure: Option<String>,
}

impl ViewApp {
    fn new(invocation: Invocation) -> Self {
        Self {
            invocation,
            state: None,
            failure: None,
        }
    }

    fn resume(&mut self, event_loop: &ActiveEventLoop) -> Result<(), String> {
        if self.state.is_some() {
            return Ok(());
        }
        let common = &self.invocation.common;
        let kind = self.invocation.kind();
        let attributes = Window::default_attributes()
            .with_title(format!(
                "space-lab | {} | drag orbit | wheel zoom | R reset | Esc quit",
                kind.name()
            ))
            .with_inner_size(LogicalSize::new(
                f64::from(common.width),
                f64::from(common.height),
            ));
        let window = Arc::new(
            event_loop
                .create_window(attributes)
                .map_err(|err| format!("创建预览窗口失败: {err}"))?,
        );
        let instance = gpu::instance();
        let surface = instance
            .create_surface(window.clone())
            .map_err(|err| format!("创建窗口 surface 失败: {err}"))?;
        let adapter = gpu::request_adapter(&instance, Some(&surface))?;
        let gpu = Gpu::from_adapter(&adapter)?;
        let size = window.inner_size();
        let width = size.width.max(1);
        let height = size.height.max(1);
        let capabilities = surface.get_capabilities(&adapter);
        let format = capabilities
            .formats
            .iter()
            .copied()
            .find(|format| is_srgb(*format))
            .unwrap_or(capabilities.formats[0]);
        let mut config = surface
            .get_default_config(&adapter, width, height)
            .ok_or_else(|| "当前窗口 surface 不支持任何纹理格式".to_string())?;
        config.format = format;
        config.present_mode = wgpu::PresentMode::AutoVsync;
        surface.configure(&gpu.device, &config);
        let base_time = self.invocation.experiment.time_seconds();
        let time_rate = self.invocation.experiment.time_rate();
        let mut space = self
            .invocation
            .experiment
            .clone()
            .create(&gpu, format, common)?;
        space.resize(&gpu, config.width, config.height);
        log::info!("{}", space.summary());
        log::info!("view controls: drag=orbit wheel=zoom R=reset Esc=quit");
        let initial_camera = space.camera();
        self.state = Some(RunningView {
            window,
            surface,
            config,
            gpu,
            time_rate,
            space,
            initial_camera,
            base_time,
            started: Instant::now(),
            dragging: false,
            cursor: None,
        });
        Ok(())
    }
}

impl ApplicationHandler for ViewApp {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if let Err(error) = self.resume(event_loop) {
            self.failure = Some(error);
            event_loop.exit();
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        if matches!(event, WindowEvent::CloseRequested) {
            event_loop.exit();
            return;
        }
        let Some(state) = self.state.as_mut() else {
            return;
        };
        match event {
            WindowEvent::Resized(size) => {
                if size.width == 0 || size.height == 0 {
                    return;
                }
                state.config.width = size.width;
                state.config.height = size.height;
                state.surface.configure(&state.gpu.device, &state.config);
                state.space.resize(&state.gpu, size.width, size.height);
                state.window.request_redraw();
            }
            WindowEvent::KeyboardInput { event, .. }
                if event.state.is_pressed() && !event.repeat =>
            {
                if let PhysicalKey::Code(code) = event.physical_key {
                    match code {
                        KeyCode::Escape => event_loop.exit(),
                        KeyCode::KeyR => *state.space.camera_mut() = state.initial_camera,
                        _ => {}
                    }
                }
            }
            WindowEvent::MouseInput {
                state: button_state,
                button: MouseButton::Left,
                ..
            } => state.dragging = button_state == ElementState::Pressed,
            WindowEvent::Focused(false) => state.dragging = false,
            WindowEvent::CursorMoved { position, .. } => {
                if let Some(previous) = state.cursor
                    && state.dragging
                {
                    let delta_x = position.x - previous.x;
                    let delta_y = position.y - previous.y;
                    state.space.camera_mut().orbit(delta_x, delta_y);
                }
                state.cursor = Some(position);
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let scroll = match delta {
                    MouseScrollDelta::LineDelta(_, y) => f64::from(y) * 120.0,
                    MouseScrollDelta::PixelDelta(position) => position.y,
                };
                state.space.camera_mut().zoom(scroll);
            }
            WindowEvent::RedrawRequested => {
                if let Err(error) = state.draw() {
                    self.failure = Some(error);
                    event_loop.exit();
                }
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, _event_loop: &ActiveEventLoop) {
        if let Some(state) = self.state.as_ref() {
            state.window.request_redraw();
        }
    }
}

struct RunningView {
    window: Arc<Window>,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    gpu: Gpu,
    time_rate: f32,
    space: Box<dyn Space>,
    initial_camera: OrbitCamera,
    base_time: f32,
    started: Instant,
    dragging: bool,
    cursor: Option<PhysicalPosition<f64>>,
}

impl RunningView {
    fn draw(&mut self) -> Result<(), String> {
        let frame = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(frame)
            | wgpu::CurrentSurfaceTexture::Suboptimal(frame) => frame,
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                self.surface.configure(&self.gpu.device, &self.config);
                return Ok(());
            }
            wgpu::CurrentSurfaceTexture::Timeout | wgpu::CurrentSurfaceTexture::Occluded => {
                return Ok(());
            }
            wgpu::CurrentSurfaceTexture::Validation => {
                return Err("交换链纹理验证失败".into());
            }
        };
        let target = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let elapsed_seconds = self.started.elapsed().as_secs_f32();
        let time_seconds = if self.time_rate == 0.0 {
            self.base_time
        } else {
            (self.base_time + elapsed_seconds * self.time_rate).rem_euclid(86_400.0)
        };
        let space_frame = SpaceFrame {
            viewport: [self.config.width, self.config.height],
            camera: self.space.camera(),
            time_seconds,
            elapsed_seconds,
        };
        self.space.update(&self.gpu, &space_frame);
        let mut encoder = self
            .gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("space-lab-view-encoder"),
            });
        self.space
            .render(&self.gpu, &mut encoder, &target, &space_frame)?;
        self.gpu.queue.submit(std::iter::once(encoder.finish()));
        self.gpu.queue.present(frame);
        Ok(())
    }
}

fn is_srgb(format: wgpu::TextureFormat) -> bool {
    matches!(
        format,
        wgpu::TextureFormat::Rgba8UnormSrgb | wgpu::TextureFormat::Bgra8UnormSrgb
    )
}
