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
//! - Esc → 打开设置并释放鼠标；再次按 Esc 或点击返回按钮继续游戏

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
use crate::settings::{Action, MenuLayout, Settings};
use crate::world::World;
use crate::world::coords::ChunkPos;
use crate::world::{MapKind, terrain::WORLD_SEED};

/// 鼠标灵敏度：弧度 / 像素。0.0022 接近 MC 默认手感。
const MOUSE_SENSITIVITY: f32 = 0.0022;
/// 飞行速度：单位 / 秒
const FLY_SPEED: f32 = 8.0;
const SETTINGS_FILE: &str = "settings.json";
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
    movement: Option<Movement>,
    preview: Option<crate::preview::Preview>,
    preview_flight: crate::preview::Flight,
    seed: u32,
    map_kind: MapKind,
    free_camera: Option<Camera>,
    free_view: bool,
    input: InputState,
    /// 光标是否被抓住（抓住时才处理鼠标位移）
    grabbed: bool,
    /// 上一帧时间，用来算 dt
    last_frame: Instant,
    settings: Settings,
    menu_open: bool,
    cursor: Option<(f64, f64)>,
    cpu: String,
    gpu_name: String,
    /// 每秒一行的性能日志（`--metrics` 启动时才创建）
    metrics: Option<crate::metrics::Metrics>,
    metrics_enabled: bool,
    trends: crate::metrics::Trends,
    show_trends: bool,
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
    pub fn new(requested: Option<MapKind>, metrics_enabled: bool, preview: Option<crate::preview::Preview>) -> Self {
        let mut settings = Settings::load(SETTINGS_FILE.as_ref()).unwrap_or_else(|e| {
            log::warn!("读取设置失败，将使用默认值: {e}");
            Settings::default()
        });
        settings.hiz |= std::env::var_os("MC_OCCLUSION").is_some();
        settings.shadows &= std::env::var_os("MC_NO_SHADOWS").is_none();
        settings.vsync &= std::env::var_os("MC_NO_VSYNC").is_none();
        settings.detail = env_i32("MC_VIEW_RADIUS", settings.detail, 2, 32);
        settings.distance = env_i32("MC_LOAD_RADIUS", settings.distance, 16, 192);
        settings.normalize();
        if let Ok(v) = std::env::var("MC_MODE") && let Ok(i) = v.parse() && let Some(mode) = crate::render::modes::RenderMode::from_index(i) {
            settings.mode = mode;
        }
        let kind = requested.unwrap_or(if settings.generation_lod { MapKind::GenerationLod } else { MapKind::Natural });
        let natural = kind.scene().is_none();
        if natural { settings.generation_lod = kind == MapKind::GenerationLod; }
        let preview = preview.or_else(|| {
            kind.scene().filter(|scene| scene.preview).map(|_| crate::preview::Preview {
                generation: crate::world::surface::ColumnStep::Exact,
                ..Default::default()
            })
        });
        let mut system = sysinfo::System::new();
        system.refresh_cpu_specifics(sysinfo::CpuRefreshKind::nothing());
        let cpu = system.cpus().first().map(|c| c.brand().trim()).filter(|s| !s.is_empty()).unwrap_or_else(|| {
            log::warn!("CPU 型号不可用"); "UNKNOWN"
        }).to_ascii_uppercase();
        let seed = preview.filter(|_| natural).map_or(WORLD_SEED, |p| p.seed.unwrap_or_else(|| getrandom::u32().expect("无法获取随机地图种子")));
        log::info!("地图: {} | 种子: {seed} | Hi-Z: {}", kind.name(), settings.hiz);
        let world = if let Some(p) = preview { World::preview(seed, kind.clone(), p) } else { World::with_map(seed, kind.clone()) };
        Self {
            window: None,
            gpu: None,
            renderer: None,
            seed,
            camera: initial_camera(&kind, preview, &world),
            map_kind: kind,
            world,
            preview_flight: Default::default(),
            free_camera: None,
            preview,
            movement: preview.is_none().then_some(Movement::Free),
            free_view: false,
            input: InputState::default(),
            grabbed: false,
            last_frame: Instant::now(),
            settings,
            cpu,
            gpu_name: String::new(),
            metrics: None,
            metrics_enabled,
            trends: Default::default(),
            show_trends: metrics_enabled,
            menu_open: false,
            cursor: None,
            show_debug: natural || preview.is_none(),
            fps: 0.0,
            overlay: String::new(),
            frame_counter: 0,
        }
    }

    fn window_title(&self) -> String {
        let title = self.map_kind.name();
        let effect = if self.settings.parallax { "ON" } else { "OFF" };
        let surface = if self.settings.surface_shading { "ON" } else { "OFF" };
        format!("{title} | Parallax {effect} (P) | PBR surface {surface} (O)")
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

    fn toggle_menu(&mut self) {
        self.menu_open = !self.menu_open;
        self.input = InputState::default();
        if let Some(player) = &mut self.movement { player.clear_taps(); }
        self.set_grab(!self.menu_open);
    }

    fn hovered(&self) -> Option<(Action, i32)> {
        MenuLayout::new(self.gpu.as_ref()?.size()).hit(self.cursor?)
    }

    fn activate(&mut self, action: Action, direction: i32) {
        let s = &mut self.settings;
        let old = *s;
        match action {
            Action::Parallax => s.parallax = !s.parallax,
            Action::Surface => s.surface_shading = !s.surface_shading,
            Action::Hiz => s.hiz = !s.hiz,
            Action::Shadows => s.shadows = !s.shadows,
            Action::Vsync => s.vsync = !s.vsync,
            Action::Detail => s.detail += direction * 2,
            Action::Distance => s.distance += direction * 8,
            Action::Mode => s.mode = if direction > 0 { s.mode.next() } else { s.mode.prev() },
            Action::Generation if self.map_kind.scene().is_none() => {
                s.generation_lod = !s.generation_lod;
                self.world.set_generation_lod(s.generation_lod);
            }
            Action::Generation => return,
            Action::Resume => { self.toggle_menu(); return; }
        }
        s.normalize();
        if old == *s { return; }
        if let (Some(gpu), Some(renderer)) = (&mut self.gpu, &mut self.renderer) {
            if gpu.vsync_enabled() != s.vsync { gpu.toggle_vsync(); }
            renderer.apply_settings(gpu, s);
        }
        if let Err(e) = s.save(SETTINGS_FILE.as_ref()) {
            log::error!("保存设置失败: {e}");
        }
        // 与 CSV 里的开关列对应，便于在控制台日志里对齐「什么时候换了配置」。
        log::info!(
            "设置变更: hi-z={} shadows={} vsync={} gen_lod={} detail={} distance={} mode={}",
            s.hiz, s.shadows, s.vsync, s.generation_lod, s.detail, s.distance, s.mode.name()
        );
        if let Some(window) = &self.window {
            window.set_title(&self.window_title());
        }
    }
}

