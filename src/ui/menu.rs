//! 设置菜单：行模型、布局命中测试与绘制。
//!
//! 这些是 UI 概念，所以不放在 [`crate::settings`] 里：配置模块只管数据与持久化，
//! 渲染器只管几何与管线，菜单由本模块组合两者（读取 `Settings`，写入 `Hud`）。

use crate::render::hud::Hud;
use crate::settings::{Lighting, Settings};

/// 菜单里的一行。左半边 `-`、右半边 `+`（`direction` 的正负）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Action {
    LightingPage,
    Back,
    Preset(Lighting),
    ToggleLighting,
    Atmosphere,
    Aerial,
    Hiz,
    Shadows,
    Parallax,
    Surface,
    Vsync,
    RuntimeLog,
    Detail,
    Distance,
    Mode,
    SaveAndTitle,
    Resume,
}

impl Action {
    #[cfg(not(feature = "dist"))]
    pub const ROWS: [Self; 9] = [
        Self::LightingPage,
        Self::Hiz,
        Self::Vsync,
        Self::Detail,
        Self::Distance,
        Self::Mode,
        Self::RuntimeLog,
        Self::SaveAndTitle,
        Self::Resume,
    ];

    #[cfg(feature = "dist")]
    pub const ROWS: [Self; 8] = [
        Self::LightingPage,
        Self::Hiz,
        Self::Vsync,
        Self::Detail,
        Self::Distance,
        Self::RuntimeLog,
        Self::SaveAndTitle,
        Self::Resume,
    ];

    pub fn needs_enhanced_lighting(self) -> bool {
        matches!(
            self,
            Self::Atmosphere | Self::Aerial | Self::Parallax | Self::Surface | Self::Shadows
        )
    }

    pub fn label(self, s: &Settings) -> String {
        let on = |b| if b { "ON" } else { "OFF" };
        match self {
            Self::Atmosphere => format!("< ATMOSPHERE: {:?} >", s.atmosphere).to_uppercase(),
            Self::Aerial => format!("AERIAL PERSPECTIVE: {}", on(s.aerial_perspective)),
            Self::LightingPage => format!("LIGHTING: {}  >", s.lighting().name()),
            Self::Back => "BACK (ESC)".into(),
            Self::Preset(lighting) => lighting.name().into(),
            Self::ToggleLighting => "TOGGLE LIGHTING (F7)".into(),
            Self::Parallax => format!("HEIGHT PARALLAX: {}", on(s.parallax)),
            Self::Surface => format!("PBR SURFACE: {}", on(s.surface_shading)),
            Self::Hiz => format!("HI-Z OCCLUSION: {}", on(s.hiz)),
            Self::Shadows => format!("SUN SHADOWS: {}", on(s.shadows)),
            Self::Vsync => format!("VSYNC: {}", on(s.vsync)),
            Self::RuntimeLog => format!("RUNTIME LOG: {}", on(s.runtime_log)),
            Self::Detail => {
                format!("< DETAIL: {}CH/{}B >", s.detail, s.detail_blocks())
            }
            Self::Distance => {
                format!("< DIST: {}CH/{}B >", s.distance, s.distance_blocks())
            }
            Self::Mode => format!("<  MODE: {}  >", s.mode.name()),
            Self::SaveAndTitle => "SAVE & QUIT TO TITLE".into(),
            Self::Resume => "BACK TO GAME".into(),
        }
    }
}

pub struct MenuLayout {
    pub x: f32,
    pub y: f32,
    pub scale: f32,
}

impl MenuLayout {
    pub const WIDTH: f32 = 232.0;
    pub const ROW: f32 = 17.0;
    pub const HEADER: f32 = 18.0;
    pub const HEIGHT: f32 = Self::HEADER + Action::ROWS.len() as f32 * Self::ROW + 3.0;

    pub fn new((w, h): (u32, u32)) -> Self {
        let scale = 2.0_f32
            .min(w as f32 / (Self::WIDTH + 8.0))
            .min(h as f32 / (Self::HEIGHT + 8.0));
        Self {
            x: (w as f32 - Self::WIDTH * scale) / 2.0,
            y: (h as f32 - Self::HEIGHT * scale) / 2.0,
            scale,
        }
    }

    pub fn hit(&self, cursor: (f64, f64)) -> Option<(Action, i32)> {
        let x = (cursor.0 as f32 - self.x) / self.scale;
        let y = (cursor.1 as f32 - self.y) / self.scale - Self::HEADER;
        if !(4.0..Self::WIDTH - 4.0).contains(&x) || y < 0.0 || y % Self::ROW >= Self::ROW - 2.0 {
            return None;
        }
        Action::ROWS
            .get((y / Self::ROW) as usize)
            .map(|&a| (a, if x < Self::WIDTH / 2.0 { -1 } else { 1 }))
    }
}

/// 一帧菜单需要的只读视图。
pub struct MenuView<'a> {
    pub settings: &'a Settings,
    pub hover: Option<Action>,
    pub lighting_open: bool,
}

pub fn draw(hud: &mut Hud, screen: (u32, u32), view: MenuView<'_>) {
    hud.rect(
        0.0,
        0.0,
        screen.0 as f32,
        screen.1 as f32,
        [0.0, 0.0, 0.0, if view.lighting_open { 0.12 } else { 0.5 }],
    );
    if view.lighting_open {
        super::frontend::lighting::draw(hud, screen, view.settings, view.hover);
        return;
    }
    let MenuLayout { x, y, scale: s } = MenuLayout::new(screen);
    let width = MenuLayout::WIDTH;
    hud.rect(
        x,
        y,
        width * s,
        MenuLayout::HEIGHT * s,
        [0.06, 0.07, 0.09, 0.95],
    );
    let title_w = hud.text_width(s, "PAUSED");
    hud.text(
        x + (width * s - title_w) * 0.5,
        y + 5.0 * s,
        s,
        [1.0; 4],
        "PAUSED",
    );
    for (i, action) in Action::ROWS.into_iter().enumerate() {
        let top = y + (MenuLayout::HEADER + i as f32 * MenuLayout::ROW) * s;
        let color = if Some(action) == view.hover {
            [0.23, 0.36, 0.46, 1.0]
        } else {
            [0.16, 0.18, 0.2, 1.0]
        };
        hud.rect(
            x + 4.0 * s,
            top,
            (width - 8.0) * s,
            (MenuLayout::ROW - 2.0) * s,
            color,
        );
        let label = action.label(view.settings);
        let label_w = hud.text_width(s, &label);
        hud.text(
            x + (width * s - label_w) * 0.5,
            top + 4.0 * s,
            s,
            [1.0; 4],
            &label,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_hits_match_rows_and_skip_gaps_at_different_sizes() {
        for size in [(1280, 720), (320, 180)] {
            let layout = MenuLayout::new(size);
            for (i, row) in Action::ROWS.into_iter().enumerate() {
                let top =
                    layout.y + (MenuLayout::HEADER + i as f32 * MenuLayout::ROW) * layout.scale;
                for (x, dir) in [(8.0, -1), (MenuLayout::WIDTH - 8.0, 1)] {
                    let x = (layout.x + x * layout.scale) as f64;
                    assert_eq!(
                        layout.hit((x, (top + layout.scale) as f64)),
                        Some((row, dir))
                    );
                    assert_eq!(
                        layout.hit((x, (top + (MenuLayout::ROW - 1.0) * layout.scale) as f64)),
                        None
                    );
                }
            }
        }
    }
}
