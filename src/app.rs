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
//! - 自由飞行：WASD 移动，左 Ctrl 加速，按住 R 长途飞行；按 Space 展开鞘翅进入滑翔
//! - 鞘翅使用原版式 20 TPS 滑翔：鼠标朝向决定航向，俯冲加速、抬头把速度换成高度，A/D 不滚转
//! - 鞘翅触地或撞墙时收翼，恢复直立行走；落地后 Space 跳跃，下落时单击 Space 展翼
//! - Esc → 打开设置并释放鼠标；再次按 Esc 或点击返回按钮继续游戏

mod building;
mod loading;
use loading::LoadingState;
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
use crate::launch::{BiomeOverride, Entry, Launch};
use crate::player::Movement;
use crate::render::Renderer;
use crate::render::hud::Hud;
use crate::runtime_log as diag;
use crate::settings::Settings;
use crate::ui::frontend::{Frontend, FrontendAction, lighting};
use crate::ui::menu::{Action, MenuLayout};
use crate::world::World;
use crate::world::coords::ChunkPos;
use crate::world::spec::WorldSpec;
use crate::world::{
    MapKind,
    terrain::{TerrainConfig, WORLD_SEED},
};

/// 鼠标灵敏度：弧度 / 像素。0.0022 接近 MC 默认手感。
const MOUSE_SENSITIVITY: f32 = 0.0022;

pub(crate) struct FrameBudget {
    pub full: usize,
    pub surface: usize,
    pub mesh: usize,
}

impl FrameBudget {
    pub fn for_elapsed(seconds: f32) -> Self {
        // 按时间给出吞吐目标，避免任务吞吐随帧率变化：60 FPS 下约 512 个完整区块/秒、
        // 4096 个地表区块/秒；高帧率时按帧均分，低帧率或恢复窗口时用单帧上限约束突发。
        // 真正的耗时上限由 advance_stream 的 deadline 再次约束。
        let seconds = seconds.clamp(1.0 / 240.0, 0.25);
        let frames = (seconds * 60.0).clamp(1.0, 4.0);
        Self {
            full: (512.0 * seconds).round().clamp(1.0, 64.0) as usize,
            surface: (4096.0 * seconds).round().clamp(1.0, 256.0) as usize,
            mesh: (4.0 * frames).round() as usize,
        }
    }

    pub fn for_loading() -> Self {
        Self {
            full: 128,
            surface: 256,
            mesh: 16,
        }
    }
}
pub(crate) const STREAM_TIME_BUDGET: Duration = Duration::from_millis(3);

#[cfg(test)]
mod playback;

/// 窗口 + GPU 上下文 + 渲染器。三者同时创建、同时销毁，所以绑成一个状态，
/// 避免两个 `Option` 永远一起从 `None` 变成 `Some` 却无法在类型上表达。
struct Graphics {
    window: Arc<Window>,
    gpu: GpuContext,
    menu_hud: Hud,
    renderer: Option<Renderer>,
}

/// 一次世界会话的全部 CPU 状态；进入或切换世界时整体替换。
struct SessionState {
    world: World,
    camera: Camera,
    movement: Movement,
    terrain_config: TerrainConfig,
    map_kind: MapKind,
    save_name: Option<String>,
    resume_elapsed: Option<f32>,
}

fn prepare_session(launch: &Launch, settings: &Settings) -> Result<SessionState, String> {
    let kind = launch.map.clone();
    let mut save_name = launch.world.clone();
    let seed = launch.seed.unwrap_or(WORLD_SEED);
    log::info!(
        "地图: {} | 种子: {seed} | 高度: {} | Hi-Z: {}",
        kind.name(),
        launch.height,
        settings.hiz
    );
    let mut terrain_config = crate::config::terrain(seed).with_height(usize::from(launch.height));
    match launch.biome {
        BiomeOverride::Default => {}
        BiomeOverride::Clear => terrain_config = terrain_config.with_biome(None),
        BiomeOverride::Force(biome) => terrain_config = terrain_config.with_biome(Some(biome)),
    }
    if let Some(name) = &save_name {
        let spec = WorldSpec::load(name)?;
        if spec.seed != Some(seed)
            || spec.height != launch.height
            || spec.biome != terrain_config.biome
            || spec.map_kind()?.name() != kind.name()
        {
            log::warn!("本次生成参数覆盖了 {name} 的定义，使用临时世界，进度不会写回");
            save_name = None;
        }
    }
    let (world, resume_elapsed) = if let Some(name) = &save_name {
        let (world, elapsed) =
            World::open_saved(&WorldSpec::dir(name)?, terrain_config, kind.clone())
                .map_err(|error| format!("打开世界 {name} 失败: {error}"))?;
        (world, Some(elapsed))
    } else if launch.entry == Entry::World && launch.capture.is_none() {
        let world = World::open_temporary(terrain_config, kind.clone())
            .map_err(|e| format!("创建临时世界失败: {e}"))?;
        (world, None)
    } else {
        (World::with_map(terrain_config, kind.clone()), None)
    };
    let camera = initial_camera(&kind, &world);
    Ok(SessionState {
        world,
        camera,
        movement: Movement::Free,
        terrain_config,
        map_kind: kind,
        save_name,
        resume_elapsed,
    })
}

fn launch_for_world(name: String, mut spec: WorldSpec) -> Result<Launch, String> {
    if spec.seed.is_none() {
        let seed = getrandom::u32().map_err(|err| format!("无法获取随机种子: {err}"))?;
        spec.seed = Some(seed);
        spec.save(&name, true)?;
    }
    let kind = spec.map_kind()?;
    Ok(Launch {
        entry: Entry::World,
        map: kind,
        seed: spec.seed,
        height: spec.height,
        biome: spec
            .biome
            .map_or(BiomeOverride::Clear, BiomeOverride::Force),
        metrics: false,
        world: Some(name),
        capture: None,
    })
}

/// F4 游离相机。它拥有独立相机状态，渲染链路只接收当前实际渲染相机；
/// 第一人称相机只在进入游离视角时提供一次初始位置与朝向，关闭后立即丢弃。
struct FreeCamera {
    camera: Option<Camera>,
}

impl FreeCamera {
    fn off() -> Self {
        Self { camera: None }
    }

    fn active(&self) -> bool {
        self.camera.is_some()
    }

    fn camera_mut(&mut self) -> Option<&mut Camera> {
        self.camera.as_mut()
    }

    /// 所有渲染、视锥与 Hi-Z 都只走这一个入口。
    fn render_camera<'a>(&'a self, first_person: &'a Camera) -> &'a Camera {
        self.camera.as_ref().unwrap_or(first_person)
    }

    /// F4：在启用/关闭之间切换；每次启用都从玩家当前第一人称相机重新复制。
    /// 返回切换后是否处于启用状态。
    fn toggle(&mut self, first_person: &Camera) -> bool {
        if self.camera.is_some() {
            self.camera = None;
            false
        } else {
            self.camera = Some(first_person.clone());
            true
        }
    }
}