fn initial_camera(kind: &MapKind, preview: Option<crate::preview::Preview>, world: &World) -> Camera {
    if let Some(scene) = kind.scene() {
        let [x, y, z, yaw, pitch] = scene.camera;
        Camera::new(glam::Vec3::new(x, y, z), yaw, pitch)
    } else {
        preview.map_or_else(Camera::default, |p| p.size.camera(world))
    }
}

impl Default for App {
    fn default() -> Self {
        Self::new(None, false, None)
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        // 先把 CPU 密集的素材处理做完（读图 + 缩放），再创建窗口。
        // 否则窗口先出现、主线程还在处理图片，用户会看到几秒白屏。
        let t_tex = Instant::now();
        let materials = crate::texture::MaterialLibrary::load().expect("加载 PBR v2 材质失败");
        log::info!("素材加载耗时 {:?}", t_tex.elapsed());

        let attributes = Window::default_attributes()
            .with_title(self.window_title())
            .with_inner_size(LogicalSize::new(1280.0, 720.0));

        let window = Arc::new(
            event_loop
                .create_window(attributes)
                .expect("创建窗口失败"),
        );

        let gpu = GpuContext::new(window.clone(), self.settings.vsync);
        self.gpu_name = gpu.adapter_info.name.to_ascii_uppercase();
        let mut renderer = Renderer::new(&gpu, materials, &self.settings, self.preview.is_none());
        if let Some(p) = self.preview {
            let start = Instant::now();
            renderer.bake_preview(&gpu, &self.world, p.size, self.camera.position);
            log::info!("预览就绪：{} 个区块，网格烘焙耗时 {:?}", self.world.loaded_count(), start.elapsed());
        }

        // 每秒一行的性能日志；需要显式 --metrics 启动，用 MC_STAGE 给整次运行打标签。
        if self.metrics_enabled {
            let dir = std::env::var("MC_METRICS_DIR").unwrap_or_else(|_| "metrics".into());
            match crate::metrics::Metrics::create(dir.as_ref(), &self.cpu, &self.gpu_name) {
                Ok(m) => {
                    log::info!(
                        "性能日志: {} (stage={})",
                        m.path().display(),
                        if m.stage().is_empty() { "-" } else { m.stage() }
                    );
                    self.metrics = Some(m);
                }
                Err(e) => log::warn!("无法创建性能日志: {e}"),
            }
        }

        if self.movement.is_some() { log::info!(
            "操作：左键抓鼠标 | 行走：Space 跳跃，双击 Space 自由飞行 | 下落或自由飞行时单击 Space 展翼 | 鞘翅：A/D 滚转，右键助推，G 收翼 | F4 快照视角 | Esc 设置 / 返回游戏"
        ); }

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
                if event.physical_key == PhysicalKey::Code(KeyCode::Escape) {
                    if event.state.is_pressed() && !event.repeat {
                        if self.movement.is_some() { self.toggle_menu(); } else { self.set_grab(false); }
                    }
                    return;
                }
                if self.menu_open { return; }
                if !self.free_view && !event.repeat && event.state.is_pressed()
                    && event.physical_key == PhysicalKey::Code(KeyCode::Space)
                    && let Some(player) = &mut self.movement
                {
                    player.tap_space(&mut self.camera, Instant::now());
                }
                self.input
                    .on_key(event.physical_key, event.state == ElementState::Pressed);
                if self.preview.is_some() && self.input.preview_axes() == glam::Vec3::ZERO {
                    self.preview_flight.reset();
                }
            }

