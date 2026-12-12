//! 用户设置：纯数据 + JSON 持久化。
//!
//! 菜单的行模型、布局与绘制在 [`crate::ui::menu`]；环境变量覆盖在 [`crate::config`]。

use std::{fs, io, path::Path};

use serde::{Deserialize, Serialize};

use crate::render_mode::RenderMode;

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

#[cfg(test)]
mod tests {
    use super::*;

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
