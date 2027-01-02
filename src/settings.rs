//! 用户设置：纯数据 + JSON 持久化。
//!
//! 菜单的行模型、布局与绘制在 [`crate::ui::menu`]；环境变量覆盖在 [`crate::config`]。

use std::{fs, io, path::Path};

use serde::{Deserialize, Serialize};

use crate::render_mode::RenderMode;
use crate::units::{
    DEFAULT_DETAIL_CHUNKS, DEFAULT_DISTANCE_CHUNKS, GENERATION_PAGE_X, GENERATION_PAGE_Z,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Lighting {
    Classic,
    Enhanced,
    Mellow,
}

impl Lighting {
    pub fn name(self) -> &'static str {
        match self {
            Self::Classic => "CLASSIC",
            Self::Enhanced => "ENHANCED",
            Self::Mellow => "MELLOW DISPLAY",
        }
    }
}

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

    pub fn to_nature_mode(self) -> nature_core::AirMode {
        match self {
            Self::Auto => nature_core::AirMode::Auto,
            Self::Clear => nature_core::AirMode::Clear,
            Self::Overcast => nature_core::AirMode::Overcast,
            Self::Mist => nature_core::AirMode::Mist,
            Self::Ground => nature_core::AirMode::Ground,
            Self::Fog => nature_core::AirMode::Fog,
            Self::Storm => nature_core::AirMode::Storm,
            Self::Off => nature_core::AirMode::Off,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub atmosphere: Air,
    pub hiz: bool,
    pub enhanced_lighting: bool,
    /// 经典模式下也记住上次选择的增强显示效果，供 F7 恢复。
    pub mellow_display: bool,
    pub parallax: bool,
    pub surface_shading: bool,
    pub aerial_perspective: bool,
    pub shadows: bool,
    pub vsync: bool,
    pub runtime_log: bool,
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
            mellow_display: false,
            parallax: true,
            surface_shading: true,
            aerial_perspective: true,
            shadows: true,
            vsync: true,
            runtime_log: false,
            detail: DEFAULT_DETAIL_CHUNKS,
            distance: DEFAULT_DISTANCE_CHUNKS,
            mode: RenderMode::Textured,
        }
    }
}

impl Settings {
    pub fn lighting(&self) -> Lighting {
        if !self.enhanced_lighting {
            Lighting::Classic
        } else if self.mellow_display {
            Lighting::Mellow
        } else {
            Lighting::Enhanced
        }
    }

    pub fn select_lighting(&mut self, lighting: Lighting) {
        self.enhanced_lighting = lighting != Lighting::Classic;
        if self.enhanced_lighting {
            self.mellow_display = lighting == Lighting::Mellow;
        }
    }

    pub fn normalize(&mut self) {
        self.detail = self.detail.clamp(2, 32);
        self.distance = self.distance.clamp(16.max(self.detail + 8), 192);
        if crate::paths::IS_DIST {
            self.mode = RenderMode::Textured;
        }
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
        assert!(!legacy.runtime_log);
        assert!(legacy.shadows);
        assert!(!legacy.parallax);
        assert!(legacy.aerial_perspective);
    }

    #[test]
    fn lighting_presets_keep_legacy_settings_and_remember_the_enhanced_display() {
        let mut settings: Settings =
            serde_json::from_str(r#"{"enhanced_lighting":true,"shadows":false}"#).unwrap();
        assert_eq!(settings.lighting(), Lighting::Enhanced);
        settings.select_lighting(Lighting::Mellow);
        assert!(settings.enhanced_lighting);
        assert_eq!(settings.lighting(), Lighting::Mellow);
        settings.select_lighting(Lighting::Classic);
        let json = serde_json::to_vec(&settings).unwrap();
        let mut loaded: Settings = serde_json::from_slice(&json).unwrap();
        assert_eq!(loaded.lighting(), Lighting::Classic);
        loaded.enhanced_lighting = true;
        assert_eq!(loaded.lighting(), Lighting::Mellow);
        loaded.select_lighting(Lighting::Enhanced);
        assert_eq!(loaded.lighting(), Lighting::Enhanced);
        assert!(!loaded.shadows);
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
            runtime_log: true,
            mode: RenderMode::Ao,
            ..Default::default()
        };
        s.save(&path).unwrap();
        let mut expected = s;
        expected.normalize();
        assert_eq!(Settings::load(&path).unwrap(), expected);
        assert_eq!(
            expected.mode,
            if crate::paths::IS_DIST {
                RenderMode::Textured
            } else {
                RenderMode::Ao
            }
        );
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