            // 左键点击 → 抓住光标，进入「视角控制」模式
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => {
                if self.menu_open {
                    if let Some((action, dir)) = self.hovered() { self.activate(action, dir); }
                } else { self.set_grab(true); }
            }

            WindowEvent::CursorMoved { position, .. } => self.cursor = Some((position.x, position.y)),
            WindowEvent::CursorLeft { .. } => self.cursor = None,

            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Right,
                ..
            } if self.grabbed && !self.free_view => {
                if let Some(player) = &mut self.movement { player.boost(); }
            }

            // 失焦：清空按键状态，否则「按住 W 切窗口」回来会一直往前走
            WindowEvent::Focused(false) => {
                if let Some(player) = &mut self.movement { player.clear_taps(); }
                self.input.clear_keys();
                self.preview_flight.reset();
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
                if self.input.just_pressed(KeyCode::KeyP) {
                    self.activate(Action::Parallax, 1);
                }
                if self.input.just_pressed(KeyCode::KeyO) {
                    self.activate(Action::Surface, 1);
                }
                if self.input.just_pressed(KeyCode::F6) {
                    self.show_trends = !self.show_trends;
                }
                let preview = self.movement.is_none();
                if self.map_kind.scene().is_none() && self.input.just_pressed(KeyCode::KeyR)
                    && let (Some(p), Some(gpu), Some(renderer)) = (self.preview, &self.gpu, &mut self.renderer)
                {
                    match getrandom::u32() {
                        Ok(seed) => {
                            self.seed = if seed == self.seed { seed.wrapping_add(1) } else { seed };
                            self.world = World::preview(self.seed, self.map_kind.clone(), p);
                            self.camera = initial_camera(&self.map_kind, Some(p), &self.world);
                            self.preview_flight.reset();
                            renderer.bake_preview(gpu, &self.world, p.size, self.camera.position);
                            log::info!("新预览种子: {}", self.seed);
                        }
                        Err(e) => log::error!("无法获取新种子，保留当前地图: {e}"),
                    }
                }
                if self.input.just_pressed(KeyCode::F4) && let Some(player) = &mut self.movement {
                    player.clear_taps();
                    if self.free_camera.is_none() {
                        let mut observer = self.camera.clone();
                        observer.level_view();
                        self.free_camera = Some(observer);
                    }
                    self.free_view = !self.free_view;
                    if self.free_view && let Some(renderer) = &mut self.renderer {
                        renderer.begin_frozen();
                    }
                    log::info!(
                        "自由视角 {}",
                        if self.free_view {
                            "已启用：冻结当前世界、网格与剔除结果"
                        } else {
                            "已关闭"
                        }
                    );
                }
                if !preview && !self.free_view {
                    for (key, action, dir) in [(KeyCode::Minus, Action::Detail, -1), (KeyCode::Equal, Action::Detail, 1),
                        (KeyCode::BracketLeft, Action::Distance, -1), (KeyCode::BracketRight, Action::Distance, 1)] {
                        if self.input.just_pressed(key) { self.activate(action, dir); }
                    }
                    if self.input.just_pressed(KeyCode::KeyM) {
                        let back = self.input.is_held(KeyCode::ShiftLeft);
                        self.activate(Action::Mode, if back { -1 } else { 1 });
                    }
                }
                if !preview && self.input.just_pressed(KeyCode::KeyV) {
                    self.activate(Action::Vsync, 1);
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
                if !self.menu_open && self.free_view {
                    let camera = self
                        .free_camera
                        .as_mut()
                        .expect("free camera is initialized");
                    if self.grabbed && (dx != 0.0 || dy != 0.0) {
                        camera.apply_look_delta(dx, dy, MOUSE_SENSITIVITY);
                    }
                    camera.fly(axes, speed, dt);
                } else if !self.menu_open {
                    if self.grabbed && (dx != 0.0 || dy != 0.0) {
                        self.camera.apply_look_delta(dx, dy, MOUSE_SENSITIVITY);
                    }
                    if let Some(player) = &mut self.movement {
                        if self.input.just_pressed(KeyCode::KeyG) { player.toggle_glide(&mut self.camera); }
                        player.advance(&mut self.camera, axes, speed,
                        self.input.just_pressed(KeyCode::Space), dt, &self.world);
                    } else if let Some(p) = self.preview {
                        if self.input.just_pressed(KeyCode::Home) {
                        self.camera = initial_camera(&self.map_kind, Some(p), &self.world);
                            self.preview_flight.reset();
                        } else {
                            let axes = self.input.preview_axes();
                            let speed = self.preview_flight.speed(axes != glam::Vec3::ZERO, FLY_SPEED, dt);
                            self.camera.fly(axes, speed, dt);
                        }
                    }
                }

                // ---- 5. 流式加载 ----
                // 每帧只花固定预算，所以移动时不会卡；队列由 `World` 内部维护，
                // 相机移动超过 QUEUE_SLACK 个区块才会重建。
                // 远裁剪面由同一份 LOD 分层推导：渲染距离拉远时，地形不会先被裁掉。
                let layout = crate::lod::LodLayout::new(self.settings.detail, self.settings.distance);
                if !preview {
                    self.camera.zfar = layout.zfar_blocks();
                    if let Some(free) = &mut self.free_camera {
                        free.zfar = layout.zfar_blocks();
                    }
                }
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
                if !preview && !self.free_view {
                    self.world.stream(
                        stream_chunk,
                        self.settings.detail,
                        self.settings.distance,
                        BUDGET_FULL,
                        BUDGET_SURFACE,
                        stream_start + STREAM_TIME_BUDGET,
                    );
                }
                let stream_ms = stream_start.elapsed().as_secs_f32() * 1000.0;

                // ---- 6. 渲染 ----
                let stats = self.renderer.as_ref().map(|r| r.stats).unwrap_or_default();
                let vsync = self.gpu.as_ref().map(|g| g.vsync_enabled()).unwrap_or(true);
                if self.show_debug && !self.show_trends && !self.menu_open {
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
                    self.overlay = if let Some(player) = &self.movement { build_overlay(
                        self.fps,
                        camera,
                        cam_chunk,
                        &self.world,
                        stats,
                        &layout,
                        vsync,
                        &mode_text,
                        self.free_view,
                        player.label(),
                        &self.cpu,
                        &self.gpu_name,
                    ) } else {
                        let p = self.preview.expect("observer has a preview profile");
                        format!("TERRAIN PREVIEW  |  SEED {}  |  SIZE {}  |  GEN STEP {}  |  AUTO MESH LOD\nWASD / ARROWS MOVE   HOLD FOR SPEED   SPACE / SHIFT UP / DOWN\nR RANDOM SEED   CLICK LOOK   ESC RELEASE   HOME RESET   F3 HIDE", self.seed, p.size.blocks(), p.generation as usize)
                    };
                }
                let overlay = if self.show_debug && !self.show_trends && !self.menu_open {
                    Some(self.overlay.as_str())
                } else {
                    None
                };

                let world = &self.world;
                let hover = self.hovered().map(|(action, _)| action);
                let menu = self.menu_open.then_some((&self.settings, self.map_kind.scene().is_none(), hover));
                let (mut mesh_ms, mut render_ms) = (0.0, 0.0);
                let (mut mesh_build_ms, mut upload_ms) = (0.0, 0.0);
                if let (Some(gpu), Some(renderer)) = (&mut self.gpu, &mut self.renderer) {
                    let mesh_start = Instant::now();
                    if preview {
                        renderer.update_preview(gpu, world, camera.position);
                    } else if !self.free_view {
                        renderer.update(
                            gpu,
                            world,
                            stream_chunk,
                            self.settings.detail,
                            self.settings.distance,
                        );
                    }
                    mesh_ms = mesh_start.elapsed().as_secs_f32() * 1000.0;
                    mesh_build_ms = renderer.stats.mesh_build_ms;
                    upload_ms = renderer.stats.upload_ms;
                    let render_start = Instant::now();
                    renderer.render(
                        gpu,
                        camera,
                        overlay,
                        self.show_trends.then_some(&self.trends),
                        menu,
                        self.free_view.then_some(&self.camera),
                    );
                    render_ms = render_start.elapsed().as_secs_f32() * 1000.0;
                }

                // ---- 7. 每秒性能样本 ----
                let sample = crate::metrics::Frame {
                    frame_ms: frame_time * 1000.0,
                    stream_ms,
                    mesh_ms,
                    mesh_build_ms,
                    upload_ms,
                    render_ms,
                    cull_ms: self.renderer.as_ref().map_or(0.0, |r| r.stats.cull_ms),
                    hiz_ms: self.renderer.as_ref().map_or(0.0, |r| r.stats.hiz_ms),
                    gpu: self.renderer.as_ref().map_or([-1.0; crate::render::timing::SPANS], |r| r.stats.gpu_ms),
                    triangles: self.renderer.as_ref().map_or(0, |r| r.stats.triangles) as u32,
                    drawn_vertices: self.renderer.as_ref().map_or(0, |r| r.stats.drawn_vertices) as u32,
                    draws: self.renderer.as_ref().map_or(0, |r| r.stats.draws) as u32,
                    drawn: self.renderer.as_ref().map_or(0, |r| r.stats.drawn) as u32,
                    culled: self.renderer.as_ref().map_or(0, |r| r.stats.culled) as u32,
                    occluded_cells: self.renderer.as_ref().map_or(0, |r| r.stats.occluded_cells) as u32,
                    in_view_cells: self.renderer.as_ref().map_or(0, |r| r.stats.in_view_cells) as u32,
                };
                let chunks = self.world.loaded_count() as u32;
                let memory_mb = self.world.memory_bytes() as f32 / (1024.0 * 1024.0);
                if let Some(window) = self.trends.record(now, sample, chunks, memory_mb)
                    && let Some(m) = &mut self.metrics
                {
                    // 几何总量每秒只统计一次，避免每帧遍历所有聚簇。
                    let stats = self.renderer.as_ref().map(|r| r.stats).unwrap_or_default();
                    let totals = self.renderer.as_ref().map(Renderer::geometry_totals).unwrap_or_default();
                    let row = crate::metrics::Row {
                        quads: totals.quads,
                        faces: totals.faces,
                        holes: totals.holes,
                        vertices: totals.vertices,
                        indices: totals.indices,
                        lod: totals.lod_summary(),
                        clusters: stats.clusters as u32,
                        mode: self.settings.mode.name(),
                        hiz: self.settings.hiz,
                        shadows: self.settings.shadows,
                        vsync: self.settings.vsync,
                        generation_lod: self.preview.map_or(self.settings.generation_lod, |p| p.generation as usize > 1),
                        detail: self.settings.detail,
                        distance: self.settings.distance,
                        loaded: chunks,
                        full: self.world.full_count() as u32,
                        surface: self.world.surface_count() as u32,
                        pending: self.world.pending_count() as u32,
                        memory_mb,
                        pos: camera.position.to_array(),
                        chunk: [cam_chunk.x, cam_chunk.z],
                    };
                    if let Err(e) = m.write_row(window, row) {
                        log::warn!("写入性能日志失败: {e}");
                    }
                }

                // ---- 8. 周期性性能日志 ----
                self.frame_counter += 1;
                if self.frame_counter % 120 == 0
                    && let Some(renderer) = &self.renderer
                {
                    let s = renderer.stats;
                    let t = renderer.geometry_totals();
                    let (quads, faces, holes) = (t.quads, t.faces, t.holes);
                    log::info!(
                        "FPS {:.0} ({:.2} MS) | 生成/网格/上传/提交 {:.2}/{:.2}/{:.2}/{:.2} MS | 剔除 {:.2} MS HIZ {:.2} MS | GPU 阴/天/主/HIZ/HUD {:.2}/{:.2}/{:.2}/{:.2}/{:.2} MS | 聚簇 {} 画 {} (draw {}) 剔 {} | 遮挡单元 {}/{} | 三角形 {} (顶点 {}) | 顶点 {} / 四边形 {} / 单位面 {} (均值 {:.2}) | 细节 {} / LOD {} | 区块 {}(面 {}) {:.0}MB | 缺面 {}",
                        self.fps,
                        if self.fps > 0.0 { 1000.0 / self.fps } else { 0.0 },
                        stream_ms,
                        mesh_ms,
                        s.upload_ms,
                        render_ms,
                        s.cull_ms,
                        s.hiz_ms,
                        s.gpu_ms[0],
                        s.gpu_ms[1],
                        s.gpu_ms[2],
                        s.gpu_ms[3],
                        s.gpu_ms[4],
                        s.clusters,
                        s.drawn,
                        s.draws,
                        s.culled,
                        s.occluded_cells,
                        s.in_view_cells,
                        s.triangles,
                        s.drawn_vertices,
                        t.vertices,
                        quads,
                        faces,
                        if quads > 0 { faces as f64 / quads as f64 } else { 0.0 },
                        self.settings.detail,
                        self.settings.distance,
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
    layout: &crate::lod::LodLayout,
    vsync: bool,
    mode: &str,
    free_view: bool,
    movement: &str,
    cpu: &str,
    gpu: &str,
) -> String {
    let p = camera.position;
    let frame_ms = if fps > 0.0 { 1000.0 / fps } else { 0.0 };

    // 驱动不支持时间戳时显示 N/A，而不是误导性的 0。
    let gpu_ms = |i: usize| -> String {
        match stats.gpu_ms.get(i).copied().unwrap_or(-1.0) {
            ms if ms >= 0.0 => format!("{ms:.2}"),
            _ => "N/A".into(),
        }
    };

    format!(
        "FPS {:.0} ({:.1} MS)  VSYNC {}\n\
         CPU {cpu}\n\
         GPU {gpu}\n\
         GPU SHADOW {} SKY {} MAIN {} HIZ {} HUD {} MS\n\
         MODE {}\n\
         VIEW {}   SPACE JUMP / DEPLOY   DOUBLE SPACE FLY   A/D ROLL   RMB BOOST\n\
         XYZ {:.1} / {:.1} / {:.1}\n\
         CHUNK {} / {}\n\
         YAW {:.0} PITCH {:.0}\n\
         DETAIL {}  LOAD {} CH  ZFAR {:.0}\n\
         LOD {}  FOG {:.0}-{:.0} M\n\
         CHUNKS {} (FULL {} / SURF {}) {:.0} MB\n\
         PENDING {}  CLUSTERS {}  DRAWN {}  CULLED {}\n\
         OCCLUDED CELLS {} / {} IN VIEW   CULL {:.2} MS   HIZ {:.2} MS\n\
         TRIS {}\n\
         ESC SETTINGS   M MODE   V VSYNC   F4 FREE VIEW",
        fps,
        frame_ms,
        if vsync { "ON" } else { "OFF" },
        gpu_ms(0),
        gpu_ms(1),
        gpu_ms(2),
        gpu_ms(3),
        gpu_ms(4),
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
        layout.detail(),
        layout.distance(),
        layout.zfar_blocks(),
        layout.summary(),
        layout.fog_blocks().0,
        layout.fog_blocks().1,
        world.loaded_count(),
        world.full_count(),
        world.surface_count(),
        world.memory_bytes() as f64 / (1024.0 * 1024.0),
        world.pending_count(),
        stats.clusters,
        stats.drawn,
        stats.culled,
        stats.occluded_cells,
        stats.in_view_cells,
        stats.cull_ms,
        stats.hiz_ms,
        stats.triangles,
    )
}
