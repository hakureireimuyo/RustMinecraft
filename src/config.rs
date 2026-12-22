//! 启动配置：CLI 参数、环境变量与 `settings.json` 的唯一汇合点。
//!
//! 只有本模块读环境变量；其余模块一律接收显式参数，这样"同参数 = 同行为"
//! 在测试里也成立。

use std::path::{Path, PathBuf};

use crate::render_mode::RenderMode;
use crate::settings::Settings;
use crate::world::terrain::{Biome, TerrainConfig};

/// 设置文件名（相对启动目录）。
pub const SETTINGS_FILE: &str = "settings.json";

/// 读取 `settings.json`，叠加环境变量覆盖，并做一次范围归一。
pub fn load_settings(path: &Path) -> Settings {
    let mut settings = Settings::load(path).unwrap_or_else(|e| {
        log::warn!("读取设置失败，将使用默认值: {e}");
        Settings::default()
    });
    apply_environment(&mut settings);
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
        match mode.as_str() {
            "classic" => settings.enhanced_lighting = false,
            "enhanced" => settings.enhanced_lighting = true,
            _ => log::warn!("MC_LIGHTING 可选 classic 或 enhanced"),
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

/// `MC_NO_GREEDY` 关闭贪心合并（几何对照实验）。
pub fn greedy() -> bool {
    std::env::var("MC_NO_GREEDY").is_err()
}

/// S5 远景粗覆盖半径（`MC_FAR_RADIUS`，方块）；未设置时跟随近景距离推导。
pub fn far_radius_blocks() -> Option<f32> {
    std::env::var("MC_FAR_RADIUS")
        .ok()?
        .parse::<f32>()
        .ok()
        .filter(|value| value.is_finite())
        .map(|value| value.clamp(1024.0, 32768.0))
}

/// 性能日志目录（`MC_METRICS_DIR`，默认 `metrics/`）。
pub fn metrics_dir() -> PathBuf {
    std::env::var("MC_METRICS_DIR")
        .unwrap_or_else(|_| "metrics".into())
        .into()
}

/// 本次运行的标签（`MC_STAGE`），写进 CSV 便于按实验分组。
pub fn metrics_stage() -> String {
    std::env::var("MC_STAGE").unwrap_or_default()
}

/// 自然地形的启动参数；自动装配 `assets/parts/` 中工厂定型的自然基底与动态环境部件。
pub fn terrain(seed: u32) -> TerrainConfig {
    let parts = crate::world::parts::load_assembled()
        .unwrap_or_else(|err| panic!("无法装配自然标准件（请运行工厂检查或重新定型部件）: {err}"));
    let mut config = TerrainConfig::from_seed(seed)
        .with_foundation(parts.foundation.params)
        .with_dynamic(parts.dynamic.params);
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

/// `MC_NO_POST` 关闭 HDR 后处理（曝光、泛光、色调映射），用于对比原始光照。
pub fn post() -> bool {
    std::env::var_os("MC_NO_POST").is_none()
}

/// 调试开关只过滤天空合成。旧的近景和云影专看模式在近景停用后也只会隐藏远云。
pub fn show_clouds() -> bool {
    show_backdrop(std::env::var("MC_CLOUD_DEBUG").ok().as_deref())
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
