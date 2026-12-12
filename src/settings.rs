use std::{fs, io, path::Path};

use serde::{Deserialize, Serialize};

use crate::render::modes::RenderMode;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub hiz: bool,
    pub parallax: bool,
    pub surface_shading: bool,
    pub shadows: bool,
    pub vsync: bool,
    pub generation_lod: bool,
    pub detail: i32,
    pub distance: i32,
    pub mode: RenderMode,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            hiz: true,
            parallax: true,
            surface_shading: true,
            shadows: true,
            vsync: true,
            generation_lod: false,
            detail: 16,
            distance: 96,
            mode: RenderMode::Textured,
        }
    }
}

impl Settings {
    pub fn normalize(&mut self) {
        self.detail = self.detail.clamp(2, 32);
        self.distance = self.distance.clamp(16.max(self.detail + 8), 192);
    }

    pub fn load(path: &Path) -> io::Result<Self> {
        let bytes = match fs::read(path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            other => other?,
        };
        let mut settings: Self = serde_json::from_slice(&bytes)?;
        settings.normalize();
        Ok(settings)
    }

    pub fn save(&self, path: &Path) -> io::Result<()> {
        let temp = path.with_extension(format!("{}.tmp", std::process::id()));
        fs::write(&temp, serde_json::to_vec_pretty(self)?)?;
        fs::rename(temp, path)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Action {
    Hiz,
    Shadows,
    Parallax,
    Surface,
    Vsync,
    Detail,
    Distance,
    Mode,
    Generation,
    Resume,
}

impl Action {
    pub const ROWS: [Self; 10] = [
        Self::Hiz,
        Self::Shadows,
        Self::Parallax,
        Self::Surface,
        Self::Vsync,
        Self::Detail,
        Self::Distance,
        Self::Mode,
        Self::Generation,
        Self::Resume,
    ];

    pub fn label(self, s: &Settings, natural: bool) -> String {
        let on = |b| if b { "ON" } else { "OFF" };
        match self {
            Self::Parallax => format!("HEIGHT PARALLAX: {}", on(s.parallax)),
            Self::Surface => format!("PBR SURFACE: {}", on(s.surface_shading)),
            Self::Hiz => format!("HI-Z OCCLUSION: {}", on(s.hiz)),
            Self::Shadows => format!("SUN SHADOWS: {}", on(s.shadows)),
            Self::Vsync => format!("VSYNC: {}", on(s.vsync)),
            Self::Detail => format!("<  DETAIL: {}  >", s.detail),
            Self::Distance => format!("<  DISTANCE: {}  >", s.distance),
            Self::Mode => format!("<  MODE: {}  >", s.mode.name()),
            Self::Generation if !natural => "GENERATION LOD: TEST MAP".into(),
            Self::Generation => format!("GENERATION LOD: {}", on(s.generation_lod)),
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

    #[test]
    fn saves_and_replaces_preferences_and_normalizes_loaded_radii() {
        let path = std::env::temp_dir().join(format!(
            "minecraft-settings-test-{}-{}.json",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let mut s = Settings {
            hiz: true,
            vsync: false,
            generation_lod: true,
            mode: RenderMode::Ao,
            ..Default::default()
        };
        s.save(&path).unwrap();
        assert_eq!(Settings::load(&path).unwrap(), s);
        s.detail = 32;
        s.distance = 16;
        s.save(&path).unwrap();
        let loaded = Settings::load(&path).unwrap();
        fs::remove_file(path).unwrap();
        assert_eq!((loaded.detail, loaded.distance), (32, 40));
    }
}
