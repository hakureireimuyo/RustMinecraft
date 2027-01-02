//! 启动配置：CLI 参数、环境变量与 `settings.json` 的唯一汇合点。
//!
//! 只有本模块读环境变量；其余模块一律接收显式参数，这样"同参数 = 同行为"
//! 在测试里也成立。

use std::path::{Path, PathBuf};

use crate::render_mode::RenderMode;
use crate::settings::Settings;
use crate::world::terrain::{Biome, TerrainConfig};

/// 设置文件名（开发模式相对启动目录，发行模式锚定在程序数据目录）。
pub const SETTINGS_FILE: &str = "settings.json";

pub fn settings_path() -> PathBuf {
    crate::paths::settings_path()
}

/// 操作系统标准用户数据根目录（供发行版在只读目录或 macOS `.app` 包内运行时回退使用）。
pub(crate) fn os_user_data_dir() -> Option<PathBuf> {
    if cfg!(target_os = "windows") {
        std::env::var_os("APPDATA").map(PathBuf::from)
    } else if cfg!(target_os = "macos") {
        std::env::var_os("HOME").map(|home| PathBuf::from(home).join("Library/Application Support"))
    } else {
        std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share")))
    }
}

/// 读取 `settings.json`，在开发模式下叠加环境变量覆盖，并做一次范围归一。
pub fn load_settings(path: &Path) -> Settings {
    let mut settings = Settings::load(path).unwrap_or_else(|e| {
        log::warn!("读取设置失败，将使用默认值: {e}");
        Settings::default()
    });
    if !crate::paths::IS_DIST {
        apply_environment(&mut settings);
    } else {
        settings.normalize();
    }
    settings
}

fn apply_environment(settings: &mut Settings) {
    if let Ok(value) = std::env::var("MC_ATMOSPHERE") {
        match serde_json::from_value(value.to_lowercase().into()) {
            Ok(air) => settings.atmosphere = air,
            Err(_) => log::warn!(
                "MC_ATMOSPHERE 可选 auto / clear / overcast / mist / ground / fog / storm / off"
            ),
        }
    }
    if let Ok(mode) = std::env::var("MC_LIGHTING") {
        match serde_json::from_value(mode.to_ascii_lowercase().into()) {
            Ok(lighting) => settings.select_lighting(lighting),
            Err(_) => log::warn!("MC_LIGHTING 可选 classic / enhanced / mellow"),
        }
    }
    if let Ok(value) = std::env::var("MC_AERIAL_PERSPECTIVE") {
        match value.to_ascii_lowercase().as_str() {
            "on" | "true" | "1" => settings.aerial_perspective = true,
            "off" | "false" | "0" => settings.aerial_perspective = false,
            _ => log::warn!("MC_AERIAL_PERSPECTIVE 可选 on 或 off"),
        }
    }
    settings.hiz |= std::env::var_os("MC_OCCLUSION").is_some();
    settings.shadows &= std::env::var_os("MC_NO_SHADOWS").is_none();
    settings.vsync &= std::env::var_os("MC_NO_VSYNC").is_none();
    settings.detail = env_i32("MC_VIEW_RADIUS", settings.detail, 2, 32);
    settings.distance = env_i32("MC_LOAD_RADIUS", settings.distance, 16, 192);
    if let Ok(v) = std::env::var("MC_MODE")
        && let Ok(i) = v.parse()
        && let Some(mode) = RenderMode::from_index(i)
    {
        settings.mode = mode;
    }
    settings.normalize();
}

/// 读一个整数环境变量（方便压测）。
fn env_i32(name: &str, default: i32, min: i32, max: i32) -> i32 {
    std::env::var(name)
        .ok()
        .and_then(|s| s.parse::<i32>().ok())
        .unwrap_or(default)
        .clamp(min, max)
}

/// `MC_NO_GREEDY` 关闭贪心合并（仅开发模式几何对照实验）。
pub fn greedy() -> bool {
    crate::paths::IS_DIST || std::env::var("MC_NO_GREEDY").is_err()
}

/// S5 远景粗覆盖半径（`MC_FAR_RADIUS`，方块）；发行模式或未设置时跟随近景距离推导。
pub fn far_radius_blocks() -> Option<f32> {
    if crate::paths::IS_DIST {
        return None;
    }
    std::env::var("MC_FAR_RADIUS")
        .ok()?
        .parse::<f32>()
        .ok()
        .filter(|value| value.is_finite())
        .map(|value| value.clamp(1024.0, 32768.0))
}

