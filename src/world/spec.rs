//! 世界配置文件：`worlds/<名字>.json`。
//!
//! 世界只保存「怎么生成」的参数，不保存方块改动：地形生成是纯函数，
//! 同一份配置在 play、preview 和 export 里得到的是同一张地图。

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::source::{Algorithm, MapKind};
use super::surface::ColumnStep;
use crate::preview::{Preview, Size};

/// 世界文件目录（相对启动目录）。
pub const DIR: &str = "worlds";
const VERSION: u32 = 1;

/// 世界默认打开的界面。`play` / `preview` 命令可以临时覆盖它。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Mode {
    #[default]
    Play,
    Preview,
}

impl Mode {
    pub fn named(name: &str) -> Result<Self, String> {
        match name {
            "play" => Ok(Self::Play),
            "preview" => Ok(Self::Preview),
            _ => Err(format!("未知的打开方式: {name}；可用：play、preview")),
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Play => "play",
            Self::Preview => "preview",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct WorldSpec {
    /// `None` 表示每次启动随机。
    pub seed: Option<u32>,
    pub algorithm: Algorithm,
    /// 固定地图名；`Some` 时 `algorithm` 不参与生成。
    pub map: Option<String>,
    pub mode: Mode,
    pub size: Size,
    pub generation_step: ColumnStep,
}

impl Default for WorldSpec {
    fn default() -> Self {
        Self {
            seed: None,
            algorithm: Algorithm::Natural,
            map: None,
            mode: Mode::Play,
            size: Size::default(),
            generation_step: ColumnStep::Four,
        }
    }
}

impl WorldSpec {
    /// 场景自己声明了 `preview`：手写场景通常只有几十个方块宽，要按原样展示。
    pub fn scene_preview(kind: &MapKind) -> bool {
        matches!(kind.scene(), Some(scene) if scene.preview)
    }

    /// 没有显式指定打开方式时的默认值：固定地图自己声明了 `preview` 就用预览。
    pub fn default_mode(kind: &MapKind) -> Mode {
        if Self::scene_preview(kind) {
            Mode::Preview
        } else {
            Mode::Play
        }
    }

    pub fn path(name: &str) -> Result<PathBuf, String> {
        let valid = !name.is_empty()
            && name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_');
        if !valid {
            return Err(format!("非法世界名: {name}（只能用字母、数字、- 和 _）"));
        }
        Ok(Path::new(DIR).join(format!("{name}.json")))
    }

    pub fn load(name: &str) -> Result<Self, String> {
        Self::load_from(&Self::path(name)?)
    }

    pub fn load_from(path: &Path) -> Result<Self, String> {
        let bytes = std::fs::read(path).map_err(|err| format!("{}: {err}", path.display()))?;
        let file: File =
            serde_json::from_slice(&bytes).map_err(|err| format!("{}: {err}", path.display()))?;
        Self::from_file(file).map_err(|err| format!("{}: {err}", path.display()))
    }

    /// `force` 为假时拒绝覆盖已有世界文件。
    pub fn save(&self, name: &str, force: bool) -> Result<PathBuf, String> {
        let path = Self::path(name)?;
        if path.exists() && !force {
            return Err(format!(
                "世界已存在: {}；用 minecraft set {name} 修改，或加 --force 覆盖",
                path.display()
            ));
        }
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|err| format!("{}: {err}", dir.display()))?;
        }
        let json = self.json()?;
        std::fs::write(&path, json).map_err(|err| format!("{}: {err}", path.display()))?;
        Ok(path)
    }

    pub fn delete(name: &str) -> Result<PathBuf, String> {
        let path = Self::path(name)?;
        std::fs::remove_file(&path).map_err(|err| match err.kind() {
            std::io::ErrorKind::NotFound => format!("世界不存在: {name}"),
            _ => format!("{}: {err}", path.display()),
        })?;
        Ok(path)
    }

    /// `worlds/` 里的世界名，已排序；目录不存在时返回空列表。
    pub fn names() -> Vec<String> {
        let Ok(entries) = std::fs::read_dir(DIR) else {
            return Vec::new();
        };
        let mut names: Vec<String> = entries
            .filter_map(|entry| {
                let path = entry.ok()?.path();
                if path.extension()? != "json" {
                    return None;
                }
                path.file_stem()?.to_str().map(str::to_owned)
            })
            .collect();
        names.sort();
        names
    }

    pub fn map_kind(&self) -> Result<MapKind, String> {
        match &self.map {
            Some(name) => MapKind::scene_named(name),
            None => Ok(self.algorithm.map_kind()),
        }
    }

    pub fn preview(&self) -> Preview {
        Preview {
            size: self.size,
            generation: self.generation_step,
            seed: self.seed,
        }
    }

    pub fn json(&self) -> Result<String, String> {
        let file = File::from(self);
        serde_json::to_string_pretty(&file)
            .map(|mut json| {
                json.push('\n');
                json
            })
            .map_err(|err| format!("无法序列化世界配置: {err}"))
    }

    fn from_file(file: File) -> Result<Self, String> {
        if file.version != VERSION {
            return Err(format!(
                "不支持的世界文件版本: {}（当前为 {VERSION}）",
                file.version
            ));
        }
        let size = Size::parse(&file.size).map_err(str::to_owned)?;
        let generation_step = ColumnStep::from_step(file.generation_step).ok_or_else(|| {
            format!("非法采样步长: {}；可用：1、2、4、8", file.generation_step)
        })?;
        Ok(Self {
            seed: file.seed,
            algorithm: file.algorithm,
            map: file.map,
            mode: file.mode,
            size,
            generation_step,
        })
    }
}

/// 磁盘格式。尺寸写成 `4x` 而不是区块数，方便手改。
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    version: u32,
    #[serde(default)]
    seed: Option<u32>,
    #[serde(default)]
    algorithm: Algorithm,
    #[serde(default)]
    map: Option<String>,
    #[serde(default)]
    mode: Mode,
    #[serde(default = "default_size")]
    size: String,
    #[serde(default = "default_generation_step")]
    generation_step: u8,
}