pub struct App {
    graphics: Option<Graphics>,
    materials: crate::texture::MaterialLibrary,
    /// `Some` 时停在标题主界面，世界字段只是不会渲染的占位会话。
    frontend: Option<Frontend>,
    /// 进入可操作世界前，等待整圈远近景、投影与首帧绘制。
    loading: Option<LoadingState>,
    world: World,
    camera: Camera,
    movement: Movement,
    terrain_config: TerrainConfig,
    map_kind: MapKind,
    /// 当前可写入运行状态的存档名；临时世界和标题页为 None。
    save_name: Option<String>,
    /// 新渲染器创建后恢复的累计游戏时间（秒）。
    resume_elapsed: Option<f32>,
    last_time_save: Instant,
    free: FreeCamera,
    input: InputState,
    /// 光标是否被抓住（抓住时才处理鼠标位移）
    grabbed: bool,
    /// 上一帧时间，用来算 dt
    last_frame: Instant,
    settings: Settings,
    inventory: crate::creative::Inventory,
    wheel: f64,
    menu_open: bool,
    lighting_open: bool,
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
    /// 指令输入框的当前文本（`Some` 表示控制台打开）
    console: Option<String>,
    /// 打开控制台前光标是否被抓住，关闭时按原状态恢复
    console_regrab: bool,
    /// 最近一条指令反馈与产生时刻（到期自动消失）
    console_message: Option<(String, Instant)>,
    /// 平滑后的 FPS
    fps: f32,
    /// F3 面板文本（每帧重建）
    overlay: String,
    /// 帧计数，用于周期性输出性能日志
    frame_counter: u64,
}

impl App {
    #[cfg(test)]
    fn new(launch: Launch) -> Self {
        let mut app = Self::with_materials(launch, crate::texture::MaterialLibrary::builtins());
        if app.loading.is_some() {
            app.open_pending_world().unwrap();
        }
        app
    }

