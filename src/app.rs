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
//! - 自由飞行：WASD 移动，Shift 下降，Ctrl 加速，单击 Space 展开鞘翅
//! - G 切换鞘翅，鼠标按机身朝向转向，A/D 滚转使升力侧倾，右键沿机头助推
//! - 鞘翅触地或撞墙时收翼，恢复直立行走；在空中撞墙后会下落
//! - 滑翔时点右键助推；落地后 Space 跳跃，下落时单击 Space 展翼，双击 Space 转自由飞行
//! - Esc → 释放鼠标

use std::sync::Arc;
use std::time::{Duration, Instant};

use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{DeviceEvent, DeviceId, ElementState, MouseButton, WindowEvent};
use winit::event_loop::ActiveEventLoop;
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::window::{CursorGrabMode, Window, WindowId};

use crate::camera::Camera;
use crate::gpu::GpuContext;
use crate::input::InputState;
use crate::player::Movement;
use crate::render::{Renderer, RenderStats};
use crate::world::World;
use crate::world::coords::ChunkPos;
use crate::world::terrain::MapKind;

/// 鼠标灵敏度：弧度 / 像素。0.0022 接近 MC 默认手感。
const MOUSE_SENSITIVITY: f32 = 0.0022;
/// 飞行速度：单位 / 秒
const FLY_SPEED: f32 = 8.0;
/// 世界种子：决定地形形状（同种子 = 同地形）
const WORLD_SEED: u32 = 20261205;
/// 全细节半径（区块数）：这个范围以内是 step=1 的完整区块
const DEFAULT_VIEW_RADIUS: i32 = 16;
const MIN_VIEW_RADIUS: i32 = 2;
const MAX_VIEW_RADIUS: i32 = 32;
/// 最远加载半径（区块数）：LOD 一直铺到这里
const DEFAULT_LOAD_RADIUS: i32 = 96;
const MIN_LOAD_RADIUS: i32 = 16;
const MAX_LOAD_RADIUS: i32 = 192;
/// 每帧最多生成多少个区块（完整 / 仅表面）。
/// 表面生成包含共享 3D 密度采样；已加载的表面区块升级时复用实心区间。
const BUDGET_FULL: usize = 2;
const BUDGET_SURFACE: usize = 12;
const STREAM_TIME_BUDGET: Duration = Duration::from_millis(3);

pub struct App {
    window: Option<Arc<Window>>,
    gpu: Option<GpuContext>,
    renderer: Option<Renderer>,
    world: World,
    camera: Camera,
    movement: Movement,
    free_camera: Option<Camera>,
    free_view: bool,
    input: InputState,
    /// 光标是否被抓住（抓住时才处理鼠标位移）
    grabbed: bool,
    /// 上一帧时间，用来算 dt
    last_frame: Instant,
    /// 全细节半径（区块），运行时可用 - / = 调整
    view_radius: i32,
    /// 最远加载半径（区块），运行时可用 [ / ] 调整
    load_radius: i32,
    /// F3 面板开关
    show_debug: bool,
    /// 平滑后的 FPS
    fps: f32,
    /// F3 面板文本（每帧重建）
    overlay: String,
    /// 帧计数，用于周期性输出性能日志
    frame_counter: u64,
}

