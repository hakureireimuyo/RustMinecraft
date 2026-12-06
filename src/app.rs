//! 应用外壳：winit 的 `ApplicationHandler`。
//!
//! 职责：把「平台窗口事件」翻译成「游戏/渲染动作」，并驱动每一帧。
//!
//! 每帧的顺序（这个顺序很重要）：
//!
//! ```text
//! 1. 算 dt          ← 上一帧到这一帧经过的秒数
//! 2. 读输入          ← 鼠标位移 → 相机朝向
//! 3. 更新逻辑        ← WASD → 相机位置（用 dt 积分）
//! 4. 渲染 + 呈现
//! 5. 清掉瞬时输入    ← mouse_delta 必须清零，否则会一直累积
//! ```
//!
//! 操作方式：
//! - 点击窗口 → 抓住鼠标（视角控制开启）
//! - WASD 前后左右，Space 上升，Shift 下降，Ctrl 加速
//! - Esc → 释放鼠标

use std::sync::Arc;
use std::time::Instant;

use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{DeviceEvent, DeviceId, ElementState, MouseButton, WindowEvent};
use winit::event_loop::ActiveEventLoop;
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::window::{CursorGrabMode, Window, WindowId};

use crate::camera::Camera;
use crate::gpu::GpuContext;
use crate::input::InputState;
use crate::render::Renderer;
use crate::world::World;
use crate::world::coords::ChunkPos;

/// 鼠标灵敏度：弧度 / 像素。0.0022 接近 MC 默认手感。
const MOUSE_SENSITIVITY: f32 = 0.0022;
/// 飞行速度：单位 / 秒
const FLY_SPEED: f32 = 8.0;
/// 世界种子：决定地形形状（同种子 = 同地形）
const WORLD_SEED: u32 = 20261205;
/// 可见半径（区块数）：6 → 13×13 = 169 个区块 ≈ 208×208 方块
const VIEW_RADIUS: i32 = 6;

pub struct App {
    window: Option<Arc<Window>>,
    gpu: Option<GpuContext>,
    renderer: Option<Renderer>,
    /// 世界数据（目前只用于生成和 mesher；第 9 步做碰撞时会真正被使用）
    world: World,
    camera: Camera,
    input: InputState,
    /// 光标是否被抓住（抓住时才处理鼠标位移）
    grabbed: bool,
    /// 上一帧时间，用来算 dt
    last_frame: Instant,
    /// 上一帧相机所在的区块，用来判断是否需要重新加载周围区块
    last_cam_chunk: Option<ChunkPos>,
}

impl App {
    pub fn new() -> Self {
        Self {
            window: None,
            gpu: None,
            renderer: None,
            world: World::new(0),
            camera: Camera::default(),
            input: InputState::default(),
            grabbed: false,
            last_frame: Instant::now(),
            last_cam_chunk: None,
        }
    }

    /// 抓住 / 释放光标。
    fn set_grab(&mut self, grab: bool) {
        let Some(window) = &self.window else {
            return;
        };

        if grab {
            // Windows 上 Locked 通常可用；失败就退到 Confined（光标被限制在窗口内）
            if window.set_cursor_grab(CursorGrabMode::Locked).is_err() {
                let _ = window.set_cursor_grab(CursorGrabMode::Confined);
            }
            window.set_cursor_visible(false);
        } else {
            let _ = window.set_cursor_grab(CursorGrabMode::None);
            window.set_cursor_visible(true);
        }

        self.grabbed = grab;
    }
}