    pub fn with_materials(launch: Launch, materials: crate::texture::MaterialLibrary) -> Self {
        let settings = crate::config::load_settings(&crate::config::settings_path());
        crate::runtime_log::set_user_enabled(settings.runtime_log);
        let mut system = sysinfo::System::new();
        system.refresh_cpu_specifics(sysinfo::CpuRefreshKind::nothing());
        let cpu = system
            .cpus()
            .first()
            .map(|c| c.brand().trim())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| {
                log::warn!("CPU 型号不可用");
                "UNKNOWN"
            })
            .to_ascii_uppercase();
        let frontend = (launch.entry == Entry::Frontend).then(Frontend::new);
        let metrics_enabled = launch.metrics;
        let loading = frontend.is_none().then(|| LoadingState::new(launch));
        let session = prepare_session(&Launch::default(), &settings).expect("标题页无需存档");
        Self {
            graphics: None,
            materials,
            frontend,
            loading,
            terrain_config: session.terrain_config,
            camera: session.camera,
            map_kind: session.map_kind,
            save_name: session.save_name,
            resume_elapsed: session.resume_elapsed,
            last_time_save: Instant::now(),
            world: session.world,
            free: FreeCamera::off(),
            movement: session.movement,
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
            inventory: Default::default(),
            wheel: 0.,
            menu_open: false,
            lighting_open: false,
            cursor: None,
            show_debug: true,
            console: None,
            console_regrab: false,
            console_message: None,
            fps: 0.0,
            overlay: String::new(),
            frame_counter: 0,
        }
    }

    /// 只有真正进入世界时才创建世界渲染器；标题页只保留一个轻量 HUD。
    fn create_renderer(&mut self) {
        let Some(graphics) = &mut self.graphics else {
            return;
        };
        log::info!(target: "runtime", "session world={:?} seed={} height={} map={} settings={:?} post={} greedy={}",
            self.save_name, self.terrain_config.seed, self.world.height(),
            self.map_kind.name(), self.settings, crate::config::post(), crate::config::greedy());
        let mut renderer = Renderer::new(
            &graphics.gpu,
            self.materials.clone(),
            &self.settings,
            crate::render::RendererOptions {
                greedy: crate::config::greedy(),
                post: crate::config::post(),
                terrain_seed: self.terrain_config.seed,
                show_clouds: crate::config::show_clouds(),
            },
        );
        renderer.set_clock_running(false);
        renderer.restore_elapsed_time(self.resume_elapsed.take().unwrap_or(0.0));
        graphics.renderer = Some(renderer);
    }

    fn enter_world(&mut self, launch: Launch) {
        if !self.persist_time() {
            return;
        }
        self.set_grab(false);
        self.frontend = None;
        self.lighting_open = false;
        self.loading = Some(LoadingState::new(launch));
        if let Some(graphics) = &self.graphics {
            graphics.window.set_title(&self.window_title());
        }
    }

    /// 首张遮罩已经呈现后才打开数据库和生成器。
    fn open_pending_world(&mut self) -> Result<(), String> {
        let loading = self.loading.as_mut().expect("打开世界需要加载页");
        let launch = loading.take_launch();
        let session = prepare_session(&launch, &self.settings)?;
        self.world = session.world;
        self.camera = session.camera;
        self.movement = session.movement;
        self.terrain_config = session.terrain_config;
        self.map_kind = session.map_kind;
        self.save_name = session.save_name;
        self.resume_elapsed = session.resume_elapsed;
        self.last_time_save = Instant::now();
        self.free = FreeCamera::off();
        self.input = InputState::default();
        self.inventory = Default::default();
        self.wheel = 0.;
        self.menu_open = false;
        self.console = None;
        self.console_message = None;
        self.console_regrab = false;
        self.trends = Default::default();
        self.metrics_enabled = launch.metrics;
        self.show_trends = launch.metrics;
        self.show_debug = true;
        self.overlay.clear();
        self.frame_counter = 0;
        self.fps = 0.0;
        log::info!(
            "进入世界：{} | 存档：{}",
            self.map_kind.name(),
            self.save_name.as_deref().unwrap_or("temporary")
        );
        Ok(())
    }

    /// 把当前累计游戏时间写入当前存档。临时世界和标题界面不产生状态文件。
    fn persist_time(&mut self) -> bool {
        self.save_time(true)
    }

    fn save_time(&mut self, wait: bool) -> bool {
        let Some(name) = self.save_name.as_deref() else {
            return true;
        };
        let Some(renderer) = self
            .graphics
            .as_ref()
            .and_then(|graphics| graphics.renderer.as_ref())
        else {
            return true;
        };
        let state = crate::world::state::WorldState {
            elapsed_seconds: renderer.elapsed_time(),
        };
        let result = if wait {
            self.world.save_progress(state)
        } else {
            self.world.autosave_progress(state)
        };
        self.last_time_save = Instant::now();
        if let Err(error) = result {
            log::warn!("保存游戏时间失败（{name}）: {error}");
            self.console_message =
                Some(("SAVE FAILED - RETRY OR CHECK LOG".into(), Instant::now()));
            return false;
        }
        true
    }

    fn return_to_title(&mut self) {
        if !self.persist_time() {
            return;
        }
        self.set_grab(false);
        if let Some(graphics) = &mut self.graphics {
            graphics.renderer = None;
            graphics.window.set_title("MINECRAFT | MAIN MENU");
        }
        if diag::enabled() {
            diag::report();
        }
        self.metrics = None;
        let mut placeholder = Launch::default();
        placeholder.entry = Entry::Frontend;
        let session = prepare_session(&placeholder, &self.settings).expect("标题页无需存档");
        self.world = session.world;
        self.camera = session.camera;
        self.movement = session.movement;
        self.terrain_config = session.terrain_config;
        self.map_kind = session.map_kind;
        self.save_name = None;
        self.resume_elapsed = None;
        self.free = FreeCamera::off();
        self.input = InputState::default();
        self.inventory = Default::default();
        self.wheel = 0.;
        self.menu_open = false;
        self.lighting_open = false;
        self.console = None;
        self.console_message = None;
        self.console_regrab = false;
        self.metrics_enabled = false;
        self.show_trends = false;
        self.show_debug = false;
        self.overlay.clear();
        self.frontend = Some(Frontend::new());
        self.loading = None;
        self.last_frame = Instant::now();
        log::info!("已返回标题主界面");
    }

    fn create_world_from_frontend(&mut self, name: String, mut spec: WorldSpec) {
        let result = (|| -> Result<(), String> {
            if spec.seed.is_none() {
                spec.seed =
                    Some(getrandom::u32().map_err(|err| format!("无法获取随机种子: {err}"))?);
            }
            spec.save(&name, false)?;
            let launch = launch_for_world(name.clone(), spec)?;
            self.enter_world(launch);
            Ok(())
        })();
        if let Err(error) = result
            && let Some(frontend) = &mut self.frontend
        {
            frontend.set_error(error);
        }
    }

    fn load_world_from_frontend(&mut self, name: String) {
        let result = WorldSpec::load(&name).and_then(|spec| launch_for_world(name, spec));
        match result {
            Ok(launch) => self.enter_world(launch),
            Err(error) => {
                if let Some(frontend) = &mut self.frontend {
                    frontend.refresh_worlds();
                    frontend.set_error(error);
                }
            }
        }
    }

    fn handle_frontend_action(&mut self, event_loop: &ActiveEventLoop, action: FrontendAction) {
        match action {
            FrontendAction::None => {}
            FrontendAction::Quit => event_loop.exit(),
            FrontendAction::Create { name, spec } => {
                self.create_world_from_frontend(name, spec);
            }
            FrontendAction::Load(name) => self.load_world_from_frontend(name),
            FrontendAction::Setting(action, direction) => self.activate(action, direction),
        }
    }

    fn render_frontend(&mut self) {
        let cursor = self.cursor;
        let settings = &self.settings;
        let Some(frontend) = &mut self.frontend else {
            return;
        };
        let Some(graphics) = &mut self.graphics else {
            return;
        };
        crate::render::frontend::render(
            &mut graphics.gpu,
            &mut graphics.menu_hud,
            crate::ui::frontend::FrontendView {
                state: frontend,
                settings,
                cursor,
                lighting_open: self.lighting_open,
            },
        );
    }

    fn session_error(&mut self, error: String) {
        log::error!("{error}");
        self.save_name = None;
        self.return_to_title();
        if let Some(frontend) = &mut self.frontend {
            frontend.set_error(error);
        }
    }

    fn window_title(&self) -> String {
        if let Some(loading) = &self.loading {
            return format!("LOADING | {}", loading.title);
        }
        if self.frontend.is_some() {
            return "MINECRAFT | MAIN MENU".into();
        }
        let title = self.map_kind.name();
        if !self.settings.enhanced_lighting {
            return format!("{title} | Classic lighting (F7)");
        }
        let effect = if self.settings.parallax { "ON" } else { "OFF" };
        let surface = if self.settings.surface_shading {
            "ON"
        } else {
            "OFF"
        };
        format!(
            "{title} | {} (F7) | Parallax {effect} (P) | PBR surface {surface} (O)",
            self.settings.lighting().name()
        )
    }

    /// F3 面板用的太阳高度角与天文阶段。
    fn sky_text(&self) -> String {
        self.graphics.as_ref().map_or_else(String::new, |graphics| {
            let Some(renderer) = &graphics.renderer else {
                return String::new();
            };
            let sky = renderer.atmosphere();
            let site = renderer.environment;
            format!(
                "SUN {:.1} DEG  {}  GROUND {:.1} C",
                sky.altitude_deg,
                sky.phase.label(),
                site.temperature_c
            )
        })
    }

    /// 抓住 / 释放光标。
    fn set_grab(&mut self, grab: bool) {
        let Some(graphics) = &self.graphics else {
            return;
        };
        let window = &graphics.window;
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
        log::info!(target: "runtime", "menu open={}", self.menu_open);
        self.input = InputState::default();
        self.movement.clear_taps();
        self.set_grab(!self.menu_open);
    }

    fn advance_motion(&mut self, dt: f32) {
        let (dx, dy) = self.input.mouse_delta;
        let axes = self.input.movement_axes();
        let speed = self.input.flight_speed();
        if self.advance_free_camera(axes, (dx, dy), speed, dt)
            || self.menu_open
            || self.inventory.open()
            || self.console.is_some()
        {
            return;
        }
        if self.grabbed && (dx != 0.0 || dy != 0.0) {
            self.camera.apply_look_delta(dx, dy, MOUSE_SENSITIVITY);
        }
        self.movement.advance(
            &mut self.camera,
            axes,
            speed,
            self.input.just_pressed(KeyCode::Space),
            dt,
            &self.world,
        );
    }

    /// 只推进当前游离相机；第一人称相机在这个分支中保持完全只读。
    fn advance_free_camera(
        &mut self,
        axes: glam::Vec3,
        mouse_delta: (f32, f32),
        speed: f32,
        dt: f32,
    ) -> bool {
        if self.menu_open || self.console.is_some() || !self.free.active() {
            return false;
        }
        let Some(camera) = self.free.camera_mut() else {
            return false;
        };
        if self.grabbed && mouse_delta != (0.0, 0.0) {
            camera.apply_look_delta(mouse_delta.0, mouse_delta.1, MOUSE_SENSITIVITY);
        }
        camera.fly(axes, speed, dt);
        true
    }

    /// T 或 / 打开底部指令输入框，以 "/" 开头；打开时释放鼠标并停掉移动。
    fn open_console(&mut self) {
        if self.menu_open || self.console.is_some() {
            return;
        }
        self.input = InputState::default();
        self.movement.clear_taps();
        self.console_regrab = self.grabbed;
        self.set_grab(false);
        self.console = Some("/".to_string());
        self.console_message = None;
    }

    fn close_console(&mut self, regrab: bool) {
        if self.console.take().is_some() && regrab && self.console_regrab && !self.menu_open {
            self.set_grab(true);
        }
    }

    fn submit_console(&mut self) {
        let Some(text) = self.console.take() else {
            return;
        };
        let message = match crate::command::parse(&text) {
            Ok(command) => {
                log::info!(target: "runtime", "command {command:?}");
                self.run_command(command)
            }
            Err(error) => error,
        };
        log::info!(target: "minecraft::app::console", "指令 {text} -> {message}");
        self.console_message = Some((message, Instant::now()));
        if self.console_regrab && !self.menu_open {
            self.set_grab(true);
        }
    }

    fn run_command(&mut self, command: crate::command::Command) -> String {
        use crate::command::Command;
        let renderer = self.graphics.as_mut().and_then(|g| g.renderer.as_mut());
        let persist = matches!(
            &command,
            Command::TimeSet(_) | Command::TimeAdd(_) | Command::TimeFreeze(_)
        );
        let status = match (command, renderer) {
            (Command::Inspect, _) => {
                let eye = &self.camera;
                self.world.pick(eye.position, eye.forward()).map_or_else(
                    || "NO BLOCK IN REACH".into(),
                    |([x, y, z], state)| {
                        format!("{x} {y} {z} {}", state.key().to_ascii_uppercase())
                    },
                )
            }
            (Command::Help, _) => crate::command::HELP.into(),
            (Command::Bag, _) => self.bag_text(),
            (Command::Give(stack), _) => match self.world.give(stack) {
                Ok(()) => self.bag_text(),
                Err(error) => Self::item_error(error),
            },
            (Command::Discard { index, count }, _) => match self.world.discard(index, count) {
                Ok(()) => self.bag_text(),
                Err(error) => Self::item_error(error),
            },
            (Command::SetBlock(point, id), _) => match self.world.set_state(point, id) {
                Ok(true) if self.save_name.is_none() => "BLOCK UPDATED".into(),
                Ok(true) => "BLOCK SAVED".into(),
                Ok(false) => "BLOCK UNCHANGED".into(),
                Err(error) => {
                    log::warn!("方块写入失败: {error}");
                    if error.to_string().is_ascii() {
                        error.to_string()
                    } else {
                        "BLOCK WRITE FAILED - SEE LOG".into()
                    }
                }
            },
            (_, None) => return "RENDERER NOT READY".into(),
            (Command::TimeSet(seconds), Some(renderer)) => {
                renderer.set_time(seconds);
                time_status(renderer)
            }
            (Command::TimeAdd(seconds), Some(renderer)) => {
                renderer.add_time(seconds);
                time_status(renderer)
            }
            (Command::TimeFreeze(frozen), Some(renderer)) => {
                renderer.freeze_time(frozen);
                time_status(renderer)
            }
            (Command::TimeQuery, Some(renderer)) => time_status(renderer),
        };
        if persist && !self.persist_time() {
            return "SAVE FAILED - RETRY OR CHECK LOG".into();
        }
        status
    }

    fn hovered(&self) -> Option<(Action, i32)> {
        let screen = self.graphics.as_ref()?.gpu.size();
        if self.lighting_open {
            lighting::hit(screen, self.cursor?)
        } else {
            MenuLayout::new(screen).hit(self.cursor?)
        }
    }

    fn activate(&mut self, action: Action, direction: i32) {
        if action == Action::SaveAndTitle {
            self.return_to_title();
            return;
        }
        let s = &mut self.settings;
        if action.needs_enhanced_lighting() && !s.enhanced_lighting {
            return;
        }
        let old = *s;
        match action {
            Action::LightingPage | Action::Back => {
                self.lighting_open = action == Action::LightingPage;
                return;
            }
            Action::Preset(lighting) => s.select_lighting(lighting),
            Action::ToggleLighting => s.enhanced_lighting = !s.enhanced_lighting,
            Action::Atmosphere => s.atmosphere = s.atmosphere.cycle(direction),
            Action::Aerial => s.aerial_perspective = !s.aerial_perspective,
            Action::Parallax => s.parallax = !s.parallax,
            Action::Surface => s.surface_shading = !s.surface_shading,
            Action::Hiz => s.hiz = !s.hiz,
            Action::Shadows => s.shadows = !s.shadows,
            Action::Vsync => s.vsync = !s.vsync,
            Action::RuntimeLog => s.runtime_log = !s.runtime_log,
            Action::Detail => s.detail += direction * 2,
            Action::Distance => s.distance += direction * 8,
            Action::Mode => {
                s.mode = if direction > 0 {
                    s.mode.next()
                } else {
                    s.mode.prev()
                }
            }
            Action::SaveAndTitle => unreachable!(),
            Action::Resume => {
                self.toggle_menu();
                return;
            }
        }
        s.normalize();
        if old == *s {
            return;
        }
        if old.runtime_log != s.runtime_log {
            crate::runtime_log::set_user_enabled(s.runtime_log);
        }
        if let Some(graphics) = &mut self.graphics {
            if graphics.gpu.vsync_enabled() != s.vsync {
                graphics.gpu.toggle_vsync();
            }
            if let Some(renderer) = graphics.renderer.as_mut() {
                renderer.apply_settings(&graphics.gpu, s);
                if self.free.active() && !old.enhanced_lighting && s.enhanced_lighting {
                    renderer.update_environment(&self.world, self.camera.position);
                }
            }
        }
        if let Err(e) = s.save(&crate::config::settings_path()) {
            log::error!("保存设置失败: {e}");
        }
        // 与 CSV 里的开关列对应，便于在控制台日志里对齐「什么时候换了配置」。
        log::info!(
            "设置变更: hi-z={} lighting={} shadows={} vsync={} runtime_log={} detail={} distance={} mode={}",
            s.hiz,
            s.lighting().name(),
            s.enhanced_lighting && s.shadows,
            s.vsync,
            s.runtime_log,
            s.detail,
            s.distance,
            s.mode.name()
        );
        if self.frontend.is_none()
            && let Some(graphics) = &self.graphics
        {
            graphics.window.set_title(&self.window_title());
        }
    }
}

