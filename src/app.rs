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
use crate::launch::{BiomeOverride, Entry, Launch, Mode as LaunchMode};
use crate::player::Movement;
use crate::render::hud::Hud;
use crate::render::Renderer;
use crate::settings::Settings;
use crate::ui::frontend::{Frontend, FrontendAction};
use crate::ui::menu::{Action, MenuLayout};
use crate::world::World;
use crate::world::coords::ChunkPos;
use crate::world::spec::{Mode as WorldMode, WorldSpec};
use crate::world::{MapKind, terrain::{TerrainConfig, WORLD_SEED}};

/// 鼠标灵敏度：弧度 / 像素。0.0022 接近 MC 默认手感。
const MOUSE_SENSITIVITY: f32 = 0.0022;
/// 飞行速度：单位 / 秒
const FLY_SPEED: f32 = 8.0;
pub(crate) struct FrameBudget {
    pub full: usize,
    pub surface: usize,
    pub mesh: usize,
}

impl FrameBudget {
    pub fn for_elapsed(seconds: f32) -> Self {
        // 低帧率时优先补近景。限制单帧突发量，窗口恢复时也遵守原有时间和在途上限。
        let frames = (seconds * 60.0).clamp(1.0, 4.0);
        Self {
            full: (2.0 * frames).round() as usize,
            surface: (12.0 * frames.min(2.0)).round() as usize,
            mesh: (4.0 * frames).round() as usize,
        }
    }
}
pub(crate) const STREAM_TIME_BUDGET: Duration = Duration::from_millis(3);

/// 窗口 + GPU 上下文 + 渲染器。三者同时创建、同时销毁，所以绑成一个状态，
/// 避免两个 `Option` 永远一起从 `None` 变成 `Some` 却无法在类型上表达。
struct Graphics {
    window: Arc<Window>,
    gpu: GpuContext,
    materials: crate::texture::MaterialLibrary,
    menu_hud: Hud,
    renderer: Option<Renderer>,
}

/// 地形预览会话：预览档位 + 按住加速的飞行速度。
///
/// 两者必须同时存在，所以绑在一起——单独的 `Flight` 没有意义。
struct PreviewSession {
    profile: crate::preview::Preview,
    flight: crate::preview::Flight,
}

/// 一次世界会话的全部 CPU 状态；进入或切换世界时整体替换。
struct SessionState {
    world: World,
    camera: Camera,
    movement: Option<Movement>,
    preview: Option<PreviewSession>,
    terrain_config: TerrainConfig,
    map_kind: MapKind,
}

fn prepare_session(launch: &Launch, settings: &mut Settings) -> SessionState {
    let kind = launch.map.clone().unwrap_or(if settings.generation_lod {
        MapKind::GenerationLod
    } else {
        MapKind::Natural
    });
    let natural = kind.scene().is_none();
    if natural {
        settings.generation_lod = kind == MapKind::GenerationLod;
    }
    let preview = match &launch.mode {
        LaunchMode::Play => None,
        LaunchMode::Preview(profile) => Some(*profile),
    };
    // 显式种子优先；预览没给种子时随机，游戏模式沿用固定种子。
    let seed = launch
        .seed
        .or(preview.and_then(|profile| profile.seed))
        .unwrap_or_else(|| {
            if preview.is_some() && natural {
                getrandom::u32().expect("无法获取随机地图种子")
            } else {
                WORLD_SEED
            }
        });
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
    let world = if let Some(profile) = preview {
        World::preview(terrain_config, kind.clone(), profile)
    } else if let Some(name) = &launch.world {
        match kind.algorithm().map(|algorithm| {
            let key = crate::world::CacheKey::from_terrain(&terrain_config, algorithm);
            crate::world::ChunkStore::open(name, key)
        }) {
            Some(Ok(store)) => World::with_store(terrain_config, kind.clone(), store),
            Some(Err(err)) => {
                log::warn!("地形缓存不可用，改为每次重新生成: {err}");
                World::with_map(terrain_config, kind.clone())
            }
            None => World::with_map(terrain_config, kind.clone()),
        }
    } else {
        World::with_map(terrain_config, kind.clone())
    };
    let camera = initial_camera(&kind, preview, &world);
    SessionState {
        world,
        camera,
        movement: preview.is_none().then_some(Movement::Free),
        preview: preview.map(|profile| PreviewSession {
            profile,
            flight: Default::default(),
        }),
        terrain_config,
        map_kind: kind,
    }
}