impl App {
    pub fn new(kind: MapKind) -> Self {
        log::info!("地图: {kind:?} | Hi-Z: {}", std::env::var_os("MC_OCCLUSION").is_some());
        Self {
            window: None,
            gpu: None,
            renderer: None,
            world: World::with_map(WORLD_SEED, kind),
            camera: match kind {
                MapKind::Natural => Camera::default(),
                MapKind::OcclusionTest => Camera::new(glam::Vec3::new(8.0, 40.0, 56.0), 0.0, 0.0),
            },
            free_camera: None,
            movement: Movement::Free,
            free_view: false,
            input: InputState::default(),
            grabbed: false,
            last_frame: Instant::now(),
            view_radius: env_i32("MC_VIEW_RADIUS", DEFAULT_VIEW_RADIUS, MIN_VIEW_RADIUS, MAX_VIEW_RADIUS),
            load_radius: env_i32("MC_LOAD_RADIUS", DEFAULT_LOAD_RADIUS, MIN_LOAD_RADIUS, MAX_LOAD_RADIUS),
            show_debug: true,
            fps: 0.0,
            overlay: String::new(),
            frame_counter: 0,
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
        Self::new(MapKind::Natural)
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

        let mut renderer = Renderer::new(&gpu, tiles);
        // 允许用 `MC_MODE=0..6` 指定初始渲染模式（方便截图/对比）
        if let Ok(v) = std::env::var("MC_MODE")
            && let Ok(i) = v.parse::<usize>()
            && let Some(mode) = crate::render::modes::RenderMode::from_index(i)
        {
            renderer.set_mode(mode);
        }

        log::info!(
            "操作：左键抓鼠标 | 行走：Space 跳跃，双击 Space 自由飞行 | 下落或自由飞行时单击 Space 展翼 | 鞘翅：A/D 滚转，右键助推，G 收翼 | F4 快照视角 | Esc 释放鼠标"
        );

        self.window = Some(window);
        self.gpu = Some(gpu);
        self.renderer = Some(renderer);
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
                if !self.free_view && !event.repeat && event.state.is_pressed()
                    && event.physical_key == PhysicalKey::Code(KeyCode::Space)
                {
                    self.movement.tap_space(&mut self.camera, Instant::now());
                }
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

            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Right,
                ..
            } if self.grabbed && !self.free_view => self.movement.boost(),

            // 失焦：清空按键状态，否则「按住 W 切窗口」回来会一直往前走
            WindowEvent::Focused(false) => {
                self.movement.clear_taps();
                self.input.clear_keys();
                if self.grabbed {
                    self.set_grab(false);
                }
            }

            WindowEvent::RedrawRequested => {
                // ---- 1. dt + FPS ----
                let now = Instant::now();
                let frame_time = (now - self.last_frame).as_secs_f32();
                // 上限 0.1s：窗口被拖动/卡顿后不要让相机瞬移几十米
                let dt = frame_time.min(0.1);
                self.last_frame = now;
                if frame_time > 0.0 {
                    let instant = 1.0 / frame_time;
                    // 指数平滑，避免数字乱跳
                    self.fps = if self.fps == 0.0 {
                        instant
                    } else {
                        self.fps * 0.9 + instant * 0.1
                    };
                }

                // ---- 2. F3 开关 / 视距调整 ----
                if self.input.just_pressed(KeyCode::F3) {
                    self.show_debug = !self.show_debug;
                }
                if self.input.just_pressed(KeyCode::F4) {
                    self.movement.clear_taps();
                    if self.free_camera.is_none() {
                        let mut observer = self.camera.clone();
                        observer.level_view();
                        self.free_camera = Some(observer);
                    }
                    self.free_view = !self.free_view;
                    log::info!(
                        "自由视角 {}",
                        if self.free_view {
                            "已启用：冻结当前世界与网格"
                        } else {
                            "已关闭"
                        }
                    );
                }
                if !self.free_view {
                    if self.input.just_pressed(KeyCode::Minus) {
                        self.view_radius = (self.view_radius - 2).max(MIN_VIEW_RADIUS);
                    }
                    if self.input.just_pressed(KeyCode::Equal) {
                        self.view_radius = (self.view_radius + 2).min(MAX_VIEW_RADIUS);
                    }
                    // 最远 LOD 加载半径
                    if self.input.just_pressed(KeyCode::BracketLeft) {
                        self.load_radius = (self.load_radius - 8).max(MIN_LOAD_RADIUS);
                    }
                    if self.input.just_pressed(KeyCode::BracketRight) {
                        self.load_radius = (self.load_radius + 8).min(MAX_LOAD_RADIUS);
                    }
                    // LOD 必须铺得比全细节范围远，否则两者相等时没有过渡区
                    self.load_radius = self.load_radius.max(self.view_radius + 8);
                    if self.input.just_pressed(KeyCode::KeyM) {
                        let back = self.input.is_held(KeyCode::ShiftLeft);
                        if let Some(renderer) = &mut self.renderer {
                            if back {
                                renderer.prev_mode();
                            } else {
                                renderer.cycle_mode();
                            }
                        }
                    }
                }
                if self.input.just_pressed(KeyCode::KeyV) {
                    if let Some(gpu) = &mut self.gpu {
                        gpu.toggle_vsync();
                    }
                }

                // ---- 3. 视角 ----
                let (dx, dy) = self.input.mouse_delta;
                // ---- 4. 移动 ----
                let speed = if self.input.is_held(KeyCode::ControlLeft) {
                    FLY_SPEED * 3.0
                } else {
                    FLY_SPEED
                };
                let axes = self.input.movement_axes();
                let velocity = if self.free_view {
                    let camera = self
                        .free_camera
                        .as_mut()
                        .expect("free camera is initialized");
                    if self.grabbed && (dx != 0.0 || dy != 0.0) {
                        camera.apply_look_delta(dx, dy, MOUSE_SENSITIVITY);
                    }
                    camera.fly(axes, speed, dt);
                    glam::Vec3::ZERO
                } else {
                    if self.grabbed && (dx != 0.0 || dy != 0.0) {
                        self.camera.apply_look_delta(dx, dy, MOUSE_SENSITIVITY);
                    }
                    if self.input.just_pressed(KeyCode::KeyG) {
                        self.movement.toggle_glide(&mut self.camera);
                    }
                    self.movement.advance(&mut self.camera, axes, speed,
                        self.input.just_pressed(KeyCode::Space), dt, &self.world)
                };

                // ---- 5. 流式加载 ----
                // 每帧只花固定预算，所以移动时不会卡；队列由 `World` 内部维护，
                // 相机移动超过 QUEUE_SLACK 个区块才会重建。
                let camera = if self.free_view {
                    self.free_camera
                        .as_ref()
                        .expect("free camera is initialized")
                } else {
                    &self.camera
                };
                let cam_chunk = chunk_of(camera);
                let stream_chunk = chunk_of(&self.camera);
                let stream_start = Instant::now();
                // 自由视角检查激活时的世界与 LOD 快照，不再加载或重建几何。
                if !self.free_view {
                    self.world.stream(
                        stream_chunk,
                        self.view_radius,
                        self.load_radius,
                        BUDGET_FULL,
                        BUDGET_SURFACE,
                        stream_start + STREAM_TIME_BUDGET,
                    );
                }
                let stream_ms = stream_start.elapsed().as_secs_f32() * 1000.0;

                // ---- 6. 渲染 ----
                let stats = self.renderer.as_ref().map(|r| r.stats).unwrap_or_default();
                let vsync = self.gpu.as_ref().map(|g| g.vsync_enabled()).unwrap_or(true);
                if self.show_debug {
                    let mode_text = self
                        .renderer
                        .as_ref()
                        .map(|r| {
                            let m = r.mode();
                            format!(
                                "{}/{} {} - {}",
                                m.index() + 1,
                                crate::render::modes::RenderMode::ALL.len(),
                                m.name(),
                                m.hint()
                            )
                        })
                        .unwrap_or_default();
                    self.overlay = build_overlay(
                        self.fps,
                        camera,
                        cam_chunk,
                        &self.world,
                        stats,
                        self.view_radius,
                        self.load_radius,
                        vsync,
                        &mode_text,
                        self.free_view,
                        self.movement.label(),
                    );
                }
                let overlay = if self.show_debug {
                    Some(self.overlay.as_str())
                } else {
                    None
                };

                let world = &self.world;
                let (mut mesh_ms, mut render_ms) = (0.0, 0.0);
                if let (Some(gpu), Some(renderer)) = (&mut self.gpu, &mut self.renderer) {
                    let mesh_start = Instant::now();
                    if !self.free_view {
                        renderer.update(
                            gpu,
                            world,
                            stream_chunk,
                            self.view_radius,
                            self.load_radius,
                        );
                    }
                    mesh_ms = mesh_start.elapsed().as_secs_f32() * 1000.0;
                    let render_start = Instant::now();
                    renderer.render(gpu, camera, &self.camera, velocity, overlay, self.free_view);
                    render_ms = render_start.elapsed().as_secs_f32() * 1000.0;
                }

                // ---- 7. 周期性性能日志 ----
                self.frame_counter += 1;
                if self.frame_counter % 120 == 0
                    && let Some(renderer) = &self.renderer
                {
                    let s = renderer.stats;
                    let (quads, faces, _, holes) = renderer.geometry_totals();
                    log::info!(
                        "FPS {:.0} ({:.2} MS) | 生成/网格/提交 {:.2}/{:.2}/{:.2} MS | 聚簇 {} 画 {} (draw {}) 剔 {} | 遮挡子区块 {} | 三角形 {} | 四边形 {} / 单位面 {} (均值 {:.2}) | 细节 {} / LOD {} | 区块 {}(面 {}) {:.0}MB | 缺面 {}",
                        self.fps,
                        if self.fps > 0.0 { 1000.0 / self.fps } else { 0.0 },
                        stream_ms,
                        mesh_ms,
                        render_ms,
                        s.clusters,
                        s.drawn,
                        s.draws,
                        s.culled,
                        s.occluded_sections,
                        s.triangles,
                        quads,
                        faces,
                        if quads > 0 { faces as f64 / quads as f64 } else { 0.0 },
                        self.view_radius,
                        self.load_radius,
                        self.world.loaded_count(),
                        self.world.surface_count(),
                        self.world.memory_bytes() as f64 / (1024.0 * 1024.0),
                        holes,
                    );
                }

                // ---- 8. 清瞬时输入 ----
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

/// 读一个整数环境变量（方便压测）
fn env_i32(name: &str, default: i32, min: i32, max: i32) -> i32 {
    std::env::var(name)
        .ok()
        .and_then(|s| s.parse::<i32>().ok())
        .unwrap_or(default)
        .clamp(min, max)
}

/// 相机所在的世界坐标 → 区块坐标
fn chunk_of(camera: &Camera) -> ChunkPos {
    ChunkPos::from_block(
        camera.position.x.floor() as i32,
        camera.position.z.floor() as i32,
    )
}

/// 构建 F3 面板文本（字体只支持大写字母，所以标签全用大写）
fn build_overlay(
    fps: f32,
    camera: &Camera,
    cam_chunk: ChunkPos,
    world: &World,
    stats: RenderStats,
    view_radius: i32,
    load_radius: i32,
    vsync: bool,
    mode: &str,
    free_view: bool,
    movement: &str,
) -> String {
    let p = camera.position;
    let frame_ms = if fps > 0.0 { 1000.0 / fps } else { 0.0 };

    format!(
        "FPS {:.0} ({:.1} MS)  VSYNC {}\n\
         MODE {}\n\
         VIEW {}   SPACE JUMP / DEPLOY   DOUBLE SPACE FLY   A/D ROLL   RMB BOOST\n\
         XYZ {:.1} / {:.1} / {:.1}\n\
         CHUNK {} / {}\n\
         YAW {:.0} PITCH {:.0}\n\
         DETAIL {}  LOD {}\n\
         CHUNKS {} (FULL {} / SURF {}) {:.0} MB\n\
         PENDING {}  CLUSTERS {}  DRAWN {}  CULLED {}  OCCLUDED SECTIONS {}\n\
         TRIS {}\n\
         M MODE   SHIFT M BACK   MINUS/EQUAL DETAIL   BRACKETS LOD   V VSYNC   F4 FREE VIEW",
        fps,
        frame_ms,
        if vsync { "ON" } else { "OFF" },
        mode,
        if free_view {
            "FREE / SNAPSHOT"
        } else {
            movement
        },
        p.x,
        p.y,
        p.z,
        cam_chunk.x,
        cam_chunk.z,
        camera.yaw.to_degrees(),
        camera.pitch.to_degrees(),
        view_radius,
        load_radius,
        world.loaded_count(),
        world.full_count(),
        world.surface_count(),
        world.memory_bytes() as f64 / (1024.0 * 1024.0),
        world.pending_count(),
        stats.clusters,
        stats.drawn,
        stats.culled,
        stats.occluded_sections,
        stats.triangles,
    )
}