/// 性能日志目录（`MC_METRICS_DIR`，开发默认 `metrics/`，发行默认程序数据目录 `metrics/`）。
pub fn metrics_dir() -> PathBuf {
    if crate::paths::IS_DIST {
        return crate::paths::data_dir().join("metrics");
    }
    std::env::var("MC_METRICS_DIR")
        .unwrap_or_else(|_| "metrics".into())
        .into()
}

/// 本次运行的标签（`MC_STAGE`），写进 CSV 便于按实验分组。
pub fn metrics_stage() -> String {
    if crate::paths::IS_DIST {
        return String::new();
    }
    std::env::var("MC_STAGE").unwrap_or_default()
}

/// 自然地形的启动参数；换种子时沿用本次运行的噪声与扰动设置。
pub fn terrain(seed: u32) -> TerrainConfig {
    let mut config = TerrainConfig::from_seed(seed);
    if crate::paths::IS_DIST {
        return config;
    }
    if let Some(value) = std::env::var("MC_PERSISTENCE")
        .ok()
        .and_then(|value| value.parse::<f32>().ok())
        .filter(|value| value.is_finite())
    {
        config.persistence = value.clamp(0.1, 0.9);
    }
    if let Ok(value) = std::env::var("MC_WOBBLE") {
        config.wobble = value != "0";
    }
    if let Ok(value) = std::env::var("MC_BIOME") {
        match value.as_str() {
            "none" | "auto" => config.biome = None,
            _ => match Biome::named(&value) {
                Some(biome) => config.biome = Some(biome),
                None => log::warn!("MC_BIOME 未知群系: {value}"),
            },
        }
    }
    config
}

/// `MC_NO_POST` 关闭 HDR 后处理（仅开发模式用于对比原始光照）。
pub fn post() -> bool {
    crate::paths::IS_DIST || std::env::var_os("MC_NO_POST").is_none()
}

/// 调试开关只过滤天空合成。发行模式始终显示天空云层。
pub fn show_clouds() -> bool {
    crate::paths::IS_DIST || show_backdrop(std::env::var("MC_CLOUD_DEBUG").ok().as_deref())
}

fn show_backdrop(filter: Option<&str>) -> bool {
    !matches!(
        filter.map(str::to_ascii_lowercase).as_deref(),
        Some("none" | "clusters" | "near" | "shadow" | "shadows")
    )
}

/// 额外的材质包目录（`MC_RESOURCE_PACK`）。
pub fn resource_pack() -> Option<PathBuf> {
    std::env::var_os("MC_RESOURCE_PACK").map(PathBuf::from)
}

/// 斜视全线性采样器的各向异性倍数（`MC_ANISOTROPY`，1/4/8/16，默认 4）。
pub fn anisotropy() -> u16 {
    if crate::paths::IS_DIST {
        return 4;
    }
    parse_anisotropy(std::env::var("MC_ANISOTROPY").ok().as_deref())
}

fn parse_anisotropy(value: Option<&str>) -> u16 {
    value
        .and_then(|text| text.parse::<u16>().ok())
        .unwrap_or(4)
        .clamp(1, 16)
}

#[cfg(test)]
mod tests {
    use super::{parse_anisotropy, show_backdrop};

    #[test]
    fn anisotropy_accepts_comparison_presets_and_clamps() {
        assert_eq!(parse_anisotropy(None), 4);
        assert_eq!(parse_anisotropy(Some("1")), 1);
        assert_eq!(parse_anisotropy(Some("4")), 4);
        assert_eq!(parse_anisotropy(Some("8")), 8);
        assert_eq!(parse_anisotropy(Some("16")), 16);
        assert_eq!(parse_anisotropy(Some("0")), 1);
        assert_eq!(parse_anisotropy(Some("32")), 16);
        assert_eq!(parse_anisotropy(Some("bad")), 4);
    }

    #[test]
    fn cloud_debug_filters_only_the_panorama() {
        assert!(show_backdrop(None));
        for value in ["off", "all", "backdrop", "far", "unknown"] {
            assert!(show_backdrop(Some(value)));
        }
        for value in ["NONE", "clusters", "near", "shadow", "shadows"] {
            assert!(!show_backdrop(Some(value)));
        }
    }
}