fn launch_for_world(name: String, mut spec: WorldSpec) -> Result<Launch, String> {
    if spec.seed.is_none() {
        let seed = getrandom::u32().map_err(|err| format!("无法获取随机种子: {err}"))?;
        spec.seed = Some(seed);
        spec.save(&name, true)?;
    }
    let kind = spec.map_kind()?;
    let mode = match spec.mode {
        WorldMode::Play => LaunchMode::Play,
        WorldMode::Preview => LaunchMode::Preview(spec.preview()),
    };
    Ok(Launch {
        entry: Entry::World,
        map: Some(kind),
        seed: spec.seed,
        height: spec.height,
        biome: spec
            .biome
            .map_or(BiomeOverride::Clear, BiomeOverride::Force),
        mode,
        metrics: false,
        world: Some(name),
        capture: None,
    })
}

/// 自由视角（F4）的三个状态。
///
/// - `Off`：跟随玩家相机
/// - `Active`：用冻结快照看"正常视角提交了什么"
/// - `Suspended`：关闭但保留相机，再按 F4 直接回到同一个观察点
enum FreeView {
    Off,
    Active(Camera),
    Suspended(Camera),
}

impl FreeView {
    fn active(&self) -> bool {
        matches!(self, Self::Active(_))
    }

    /// 当前应该用来渲染/剔除的相机（只有启用时才有）。
    fn active_camera(&self) -> Option<&Camera> {
        match self {
            Self::Active(camera) => Some(camera),
            Self::Suspended(_) | Self::Off => None,
        }
    }

    fn camera_mut(&mut self) -> Option<&mut Camera> {
        match self {
            Self::Active(camera) | Self::Suspended(camera) => Some(camera),
            Self::Off => None,
        }
    }

    /// F4：在"启用/挂起"之间切换；首次启用时从当前相机复制一个水平视角。
    /// 返回切换后是否处于启用状态。
    fn toggle(&mut self, source: &Camera) -> bool {
        let next = match self {
            Self::Off => {
                let mut observer = source.clone();
                observer.level_view();
                Self::Active(observer)
            }
            Self::Active(camera) => Self::Suspended(camera.clone()),
            Self::Suspended(camera) => Self::Active(camera.clone()),
        };
        let active = next.active();
        *self = next;
        active
    }
}