fn default_size() -> String {
    Size::default().to_string()
}

fn default_generation_step() -> u8 {
    ColumnStep::Four.step()
}

impl From<&WorldSpec> for File {
    fn from(spec: &WorldSpec) -> Self {
        Self {
            version: VERSION,
            seed: spec.seed,
            algorithm: spec.algorithm,
            map: spec.map.clone(),
            mode: spec.mode,
            size: spec.size.to_string(),
            generation_step: spec.generation_step.step(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_path() -> PathBuf {
        std::env::temp_dir().join(format!(
            "minecraft-world-{}-{}.json",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ))
    }

    #[test]
    fn round_trips_every_world_parameter() {
        let path = temp_path();
        let spec = WorldSpec {
            seed: Some(999),
            algorithm: Algorithm::GenerationLod,
            map: None,
            mode: Mode::Preview,
            size: Size::parse("4x").unwrap(),
            generation_step: ColumnStep::Exact,
        };
        let json = spec.json().unwrap();
        assert!(json.contains("\"seed\": 999"));
        assert!(json.contains("\"size\": \"4x\""));
        std::fs::write(&path, &json).unwrap();
        assert_eq!(WorldSpec::load_from(&path).unwrap(), spec);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn missing_fields_fall_back_to_defaults_and_bad_values_are_rejected() {
        let path = temp_path();
        std::fs::write(&path, r#"{"version":1,"seed":7}"#).unwrap();
        let spec = WorldSpec::load_from(&path).unwrap();
        assert_eq!(
            (spec.seed, spec.algorithm, spec.mode),
            (Some(7), Algorithm::Natural, Mode::Play)
        );
        assert_eq!(
            (spec.size, spec.generation_step),
            (Size::default(), ColumnStep::Four)
        );

        for body in [
            r#"{"version":2}"#,
            r#"{"version":1,"generation_step":3}"#,
            r#"{"version":1,"size":"0x"}"#,
            r#"{"version":1,"algorithm":"moon"}"#,
        ] {
            std::fs::write(&path, body).unwrap();
            assert!(WorldSpec::load_from(&path).is_err(), "{body}");
        }
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn world_names_are_restricted_to_file_safe_characters() {
        for valid in ["hills", "my-world_2", "A1"] {
            assert!(WorldSpec::path(valid).is_ok(), "{valid}");
        }
        for invalid in ["", "a/b", "a b", "../x", "世界"] {
            assert!(WorldSpec::path(invalid).is_err(), "{invalid}");
        }
    }

    #[test]
    fn fixed_map_and_algorithm_are_resolved_separately() {
        let mut spec = WorldSpec::default();
        assert_eq!(spec.map_kind().unwrap(), MapKind::Natural);
        spec.algorithm = Algorithm::GenerationLod;
        assert_eq!(spec.map_kind().unwrap(), MapKind::GenerationLod);
        assert!(MapKind::scene_named("natural").is_err());
        let scene = MapKind::scene_named("occlusion-test").unwrap();
        assert!(scene.scene().is_some());
        spec.map = Some("occlusion-test".into());
        assert_eq!(spec.map_kind().unwrap(), scene);
    }
}
