//! 用户设置：纯数据 + JSON 持久化。
//!
//! 菜单的行模型、布局与绘制在 [`crate::ui::menu`]；环境变量覆盖在 [`crate::config`]。

use std::{fs, io, path::Path};

use serde::{Deserialize, Serialize};

use crate::render_mode::RenderMode;
use crate::units::{
    DEFAULT_DETAIL_CHUNKS, DEFAULT_DISTANCE_CHUNKS, GENERATION_PAGE_X, GENERATION_PAGE_Z,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Air {
    Auto,
    Clear,
    Overcast,
    Mist,
    Ground,
    Fog,
    Storm,
    Off,
}

impl Air {
    pub const ALL: [Self; 8] = [
        Self::Auto,
        Self::Clear,
        Self::Overcast,
        Self::Mist,
        Self::Ground,
        Self::Fog,
        Self::Storm,
        Self::Off,
    ];

    pub fn cycle(self, direction: i32) -> Self {
        let index = Self::ALL.iter().position(|&a| a == self).unwrap() as i32;
        Self::ALL[(index + direction).rem_euclid(Self::ALL.len() as i32) as usize]
    }

    pub fn to_nature_mode(self) -> mc_nature::AirMode {
        match self {
            Self::Auto => mc_nature::AirMode::Auto,
            Self::Clear => mc_nature::AirMode::Clear,
            Self::Overcast => mc_nature::AirMode::Overcast,
            Self::Mist => mc_nature::AirMode::Mist,
            Self::Ground => mc_nature::AirMode::Ground,
            Self::Fog => mc_nature::AirMode::Fog,
            Self::Storm => mc_nature::AirMode::Storm,
            Self::Off => mc_nature::AirMode::Off,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub atmosphere: Air,
    pub hiz: bool,
    pub enhanced_lighting: bool,
    pub parallax: bool,
    pub surface_shading: bool,
    pub aerial_perspective: bool,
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
            atmosphere: Air::Auto,
            hiz: true,
            enhanced_lighting: false,
            parallax: true,
            surface_shading: true,
            aerial_perspective: true,
            shadows: true,
            vsync: true,
            generation_lod: false,
            detail: DEFAULT_DETAIL_CHUNKS,
            distance: DEFAULT_DISTANCE_CHUNKS,
            mode: RenderMode::Textured,
        }
    }
}

impl Settings {
    pub fn normalize(&mut self) {
        self.detail = self.detail.clamp(2, 32);
        self.distance = self.distance.clamp(16.max(self.detail + 8), 192);
    }

    /// 全细节方块半径。设置文件继续保存生成页半径，换算只在进入布局层时做一次。
    pub fn detail_blocks(&self) -> i32 {
        self.detail.saturating_mul(GENERATION_PAGE_X as i32)
    }

    /// 加载/可见方块半径。
    pub fn distance_blocks(&self) -> i32 {
        self.distance.saturating_mul(GENERATION_PAGE_Z as i32)
    }

    pub fn layout(&self) -> crate::lod::LodLayout {
        crate::lod::LodLayout::from_block_radii(self.detail_blocks(), self.distance_blocks())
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
    fn classic_lighting_keeps_saved_effect_preferences() {
        let legacy: Settings =
            serde_json::from_str(r#"{"shadows":true,"parallax":false}"#).unwrap();
        assert!(!legacy.enhanced_lighting);
        assert!(legacy.shadows);
        assert!(!legacy.parallax);
        assert!(legacy.aerial_perspective);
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
            enhanced_lighting: true,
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
        assert_eq!(loaded.detail_blocks(), 32 * 16);
        assert_eq!(loaded.distance_blocks(), 40 * 16);
        assert_eq!(loaded.layout().detail_blocks(), loaded.detail_blocks());
    }
}
