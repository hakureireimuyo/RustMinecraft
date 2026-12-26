//! 标题主界面：顶部菜单栏、创建表单、存档浏览与设置页。
//!
//! 这里只维护界面状态并返回 [`FrontendAction`]。磁盘写入、随机种子固定和
//! 进入世界都由 [`crate::app::App`] 执行，这样界面布局可以在无 GPU 环境测试。

use winit::keyboard::KeyCode;

use crate::preview::Size;
use crate::render::hud::Hud;
use crate::settings::Settings;
use crate::ui::menu::Action;
use crate::world::Algorithm;
use crate::world::spec::{Mode as WorldMode, WorldSpec, valid_name};
use crate::world::surface::ColumnStep;
use crate::world::terrain::Biome;

const VW: f32 = 640.0;
const VH: f32 = 360.0;
const LOAD_ROWS: usize = 6;
const PREVIEW_SIZES: [u32; 3] = [1, 2, 4];
const HEIGHTS: [u16; 3] = [2048, 1024, 512];
const STEPS: [ColumnStep; 4] = [
    ColumnStep::Exact,
    ColumnStep::Two,
    ColumnStep::Four,
    ColumnStep::Eight,
];
const SETTINGS_ROWS: [Action; 12] = [
    Action::Lighting,
    Action::Atmosphere,
    Action::Aerial,
    Action::Hiz,
    Action::Shadows,
    Action::Parallax,
    Action::Surface,
    Action::Vsync,
    Action::Detail,
    Action::Distance,
    Action::Mode,
    Action::Generation,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tab {
    Play,
    Create,
    Load,
    Settings,
}

impl Tab {
    const ALL: [Self; 4] = [Self::Play, Self::Create, Self::Load, Self::Settings];

    fn label(self) -> &'static str {
        match self {
            Self::Play => "PLAY",
            Self::Create => "CREATE",
            Self::Load => "LOAD",
            Self::Settings => "SETTINGS",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum InputField {
    Name,
    Seed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ParamKind {
    Algorithm,
    Mode,
    Height,
    Biome,
    Size,
    Step,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Widget {
    Nav(Tab),
    Exit,
    HomeCreate,
    HomeLoad,
    HomeRecent(usize),
    Input(InputField),
    Param(ParamKind, i32),
    SubmitCreate,
    ResetCreate,
    LoadRow(usize),
    LoadPrev,
    LoadNext,
    RefreshLoads,
    Setting(Action, i32),
}

/// 主界面交给应用层执行的一次明确操作。
#[derive(Clone, Debug, PartialEq)]
pub enum FrontendAction {
    None,
    Quit,
    Create { name: String, spec: WorldSpec },
    Load(String),
    Setting(Action, i32),
}

#[derive(Clone, Debug)]
struct CreateForm {
    name: String,
    seed: String,
    algorithm: Algorithm,
    mode: WorldMode,
    height: u16,
    biome: Option<Biome>,
    size_multiplier: u32,
    generation_step: ColumnStep,
}

impl Default for CreateForm {
    fn default() -> Self {
        Self {
            name: String::new(),
            seed: String::new(),
            algorithm: Algorithm::Natural,
            mode: WorldMode::Play,
            height: crate::units::DEFAULT_WORLD_HEIGHT as u16,
            biome: None,
            size_multiplier: 1,
            generation_step: ColumnStep::Four,
        }
    }
}

impl CreateForm {
    fn cycle(&mut self, kind: ParamKind, direction: i32) {
        match kind {
            ParamKind::Algorithm => {
                self.algorithm = cycle_value(&Algorithm::ALL, self.algorithm, direction);
            }
            ParamKind::Mode => {
                self.mode = if self.mode == WorldMode::Play {
                    WorldMode::Preview
                } else {
                    WorldMode::Play
                };
            }
            ParamKind::Height => {
                self.height = cycle_value(&HEIGHTS, self.height, direction);
            }
            ParamKind::Biome if self.algorithm == Algorithm::Superflat => {}
            ParamKind::Biome => {
                let len = Biome::ALL.len() as i32;
                // -1 表示自动气候分布，0.. 对应 Biome::ALL。
                let mut index = self.biome.map_or(-1, |biome| biome.index() as i32);
                index = (index + 1 + direction).rem_euclid(len + 1) - 1;
                self.biome = (index >= 0).then(|| Biome::ALL[index as usize]);
            }
            ParamKind::Size => {
                self.size_multiplier = cycle_value(&PREVIEW_SIZES, self.size_multiplier, direction);
            }
            ParamKind::Step => {
                self.generation_step = cycle_value(&STEPS, self.generation_step, direction);
            }
        }
    }

    fn value_label(&self, kind: ParamKind) -> String {
        match kind {
            ParamKind::Algorithm => self.algorithm.name().to_ascii_uppercase(),
            ParamKind::Mode => self.mode.name().to_ascii_uppercase(),
            ParamKind::Height => format!("{} BLOCKS", self.height),
            ParamKind::Biome if self.algorithm == Algorithm::Superflat => "FLAT".into(),
            ParamKind::Biome => self.biome.map_or_else(
                || "AUTO / CLIMATE".into(),
                |biome| biome.name().to_ascii_uppercase(),
            ),
            ParamKind::Size => format!(
                "{}x / {} BLOCKS",
                self.size_multiplier,
                self.size_multiplier * 256
            ),
            ParamKind::Step => format!("{}  /  SAMPLE STEP", self.generation_step.step()),
        }
    }

    fn build_spec(&self) -> Result<WorldSpec, String> {
        let name = self.name.trim();
        if !valid_name(name) {
            return Err("NAME: 1-32 ASCII LETTERS, DIGITS, - OR _".into());
        }
        let seed = if self.seed.trim().is_empty() {
            None
        } else {
            Some(
                self.seed
                    .trim()
                    .parse::<u32>()
                    .map_err(|_| "SEED: USE A NUMBER FROM 0 TO 4294967295".to_string())?,
            )
        };
        let size = Size::from_multiplier(self.size_multiplier).map_err(str::to_owned)?;
        Ok(WorldSpec {
            seed,
            algorithm: self.algorithm,
            map: None,
            mode: self.mode,
            size,
            generation_step: self.generation_step,
            height: self.height,
            biome: self
                .biome
                .filter(|_| self.algorithm != Algorithm::Superflat),
        })
    }
}

fn cycle_value<T: Copy + PartialEq>(values: &[T], current: T, direction: i32) -> T {
    let index = values.iter().position(|&v| v == current).unwrap_or(0) as i32;
    let next = (index + direction).rem_euclid(values.len() as i32) as usize;
    values[next]
}

#[derive(Clone, Debug)]
struct LoadEntry {
    name: String,
    spec: Option<WorldSpec>,
    error: Option<String>,
}

/// 标题页状态。所有布局都以 640×360 的虚拟画布计算，再等比缩放到窗口。
pub struct Frontend {
    tab: Tab,
    focused: Option<InputField>,
    form: CreateForm,
    worlds: Vec<LoadEntry>,
    page: usize,
    error: Option<String>,
}

impl Frontend {
    pub fn new() -> Self {
        let mut frontend = Self {
            tab: Tab::Play,
            focused: None,
            form: CreateForm::default(),
            worlds: Vec::new(),
            page: 0,
            error: None,
        };
        frontend.refresh_worlds();
        frontend.assign_default_name();
        frontend
    }

    pub fn set_error(&mut self, error: impl Into<String>) {
        self.error = Some(display_error(&error.into()));
    }

    pub fn refresh_worlds(&mut self) {
        self.worlds = WorldSpec::names()
            .into_iter()
            .map(|name| {
                match WorldSpec::load(&name).and_then(|spec| {
                    spec.map_kind()?;
                    Ok(spec)
                }) {
                    Ok(spec) => LoadEntry {
                        name,
                        spec: Some(spec),
                        error: None,
                    },
                    Err(error) => LoadEntry {
                        name,
                        spec: None,
                        error: Some(display_error(&error)),
                    },
                }
            })
            .collect();
        let pages = self.page_count();
        self.page = self.page.min(pages.saturating_sub(1));
        if self.form.name.is_empty() {
            self.assign_default_name();
        }
    }

    fn assign_default_name(&mut self) {
        for index in 1..=9999 {
            let candidate = if index == 1 {
                "world".to_string()
            } else {
                format!("world-{index}")
            };
            if !self.worlds.iter().any(|entry| entry.name == candidate) {
                self.form.name = candidate;
                return;
            }
        }
        self.form.name = "world".into();
    }

    fn valid_world_count(&self) -> usize {
        self.worlds
            .iter()
            .filter(|entry| entry.spec.is_some())
            .count()
    }

    fn page_count(&self) -> usize {
        self.worlds.len().max(1).div_ceil(LOAD_ROWS)
    }

    fn switch_tab(&mut self, tab: Tab) {
        self.tab = tab;
        self.focused = None;
        self.error = None;
        if tab == Tab::Load {
            self.refresh_worlds();
        }
    }

    pub fn on_text(&mut self, text: &str) {
        let Some(field) = self.focused else {
            return;
        };
        for ch in text.chars() {
            if !ch.is_ascii() || ch.is_control() {
                continue;
            }
            match field {
                InputField::Name if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' => {
                    if self.form.name.len() < 32 {
                        self.form.name.push(ch);
                        self.error = None;
                    }
                }
                InputField::Seed if ch.is_ascii_digit() => {
                    if self.form.seed.len() < 10 {
                        self.form.seed.push(ch);
                        self.error = None;
                    }
                }
                _ => {}
            }
        }
    }

    pub fn on_key(&mut self, code: KeyCode, repeat: bool) -> FrontendAction {
        if self.focused.is_some() {
            match code {
                KeyCode::Backspace => {
                    match self.focused {
                        Some(InputField::Name) => {
                            self.form.name.pop();
                        }
                        Some(InputField::Seed) => {
                            self.form.seed.pop();
                        }
                        None => {}
                    }
                    self.error = None;
                }
                KeyCode::Tab | KeyCode::ArrowDown if !repeat => {
                    self.focused = match self.focused {
                        Some(InputField::Name) => Some(InputField::Seed),
                        _ => Some(InputField::Name),
                    };
                }
                KeyCode::ArrowUp if !repeat => {
                    self.focused = match self.focused {
                        Some(InputField::Name) => Some(InputField::Seed),
                        _ => Some(InputField::Name),
                    };
                }
                KeyCode::Escape if !repeat => self.focused = None,
                KeyCode::Enter | KeyCode::NumpadEnter if !repeat => {
                    self.focused = None;
                    return self.submit_create();
                }
                _ => {}
            }
            return FrontendAction::None;
        }

        match code {
            KeyCode::Tab if !repeat => {
                let index = Tab::ALL
                    .iter()
                    .position(|&tab| tab == self.tab)
                    .unwrap_or(0);
                self.switch_tab(Tab::ALL[(index + 1) % Tab::ALL.len()]);
            }
            KeyCode::Escape if !repeat && self.tab != Tab::Play => self.switch_tab(Tab::Play),
            KeyCode::Enter | KeyCode::NumpadEnter if !repeat && self.tab == Tab::Create => {
                return self.submit_create();
            }
            _ => {}
        }
        FrontendAction::None
    }

    pub fn on_click(&mut self, screen: (u32, u32), cursor: (f64, f64)) -> FrontendAction {
        let Some(widget) = self.hit(screen, cursor) else {
            self.focused = None;
            return FrontendAction::None;
        };
        match widget {
            Widget::Nav(tab) => {
                self.switch_tab(tab);
                FrontendAction::None
            }
            Widget::Exit => FrontendAction::Quit,
            Widget::HomeCreate => {
                self.switch_tab(Tab::Create);
                FrontendAction::None
            }
            Widget::HomeLoad => {
                self.switch_tab(Tab::Load);
                FrontendAction::None
            }
            Widget::HomeRecent(index) => {
                if let Some(entry) = self.worlds.get(index)
                    && entry.spec.is_some()
                {
                    return FrontendAction::Load(entry.name.clone());
                }
                FrontendAction::None
            }
            Widget::Input(field) => {
                self.focused = Some(field);
                self.error = None;
                FrontendAction::None
            }
            Widget::Param(kind, direction) => {
                self.focused = None;
                self.form.cycle(kind, direction);
                self.error = None;
                FrontendAction::None
            }
            Widget::SubmitCreate => self.submit_create(),
            Widget::ResetCreate => {
                let worlds = std::mem::take(&mut self.worlds);
                self.form = CreateForm::default();
                self.worlds = worlds;
                self.assign_default_name();
                self.focused = None;
                self.error = None;
                FrontendAction::None
            }
            Widget::LoadRow(index) => {
                self.focused = None;
                match self.worlds.get(index) {
                    Some(LoadEntry {
                        name,
                        spec: Some(_),
                        ..
                    }) => FrontendAction::Load(name.clone()),
                    Some(entry) => {
                        self.error = entry.error.clone();
                        FrontendAction::None
                    }
                    None => FrontendAction::None,
                }
            }
            Widget::LoadPrev => {
                self.page = self.page.saturating_sub(1);
                FrontendAction::None
            }
            Widget::LoadNext => {
                self.page = (self.page + 1).min(self.page_count().saturating_sub(1));
                FrontendAction::None
            }
            Widget::RefreshLoads => {
                self.refresh_worlds();
                self.error = None;
                FrontendAction::None
            }
            Widget::Setting(action, direction) => {
                self.focused = None;
                FrontendAction::Setting(action, direction)
            }
        }
    }

    fn submit_create(&mut self) -> FrontendAction {
        let name = self.form.name.trim().to_ascii_lowercase();
        if self.worlds.iter().any(|entry| entry.name == name) {
            self.error = Some("A SAVE WITH THIS NAME ALREADY EXISTS".into());
            return FrontendAction::None;
        }
        match self.form.build_spec() {
            Ok(spec) => {
                self.error = None;
                FrontendAction::Create { name, spec }
            }
            Err(error) => {
                self.error = Some(error);
                FrontendAction::None
            }
        }
    }

    fn hit(&self, screen: (u32, u32), cursor: (f64, f64)) -> Option<Widget> {
        let canvas = Canvas::new(screen);
        let (x, y) = canvas.to_virtual(cursor)?;
        self.widget_rects()
            .into_iter()
            .find(|(rect, _)| rect.contains(x, y))
            .map(|(_, widget)| widget)
    }

    fn widget_rects(&self) -> Vec<(Rect, Widget)> {
        let mut widgets = Vec::new();
        for (index, tab) in Tab::ALL.into_iter().enumerate() {
            widgets.push((
                Rect::new(176.0 + index as f32 * 79.0, 5.0, 74.0, 25.0),
                Widget::Nav(tab),
            ));
        }
        widgets.push((Rect::new(568.0, 5.0, 54.0, 25.0), Widget::Exit));

        match self.tab {
            Tab::Play => {
                widgets.push((Rect::new(40.0, 211.0, 238.0, 30.0), Widget::HomeCreate));
                widgets.push((Rect::new(40.0, 249.0, 238.0, 30.0), Widget::HomeLoad));
                for (slot, (index, entry)) in self
                    .worlds
                    .iter()
                    .enumerate()
                    .filter(|(_, entry)| entry.spec.is_some())
                    .take(3)
                    .enumerate()
                {
                    let _ = entry;
                    widgets.push((
                        Rect::new(316.0, 92.0 + slot as f32 * 62.0, 288.0, 52.0),
                        Widget::HomeRecent(index),
                    ));
                }
            }
            Tab::Create => {
                widgets.push((
                    Rect::new(40.0, 84.0, 260.0, 23.0),
                    Widget::Input(InputField::Name),
                ));
                widgets.push((
                    Rect::new(40.0, 123.0, 260.0, 23.0),
                    Widget::Input(InputField::Seed),
                ));
                for (kind, rect) in param_rects() {
                    let half = rect.w / 2.0;
                    widgets.push((
                        Rect::new(rect.x, rect.y, half, rect.h),
                        Widget::Param(kind, -1),
                    ));
                    widgets.push((
                        Rect::new(rect.x + half, rect.y, half, rect.h),
                        Widget::Param(kind, 1),
                    ));
                }
                widgets.push((Rect::new(40.0, 304.0, 132.0, 23.0), Widget::ResetCreate));
                widgets.push((Rect::new(382.0, 304.0, 218.0, 23.0), Widget::SubmitCreate));
            }
            Tab::Load => {
                let start = self.page * LOAD_ROWS;
                for slot in 0..LOAD_ROWS {
                    let index = start + slot;
                    if index >= self.worlds.len() {
                        break;
                    }
                    widgets.push((
                        Rect::new(34.0, 84.0 + slot as f32 * 34.0, 582.0, 32.0),
                        Widget::LoadRow(index),
                    ));
                }
                widgets.push((Rect::new(34.0, 302.0, 96.0, 22.0), Widget::RefreshLoads));
                if self.page > 0 {
                    widgets.push((Rect::new(218.0, 302.0, 90.0, 22.0), Widget::LoadPrev));
                }
                if self.page + 1 < self.page_count() {
                    widgets.push((Rect::new(318.0, 302.0, 90.0, 22.0), Widget::LoadNext));
                }
            }
            Tab::Settings => {
                for (index, action) in SETTINGS_ROWS.into_iter().enumerate() {
                    let y = 82.0 + index as f32 * 21.0;
                    let half = 166.0;
                    widgets.push((Rect::new(154.0, y, half, 19.0), Widget::Setting(action, -1)));
                    widgets.push((
                        Rect::new(154.0 + half, y, half, 19.0),
                        Widget::Setting(action, 1),
                    ));
                }
            }
        }
        widgets
    }
}

impl Default for Frontend {
    fn default() -> Self {
        Self::new()
    }
}

fn param_rects() -> [(ParamKind, Rect); 6] {
    [
        (ParamKind::Algorithm, Rect::new(160.0, 154.0, 154.0, 22.0)),
        (ParamKind::Mode, Rect::new(160.0, 182.0, 154.0, 22.0)),
        (ParamKind::Height, Rect::new(160.0, 210.0, 154.0, 22.0)),
        (ParamKind::Biome, Rect::new(160.0, 238.0, 154.0, 22.0)),
        (ParamKind::Size, Rect::new(440.0, 154.0, 154.0, 22.0)),
        (ParamKind::Step, Rect::new(440.0, 182.0, 154.0, 22.0)),
    ]
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Rect {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

impl Rect {
    const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    fn contains(self, x: f32, y: f32) -> bool {
        (self.x..self.x + self.w).contains(&x) && (self.y..self.y + self.h).contains(&y)
    }
}

#[derive(Clone, Copy)]
struct Canvas {
    ox: f32,
    oy: f32,
    scale: f32,
    width: f32,
    height: f32,
}

impl Canvas {
    fn new((width, height): (u32, u32)) -> Self {
        let width = width.max(1) as f32;
        let height = height.max(1) as f32;
        let scale = (width / VW).min(height / VH).max(0.1);
        Self {
            ox: (width - VW * scale) * 0.5,
            oy: (height - VH * scale) * 0.5,
            scale,
            width,
            height,
        }
    }

    fn to_virtual(self, cursor: (f64, f64)) -> Option<(f32, f32)> {
        let x = (cursor.0 as f32 - self.ox) / self.scale;
        let y = (cursor.1 as f32 - self.oy) / self.scale;
        ((0.0..VW).contains(&x) && (0.0..VH).contains(&y)).then_some((x, y))
    }

    fn px(self, x: f32) -> f32 {
        self.ox + x * self.scale
    }

    fn py(self, y: f32) -> f32 {
        self.oy + y * self.scale
    }
}

/// 绘制主界面所需的只读设置与鼠标位置。
pub struct FrontendView<'a> {
    pub state: &'a mut Frontend,
    pub settings: &'a Settings,
    pub cursor: Option<(f64, f64)>,
}

pub fn draw(hud: &mut Hud, screen: (u32, u32), view: FrontendView<'_>) {
    let canvas = Canvas::new(screen);
    let state = view.state;
    let hovered = view.cursor.and_then(|cursor| state.hit(screen, cursor));

    draw_backdrop(hud, canvas);
    draw_nav(hud, canvas, state, hovered);
    match state.tab {
        Tab::Play => draw_play(hud, canvas, state, hovered),
        Tab::Create => draw_create(hud, canvas, state, view.settings, hovered),
        Tab::Load => draw_load(hud, canvas, state, hovered),
        Tab::Settings => draw_settings(hud, canvas, view.settings, hovered),
    }
    draw_footer(hud, canvas, state);
}

fn draw_backdrop(hud: &mut Hud, c: Canvas) {
    hud.rect(0.0, 0.0, c.width, c.height, [0.015, 0.022, 0.035, 1.0]);
    let top = [0.025, 0.055, 0.105];
    let horizon = [0.115, 0.265, 0.32];
    let bands = 24;
    for band in 0..bands {
        let t = band as f32 / (bands - 1) as f32;
        let color = [
            top[0] + (horizon[0] - top[0]) * t,
            top[1] + (horizon[1] - top[1]) * t,
            top[2] + (horizon[2] - top[2]) * t,
            1.0,
        ];
        let y = c.py(band as f32 * VH / bands as f32);
        let y1 = c.py((band + 1) as f32 * VH / bands as f32 + 0.5);
        hud.rect(0.0, y, c.width, y1 - y, color);
    }

    // 像素太阳与薄云，给标题页一个明确的昼间地平线。
    for (dx, dy, color) in [
        (0.0, 0.0, [1.0, 0.76, 0.32, 0.12]),
        (10.0, 10.0, [1.0, 0.76, 0.32, 0.22]),
        (20.0, 20.0, [1.0, 0.86, 0.55, 0.95]),
    ] {
        let size = 84.0 - dx * 0.5;
        vrect(hud, c, Rect::new(448.0 + dx, 70.0 + dy, size, size), color);
    }
    for (x, y, w) in [
        (366.0, 114.0, 54.0),
        (420.0, 122.0, 38.0),
        (492.0, 122.0, 64.0),
        (80.0, 108.0, 48.0),
        (122.0, 100.0, 52.0),
        (174.0, 108.0, 34.0),
    ] {
        vrect(hud, c, Rect::new(x, y, w, 7.0), [0.72, 0.86, 0.9, 0.16]);
        vrect(
            hud,
            c,
            Rect::new(x + 8.0, y + 5.0, w - 16.0, 5.0),
            [0.72, 0.86, 0.9, 0.12],
        );
    }

    let layers = [
        (212.0, 48.0, [0.026, 0.085, 0.12, 0.92], 3usize),
        (250.0, 42.0, [0.028, 0.10, 0.105, 1.0], 11),
        (288.0, 32.0, [0.025, 0.075, 0.065, 1.0], 23),
    ];
    for (layer, (base, amplitude, color, seed)) in layers.into_iter().enumerate() {
        let step = 16.0;
        let cols = 40;
        for i in 0..cols {
            let pattern = ((i * 7 + seed + layer * 5) % 13) as f32;
            let triangle = 1.0 - ((pattern / 12.0) * 2.0 - 1.0).abs();
            let bump = ((i + layer * 3) % 5) as f32 * 2.0;
            let y = base - triangle * amplitude - bump;
            vrect(
                hud,
                c,
                Rect::new(i as f32 * step - 2.0, y, step + 1.0, VH - y),
                color,
            );
            vrect(
                hud,
                c,
                Rect::new(i as f32 * step - 2.0, y, step + 1.0, 2.0),
                [color[0] + 0.05, color[1] + 0.09, color[2] + 0.07, 0.42],
            );
        }
    }
}

fn draw_nav(hud: &mut Hud, c: Canvas, state: &Frontend, hovered: Option<Widget>) {
    vrect(
        hud,
        c,
        Rect::new(0.0, 0.0, VW, 36.0),
        [0.012, 0.02, 0.03, 0.94],
    );
    vrect(
        hud,
        c,
        Rect::new(0.0, 35.0, VW, 1.0),
        [0.69, 0.56, 0.25, 0.55],
    );
    vrect(
        hud,
        c,
        Rect::new(16.0, 9.0, 8.0, 16.0),
        [0.93, 0.72, 0.28, 1.0],
    );
    vrect(
        hud,
        c,
        Rect::new(19.0, 13.0, 8.0, 8.0),
        [0.17, 0.33, 0.27, 1.0],
    );
    vtext_shadow(
        hud,
        c,
        29.0,
        12.0,
        1.22,
        [0.98, 0.93, 0.8, 1.0],
        "MINECRAFT",
    );

    for (index, tab) in Tab::ALL.into_iter().enumerate() {
        let rect = Rect::new(176.0 + index as f32 * 79.0, 5.0, 74.0, 25.0);
        let active = state.tab == tab;
        let hover = hovered == Some(Widget::Nav(tab));
        let color = if active {
            [0.76, 0.57, 0.22, 1.0]
        } else if hover {
            [0.16, 0.25, 0.31, 0.96]
        } else {
            [0.055, 0.085, 0.115, 0.86]
        };
        vrect(hud, c, rect, color);
        if active {
            vrect(
                hud,
                c,
                Rect::new(rect.x, 28.0, rect.w, 2.0),
                [1.0, 0.85, 0.45, 1.0],
            );
        }
        let ink = if active {
            [0.06, 0.055, 0.035, 1.0]
        } else {
            [0.9, 0.92, 0.9, 1.0]
        };
        centered(hud, c, rect, tab.label(), 0.82, ink);
    }
    let exit = Rect::new(568.0, 5.0, 54.0, 25.0);
    vrect(
        hud,
        c,
        exit,
        if hovered == Some(Widget::Exit) {
            [0.48, 0.16, 0.14, 1.0]
        } else {
            [0.12, 0.075, 0.075, 0.92]
        },
    );
    centered(hud, c, exit, "EXIT", 0.78, [0.98, 0.88, 0.84, 1.0]);
}

fn draw_play(hud: &mut Hud, c: Canvas, state: &Frontend, hovered: Option<Widget>) {
    panel(hud, c, Rect::new(24.0, 48.0, 272.0, 272.0));
    panel(hud, c, Rect::new(306.0, 48.0, 310.0, 272.0));

    vrect(
        hud,
        c,
        Rect::new(40.0, 64.0, 60.0, 3.0),
        [0.93, 0.71, 0.28, 1.0],
    );
    vtext_shadow(
        hud,
        c,
        40.0,
        75.0,
        2.55,
        [1.0, 0.93, 0.76, 1.0],
        "MINECRAFT",
    );
    vtext(
        hud,
        c,
        41.0,
        104.0,
        0.82,
        [0.61, 0.82, 0.86, 1.0],
        "VOXEL WORLD EXPLORER",
    );
    vtext(
        hud,
        c,
        41.0,
        137.0,
        0.72,
        [0.84, 0.88, 0.87, 1.0],
        "PROCEDURAL TERRAIN. BOUNDLESS HORIZONS.",
    );
    vtext(
        hud,
        c,
        41.0,
        153.0,
        0.72,
        [0.68, 0.75, 0.77, 1.0],
        "CREATE A SEED. CHOOSE A BIOME. EXPLORE.",
    );
    vtext(
        hud,
        c,
        41.0,
        184.0,
        0.76,
        [0.96, 0.78, 0.38, 1.0],
        &format!("SAVED WORLDS: {}", state.valid_world_count()),
    );
    button(
        hud,
        c,
        Rect::new(40.0, 211.0, 238.0, 30.0),
        "CREATE NEW WORLD",
        hovered == Some(Widget::HomeCreate),
        true,
        false,
        0.96,
    );
    button(
        hud,
        c,
        Rect::new(40.0, 249.0, 238.0, 30.0),
        "LOAD SAVED WORLD",
        hovered == Some(Widget::HomeLoad),
        false,
        false,
        0.96,
    );

    vtext(
        hud,
        c,
        324.0,
        64.0,
        1.02,
        [0.98, 0.9, 0.72, 1.0],
        "RECENT WORLDS",
    );
    vrect(
        hud,
        c,
        Rect::new(324.0, 78.0, 274.0, 1.0),
        [0.45, 0.42, 0.31, 0.55],
    );
    let valid: Vec<(usize, &LoadEntry)> = state
        .worlds
        .iter()
        .enumerate()
        .filter(|(_, entry)| entry.spec.is_some())
        .collect();
    if valid.is_empty() {
        vtext(
            hud,
            c,
            344.0,
            150.0,
            0.86,
            [0.76, 0.82, 0.83, 1.0],
            "NO SAVED WORLDS YET",
        );
        vtext(
            hud,
            c,
            330.0,
            169.0,
            0.68,
            [0.54, 0.62, 0.64, 1.0],
            "START WITH CREATE NEW WORLD",
        );
    } else {
        for (slot, (index, entry)) in valid.into_iter().take(3).enumerate() {
            let rect = Rect::new(316.0, 92.0 + slot as f32 * 62.0, 288.0, 52.0);
            let hover = hovered == Some(Widget::HomeRecent(index));
            vrect(
                hud,
                c,
                rect,
                if hover {
                    [0.13, 0.23, 0.27, 0.96]
                } else {
                    [0.055, 0.085, 0.105, 0.9]
                },
            );
            vrect(
                hud,
                c,
                Rect::new(rect.x, rect.y, 3.0, rect.h),
                [0.9, 0.68, 0.27, 1.0],
            );
            vtext(
                hud,
                c,
                rect.x + 13.0,
                rect.y + 9.0,
                0.96,
                [0.98; 4],
                &entry.name,
            );
            let summary = entry.spec.as_ref().map(world_summary).unwrap_or_default();
            vtext(
                hud,
                c,
                rect.x + 13.0,
                rect.y + 29.0,
                0.66,
                [0.68, 0.77, 0.79, 1.0],
                &truncate(&summary, 47),
            );
            vtext(
                hud,
                c,
                rect.x + rect.w - 52.0,
                rect.y + 9.0,
                0.65,
                [0.95, 0.76, 0.34, 1.0],
                "LOAD",
            );
        }
    }
}

fn draw_create(
    hud: &mut Hud,
    c: Canvas,
    state: &Frontend,
    settings: &Settings,
    hovered: Option<Widget>,
) {
    let _ = settings;
    panel(hud, c, Rect::new(24.0, 42.0, 592.0, 292.0));
    vtext_shadow(
        hud,
        c,
        40.0,
        51.0,
        1.38,
        [1.0, 0.92, 0.74, 1.0],
        "CREATE NEW WORLD",
    );
    vtext(
        hud,
        c,
        448.0,
        55.0,
        0.68,
        [0.61, 0.75, 0.79, 1.0],
        "CONFIGURE BEFORE GENERATION",
    );

    vtext(
        hud,
        c,
        40.0,
        73.0,
        0.72,
        [0.75, 0.82, 0.84, 1.0],
        "WORLD NAME",
    );
    draw_input(
        hud,
        c,
        Rect::new(40.0, 84.0, 260.0, 23.0),
        &state.form.name,
        state.focused == Some(InputField::Name),
        "WORLD NAME",
    );
    vtext(
        hud,
        c,
        40.0,
        112.0,
        0.72,
        [0.75, 0.82, 0.84, 1.0],
        "SEED  /  BLANK = RANDOM",
    );
    draw_input(
        hud,
        c,
        Rect::new(40.0, 123.0, 260.0, 23.0),
        &state.form.seed,
        state.focused == Some(InputField::Seed),
        "RANDOM SEED",
    );

    let labels = [
        (ParamKind::Algorithm, "GENERATION", 40.0, 154.0),
        (ParamKind::Mode, "DEFAULT MODE", 40.0, 182.0),
        (ParamKind::Height, "WORLD HEIGHT", 40.0, 210.0),
        (ParamKind::Biome, "BIOME", 40.0, 238.0),
        (ParamKind::Size, "PREVIEW SIZE", 320.0, 154.0),
        (ParamKind::Step, "PREVIEW LOD", 320.0, 182.0),
    ];
    for (kind, label, x, y) in labels {
        vtext(hud, c, x, y + 7.0, 0.68, [0.68, 0.77, 0.79, 1.0], label);
        let rect = param_rects()
            .into_iter()
            .find_map(|(candidate, rect)| (candidate == kind).then_some(rect))
            .unwrap();
        let left_hover = hovered == Some(Widget::Param(kind, -1));
        let right_hover = hovered == Some(Widget::Param(kind, 1));
        vrect(
            hud,
            c,
            rect,
            if left_hover || right_hover {
                [0.12, 0.22, 0.27, 0.98]
            } else {
                [0.065, 0.095, 0.12, 0.96]
            },
        );
        vrect(
            hud,
            c,
            Rect::new(rect.x, rect.y + rect.h - 1.0, rect.w, 1.0),
            [0.22, 0.33, 0.37, 1.0],
        );
        vtext(
            hud,
            c,
            rect.x + 7.0,
            rect.y + 8.0,
            0.7,
            [0.95, 0.74, 0.31, 1.0],
            "<",
        );
        centered(
            hud,
            c,
            rect,
            &state.form.value_label(kind),
            0.69,
            [0.93, 0.95, 0.91, 1.0],
        );
        vtext(
            hud,
            c,
            rect.x + rect.w - 12.0,
            rect.y + 8.0,
            0.7,
            [0.95, 0.74, 0.31, 1.0],
            ">",
        );
    }

    vrect(
        hud,
        c,
        Rect::new(320.0, 216.0, 274.0, 68.0),
        [0.035, 0.06, 0.075, 0.78],
    );
    vtext(
        hud,
        c,
        331.0,
        225.0,
        0.7,
        [0.76, 0.82, 0.82, 1.0],
        "WORLD PROFILE",
    );
    let seed_note = if state.form.seed.is_empty() {
        "RANDOM, PINNED AT CREATION"
    } else {
        "FIXED BY YOU"
    };
    vtext(
        hud,
        c,
        331.0,
        242.0,
        0.65,
        [0.58, 0.69, 0.72, 1.0],
        &format!("SEED: {seed_note}"),
    );
    let mode_note = if state.form.mode == WorldMode::Preview {
        "PREVIEW LIMITS THE MAP TO A FIXED AREA"
    } else {
        "PLAY STREAMS TERRAIN AROUND THE PLAYER"
    };
    vtext(
        hud,
        c,
        331.0,
        257.0,
        0.62,
        [0.58, 0.69, 0.72, 1.0],
        mode_note,
    );
    vtext(
        hud,
        c,
        331.0,
        271.0,
        0.6,
        [0.45, 0.58, 0.6, 0.95],
        "ARCHIVE: MCWL V3 BINARY",
    );

    if let Some(error) = &state.error {
        vtext(
            hud,
            c,
            40.0,
            292.0,
            0.66,
            [1.0, 0.46, 0.4, 1.0],
            &truncate(error, 92),
        );
    } else {
        let biome = state.form.value_label(ParamKind::Biome);
        let summary = format!(
            "{} | {} | {} | {} | SEED: {}",
            state.form.algorithm.name(),
            state.form.mode.name(),
            state.form.height,
            biome,
            if state.form.seed.is_empty() {
                "RANDOM"
            } else {
                &state.form.seed
            }
        );
        vtext(
            hud,
            c,
            40.0,
            292.0,
            0.68,
            [0.7, 0.8, 0.79, 1.0],
            &truncate(&summary, 105),
        );
    }
    button(
        hud,
        c,
        Rect::new(40.0, 304.0, 132.0, 23.0),
        "RESET",
        hovered == Some(Widget::ResetCreate),
        false,
        false,
        0.74,
    );
    button(
        hud,
        c,
        Rect::new(382.0, 304.0, 218.0, 23.0),
        "CREATE AND ENTER WORLD",
        hovered == Some(Widget::SubmitCreate),
        true,
        false,
        0.82,
    );
}

fn draw_load(hud: &mut Hud, c: Canvas, state: &Frontend, hovered: Option<Widget>) {
    panel(hud, c, Rect::new(24.0, 42.0, 592.0, 292.0));
    vtext_shadow(
        hud,
        c,
        40.0,
        51.0,
        1.38,
        [1.0, 0.92, 0.74, 1.0],
        "LOAD WORLD",
    );
    if state.worlds.is_empty() {
        vtext(
            hud,
            c,
            194.0,
            146.0,
            0.92,
            [0.78, 0.83, 0.82, 1.0],
            "NO SAVED WORLDS FOUND",
        );
        vtext(
            hud,
            c,
            188.0,
            168.0,
            0.7,
            [0.57, 0.66, 0.68, 1.0],
            "OPEN CREATE TO START A NEW WORLD",
        );
    } else {
        let start = state.page * LOAD_ROWS;
        for slot in 0..LOAD_ROWS {
            let index = start + slot;
            let Some(entry) = state.worlds.get(index) else {
                break;
            };
            let rect = Rect::new(34.0, 84.0 + slot as f32 * 34.0, 582.0, 32.0);
            let hover = hovered == Some(Widget::LoadRow(index));
            let valid = entry.spec.is_some();
            let fill = if hover && valid {
                [0.12, 0.23, 0.27, 0.97]
            } else if valid {
                [0.055, 0.09, 0.11, 0.93]
            } else {
                [0.125, 0.065, 0.065, 0.92]
            };
            vrect(hud, c, rect, fill);
            vrect(
                hud,
                c,
                Rect::new(rect.x, rect.y, 3.0, rect.h),
                if valid {
                    [0.91, 0.69, 0.28, 1.0]
                } else {
                    [0.86, 0.31, 0.28, 1.0]
                },
            );
            vtext(
                hud,
                c,
                rect.x + 13.0,
                rect.y + 7.0,
                0.92,
                [0.98, 0.95, 0.86, 1.0],
                &entry.name,
            );
            if let Some(spec) = &entry.spec {
                vtext(
                    hud,
                    c,
                    rect.x + 148.0,
                    rect.y + 12.0,
                    0.68,
                    [0.67, 0.77, 0.79, 1.0],
                    &truncate(&world_summary(spec), 79),
                );
                let button_rect = Rect::new(rect.x + 496.0, rect.y + 5.0, 76.0, 22.0);
                button(hud, c, button_rect, "LOAD", hover, true, false, 0.72);
            } else {
                let error = entry.error.as_deref().unwrap_or("CORRUPT ARCHIVE");
                vtext(
                    hud,
                    c,
                    rect.x + 148.0,
                    rect.y + 12.5,
                    0.65,
                    [1.0, 0.56, 0.5, 1.0],
                    &truncate(&format!("DAMAGED: {error}"), 82),
                );
            }
        }
    }

    if let Some(error) = &state.error {
        vtext(
            hud,
            c,
            140.0,
            308.0,
            0.64,
            [1.0, 0.46, 0.4, 1.0],
            &truncate(error, 65),
        );
    }
    button(
        hud,
        c,
        Rect::new(34.0, 302.0, 96.0, 22.0),
        "REFRESH",
        hovered == Some(Widget::RefreshLoads),
        false,
        false,
        0.68,
    );
    if state.page > 0 {
        button(
            hud,
            c,
            Rect::new(218.0, 302.0, 90.0, 22.0),
            "< PREV",
            hovered == Some(Widget::LoadPrev),
            false,
            false,
            0.68,
        );
    }
    if state.page + 1 < state.page_count() {
        button(
            hud,
            c,
            Rect::new(318.0, 302.0, 90.0, 22.0),
            "NEXT >",
            hovered == Some(Widget::LoadNext),
            false,
            false,
            0.68,
        );
    }
    vtext(
        hud,
        c,
        436.0,
        309.0,
        0.68,
        [0.68, 0.76, 0.77, 1.0],
        &format!(
            "PAGE {} / {}  |  {} WORLDS",
            state.page + 1,
            state.page_count(),
            state.worlds.len()
        ),
    );
}

fn draw_settings(hud: &mut Hud, c: Canvas, settings: &Settings, hovered: Option<Widget>) {
    panel(hud, c, Rect::new(112.0, 42.0, 416.0, 292.0));
    vtext_shadow(
        hud,
        c,
        154.0,
        51.0,
        1.38,
        [1.0, 0.92, 0.74, 1.0],
        "GAME SETTINGS",
    );
    vtext(
        hud,
        c,
        380.0,
        55.0,
        0.64,
        [0.61, 0.75, 0.79, 1.0],
        "SAVED AUTOMATICALLY",
    );
    for (index, action) in SETTINGS_ROWS.into_iter().enumerate() {
        let y = 82.0 + index as f32 * 21.0;
        let disabled = action.needs_enhanced_lighting() && !settings.enhanced_lighting;
        let hover = hovered == Some(Widget::Setting(action, -1))
            || hovered == Some(Widget::Setting(action, 1));
        vrect(
            hud,
            c,
            Rect::new(154.0, y, 332.0, 19.0),
            if hover && !disabled {
                [0.16, 0.31, 0.38, 0.96]
            } else {
                [0.055, 0.085, 0.105, 0.94]
            },
        );
        vrect(
            hud,
            c,
            Rect::new(154.0, y, 3.0, 19.0),
            [0.85, 0.63, 0.25, if disabled { 0.25 } else { 0.9 }],
        );
        let label = action.label(settings, true);
        let ink = if disabled {
            [0.46, 0.49, 0.5, 1.0]
        } else {
            [0.92, 0.94, 0.9, 1.0]
        };
        centered(hud, c, Rect::new(154.0, y, 332.0, 19.0), &label, 0.74, ink);
        if !disabled && !label.starts_with('<') {
            vtext(hud, c, 164.0, y + 6.0, 0.68, [0.94, 0.72, 0.31, 0.8], "<");
            vtext(hud, c, 470.0, y + 6.0, 0.68, [0.94, 0.72, 0.31, 0.8], ">");
        }
    }
    vtext(
        hud,
        c,
        154.0,
        316.0,
        0.62,
        [0.5, 0.6, 0.62, 1.0],
        "ENHANCED LIGHTING ENABLES ATMOSPHERE, SHADOWS, PARALLAX AND SURFACE",
    );
}

fn draw_footer(hud: &mut Hud, c: Canvas, state: &Frontend) {
    vrect(
        hud,
        c,
        Rect::new(0.0, 338.0, VW, 22.0),
        [0.012, 0.02, 0.03, 0.95],
    );
    vrect(
        hud,
        c,
        Rect::new(0.0, 338.0, VW, 1.0),
        [0.4, 0.37, 0.27, 0.55],
    );
    let hint = match state.tab {
        Tab::Play => "CLICK A MENU OR WORLD TO BEGIN  |  TAB: SWITCH SECTION",
        Tab::Create => {
            if state.focused.is_some() {
                "TYPE TO EDIT  |  TAB: NEXT FIELD  |  ENTER: CREATE  |  ESC: DONE"
            } else {
                "CLICK A FIELD OR VALUE  |  TAB: SWITCH SECTION  |  ESC: HOME"
            }
        }
        Tab::Load => "SELECT A SAVED WORLD TO LOAD  |  REFRESH READS WORLDS/*.WORLD",
        Tab::Settings => "CLICK LEFT OR RIGHT HALF OF A ROW TO CHANGE A VALUE",
    };
    vtext(hud, c, 18.0, 345.0, 0.65, [0.68, 0.74, 0.75, 1.0], hint);
    vtext(
        hud,
        c,
        538.0,
        345.0,
        0.62,
        [0.51, 0.61, 0.64, 1.0],
        "MCWL V3",
    );
}

fn panel(hud: &mut Hud, c: Canvas, rect: Rect) {
    vrect(
        hud,
        c,
        Rect::new(rect.x + 4.0, rect.y + 5.0, rect.w, rect.h),
        [0.0, 0.0, 0.0, 0.35],
    );
    vrect(hud, c, rect, [0.53, 0.47, 0.31, 0.68]);
    vrect(
        hud,
        c,
        Rect::new(rect.x + 1.0, rect.y + 1.0, rect.w - 2.0, rect.h - 2.0),
        [0.025, 0.043, 0.06, 0.98],
    );
    vrect(
        hud,
        c,
        Rect::new(rect.x + 1.0, rect.y + 1.0, rect.w - 2.0, 2.0),
        [0.72, 0.62, 0.36, 0.28],
    );
}

fn button(
    hud: &mut Hud,
    c: Canvas,
    rect: Rect,
    label: &str,
    hover: bool,
    primary: bool,
    disabled: bool,
    text_scale: f32,
) {
    let color = if disabled {
        [0.09, 0.1, 0.11, 0.85]
    } else if primary && hover {
        [0.98, 0.79, 0.36, 1.0]
    } else if primary {
        [0.8, 0.6, 0.24, 1.0]
    } else if hover {
        [0.15, 0.29, 0.36, 1.0]
    } else {
        [0.065, 0.105, 0.13, 0.98]
    };
    vrect(hud, c, rect, color);
    let edge = if primary {
        [1.0, 0.88, 0.58, 0.72]
    } else {
        [0.34, 0.49, 0.53, 0.8]
    };
    vrect(hud, c, Rect::new(rect.x, rect.y, rect.w, 1.0), edge);
    let ink = if disabled {
        [0.48, 0.5, 0.5, 1.0]
    } else if primary {
        [0.07, 0.06, 0.035, 1.0]
    } else {
        [0.94, 0.95, 0.91, 1.0]
    };
    centered(hud, c, rect, label, text_scale, ink);
}

fn draw_input(hud: &mut Hud, c: Canvas, rect: Rect, value: &str, focused: bool, placeholder: &str) {
    vrect(
        hud,
        c,
        rect,
        if focused {
            [0.06, 0.08, 0.1, 1.0]
        } else {
            [0.03, 0.05, 0.065, 0.96]
        },
    );
    let edge = if focused {
        [0.98, 0.76, 0.32, 1.0]
    } else {
        [0.28, 0.39, 0.43, 1.0]
    };
    vrect(hud, c, Rect::new(rect.x, rect.y, rect.w, 1.0), edge);
    vrect(
        hud,
        c,
        Rect::new(rect.x, rect.y + rect.h - 1.0, rect.w, 1.0),
        edge,
    );
    if value.is_empty() && !focused {
        vtext(
            hud,
            c,
            rect.x + 8.0,
            rect.y + 8.0,
            0.74,
            [0.42, 0.5, 0.52, 1.0],
            placeholder,
        );
    } else {
        let shown = if focused {
            format!("{value}|")
        } else {
            value.to_string()
        };
        vtext(
            hud,
            c,
            rect.x + 8.0,
            rect.y + 8.0,
            0.78,
            [0.97, 0.95, 0.86, 1.0],
            &shown,
        );
    }
}

fn world_summary(spec: &WorldSpec) -> String {
    let source = spec.map.as_deref().unwrap_or_else(|| spec.algorithm.name());
    let seed = spec
        .seed
        .map_or_else(|| "random".into(), |seed| seed.to_string());
    let biome = if spec.algorithm == Algorithm::Superflat {
        "flat"
    } else {
        spec.biome.map_or("auto", Biome::name)
    };
    format!(
        "SEED {seed} | {source} | {} | {}B | {biome}",
        spec.mode.name().to_ascii_uppercase(),
        spec.height
    )
}

fn truncate(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_ascii_uppercase();
    }
    let mut out: String = text.chars().take(max_chars.saturating_sub(2)).collect();
    out.push_str("..");
    out.to_ascii_uppercase()
}

/// HUD 字模只有 ASCII；把核心格式错误翻译成可读英文，避免中文在界面上消失成空白。
fn display_error(error: &str) -> String {
    const KNOWN: [(&str, &str); 16] = [
        ("世界写锁", "WORLD ALREADY IN USE OR LOCK UNAVAILABLE"),
        (
            "世界生成参数与数据库不一致",
            "WORLD SETTINGS DO NOT MATCH SAVED VOXELS",
        ),
        ("无法识别世界库", "INVALID OR UNSUPPORTED WORLD DATABASE"),
        ("读写失败", "WORLD READ OR WRITE FAILED - SEE LOG"),
        (
            "不支持的存档版本",
            "UNSUPPORTED SAVE VERSION - RECREATE WORLD",
        ),
        ("不是世界存档", "NOT AN MCWL SAVE ARCHIVE"),
        ("二进制数据被截断", "TRUNCATED SAVE ARCHIVE"),
        ("多余字节", "TRAILING BYTES IN SAVE ARCHIVE"),
        ("无法识别的存档标志", "UNSUPPORTED ARCHIVE FLAGS"),
        ("未知的生成算法编号", "UNKNOWN ALGORITHM IN ARCHIVE"),
        ("未知的打开方式编号", "UNKNOWN MODE IN ARCHIVE"),
        ("非法采样步长", "INVALID SAMPLE STEP IN ARCHIVE"),
        ("非法的世界高度", "INVALID WORLD HEIGHT IN ARCHIVE"),
        ("未知群系编号", "UNKNOWN BIOME IN ARCHIVE"),
        ("非法固定地图名", "INVALID FIXED MAP NAME IN ARCHIVE"),
        ("固定地图", "FIXED MAP IS MISSING OR INVALID"),
    ];
    if let Some((_, message)) = KNOWN.iter().find(|(needle, _)| error.contains(needle)) {
        return (*message).to_string();
    }
    if error.is_ascii() {
        return error.to_string();
    }
    let ascii: String = error
        .chars()
        .filter(|ch| ch.is_ascii() && !ch.is_control())
        .collect();
    let ascii = ascii.trim().trim_end_matches(':').trim();
    if ascii.len() >= 8 {
        format!("{ascii} - SEE LOG")
    } else {
        "UNREADABLE SAVE ARCHIVE".into()
    }
}

fn vrect(hud: &mut Hud, c: Canvas, rect: Rect, color: [f32; 4]) {
    hud.rect(
        c.px(rect.x),
        c.py(rect.y),
        rect.w * c.scale,
        rect.h * c.scale,
        color,
    );
}

fn vtext(hud: &mut Hud, c: Canvas, x: f32, y: f32, scale: f32, color: [f32; 4], text: &str) {
    hud.text(c.px(x), c.py(y), scale * c.scale, color, text);
}

fn vtext_shadow(hud: &mut Hud, c: Canvas, x: f32, y: f32, scale: f32, color: [f32; 4], text: &str) {
    vtext(hud, c, x + 1.5, y + 2.0, scale, [0.0, 0.0, 0.0, 0.65], text);
    vtext(hud, c, x, y, scale, color, text);
}

fn centered(hud: &mut Hud, c: Canvas, rect: Rect, text: &str, scale: f32, color: [f32; 4]) {
    let text_width = text.chars().count() as f32 * 8.0 * scale;
    let text_height = 8.0 * scale;
    vtext(
        hud,
        c,
        rect.x + (rect.w - text_width) * 0.5,
        rect.y + (rect.h - text_height) * 0.5,
        scale,
        color,
        text,
    );
}

#[cfg(test)]
mod tests;
