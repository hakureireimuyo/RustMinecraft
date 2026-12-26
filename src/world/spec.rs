//! 世界存档：`worlds/<名字>.world`，自有紧凑二进制。
//!
//! 规格文件定义基础地形和启动方式。命名游玩的实际体素和进度另存于同名目录的 world.sqlite。
//!
//! # 布局
//!
//! 小端；定长头 + 两个可选字段：
//!
//! ```text
//! 0..4   魔数 "MCWL"
//! 4..6   格式版本 u16（当前 3）
//! 6      标志 u8：bit0 = 有种子，bit1 = 有固定地图
//! 7      生成算法 u8：0 = natural，1 = generation-lod，2 = superflat
//! 8      默认模式 u8：0 = play，1 = preview
//! 9      采样步长 u8：1、2、4、8
//! 10..12 预览边长倍数 u16
//! 12..14 世界高度 u16（512、1024 或 2048）
//! 14     强制群系 u8：0 = 按气候自然分布，1.. = Biome::index + 1
//! 15..19 种子 u32（仅当 bit0）
//! 19..   地图名长度 u16 + UTF-8 字节（仅当 bit1）
//! ```
//!
//! 字段全部定长或带长度前缀，读取时逐项检查：截断、多余字节、未知标志
//! 和非法枚举都会直接报错，不会悄悄退回默认值。

use std::path::{Path, PathBuf};

use super::binary::{Reader, Writer};
use super::source::{Algorithm, MapKind};
use super::surface::ColumnStep;
use super::terrain::Biome;
use crate::preview::{Preview, Size};

/// 世界存档目录（相对启动目录）。
pub const DIR: &str = "worlds";
/// 存档扩展名。
const EXTENSION: &str = "world";
const MAGIC: &[u8; 4] = b"MCWL";
const VERSION: u16 = 3;
const FLAG_SEED: u8 = 1;
const FLAG_MAP: u8 = 1 << 1;
const HEADER_LEN: usize = 15;

/// 世界默认打开的界面。`play` / `preview` 命令可以临时覆盖它。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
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

    fn code(self) -> u8 {
        match self {
            Self::Play => 0,
            Self::Preview => 1,
        }
    }

    fn decode(code: u8) -> Result<Self, String> {
        match code {
            0 => Ok(Self::Play),
            1 => Ok(Self::Preview),
            other => Err(format!("未知的打开方式编号: {other}")),
        }
    }
}

fn algorithm_code(algorithm: Algorithm) -> u8 {
    match algorithm {
        Algorithm::Natural => 0,
        Algorithm::GenerationLod => 1,
        Algorithm::Superflat => 2,
    }
}

fn decode_algorithm(code: u8) -> Result<Algorithm, String> {
    match code {
        0 => Ok(Algorithm::Natural),
        1 => Ok(Algorithm::GenerationLod),
        2 => Ok(Algorithm::Superflat),
        other => Err(format!("未知的生成算法编号: {other}")),
    }
}

