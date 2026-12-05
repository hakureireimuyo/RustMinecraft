//! 应用外壳：winit 的 `ApplicationHandler`。
//!
//! 职责：把「平台窗口事件」翻译成「游戏/渲染动作」，并驱动每一帧。
//!
//! 三个回调就够了（winit 0.30 的风格）：
//! - `resumed`       : 应用真正可以创建窗口的时机（移动端/Web 上窗口可能被系统回收）
//! - `window_event`  : 键盘、鼠标、尺寸变化、请求重绘……
//! - `about_to_wait` : 事件处理完、即将进入空闲 → 在这里主动请求下一帧，形成渲染循环
//!
//! ⚠️ 「每帧」在 winit 里不是自动的：没有 `request_redraw()` 就没有 `RedrawRequested`。
//! 配合 `PresentMode::AutoVsync`，present 会阻塞到显示器刷新 → 天然锁在刷新率上。

use std::sync::Arc;
use std::time::Instant;

use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::WindowEvent;
use winit::event_loop::ActiveEventLoop;
use winit::window::{Window, WindowId};

use crate::camera::Camera;
use crate::gpu::GpuContext;
use crate::render::Renderer;

pub struct App {
    window: Option<Arc<Window>>,
    gpu: Option<GpuContext>,
    renderer: Option<Renderer>,
    camera: Camera,
    /// 启动时刻，用于算 `time`（第 4 步驱动立方体旋转）
    start: Instant,
}

impl App {
    pub fn new() -> Self {
        Self {
            window: None,
            gpu: None,
            renderer: None,
            camera: Camera::default(),
            start: Instant::now(),
        }
    }
}

impl Default for App {
    fn default() -> Self {
        Self::new()
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        // 窗口属性：标题 + 逻辑尺寸（逻辑尺寸会自动乘以系统缩放比例）。
        let attributes = Window::default_attributes()
            .with_title("Minecraft (Rust)")
            .with_inner_size(LogicalSize::new(1280.0, 720.0));

        let window = Arc::new(
            event_loop
                .create_window(attributes)
                .expect("创建窗口失败"),
        );

        let gpu = GpuContext::new(window.clone());
        let renderer = Renderer::new(&gpu);

        self.window = Some(window);
        self.gpu = Some(gpu);
        self.renderer = Some(renderer);
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => {
                log::info!("window closed, exit");
                event_loop.exit();
            }

            WindowEvent::Resized(size) => {
                if let Some(gpu) = &mut self.gpu {
                    gpu.resize(size.width, size.height);
                    // 交换链重建后，深度纹理也必须是同样的像素尺寸
                    if let Some(renderer) = &mut self.renderer {
                        renderer.resize(gpu);
                    }
                }
                // 有些平台在 resize 后不会自动补一次重绘，主动要一帧保证画面正确。
                if let Some(window) = &self.window {
                    window.request_redraw();
                }
            }

            WindowEvent::RedrawRequested => {
                let time = self.start.elapsed().as_secs_f32();
                let camera = &self.camera;
                if let (Some(gpu), Some(renderer)) = (&mut self.gpu, &mut self.renderer) {
                    renderer.render(gpu, camera, time);
                }
            }

            _ => {}
        }
    }

    fn about_to_wait(&mut self, _event_loop: &ActiveEventLoop) {
        if let Some(window) = &self.window {
            window.request_redraw();
        }
    }
}