pub(crate) fn initial_camera(kind: &MapKind, world: &World) -> Camera {
    if *kind == MapKind::Superflat {
        let floor = f32::from(crate::world::FLAT_FLOOR);
        Camera::new(glam::Vec3::new(0.5, floor + 1.62, 0.5), 0., -0.5)
    } else if let Some(scene) = kind.scene() {
        let [x, y, z, yaw, pitch] = scene.camera;
        Camera::new(glam::Vec3::new(x, y, z), yaw, pitch)
    } else {
        let mut camera = Camera::default();
        let ground = world
            .environment(camera.position.x, camera.position.z, 0.0)
            .elevation;
        camera.position.y = camera.position.y.max(ground + 100.0);
        camera
    }
}

fn time_status(renderer: &Renderer) -> String {
    let sky = renderer.atmosphere();
    format!(
        "TIME {:.1}S / {:.0}S {} | {} ({:.1} DEG)",
        renderer.time(),
        crate::render::clock::DAY_CYCLE_SECONDS,
        if renderer.time_frozen() {
            "FROZEN"
        } else {
            "RUNNING"
        },
        sky.phase.label(),
        sky.altitude_deg
    )
}

#[cfg(test)]
impl Default for App {
    fn default() -> Self {
        Self::new(crate::launch::Launch::default())
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        // 重复的恢复事件不能丢掉已创建的世界渲染器或正在准备的首帧。
        if self.graphics.is_some() {
            return;
        }
        let material_summary = {
            let r = self.materials.report();
            format!(
                "bound={} total={} fallback={} skipped_packs={} layers={} size={} packs={}",
                r.bound_faces,
                r.total_faces,
                r.fallback_faces,
                r.skipped_packs(),
                r.layers,
                r.tile_size,
                r.loaded_packs().count()
            )
        };

        let attributes = Window::default_attributes()
            .with_title(self.window_title())
            .with_inner_size(LogicalSize::new(1280.0, 720.0));

        let window = Arc::new(event_loop.create_window(attributes).expect("创建窗口失败"));

        let gpu = GpuContext::new(window.clone(), self.settings.vsync);
        self.gpu_name = gpu.adapter_info.name.to_ascii_uppercase();
        log::info!(target: "runtime", "device cpu={:?} rayon={} gpu={:?} backend={:?} driver={:?} info={:?} materials=[{}]",
            self.cpu, rayon::current_num_threads(), self.gpu_name, gpu.adapter_info.backend,
            gpu.adapter_info.driver, gpu.adapter_info.driver_info, material_summary);
        let menu_hud = Hud::new(&gpu.device, &gpu.queue, gpu.config.format);

        // 每秒一行的性能日志；需要显式 --metrics 启动，用 MC_STAGE 给整次运行打标签。
        if self.metrics_enabled {
            let dir = crate::config::metrics_dir();
            let metadata = [
                ("backend", format!("{:?}", gpu.adapter_info.backend)),
                (
                    "driver",
                    format!(
                        "{} {}",
                        gpu.adapter_info.driver, gpu.adapter_info.driver_info
                    ),
                ),
                (
                    "resolution",
                    format!("{}x{}", gpu.config.width, gpu.config.height),
                ),
                ("fov_deg", format!("{:.1}", self.camera.fov_y.to_degrees())),
                ("cpu_threads", rayon::current_num_threads().to_string()),
                (
                    "cpu_cores",
                    std::thread::available_parallelism()
                        .map_or(0, |n| n.get())
                        .to_string(),
                ),
                ("vsync", self.settings.vsync.to_string()),
                ("hiz", self.settings.hiz.to_string()),
                ("lighting", self.settings.lighting().name().to_owned()),
                (
                    "enhanced_lighting",
                    self.settings.enhanced_lighting.to_string(),
                ),
                (
                    "shadows",
                    (self.settings.enhanced_lighting && self.settings.shadows).to_string(),
                ),
                ("detail", self.settings.detail.to_string()),
                ("distance", self.settings.distance.to_string()),
                ("detail_blocks", self.settings.detail_blocks().to_string()),
                (
                    "distance_blocks",
                    self.settings.distance_blocks().to_string(),
                ),
                ("mode", self.settings.mode.name().to_string()),
                ("post", crate::config::post().to_string()),
                ("materials", material_summary.clone()),
            ];
            match crate::metrics::Metrics::create_with_metadata(
                dir.as_ref(),
                &self.cpu,
                &self.gpu_name,
                &metadata,
            ) {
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

        if self.frontend.is_none() {
            log::info!(
                "操作：左键抓鼠标 | 行走：Space 跳跃，下落时单击 Space 展开鞘翅，双击 Space 自由飞行 | 自由飞行时按 Space 展开鞘翅 | 滑翔：鼠标控制方向与俯仰 | F4 当前视角游离 | Esc 暂停菜单"
            );
        }

        self.graphics = Some(Graphics {
            window,
            gpu,
            menu_hud,
            renderer: None,
        });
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
                if !self.persist_time() {
                    return;
                }
                self.save_name = None;
                log::info!("window closed, exit");
                event_loop.exit();
            }

            WindowEvent::Resized(size) => {
                log::info!(target: "runtime", "resize {}x{}", size.width, size.height);
                if let Some(graphics) = &mut self.graphics {
                    graphics.gpu.resize(size.width, size.height);
                    // 深度纹理也必须跟着改成同样的像素尺寸
                    if let Some(renderer) = graphics.renderer.as_mut() {
                        renderer.resize(&graphics.gpu);
                    }
                }
                if let Some(graphics) = &self.graphics {
                    graphics.window.request_redraw();
                }
            }

            WindowEvent::KeyboardInput { event, .. } => {
                if self.lighting_open {
                    if event.state.is_pressed()
                        && !event.repeat
                        && let PhysicalKey::Code(code) = event.physical_key
                        && let Some(action) = lighting::key(code)
                    {
                        self.activate(action, 1);
                    }
                    return;
                }
                if self.frontend.is_some() {
                    if event.state.is_pressed() {
                        let mut action = FrontendAction::None;
                        if let PhysicalKey::Code(code) = event.physical_key
                            && let Some(frontend) = &mut self.frontend
                        {
                            action = frontend.on_key(code, event.repeat);
                        }
                        if !event.repeat
                            && let Some(text) = event.text.as_deref()
                            && let Some(frontend) = &mut self.frontend
                        {
                            frontend.on_text(text);
                        }
                        self.handle_frontend_action(event_loop, action);
                    }
                    return;
                }
                if self.loading.is_some() {
                    return;
                }
                // 控制台打开时吞掉所有按键：只处理编辑、提交和关闭。
                if self.console.is_some() {
                    if event.state.is_pressed() {
                        match event.physical_key {
                            PhysicalKey::Code(KeyCode::Escape) => {
                                if !event.repeat {
                                    self.close_console(true);
                                }
                            }
                            PhysicalKey::Code(KeyCode::Enter)
                            | PhysicalKey::Code(KeyCode::NumpadEnter) => {
                                if !event.repeat {
                                    self.submit_console();
                                }
                            }
                            PhysicalKey::Code(KeyCode::Backspace) => {
                                if let Some(input) = &mut self.console {
                                    input.pop();
                                }
                            }
                            _ => {
                                if let Some(text) = event.text.as_deref()
                                    && let Some(input) = &mut self.console
                                {
                                    // HUD 只有 ASCII 字模，中文输入法打进来的字符会被忽略。
                                    for ch in text.chars() {
                                        if ch.is_ascii() && !ch.is_control() && input.len() < 128 {
                                            input.push(ch);
                                        }
                                    }
                                }
                            }
                        }
                    }
                    return;
                }
                if self.can_build() && (self.inventory.open() || event.state.is_pressed()) {
                    if !event.repeat
                        && event.state.is_pressed()
                        && self.build_key(event.physical_key)
                    {
                        return;
                    }
                    if self.inventory.open() {
                        return;
                    }
                }
                if event.physical_key == PhysicalKey::Code(KeyCode::Escape) {
                    if event.state.is_pressed() && !event.repeat {
                        self.toggle_menu();
                    }
                    return;
                }
                if self.menu_open {
                    return;
                }
                if !event.repeat
                    && event.state.is_pressed()
                    && matches!(
                        event.physical_key,
                        PhysicalKey::Code(KeyCode::Slash) | PhysicalKey::Code(KeyCode::KeyT)
                    )
                {
                    self.open_console();
                    return;
                }
                if !self.free.active()
                    && !event.repeat
                    && event.state.is_pressed()
                    && event.physical_key == PhysicalKey::Code(KeyCode::Space)
                {
                    self.movement.tap_space(&mut self.camera, Instant::now());
                }
                self.input
                    .on_key(event.physical_key, event.state == ElementState::Pressed);
            }

            WindowEvent::MouseWheel { delta, .. }
                if self.can_build() && (self.grabbed || self.inventory.open()) =>
            {
                self.scroll_bar(delta);
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button,
                ..
            } if self.can_build() && (self.grabbed || self.inventory.open()) => {
                self.build_click(button);
            }
            // 左键点击 → 抓住光标，进入「视角控制」模式
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => {
                if self.lighting_open || self.menu_open {
                    if let Some((action, dir)) = self.hovered() {
                        self.activate(action, dir);
                    }
                    return;
                }
                if self.frontend.is_some() {
                    let screen = self.graphics.as_ref().map(|g| g.gpu.size());
                    let action = match (screen, self.cursor, self.frontend.as_mut()) {
                        (Some(screen), Some(cursor), Some(frontend)) => {
                            frontend.on_click(screen, cursor)
                        }
                        _ => FrontendAction::None,
                    };
                    self.handle_frontend_action(event_loop, action);
                    return;
                }
                if self.loading.is_some() {
                    return;
                }
                if self.console.is_some() {
                    return;
                }
                self.set_grab(true);
            }

            WindowEvent::CursorMoved { position, .. } => {
                self.cursor = Some((position.x, position.y))
            }
            WindowEvent::CursorLeft { .. } => self.cursor = None,

            // 失焦：清空按键状态，否则「按住 W 切窗口」回来会一直往前走
            WindowEvent::Focused(true) => log::info!(target: "runtime", "focus gained"),
            WindowEvent::Focused(false) => {
                log::info!(target: "runtime", "focus lost");
                self.movement.clear_taps();
                self.input.clear_keys();
                if self.grabbed {
                    self.set_grab(false);
                }
            }

            WindowEvent::RedrawRequested => {
                // ---- 1. dt + FPS ----
                let now = Instant::now();
                let elapsed = now - self.last_frame;
                let frame_time = elapsed.as_secs_f32();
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

                if self.frontend.is_some() {
                    self.render_frontend();
                    self.input.end_frame();
                    return;
                }
                if self.loading.is_some() {
                    if let Err(error) = self.redraw_loading() {
                        self.session_error(error);
                    }
                    self.input.end_frame();
                    return;
                }

                // ---- 2. F3 开关 / 视距调整 ----
                if self.input.just_pressed(KeyCode::F3) {
                    self.show_debug = !self.show_debug;
                }
                if self.input.just_pressed(KeyCode::F7) {
                    self.activate(Action::ToggleLighting, 1);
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
                if self.input.just_pressed(KeyCode::F4) {
                    self.movement.clear_taps();
                    let frozen = self.free.toggle(&self.camera);
                    if let Some(graphics) = &mut self.graphics
                        && let Some(renderer) = graphics.renderer.as_mut()
                    {
                        if frozen {
                            renderer.begin_snapshot();
                        } else {
                            renderer.end_snapshot();
                        }
                    }
                    log::info!(
                        "自由视角 {}",
                        if frozen {
                            "已启用：冻结第一人称提交集合，游离相机仅改变观察矩阵"
                        } else {
                            "已关闭"
                        }
                    );
                }
                if !self.free.active() {
                    for (key, action, dir) in [
                        (KeyCode::Minus, Action::Detail, -1),
                        (KeyCode::Equal, Action::Detail, 1),
                        (KeyCode::BracketLeft, Action::Distance, -1),
                        (KeyCode::BracketRight, Action::Distance, 1),
                    ] {
                        if self.input.just_pressed(key) {
                            self.activate(action, dir);
                        }
                    }
                    if self.input.just_pressed(KeyCode::KeyM) {
                        let back = self.input.is_held(KeyCode::ShiftLeft);
                        self.activate(Action::Mode, if back { -1 } else { 1 });
                    }
                }
                if self.input.just_pressed(KeyCode::KeyV) {
                    self.activate(Action::Vsync, 1);
                }

                // ---- 3/4. 视角与移动 ----
                self.update_machines(elapsed);
                self.advance_motion(dt);

                // ---- 5. 流式加载 ----
                // 每帧只花固定预算，所以移动时不会卡；队列由 `World` 内部维护，
                // 相机移动超过 QUEUE_SLACK 个区块才会重建。
                // 远裁剪面由同一份 LOD 分层推导：渲染距离拉远时，地形不会先被裁掉。
                let layout = self.settings.layout();
                let far_radius =
                    update_view_distance(&mut self.camera, &layout, self.world.height());
                if let Some(free) = self.free.camera_mut() {
                    free.zfar = self.camera.zfar;
                }
                let camera = self.free.render_camera(&self.camera);
                if !self.free.active()
                    && let Some(graphics) = &mut self.graphics
                {
                    if let Some(renderer) = graphics.renderer.as_mut() {
                        let _timer = diag::WEATHER.start();
                        renderer.update_environment(&self.world, camera.position);
                    }
                }
                let cam_chunk = chunk_of(camera);
                let stream_chunk = chunk_of(&self.camera);
                let stream_start = Instant::now();
                let budget = FrameBudget::for_elapsed(frame_time);
                let stream_deadline = stream_start + STREAM_TIME_BUDGET;
                // 自由视角检查激活时的世界与 LOD 快照，不再加载或重建几何。
                let refined = if !self.free.active() {
                    self.world.advance_stream(
                        stream_chunk,
                        layout.detail_blocks(),
                        layout.distance_blocks(),
                        budget.full,
                        budget.surface,
                        stream_deadline,
                    )
                } else {
                    Vec::new()
                };
                if let Some(error) = self.world.autosave_error.take() {
                    log::warn!("{error}");
                    self.console_message =
                        Some(("AUTOSAVE FAILED - WILL RETRY".into(), Instant::now()));
                }
                if let Some(error) = self
                    .world
                    .storage_error
                    .take()
                    .or_else(|| self.world.tile_scheduler_mut().storage_error.take())
                {
                    self.session_error(error);
                    return;
                }
                let stream_elapsed = stream_start.elapsed();
                diag::STREAM.record(stream_elapsed);
                let stream_ms = stream_elapsed.as_secs_f32() * 1000.0;
                if !self.free.active()
                    && let Some(renderer) = self.graphics.as_ref().and_then(|g| g.renderer.as_ref())
                {
                    let _timer = diag::VEGETATION.start();
                    renderer.advance_vegetation(&mut self.world, camera.position, far_radius);
                }
                // ---- 6. 渲染 ----
                let ui_timer = diag::UI.start();
                let stats = self
                    .graphics
                    .as_ref()
                    .and_then(|g| g.renderer.as_ref())
                    .map_or_default(|renderer| renderer.stats);
                let vsync = self
                    .graphics
                    .as_ref()
                    .map(|g| g.gpu.vsync_enabled())
                    .unwrap_or(true);
                if self.show_debug && !self.show_trends && !self.menu_open {
                    let mode_text = self
                        .graphics
                        .as_ref()
                        .and_then(|g| g.renderer.as_ref())
                        .map(|renderer| {
                            let m = renderer.mode();
                            format!(
                                "{}/{} {} - {}",
                                m.index() + 1,
                                crate::render_mode::RenderMode::ALL.len(),
                                m.name(),
                                m.hint()
                            )
                        })
                        .unwrap_or_default();
                    self.overlay =
                        crate::ui::debug_overlay::build(crate::ui::debug_overlay::DebugInfo {
                            fps: self.fps,
                            camera,
                            cam_chunk,
                            world: &self.world,
                            stats,
                            layout: &layout,
                            vsync,
                            lighting: self.settings.lighting(),
                            mode: &mode_text,
                            sky: &self.sky_text(),
                            free_view: self.free.active(),
                            flight_speed: (self.free.active()
                                || matches!(self.movement, Movement::Free))
                            .then(|| self.input.flight_speed()),
                            movement: self.movement.label(),
                            cpu: &self.cpu,
                            gpu: &self.gpu_name,
                        });
                }
                let overlay = if self.show_debug && !self.show_trends && !self.menu_open {
                    Some(self.overlay.as_str())
                } else {
                    None
                };

                let world = &self.world;
                let hover = self.hovered().map(|(action, _)| action);
                if let Some((_, at)) = &self.console_message
                    && at.elapsed() > Duration::from_secs(6)
                {
                    self.console_message = None;
                }
                let console_message = self.console_message.as_ref().map(|(text, _)| text.as_str());
                let console = (self.console.is_some() || console_message.is_some()).then_some(
                    crate::ui::console::ConsoleView {
                        input: self.console.as_deref(),
                        message: console_message,
                    },
                );
                let ui = crate::ui::UiFrame {
                    inventory: (!self.free.active() && !self.menu_open && self.console.is_none())
                        .then_some(crate::ui::inventory::View {
                            inventory: &self.inventory,
                            cursor: self.cursor,
                            furnace: match self.inventory.panel {
                                crate::creative::Panel::Furnace(cell) => {
                                    world.furnace(cell).ok().map(|f| (world.bag(), f))
                                }
                                _ => None,
                            },
                        }),
                    overlay,
                    trends: self.show_trends.then_some(&self.trends),
                    menu: self.menu_open.then_some(crate::ui::menu::MenuView {
                        settings: &self.settings,
                        hover,
                        lighting_open: self.lighting_open,
                    }),
                    console,
                };
                drop(ui_timer);
                let (mut mesh_ms, mut render_ms) = (0.0, 0.0);
                let (mut mesh_build_ms, mut upload_ms) = (0.0, 0.0);
                if let Some(graphics) = &mut self.graphics {
                    let gpu = &mut graphics.gpu;
                    if let Some(renderer) = graphics.renderer.as_mut() {
                        // Free camera replays the frozen GPU buffers.
                        let vegetation_plan = if !self.free.active() {
                            let _timer = diag::PLAN.start();
                            renderer.prepare_vegetation(world, camera.position)
                        } else {
                            None
                        };
                        let mesh_start = Instant::now();
                        if !self.free.active() {
                            let mesh_timer = diag::MESH.start();
                            renderer.update(
                                gpu,
                                world,
                                &refined,
                                stream_chunk,
                                budget.mesh,
                                layout.detail_blocks(),
                                layout.distance_blocks(),
                            );
                            drop(mesh_timer);
                            let _timer = diag::TILES.start();
                            renderer.update_tiles(gpu, &mut self.world, camera, far_radius);
                        }
                        if let Some(plan) = vegetation_plan {
                            let _timer = diag::VEG_UPLOAD.start();
                            renderer.update_vegetation(gpu, &plan);
                        }
                        mesh_ms = mesh_start.elapsed().as_secs_f32() * 1000.0;
                        mesh_build_ms = renderer.stats.mesh_build_ms;
                        upload_ms = renderer.stats.upload_ms;
                        let render_start = Instant::now();
                        renderer.render(gpu, camera, ui);
                        let render_elapsed = render_start.elapsed();
                        diag::RENDER.record(render_elapsed);
                        render_ms = render_elapsed.as_secs_f32() * 1000.0;
                    }
                }

                // ---- 7. 每秒性能样本 ----
                let stats = self
                    .graphics
                    .as_ref()
                    .and_then(|g| g.renderer.as_ref())
                    .map_or_default(|renderer| renderer.stats);
                // 没有渲染器时保持 -1（"未测量"），与 CSV 的约定一致。
                let gpu_ms = self
                    .graphics
                    .as_ref()
                    .and_then(|g| g.renderer.as_ref())
                    .map_or([-1.0; crate::render::timing::SPANS], |renderer| {
                        renderer.stats.gpu_ms
                    });
                let sample = crate::metrics::Frame {
                    frame_ms: frame_time * 1000.0,
                    stream_ms,
                    mesh_ms,
                    mesh_build_ms,
                    upload_ms,
                    upload_bytes: stats.upload_bytes as u32,
                    render_ms,
                    cull_ms: stats.cull_ms,
                    hiz_ms: stats.hiz_ms,
                    gpu: gpu_ms,
                    triangles: stats.triangles as u32,
                    drawn_vertices: stats.drawn_vertices as u32,
                    draws: stats.draws as u32,
                    drawn: stats.drawn as u32,
                    culled: stats.culled as u32,
                    occluded_cells: stats.occluded_cells as u32,
                    in_view_cells: stats.in_view_cells as u32,
                };
                let chunks = self.world.loaded_count() as u32;
                let memory_mb = self.world.memory_bytes() as f32 / (1024.0 * 1024.0);
                let window = self.trends.record(now, sample, chunks, memory_mb);
                if diag::enabled() {
                    diag::FRAME.record(Duration::from_secs_f32(frame_time));
                    if let Some(acc) = &window {
                        acc.log_runtime();
                        log::info!(target: "runtime", "view frame={} loading=false free={} menu={} player_chunk={},{} far={} vsync={}",
                            self.frame_counter, self.free.active(), self.menu_open,
                            stream_chunk.x, stream_chunk.z, far_radius, vsync);
                        if let Some(renderer) =
                            self.graphics.as_ref().and_then(|g| g.renderer.as_ref())
                        {
                            diag::snapshot(&self.world, renderer, camera);
                        }
                        diag::report();
                    }
                }
                if let Some(window) = window
                    && let Some(m) = &mut self.metrics
                {
                    // 几何总量每秒只统计一次，避免每帧遍历所有聚簇。
                    let (stats, totals, memory) = self.graphics.as_ref().map_or(
                        (Default::default(), Default::default(), Default::default()),
                        |g| {
                            g.renderer.as_ref().map_or(
                                (Default::default(), Default::default(), Default::default()),
                                |renderer| {
                                    (
                                        renderer.stats,
                                        renderer.geometry_totals(),
                                        renderer.memory_usage(),
                                    )
                                },
                            )
                        },
                    );
                    let row = crate::metrics::Row::capture(crate::metrics::RowInput {
                        totals,
                        stats,
                        mode: self.settings.mode.name(),
                        hiz: self.settings.hiz,
                        shadows: self.settings.enhanced_lighting && self.settings.shadows,
                        vsync: self.settings.vsync,
                        detail: self.settings.detail,
                        distance: self.settings.distance,
                        loaded: chunks,
                        full: self.world.full_count() as u32,
                        surface: self.world.surface_count() as u32,
                        pending: self.world.pending_count() as u32,
                        memory_mb,
                        pos: camera.position.to_array(),
                        chunk: [cam_chunk.x, cam_chunk.z],
                        stream: self.world.stream_stats(),
                        memory,
                    });
                    if let Err(e) = m.write_row(window, row) {
                        log::warn!("写入性能日志失败: {e}");
                    }
                }

                // ---- 8. 周期性性能日志 ----
                self.frame_counter += 1;
                if self.frame_counter % 120 == 0
                    && let Some(graphics) = &self.graphics
                    && let Some(renderer) = &graphics.renderer
                {
                    let s = renderer.stats;
                    let t = renderer.geometry_totals();
                    let (quads, faces, holes) = (t.quads, t.faces, t.holes);
                    log::info!(
                        "FPS {:.0} ({:.2} MS) | 生成/网格/上传/提交 {:.2}/{:.2}/{:.2}/{:.2} MS | 剔除 {:.2} MS HIZ {:.2} MS | GPU 阴/天/主/后/HIZ/HUD {:.2}/{:.2}/{:.2}/{:.2}/{:.2}/{:.2} MS | 聚簇 {} 画 {} (draw {} bind {}) 剔 {} | 遮挡单元 {}/{} | 三角形 {} (顶点 {}) | 顶点 {} / 四边形 {} / 单位面 {} (均值 {:.2}) | 细节 {} / LOD {} | 区块 {}(面 {}) {:.0}MB | 缺面 {}",
                        self.fps,
                        if self.fps > 0.0 {
                            1000.0 / self.fps
                        } else {
                            0.0
                        },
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
                        s.gpu_ms[5],
                        s.clusters,
                        s.drawn,
                        s.draws,
                        s.binds,
                        s.culled,
                        s.occluded_cells,
                        s.in_view_cells,
                        s.triangles,
                        s.drawn_vertices,
                        t.vertices,
                        quads,
                        faces,
                        if quads > 0 {
                            faces as f64 / quads as f64
                        } else {
                            0.0
                        },
                        self.settings.detail,
                        self.settings.distance,
                        self.world.loaded_count(),
                        self.world.surface_count(),
                        self.world.memory_bytes() as f64 / (1024.0 * 1024.0),
                        holes,
                    );
                }

                // ---- 8. 清瞬时输入 ----
                if self.save_name.is_some()
                    && self.last_time_save.elapsed() >= Duration::from_secs(5)
                {
                    self.save_time(false);
                }
                self.input.end_frame();
            }

            _ => {}
        }
    }

    fn about_to_wait(&mut self, _event_loop: &ActiveEventLoop) {
        if let Some(graphics) = &self.graphics {
            graphics.window.request_redraw();
        }
    }
}

impl Drop for App {
    fn drop(&mut self) {
        self.persist_time();
    }
}

fn update_view_distance(camera: &mut Camera, layout: &crate::lod::LodLayout, height: usize) -> f32 {
    let far_radius = crate::config::far_radius_blocks().unwrap_or_else(|| {
        crate::world::terrain::tile::far_view_radius_blocks(layout.distance_blocks())
    });
    camera.zfar = layout
        .zfar_blocks(height)
        .max(crate::world::terrain::tile::far_zfar_blocks(
            far_radius, height,
        ));
    far_radius
}

/// 相机所在的世界坐标 → 区块坐标
fn chunk_of(camera: &Camera) -> ChunkPos {
    ChunkPos::from_block(
        camera.position.x.floor() as i32,
        camera.position.z.floor() as i32,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slow_frames_prioritize_near_work_with_a_bounded_burst() {
        for (elapsed, expected) in [
            (1.0 / 240.0, (2, 17, 4)),
            (1.0 / 144.0, (4, 28, 4)),
            (1.0 / 60.0, (9, 68, 4)),
            (1.0 / 30.0, (17, 137, 8)),
            (1.0 / 15.0, (34, 256, 16)),
            (10.0, (64, 256, 16)),
        ] {
            let budget = FrameBudget::for_elapsed(elapsed);
            assert_eq!((budget.full, budget.surface, budget.mesh), expected);
        }
        let loading = FrameBudget::for_loading();
        assert_eq!(
            (loading.full, loading.surface, loading.mesh),
            (128, 256, 16)
        );
    }

    #[test]
    fn free_view_restarts_from_the_current_first_person_camera_each_time() {
        let source = Camera::new(glam::Vec3::new(4.0, 40.0, -8.0), 0.5, -0.7);
        let mut free = FreeCamera::off();

        assert!(free.toggle(&source), "首次按 F4 应进入游离视角");
        let observer = free.render_camera(&source).clone();
        assert_eq!(observer.position, source.position);
        assert_eq!(observer.pitch, source.pitch);
        assert_eq!(observer.yaw, source.yaw);
        free.camera_mut().unwrap().position += glam::Vec3::new(30.0, 5.0, -20.0);
        assert_ne!(
            free.render_camera(&source).position,
            source.position,
            "激活后渲染相机必须与第一人称相机完全独立"
        );

        assert!(!free.toggle(&source), "第二次按 F4 应关闭");
        assert!(free.camera_mut().is_none(), "关闭后不保留旧观察点");
        assert_eq!(free.render_camera(&source).position, source.position);

        let moved = Camera::new(glam::Vec3::new(18.0, 44.0, 6.0), 1.2, -0.3);
        assert!(free.toggle(&moved), "角色移动后再次按 F4 应重新启用");
        let observer = free.render_camera(&moved);
        assert_eq!(observer.position, moved.position);
        assert_eq!((observer.yaw, observer.pitch), (moved.yaw, moved.pitch));
    }

    #[test]
    fn lighting_page_returns_to_the_original_menu_without_changing_preferences() {
        let mut app = App::new(Launch::default());
        let saved = app.settings;
        let screen = (1280, 720);
        let frontend = app.frontend.as_mut().unwrap();
        frontend.on_click(screen, (900., 34.));
        let click = (460., 225.);
        let open = FrontendAction::Setting(Action::LightingPage, -1);
        assert_eq!(frontend.on_click(screen, click), open);
        app.activate(Action::LightingPage, -1);
        assert!(app.lighting_open);
        app.activate(lighting::key(KeyCode::Escape).unwrap(), 1);
        assert!(!app.lighting_open);
        assert_eq!(app.frontend.as_mut().unwrap().on_click(screen, click), open);

        app.frontend = None;
        app.toggle_menu();
        app.activate(Action::LightingPage, 1);
        assert!(app.lighting_open && app.menu_open);
        app.activate(Action::Back, 1);
        assert!(!app.lighting_open && app.menu_open);
        assert_eq!(app.settings, saved);
    }

    #[test]
    fn long_distance_flight_moves_the_stream_camera_and_releases_to_held_speed() {
        let mut app = App::new(Launch::default());
        app.camera = Camera::new(glam::Vec3::ZERO, 0.0, 0.0);
        app.input.on_key(PhysicalKey::Code(KeyCode::KeyW), true);
        for (key, pressed, distance) in [
            (KeyCode::ControlLeft, true, 24.0),
            (KeyCode::KeyR, true, 128.0),
            (KeyCode::KeyR, false, 24.0),
            (KeyCode::ControlLeft, false, 8.0),
            (KeyCode::KeyR, true, 128.0),
        ] {
            app.input.on_key(PhysicalKey::Code(key), pressed);
            let start = app.camera.position;
            for _ in 0..16 {
                app.advance_motion(1.0 / 16.0);
                app.input.end_frame();
            }
            assert_eq!(app.camera.position.distance(start), distance);
        }
        assert!(!app.free.active());
        app.input.clear_keys();
        let stopped = app.camera.position;
        app.advance_motion(0.1);
        assert_eq!(app.camera.position, stopped);
    }

    #[test]
    fn active_free_camera_consumes_gameplay_input_and_first_person_stays_put() {
        let mut app = App::new(Launch::default());
        app.grabbed = true;
        let first_person = app.camera.clone();
        assert!(app.free.toggle(&app.camera));

        assert!(app.advance_free_camera(glam::Vec3::Z, (40.0, 0.0), 8.0, 0.5));
        let observer = app.free.render_camera(&app.camera);
        assert_ne!(observer.position, first_person.position);
        assert_ne!(observer.yaw, first_person.yaw);
        assert_eq!(app.camera.position, first_person.position);
        assert_eq!(app.camera.yaw, first_person.yaw);
        assert_eq!(app.camera.pitch, first_person.pitch);

        app.menu_open = true;
        let paused_at = observer.position;
        assert!(!app.advance_free_camera(glam::Vec3::Z, (40.0, 0.0), 8.0, 0.5));
        assert_eq!(app.free.render_camera(&app.camera).position, paused_at);
    }

    #[test]
    fn frontend_create_enter_title_and_load_round_trip() {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .subsec_nanos();
        let name = format!("menu-flow-{}-{stamp}", std::process::id());
        let mut app = App::new(Launch::default());
        assert!(app.frontend.is_some(), "裸启动应停在标题页");

        let spec = WorldSpec {
            seed: Some(4242),
            algorithm: crate::world::Algorithm::Natural,
            height: 512,
            biome: Some(crate::world::terrain::Biome::Alpine),
            ..Default::default()
        };
        app.create_world_from_frontend(name.clone(), spec.clone());
        assert_eq!(app.loading.as_ref().unwrap().view().status, "OPENING WORLD");
        assert!(app.save_name.is_none());
        app.open_pending_world().unwrap();
        assert!(app.frontend.is_none(), "创建后直接进入世界");
        assert_eq!(app.world.height(), 512);
        assert_eq!(app.terrain_config.seed, 4242);
        assert_eq!(WorldSpec::load(&name).unwrap(), spec);
        let dir = WorldSpec::dir(&name).unwrap();
        assert!(dir.join("world.sqlite").is_file());
        assert!(WorldSpec::delete(&name).is_err());
        let mut changed = spec.clone();
        changed.seed = Some(42);
        assert!(changed.save(&name, true).is_err());
        let override_launch = launch_for_world(name.clone(), changed).unwrap();
        let temporary = prepare_session(&override_launch, &app.settings).unwrap();
        assert!(temporary.save_name.is_none());

        app.return_to_title();
        assert!(app.frontend.is_some(), "保存并返回后回到标题页");
        assert!(app.graphics.is_none());

        app.load_world_from_frontend(name.clone());
        app.open_pending_world().unwrap();
        assert!(app.frontend.is_none(), "从标题页加载存档后进入世界");
        assert_eq!(app.world.height(), 512);
        assert_eq!(app.terrain_config.seed, 4242);

        app.return_to_title();
        WorldSpec::delete(&name).unwrap();

        let auto_name = format!("menu-auto-{}-{stamp}", std::process::id());
        let auto_spec = WorldSpec {
            algorithm: crate::world::Algorithm::Superflat,
            height: 512,
            ..Default::default()
        };
        app.create_world_from_frontend(auto_name.clone(), auto_spec);
        app.open_pending_world().unwrap();
        let pinned = WorldSpec::load(&auto_name).unwrap().seed;
        assert!(pinned.is_some(), "空白种子应在创建时随机并固定");
        assert_eq!(app.terrain_config.seed, pinned.unwrap());
        app.return_to_title();
        app.load_world_from_frontend(auto_name.clone());
        app.open_pending_world().unwrap();
        assert_eq!(app.map_kind, MapKind::Superflat);
        assert_eq!(
            app.camera.position.y,
            f32::from(crate::world::FLAT_FLOOR) + 1.62
        );
        app.return_to_title();
        WorldSpec::delete(&auto_name).unwrap();
    }
}