pub fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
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
    /// 世界高度（方块）；允许 512、1024、2048。
    pub height: u16,
    /// 强制单一群系；`None` 按气候自然分布。
    pub biome: Option<Biome>,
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
            height: crate::units::DEFAULT_WORLD_HEIGHT as u16,
            biome: None,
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
        if !valid_name(name) {
            return Err(format!("非法世界名: {name}（只能用字母、数字、- 和 _）"));
        }
        Ok(Path::new(DIR).join(format!("{name}.{EXTENSION}")))
    }

    /// 世界的数据目录（含正式体素和进度）；与世界文件同名、同目录。
    pub fn dir(name: &str) -> Result<PathBuf, String> {
        Ok(Self::path(name)?.with_extension(""))
    }

    pub fn load(name: &str) -> Result<Self, String> {
        Self::load_from(&Self::path(name)?)
    }

    pub fn load_from(path: &Path) -> Result<Self, String> {
        let bytes = std::fs::read(path).map_err(|err| format!("{}: {err}", path.display()))?;
        Self::from_bytes(&bytes).map_err(|err| format!("{}: {err}", path.display()))
    }

    /// `force` 为假时拒绝覆盖已有存档。
    pub fn save(&self, name: &str, force: bool) -> Result<PathBuf, String> {
        let path = Self::path(name)?;
        if Self::dir(name)?
            .join("world.sqlite")
            .try_exists()
            .map_err(|e| e.to_string())?
        {
            let old = Self::load(name)?;
            if self.seed != old.seed
                || self.height != old.height
                || self.map != old.map
                || self.algorithm != old.algorithm
                || self.biome != old.biome
            {
                return Err(format!("{name} 已有体素存档，修改生成参数请另建世界"));
            }
        }
        if path.exists() && !force {
            return Err(format!(
                "世界已存在: {}；用 minecraft set {name} 修改，或加 --force 覆盖",
                path.display()
            ));
        }
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|err| format!("{}: {err}", dir.display()))?;
        }
        let bytes = self.to_bytes()?;
        let temp = path.with_extension(format!("{}.tmp", std::process::id()));
        std::fs::write(&temp, bytes).map_err(|err| format!("{}: {err}", temp.display()))?;
        std::fs::rename(&temp, &path).map_err(|err| format!("{}: {err}", path.display()))?;
        Ok(path)
    }

    pub fn delete(name: &str) -> Result<PathBuf, String> {
        let path = Self::path(name)?;
        let dir = Self::dir(name)?;
        let _lock = if dir.is_dir() {
            let lock = std::fs::File::options()
                .create(true)
                .truncate(false)
                .read(true)
                .write(true)
                .open(dir.join("world.lock"))
                .map_err(|e| e.to_string())?;
            lock.try_lock()
                .map_err(|e| format!("无法删除正在使用的世界 {name}: {e}"))?;
            Some(lock)
        } else {
            None
        };
        std::fs::remove_file(&path).map_err(|err| match err.kind() {
            std::io::ErrorKind::NotFound => format!("世界不存在: {name}"),
            _ => format!("{}: {err}", path.display()),
        })?;

        if dir.exists() {
            std::fs::remove_dir_all(&dir).map_err(|err| format!("{}: {err}", dir.display()))?;
        }
        Ok(path)
    }

    /// `worlds/` 里的世界名，已排序；目录不存在时返回空列表。
    pub fn names() -> Vec<String> {
        scan(EXTENSION)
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

    pub fn to_bytes(&self) -> Result<Vec<u8>, String> {
        let multiplier =
            u16::try_from(self.size.multiplier()).map_err(|_| "预览尺寸过大".to_string())?;
        let mut flags = 0;
        if self.seed.is_some() {
            flags |= FLAG_SEED;
        }
        if self.map.is_some() {
            flags |= FLAG_MAP;
        }
        let mut writer = Writer::new(HEADER_LEN + 32);
        writer.bytes(MAGIC);
        writer.u16(VERSION);
        writer.u8(flags);
        writer.u8(algorithm_code(self.algorithm));
        writer.u8(self.mode.code());
        writer.u8(self.generation_step.step());
        writer.u16(multiplier);
        writer.u16(self.height);
        writer.u8(self.biome.map_or(0, |biome| biome.index() as u8 + 1));
        if let Some(seed) = self.seed {
            writer.u32(seed);
        }
        if let Some(map) = &self.map {
            let len = u16::try_from(map.len()).map_err(|_| format!("固定地图名过长: {map}"))?;
            writer.u16(len);
            writer.bytes(map.as_bytes());
        }
        Ok(writer.finish())
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, String> {
        let mut reader = Reader::new(bytes);
        if reader.take(4)? != MAGIC {
            return Err("不是世界存档（魔数不匹配）".into());
        }
        let version = reader.u16()?;
        if version != VERSION {
            return Err(format!(
                "不支持的存档版本: {version}（当前 {VERSION}）；旧存档已不兼容，请重新创建世界"
            ));
        }
        let flags = reader.u8()?;
        if flags & !(FLAG_SEED | FLAG_MAP) != 0 {
            return Err(format!("无法识别的存档标志: {flags:#04x}"));
        }
        let algorithm = decode_algorithm(reader.u8()?)?;
        let mode = Mode::decode(reader.u8()?)?;
        let raw_step = reader.u8()?;
        let generation_step = ColumnStep::from_step(raw_step)
            .ok_or_else(|| format!("非法采样步长: {raw_step}；可用：1、2、4、8"))?;
        let size = Size::from_multiplier(u32::from(reader.u16()?)).map_err(str::to_owned)?;
        let height = reader.u16()?;
        if !crate::units::valid_world_height(usize::from(height)) {
            return Err(format!(
                "非法的世界高度: {height}；可用：512、1024、2048"
            ));
        }
        let biome = match reader.u8()? {
            0 => None,
            code => Some(
                Biome::ALL
                    .get(usize::from(code - 1))
                    .copied()
                    .ok_or_else(|| format!("未知群系编号: {code}"))?,
            ),
        };
        let seed = if flags & FLAG_SEED != 0 {
            Some(reader.u32()?)
        } else {
            None
        };
        let map = if flags & FLAG_MAP != 0 {
            let len = usize::from(reader.u16()?);
            let name = std::str::from_utf8(reader.take(len)?)
                .map_err(|_| "固定地图名不是 UTF-8".to_string())?;
            if !valid_name(name) {
                return Err(format!("非法固定地图名: {name}"));
            }
            Some(name.to_owned())
        } else {
            None
        };
        reader.finish()?;
        Ok(Self {
            seed,
            algorithm,
            map,
            mode,
            size,
            generation_step,
            height,
            biome,
        })
    }
}

fn scan(extension: &str) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(DIR) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .filter_map(|entry| {
            let path = entry.ok()?.path();
            if path.extension()? != extension {
                return None;
            }
            path.file_stem()?.to_str().map(str::to_owned)
        })
        .collect();
    names.sort();
    names
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_path() -> PathBuf {
        std::env::temp_dir().join(format!(
            "minecraft-world-{}-{}.world",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ))
    }

    #[test]
    fn round_trips_every_world_parameter_through_the_file() {
        let path = temp_path();
        let spec = WorldSpec {
            seed: Some(999),
            algorithm: Algorithm::GenerationLod,
            map: None,
            mode: Mode::Preview,
            size: Size::parse("4x").unwrap(),
            generation_step: ColumnStep::Exact,
            height: 1024,
            biome: Some(Biome::Steppe),
        };
        let bytes = spec.to_bytes().unwrap();
        assert_eq!(&bytes[..4], MAGIC, "存档带魔数");
        assert!(bytes.len() <= 36, "存档保持紧凑: {} 字节", bytes.len());
        std::fs::write(&path, &bytes).unwrap();
        assert_eq!(WorldSpec::load_from(&path).unwrap(), spec);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn fixed_map_names_round_trip_as_utf8() {
        let spec = WorldSpec {
            map: Some("occlusion-test".into()),
            ..Default::default()
        };
        assert_eq!(WorldSpec::from_bytes(&spec.to_bytes().unwrap()).unwrap(), spec);
    }

    #[test]
    fn truncated_and_unknown_archives_are_rejected() {
        let spec = WorldSpec {
            seed: Some(1),
            ..Default::default()
        };
        let bytes = spec.to_bytes().unwrap();
        for cut in 0..bytes.len() {
            assert!(WorldSpec::from_bytes(&bytes[..cut]).is_err(), "cut={cut}");
        }

        let mut wrong_magic = bytes.clone();
        wrong_magic[0] = b'X';
        assert!(WorldSpec::from_bytes(&wrong_magic).is_err());

        let mut wrong_version = bytes.clone();
        wrong_version[4] = 9;
        assert!(WorldSpec::from_bytes(&wrong_version).is_err());
        let mut legacy_version = bytes.clone();
        legacy_version[4..6].copy_from_slice(&1u16.to_le_bytes());
        let err = WorldSpec::from_bytes(&legacy_version).unwrap_err();
        assert!(err.contains("旧存档已不兼容"));

        let mut unknown_flag = bytes.clone();
        unknown_flag[6] |= 0x80;
        assert!(WorldSpec::from_bytes(&unknown_flag).is_err());

        let mut bad_step = bytes.clone();
        bad_step[9] = 3;
        assert!(WorldSpec::from_bytes(&bad_step).is_err());

        let mut trailing = bytes.clone();
        trailing.push(0);
        assert!(WorldSpec::from_bytes(&trailing).is_err());

        let mut bad_biome = bytes.clone();
        bad_biome[14] = 0xFF;
        assert!(WorldSpec::from_bytes(&bad_biome).is_err());
    }

    #[test]
    fn zero_size_invalid_height_and_invalid_map_names_are_rejected() {
        let mut bytes = WorldSpec::default().to_bytes().unwrap();
        bytes[10..12].copy_from_slice(&0u16.to_le_bytes());
        assert!(WorldSpec::from_bytes(&bytes).is_err());

        for bad in [0u16, 500, 4096] {
            let mut bytes = WorldSpec::default().to_bytes().unwrap();
            bytes[12..14].copy_from_slice(&bad.to_le_bytes());
            assert!(WorldSpec::from_bytes(&bytes).is_err(), "height={bad}");
        }
        for good in [512u16, 1024, 2048] {
            let mut spec = WorldSpec::default();
            spec.height = good;
            assert_eq!(
                WorldSpec::from_bytes(&spec.to_bytes().unwrap()).unwrap().height,
                good
            );
        }

        let spec = WorldSpec {
            map: Some("x".into()),
            ..Default::default()
        };
        let mut bytes = spec.to_bytes().unwrap();
        bytes[HEADER_LEN..HEADER_LEN + 2].copy_from_slice(&0u16.to_le_bytes());
        assert!(WorldSpec::from_bytes(&bytes).is_err());

        let mut bytes = spec.to_bytes().unwrap();
        *bytes.last_mut().unwrap() = 0xFF;
        assert!(WorldSpec::from_bytes(&bytes).is_err(), "非 UTF-8 的地图名");

        let mut bytes = spec.to_bytes().unwrap();
        *bytes.last_mut().unwrap() = b'/';
        assert!(WorldSpec::from_bytes(&bytes).is_err(), "地图名不能越出目录");
    }

    #[test]
    fn world_names_are_restricted_to_file_safe_characters() {
        for valid in ["hills", "my-world_2", "A1"] {
            assert!(WorldSpec::path(valid).is_ok(), "{valid}");
        }
        for invalid in ["", "a/b", "a b", "../x", "世界"] {
            assert!(WorldSpec::path(invalid).is_err(), "{invalid}");
        }
        assert!(
            WorldSpec::path("hills")
                .unwrap()
                .to_string_lossy()
                .ends_with("hills.world")
        );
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