pub struct App {
    graphics: Option<Graphics>,
    /// `Some` 时停在标题主界面，世界字段只是不会渲染的占位会话。
    frontend: Option<Frontend>,
    world: World,
    camera: Camera,
    movement: Option<Movement>,
    preview: Option<PreviewSession>,
    terrain_config: TerrainConfig,
    map_kind: MapKind,
    free: FreeView,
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
    pub fn new(launch: Launch) -> Self {
        let mut settings = crate::config::load_settings(crate::config::SETTINGS_FILE.as_ref());
        let mut system = sysinfo::System::new();
        system.refresh_cpu_specifics(sysinfo::CpuRefreshKind::nothing());
        let cpu = system.cpus().first().map(|c| c.brand().trim()).filter(|s| !s.is_empty()).unwrap_or_else(|| {
            log::warn!("CPU 型号不可用"); "UNKNOWN"
        }).to_ascii_uppercase();
        let show_frontend = launch.entry == Entry::Frontend;
        let session = prepare_session(&launch, &mut settings);
        let natural = session.map_kind.scene().is_none();
        let preview_is_some = session.preview.is_some();
        let frontend = show_frontend.then(Frontend::new);
        let show_debug = natural || !preview_is_some;
        Self {
            graphics: None,
            frontend,
            terrain_config: session.terrain_config,
            camera: session.camera,
            map_kind: session.map_kind,
            world: session.world,
            free: FreeView::Off,
            preview: session.preview,
            movement: session.movement,
            input: InputState::default(),
            grabbed: false,
            last_frame: Instant::now(),
            settings,
            cpu,
            gpu_name: String::new(),
            metrics: None,
            metrics_enabled: launch.metrics,
            trends: Default::default(),
            show_trends: launch.metrics,
            menu_open: false,
            cursor: None,
            show_debug,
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
        let preview = self.preview.as_ref().map(|session| session.profile);
        let mut renderer = Renderer::new(
            &graphics.gpu,
            graphics.materials.clone(),
            &self.settings,
            crate::render::RendererOptions {
                preview: preview.is_some(),
                greedy: crate::config::greedy(),
                post: crate::config::post(),
                terrain_seed: self.terrain_config.seed,
            },
        );
        if let Some(profile) = preview {
            let start = Instant::now();
            renderer.bake_preview(
                &graphics.gpu,
                &self.world,
                profile.size,
                self.camera.position,
            );
            log::info!(
                "预览就绪：{} 个区块，网格烘焙耗时 {:?}",
                self.world.loaded_count(),
                start.elapsed()
            );
        }
        graphics.renderer = Some(renderer);
        self.last_frame = Instant::now();
    }

    /// 用一份完整的启动意图替换当前世界会话，并立即进入游戏。
    fn enter_world(&mut self, launch: Launch) {
        let session = prepare_session(&launch, &mut self.settings);
        let show_debug = session.map_kind.scene().is_none() || session.preview.is_none();
        self.world = session.world;
        self.camera = session.camera;
        self.movement = session.movement;
        self.preview = session.preview;
        self.terrain_config = session.terrain_config;
        self.map_kind = session.map_kind;
        self.free = FreeView::Off;
        self.input = InputState::default();
        self.menu_open = false;
        self.console = None;
        self.console_message = None;
        self.console_regrab = false;
        self.trends = Default::default();
        self.metrics_enabled = launch.metrics;
        self.show_trends = launch.metrics;
        self.show_debug = show_debug;
        self.overlay.clear();
        self.frame_counter = 0;
        self.fps = 0.0;
        self.frontend = None;
        self.create_renderer();
        self.set_grab(true);
        if let Some(graphics) = &self.graphics {
            graphics.window.set_title(&self.window_title());
        }
        log::info!(
            "进入世界：{} | 存档：{}",
            self.map_kind.name(),
            launch.world.as_deref().unwrap_or("temporary")
        );
    }

    fn return_to_title(&mut self) {
        self.set_grab(false);
        if let Some(graphics) = &mut self.graphics {
            graphics.renderer = None;
            graphics.window.set_title("MINECRAFT | MAIN MENU");
        }
        self.metrics = None;
        let mut placeholder = Launch::default();
        placeholder.entry = Entry::Frontend;
        let session = prepare_session(&placeholder, &mut self.settings);
        self.world = session.world;
        self.camera = session.camera;
        self.movement = session.movement;
        self.preview = session.preview;
        self.terrain_config = session.terrain_config;
        self.map_kind = session.map_kind;
        self.free = FreeView::Off;
        self.input = InputState::default();
        self.menu_open = false;
        self.console = None;
        self.console_message = None;
        self.console_regrab = false;
        self.metrics_enabled = false;
        self.show_trends = false;
        self.show_debug = false;
        self.overlay.clear();
        self.frontend = Some(Frontend::new());
        self.last_frame = Instant::now();
        log::info!("已返回标题主界面");
    }

    fn create_world_from_frontend(&mut self, name: String, mut spec: WorldSpec) {
        let result = (|| -> Result<(), String> {
            if spec.seed.is_none() {
                spec.seed = Some(
                    getrandom::u32()
                        .map_err(|err| format!("无法获取随机种子: {err}"))?,
                );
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

    fn handle_frontend_action(
        &mut self,
        event_loop: &ActiveEventLoop,
        action: FrontendAction,
    ) {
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
            },
        );
    }

    fn window_title(&self) -> String {
        if self.frontend.is_some() {
            return "MINECRAFT | MAIN MENU".into();
        }
        let title = self.map_kind.name();
        if !self.settings.enhanced_lighting {
            return format!("{title} | Classic lighting (F7)");
        }
        let effect = if self.settings.parallax { "ON" } else { "OFF" };
        let surface = if self.settings.surface_shading { "ON" } else { "OFF" };
        format!("{title} | Enhanced lighting (F7) | Parallax {effect} (P) | PBR surface {surface} (O)")
    }

    /// F3 面板用的太阳高度角与天文阶段。
    fn sky_text(&self) -> String {
        self.graphics.as_ref().map_or_else(String::new, |graphics| {
            let Some(renderer) = &graphics.renderer else {
                return String::new();
            };
            let sky = renderer.atmosphere();
            let site = renderer.environment;
            format!("SUN {:.1} DEG  {}  GROUND {:.1} C", sky.altitude_deg, sky.phase.label(), site.temperature_c)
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
        self.input = InputState::default();
        if let Some(player) = &mut self.movement { player.clear_taps(); }
        self.set_grab(!self.menu_open);
    }

    /// T 或 / 打开底部指令输入框，以 "/" 开头；打开时释放鼠标并停掉移动。
    fn open_console(&mut self) {
        if self.menu_open || self.console.is_some() {
            return;
        }
        self.input = InputState::default();
        if let Some(player) = &mut self.movement { player.clear_taps(); }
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
            Ok(command) => self.run_command(command),
            Err(error) => error,
        };
        log::info!("指令 {text} -> {message}");
        self.console_message = Some((message, Instant::now()));
        if self.console_regrab && !self.menu_open {
            self.set_grab(true);
        }
    }

    fn run_command(&mut self, command: crate::command::Command) -> String {
        use crate::command::Command;
        let Some(graphics) = &mut self.graphics else {
            return "RENDERER NOT READY".into();
        };
        let Some(renderer) = graphics.renderer.as_mut() else {
            return "RENDERER NOT READY".into();
        };
        match command {
            Command::Help => crate::command::HELP.into(),
            Command::TimeSet(seconds) => {
                renderer.set_time(seconds);
                time_status(renderer)
            }
            Command::TimeAdd(seconds) => {
                renderer.add_time(seconds);
                time_status(renderer)
            }
            Command::TimeFreeze(frozen) => {
                renderer.freeze_time(frozen);
                time_status(renderer)
            }
            Command::TimeQuery => time_status(renderer),
        }
    }

    fn hovered(&self) -> Option<(Action, i32)> {
        MenuLayout::new(self.graphics.as_ref()?.gpu.size()).hit(self.cursor?)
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
            Action::Lighting => s.enhanced_lighting = !s.enhanced_lighting,
            Action::Atmosphere => s.atmosphere = s.atmosphere.cycle(direction),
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
            Action::SaveAndTitle => unreachable!(),
            Action::Resume => { self.toggle_menu(); return; }
        }
        s.normalize();
        if old == *s { return; }
        if let Some(graphics) = &mut self.graphics {
            if graphics.gpu.vsync_enabled() != s.vsync {
                graphics.gpu.toggle_vsync();
            }
            if let Some(renderer) = graphics.renderer.as_mut() {
                renderer.apply_settings(&graphics.gpu, s);
                if self.free.active() && !old.enhanced_lighting && s.enhanced_lighting {
                    renderer.update_weather(&graphics.gpu.queue, &self.world, self.camera.position);
                }
            }
        }
        if let Err(e) = s.save(crate::config::SETTINGS_FILE.as_ref()) {
            log::error!("保存设置失败: {e}");
        }
        // 与 CSV 里的开关列对应，便于在控制台日志里对齐「什么时候换了配置」。
        log::info!(
            "设置变更: hi-z={} enhanced={} shadows={} vsync={} gen_lod={} detail={} distance={} mode={}",
            s.hiz, s.enhanced_lighting, s.enhanced_lighting && s.shadows, s.vsync, s.generation_lod, s.detail, s.distance, s.mode.name()
        );
        if self.frontend.is_none()
            && let Some(graphics) = &self.graphics
        {
            graphics.window.set_title(&self.window_title());
        }
    }
}

pub(crate) fn initial_camera(kind: &MapKind, preview: Option<crate::preview::Preview>, world: &World) -> Camera {
    if let Some(scene) = kind.scene() {
        let [x, y, z, yaw, pitch] = scene.camera;
        Camera::new(glam::Vec3::new(x, y, z), yaw, pitch)
    } else {
        preview.map_or_else(|| {
            let mut camera = Camera::default();
            let ground = world.environment(camera.position.x, camera.position.z, 0.0).elevation;
            camera.position.y = camera.position.y.max(ground + 100.0);
            camera
        }, |p| p.size.camera(world))
    }
}

fn time_status(renderer: &Renderer) -> String {
    let sky = renderer.atmosphere();
    format!(
        "TIME {:.1}S / {:.0}S {} | {} ({:.1} DEG)",
        renderer.time(),
        crate::render::clock::DAY_CYCLE_SECONDS,
        if renderer.time_frozen() { "FROZEN" } else { "RUNNING" },
        sky.phase.label(),
        sky.altitude_deg
    )
}

impl Default for App {
    fn default() -> Self {
        Self::new(crate::launch::Launch::default())
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        // 先把 CPU 密集的素材处理做完（读图 + 缩放），再创建窗口。
        // 否则窗口先出现、主线程还在处理图片，用户会看到几秒白屏。
        let t_tex = Instant::now();
        let blocks: Vec<&'static str> = crate::world::block::names().collect();
        let materials = crate::texture::MaterialLibrary::load(
            &blocks,
            &crate::assets::root_for("pbr"),
            crate::config::resource_pack().as_deref(),
        )
        .expect("加载 PBR v2 材质失败");
        let material_summary = {
            let r = materials.report();
            format!(
                "bound={} total={} fallback={} missing={} failed={} layers={} size={} packs={}",
                r.bound_faces,
                r.total_faces,
                r.fallback_faces,
                r.missing_bindings,
                r.failed_decodes,
                r.layers,
                r.tile_size,
                r.loaded_packs().count()
            )
        };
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
        let menu_hud = Hud::new(&gpu.device, &gpu.queue, gpu.config.format);

        // 每秒一行的性能日志；需要显式 --metrics 启动，用 MC_STAGE 给整次运行打标签。
        if self.metrics_enabled {
            let dir = crate::config::metrics_dir();
            let metadata = [
                ("backend", format!("{:?}", gpu.adapter_info.backend)),
                (
                    "driver",
                    format!("{} {}", gpu.adapter_info.driver, gpu.adapter_info.driver_info),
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
                ("enhanced_lighting", self.settings.enhanced_lighting.to_string()),
                ("shadows", (self.settings.enhanced_lighting && self.settings.shadows).to_string()),
                ("detail", self.settings.detail.to_string()),
                ("distance", self.settings.distance.to_string()),
                ("detail_blocks", self.settings.detail_blocks().to_string()),
                ("distance_blocks", self.settings.distance_blocks().to_string()),
                ("mode", self.settings.mode.name().to_string()),
                ("generation_lod", self.settings.generation_lod.to_string()),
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

        if self.movement.is_some() && self.frontend.is_none() { log::info!(
            "操作：左键抓鼠标 | 行走：Space 跳跃，双击 Space 自由飞行 | 下落或自由飞行时单击 Space 展翼 | 鞘翅：A/D 滚转，右键助推，G 收翼 | F4 快照视角 | Esc 暂停菜单"
        ); }

        self.graphics = Some(Graphics {
            window,
            gpu,
            materials,
            menu_hud,
            renderer: None,
        });
        if self.frontend.is_none() {
            self.create_renderer();
        }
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
                if event.physical_key == PhysicalKey::Code(KeyCode::Escape) {
                    if event.state.is_pressed() && !event.repeat {
                        self.toggle_menu();
                    }
                    return;
                }
                if self.menu_open { return; }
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
                if !self.free.active() && !event.repeat && event.state.is_pressed()
                    && event.physical_key == PhysicalKey::Code(KeyCode::Space)
                    && let Some(player) = &mut self.movement
                {
                    player.tap_space(&mut self.camera, Instant::now());
                }
                self.input
                    .on_key(event.physical_key, event.state == ElementState::Pressed);
                if let Some(session) = &mut self.preview
                    && self.input.preview_axes() == glam::Vec3::ZERO
                {
                    session.flight.reset();
                }
            }

            // 左键点击 → 抓住光标，进入「视角控制」模式
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => {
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
                if self.console.is_some() {
                    return;
                }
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
            } if self.grabbed && !self.free.active() => {
                if let Some(player) = &mut self.movement { player.boost(); }
            }

            // 失焦：清空按键状态，否则「按住 W 切窗口」回来会一直往前走
            WindowEvent::Focused(false) => {
                if let Some(player) = &mut self.movement { player.clear_taps(); }
                self.input.clear_keys();
                if let Some(session) = &mut self.preview {
                    session.flight.reset();
                }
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

                if self.frontend.is_some() {
                    self.render_frontend();
                    self.input.end_frame();
                    return;
                }

                // ---- 2. F3 开关 / 视距调整 ----
                if self.input.just_pressed(KeyCode::F3) {
                    self.show_debug = !self.show_debug;
                }
                if self.input.just_pressed(KeyCode::F7) {
                    self.activate(Action::Lighting, 1);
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
                    && let Some(graphics) = &mut self.graphics
                    && let Some(session) = &mut self.preview
                {
                    let p = session.profile;
                    match getrandom::u32() {
                        Ok(seed) => {
                            self.terrain_config.seed = if seed == self.terrain_config.seed { seed.wrapping_add(1) } else { seed };
                            self.world = World::preview(self.terrain_config, self.map_kind.clone(), p);
                            self.camera = initial_camera(&self.map_kind, Some(p), &self.world);
                            session.flight.reset();
                            if let Some(renderer) = graphics.renderer.as_mut() {
                                renderer.bake_preview(&graphics.gpu, &self.world, p.size, self.camera.position);
                            }
                            log::info!("新预览种子: {}", self.terrain_config.seed);
                        }
                        Err(e) => log::error!("无法获取新种子，保留当前地图: {e}"),
                    }
                }
                if self.input.just_pressed(KeyCode::F4) && let Some(player) = &mut self.movement {
                    player.clear_taps();
                    let frozen = self.free.toggle(&self.camera);
                    if frozen && let Some(graphics) = &mut self.graphics {
                        if let Some(renderer) = graphics.renderer.as_mut() {
                            renderer.begin_frozen();
                        }
                    }
                    log::info!(
                        "自由视角 {}",
                        if frozen {
                            "已启用：冻结当前世界、网格与剔除结果"
                        } else {
                            "已关闭"
                        }
                    );
                }
                if !preview && !self.free.active() {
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
                if !self.menu_open && self.console.is_none() && self.free.active() {
                    if let Some(camera) = self.free.camera_mut() {
                        if self.grabbed && (dx != 0.0 || dy != 0.0) {
                            camera.apply_look_delta(dx, dy, MOUSE_SENSITIVITY);
                        }
                        camera.fly(axes, speed, dt);
                    }
                } else if !self.menu_open && self.console.is_none() {
                    if self.grabbed && (dx != 0.0 || dy != 0.0) {
                        self.camera.apply_look_delta(dx, dy, MOUSE_SENSITIVITY);
                    }
                    if let Some(player) = &mut self.movement {
                        if self.input.just_pressed(KeyCode::KeyG) { player.toggle_glide(&mut self.camera); }
                        player.advance(&mut self.camera, axes, speed,
                        self.input.just_pressed(KeyCode::Space), dt, &self.world);
                    } else if let Some(session) = &mut self.preview {
                        let p = session.profile;
                        if self.input.just_pressed(KeyCode::Home) {
                            self.camera = initial_camera(&self.map_kind, Some(p), &self.world);
                            session.flight.reset();
                        } else {
                            let axes = self.input.preview_axes();
                            let speed = session.flight.speed(axes != glam::Vec3::ZERO, FLY_SPEED, dt);
                            self.camera.fly(axes, speed, dt);
                        }
                    }
                }

                // ---- 5. 流式加载 ----
                // 每帧只花固定预算，所以移动时不会卡；队列由 `World` 内部维护，
                // 相机移动超过 QUEUE_SLACK 个区块才会重建。
                // 远裁剪面由同一份 LOD 分层推导：渲染距离拉远时，地形不会先被裁掉。
                let layout = self.settings.layout();
                let far_radius = crate::config::far_radius_blocks().unwrap_or_else(|| {
                    crate::world::terrain::tile::far_view_radius_blocks(
                        layout.distance_blocks(),
                    )
                });
                if !preview {
                    let zfar = layout
                        .zfar_blocks(self.world.height())
                        .max(crate::world::terrain::tile::far_zfar_blocks(
                            far_radius,
                            self.world.height(),
                        ));
                    self.camera.zfar = zfar;
                    if let Some(free) = self.free.camera_mut() {
                        free.zfar = zfar;
                    }
                }
                let camera = self.free.active_camera().unwrap_or(&self.camera);
                if !self.free.active() && let Some(graphics) = &mut self.graphics {
                    if let Some(renderer) = graphics.renderer.as_mut() {
                        renderer.update_weather(&graphics.gpu.queue, &self.world, camera.position);
                    }
                }
                let cam_chunk = chunk_of(camera);
                let stream_chunk = chunk_of(&self.camera);
                let stream_start = Instant::now();
                let budget = FrameBudget::for_elapsed(frame_time);
                // 自由视角检查激活时的世界与 LOD 快照，不再加载或重建几何。
                let refined = if !preview && !self.free.active() {
                    self.world.advance_stream(
                        stream_chunk,
                        layout.detail_blocks(),
                        layout.distance_blocks(),
                        budget.full,
                        budget.surface,
                        stream_start + STREAM_TIME_BUDGET,
                    )
                } else {
                    Vec::new()
                };
                let stream_ms = stream_start.elapsed().as_secs_f32() * 1000.0;
                if !preview && !self.free.active() {
                    let visibility = self.graphics.as_ref().map_or(f32::INFINITY, |g| {
                        g.renderer.as_ref().map_or(f32::INFINITY, |renderer| {
                            renderer.visibility_blocks(renderer.time())
                        })
                    });
                    let (detail, summary) = crate::render::vegetation::view_radii(
                        layout.distance_blocks(), far_radius, visibility,
                    );
                    self.world.vegetation_mut().advance_view(
                        crate::world::vegetation::WorldXZ::new(
                            camera.position.x,
                            camera.position.z,
                        ),
                        detail,
                        summary,
                        Instant::now() + Duration::from_millis(6),
                    );
                }
                let vegetation_plan = crate::render::vegetation::plan_view(
                    camera.position,
                    self.world
                        .vegetation()
                        .published_instances()
                        .flat_map(|(_, instances)| instances.iter()),
                    self.world
                        .vegetation()
                        .summaries()
                        .map(|(_, summary)| summary),
                    |x, z| self.world.ground_height_at(x, z),
                );

                // ---- 6. 渲染 ----
                let stats = self
                    .graphics
                    .as_ref()
                    .and_then(|g| g.renderer.as_ref())
                    .map_or_default(|renderer| renderer.stats);
                let vsync = self.graphics.as_ref().map(|g| g.gpu.vsync_enabled()).unwrap_or(true);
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
                    self.overlay = if let Some(player) = &self.movement {
                        crate::ui::debug_overlay::build(crate::ui::debug_overlay::DebugInfo {
                            fps: self.fps,
                            camera,
                            cam_chunk,
                            world: &self.world,
                            stats,
                            layout: &layout,
                            vsync,
                            enhanced_lighting: self.settings.enhanced_lighting,
                            mode: &mode_text,
                            sky: &self.sky_text(),
                            free_view: self.free.active(),
                            movement: player.label(),
                            cpu: &self.cpu,
                            gpu: &self.gpu_name,
                        })
                    } else {
                        let p = self.preview.as_ref().expect("observer has a preview profile").profile;
                        crate::ui::debug_overlay::preview_hint(
                            self.terrain_config.seed,
                            p.size.blocks(),
                            p.generation as usize,
                        )
                    };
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
                    overlay,
                    trends: self.show_trends.then_some(&self.trends),
                    menu: self.menu_open.then_some(crate::ui::menu::MenuView {
                        settings: &self.settings,
                        natural: self.map_kind.scene().is_none(),
                        hover,
                    }),
                    console,
                };
                let (mut mesh_ms, mut render_ms) = (0.0, 0.0);
                let (mut mesh_build_ms, mut upload_ms) = (0.0, 0.0);
                if let Some(graphics) = &mut self.graphics {
                    let gpu = &mut graphics.gpu;
                    if let Some(renderer) = graphics.renderer.as_mut() {
                        let mesh_start = Instant::now();
                        if preview {
                            renderer.update_preview(gpu, world, camera.position);
                        } else if !self.free.active() {
                            renderer.update(
                                gpu,
                                world,
                                &refined,
                                stream_chunk,
                                budget.mesh,
                                layout.detail_blocks(),
                                layout.distance_blocks(),
                            );
                            renderer.update_tiles(gpu, &mut self.world, camera, far_radius);
                        }
                        renderer.update_vegetation(gpu, &vegetation_plan);
                        mesh_ms = mesh_start.elapsed().as_secs_f32() * 1000.0;
                        mesh_build_ms = renderer.stats.mesh_build_ms;
                        upload_ms = renderer.stats.upload_ms;
                        let render_start = Instant::now();
                        renderer.render(
                            gpu,
                            camera,
                            ui,
                            self.free.active().then_some(&self.camera),
                        );
                        render_ms = render_start.elapsed().as_secs_f32() * 1000.0;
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
                    .map_or([-1.0; crate::render::timing::SPANS], |renderer| renderer.stats.gpu_ms);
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
                if let Some(window) = self.trends.record(now, sample, chunks, memory_mb)
                    && let Some(m) = &mut self.metrics
                {
                    // 几何总量每秒只统计一次，避免每帧遍历所有聚簇。
                    let (stats, totals, memory) = self
                        .graphics
                        .as_ref()
                        .map_or(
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
                        generation_lod: self.preview.as_ref().map_or(self.settings.generation_lod, |s| s.profile.generation as usize > 1),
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
        if let Some(graphics) = &self.graphics {
            graphics.window.request_redraw();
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slow_frames_prioritize_near_work_with_a_bounded_burst() {
        for (elapsed, expected) in [
            (1.0 / 144.0, (2, 12, 4)),
            (1.0 / 60.0, (2, 12, 4)),
            (1.0 / 30.0, (4, 24, 8)),
            (1.0 / 15.0, (8, 24, 16)),
            (10.0, (8, 24, 16)),
        ] {
            let budget = FrameBudget::for_elapsed(elapsed);
            assert_eq!((budget.full, budget.surface, budget.mesh), expected);
        }
    }

    #[test]
    fn free_view_toggles_between_active_and_suspended_and_keeps_the_observer() {
        let source = Camera::new(glam::Vec3::new(4.0, 40.0, -8.0), 0.5, -0.7);
        let mut free = FreeView::Off;

        assert!(free.toggle(&source), "首次按 F4 应进入快照视角");
        let observer = free.active_camera().expect("active view has a camera").clone();
        assert_eq!(observer.pitch, source.pitch, "快照视角只清除滚转，不改俯仰");
        assert_eq!(observer.yaw, source.yaw);

        assert!(!free.toggle(&source), "第二次按 F4 应关闭");
        assert!(free.active_camera().is_none(), "挂起时不再参与渲染");
        assert_eq!(
            free.camera_mut().expect("observer is retained").position,
            observer.position,
            "关闭后保留观察点"
        );

        assert!(free.toggle(&source), "第三次按 F4 直接回到同一个观察点");
        assert_eq!(free.active_camera().unwrap().position, observer.position);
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
            algorithm: crate::world::Algorithm::GenerationLod,
            mode: WorldMode::Play,
            height: 512,
            biome: Some(crate::world::terrain::Biome::Alpine),
            ..Default::default()
        };
        app.create_world_from_frontend(name.clone(), spec.clone());
        assert!(app.frontend.is_none(), "创建后直接进入世界");
        assert_eq!(app.world.height(), 512);
        assert_eq!(app.terrain_config.seed, 4242);
        assert_eq!(WorldSpec::load(&name).unwrap(), spec);

        app.return_to_title();
        assert!(app.frontend.is_some(), "保存并返回后回到标题页");
        assert!(app.graphics.is_none());

        app.load_world_from_frontend(name.clone());
        assert!(app.frontend.is_none(), "从标题页加载存档后进入世界");
        assert_eq!(app.world.height(), 512);
        assert_eq!(app.terrain_config.seed, 4242);

        app.return_to_title();
        WorldSpec::delete(&name).unwrap();

        let auto_name = format!("menu-auto-{}-{stamp}", std::process::id());
        let auto_spec = WorldSpec {
            height: 512,
            ..Default::default()
        };
        app.create_world_from_frontend(auto_name.clone(), auto_spec);
        let pinned = WorldSpec::load(&auto_name).unwrap().seed;
        assert!(pinned.is_some(), "空白种子应在创建时随机并固定");
        assert_eq!(app.terrain_config.seed, pinned.unwrap());
        app.return_to_title();
        WorldSpec::delete(&auto_name).unwrap();
    }
}