impl Default for App {
    fn default() -> Self {
        Self::new()
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        // 先把 CPU 密集的素材处理做完（读图 + 缩放），再创建窗口。
        // 否则窗口先出现、主线程还在处理图片，用户会看到几秒白屏。
        let t_tex = Instant::now();
        let tiles = crate::texture::source::load_tiles();
        log::info!("素材加载耗时 {:?}", t_tex.elapsed());

        let attributes = Window::default_attributes()
            .with_title("Minecraft (Rust)")
            .with_inner_size(LogicalSize::new(1280.0, 720.0));

        let window = Arc::new(
            event_loop
                .create_window(attributes)
                .expect("创建窗口失败"),
        );

        let gpu = GpuContext::new(window.clone());

        // 世界只“按需生成”：先铺一圈初始区块，网格由渲染器按预算慢慢补齐。
        let mut world = World::new(WORLD_SEED);
        let start_chunk = chunk_of(&self.camera);
        let t0 = Instant::now();
        world.generate_area(start_chunk, VIEW_RADIUS + 1);
        log::info!(
            "初始区块 {} 个（耗时 {:?}）",
            world.loaded_count(),
            t0.elapsed()
        );

        let renderer = Renderer::new(&gpu, tiles);

        log::info!("操作：左键点击窗口抓鼠标 | WASD 移动 | Space 上升 | Shift 下降 | Ctrl 加速 | Esc 释放鼠标");

        self.window = Some(window);
        self.gpu = Some(gpu);
        self.renderer = Some(renderer);
        self.world = world;
        self.last_cam_chunk = Some(start_chunk);
        self.last_frame = Instant::now();
    }

    /// 原始鼠标位移走这里（`DeviceEvent` 不属于任何具体窗口）。
    /// 抓不到光标时鼠标位移没有意义，所以只在 `grabbed` 为真时记录。
    fn device_event(
        &mut self,
        _event_loop: &ActiveEventLoop,
        _device_id: DeviceId,
        event: DeviceEvent,
    ) {
        if let DeviceEvent::MouseMotion { delta } = event
            && self.grabbed
        {
            self.input.on_mouse_motion(delta.0, delta.1);
        }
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
                    // 深度纹理也必须跟着改成同样的像素尺寸
                    if let Some(renderer) = &mut self.renderer {
                        renderer.resize(gpu);
                    }
                }
                if let Some(window) = &self.window {
                    window.request_redraw();
                }
            }

            WindowEvent::KeyboardInput { event, .. } => {
                // Esc：释放鼠标。放在 on_key 之前，避免这个键被逻辑层消费
                if event.state.is_pressed()
                    && event.physical_key == PhysicalKey::Code(KeyCode::Escape)
                {
                    self.set_grab(false);
                }
                self.input
                    .on_key(event.physical_key, event.state == ElementState::Pressed);
            }

            // 左键点击 → 抓住光标，进入「视角控制」模式
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => self.set_grab(true),

            // 失焦：清空按键状态，否则「按住 W 切窗口」回来会一直往前走
            WindowEvent::Focused(false) => {
                self.input.clear_keys();
                if self.grabbed {
                    self.set_grab(false);
                }
            }

            WindowEvent::RedrawRequested => {
                // ---- 1. dt ----
                let now = Instant::now();
                // 上限 0.1s：窗口被拖动/卡顿后不要让相机瞬移几十米
                let dt = (now - self.last_frame).as_secs_f32().min(0.1);
                self.last_frame = now;

                // ---- 2. 视角 ----
                let (dx, dy) = self.input.mouse_delta;
                if self.grabbed && (dx != 0.0 || dy != 0.0) {
                    self.camera.apply_look_delta(dx, dy, MOUSE_SENSITIVITY);
                }

                // ---- 3. 移动 ----
                let speed = if self.input.is_held(KeyCode::ControlLeft) {
                    FLY_SPEED * 3.0
                } else {
                    FLY_SPEED
                };
                self.camera.fly(self.input.movement_axes(), speed, dt);

                // ---- 4. 流式加载 + 渲染 ----
                let cam_chunk = chunk_of(&self.camera);
                if self.last_cam_chunk != Some(cam_chunk) {
                    // 多生成一圈供邻居查询；卸载半径再大一圈防止抖动
                    self.world.generate_area(cam_chunk, VIEW_RADIUS + 1);
                    self.world.unload_outside(cam_chunk, VIEW_RADIUS + 2);
                    self.last_cam_chunk = Some(cam_chunk);
                }

                let camera = &self.camera;
                let world = &self.world;
                if let (Some(gpu), Some(renderer)) = (&mut self.gpu, &mut self.renderer) {
                    renderer.update(gpu, world, cam_chunk, VIEW_RADIUS);
                    renderer.render(gpu, camera);
                }

                // ---- 5. 清瞬时输入 ----
                self.input.end_frame();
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

/// 相机所在的世界坐标 → 区块坐标
fn chunk_of(camera: &Camera) -> ChunkPos {
    ChunkPos::from_block(
        camera.position.x.floor() as i32,
        camera.position.z.floor() as i32,
    )
}
