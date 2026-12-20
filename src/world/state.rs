//! 存档的可变运行状态：`worlds/<名字>/state.bin`。
//!
//! 世界文件只记录生成参数，地形缓存是可重建的派生数据；已经流逝的游戏时间属于玩家进度，
//! 单独保存在存档目录里。布局为小端定长头：
//!
//! ```text
//! 0..4   魔数 "MCST"
//! 4..6   格式版本 u16（当前 1）
//! 6..10  累计游戏时间 f32 秒（从创世起连续累加，不按昼夜周期回绕）
//! ```

use std::io::ErrorKind;
use std::path::PathBuf;

use super::binary::{Reader, Writer};
use super::spec::WorldSpec;

const MAGIC: &[u8; 4] = b"MCST";
const VERSION: u16 = 1;
const FILE_NAME: &str = "state.bin";
const BYTE_LEN: usize = 10;
const MAX_ELAPSED_SECONDS: f32 = 1.0e9;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WorldState {
    /// 累计游戏时间（秒）。渲染时对昼夜周期取模得到当前时刻，余数也保留季节进度。
    pub elapsed_seconds: f32,
}

impl Default for WorldState {
    fn default() -> Self {
        Self { elapsed_seconds: 0.0 }
    }
}

impl WorldState {
    pub fn path(name: &str) -> Result<PathBuf, String> {
        Ok(WorldSpec::dir(name)?.join(FILE_NAME))
    }

    pub fn to_bytes(self) -> Result<Vec<u8>, String> {
        if !self.elapsed_seconds.is_finite()
            || self.elapsed_seconds < 0.0
            || self.elapsed_seconds > MAX_ELAPSED_SECONDS
        {
            return Err(format!("非法游戏时间: {}", self.elapsed_seconds));
        }
        let mut writer = Writer::new(BYTE_LEN);
        writer.bytes(MAGIC);
        writer.u16(VERSION);
        writer.f32(self.elapsed_seconds);
        Ok(writer.finish())
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, String> {
        let mut reader = Reader::new(bytes);
        if reader.take(4)? != MAGIC {
            return Err("不是世界运行状态存档（魔数不匹配）".into());
        }
        let version = reader.u16()?;
        if version != VERSION {
            return Err(format!(
                "不支持的运行状态版本: {version}（当前 {VERSION}）；请删除旧的状态文件后重新进入世界"
            ));
        }
        let elapsed_seconds = reader.f32()?;
        reader.finish()?;
        if !elapsed_seconds.is_finite()
            || elapsed_seconds < 0.0
            || elapsed_seconds > MAX_ELAPSED_SECONDS
        {
            return Err(format!("非法游戏时间: {elapsed_seconds}"));
        }
        Ok(Self { elapsed_seconds })
    }

    /// 读取存档时间；尚未写入过状态的新世界返回 `None`。损坏或未知版本必须显式报错。
    pub fn load(name: &str) -> Result<Option<Self>, String> {
        let path = Self::path(name)?;
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(err) if err.kind() == ErrorKind::NotFound => return Ok(None),
            Err(err) => return Err(format!("{}: {err}", path.display())),
        };
        Self::from_bytes(&bytes)
            .map(Some)
            .map_err(|err| format!("{}: {err}", path.display()))
    }

    /// 同目录临时文件写完再替换，避免退出时留下半截状态。
    pub fn save(self, name: &str) -> Result<(), String> {
        let path = Self::path(name)?;
        let dir = path.parent().ok_or_else(|| format!("{} 没有父目录", path.display()))?;
        std::fs::create_dir_all(dir).map_err(|err| format!("{}: {err}", dir.display()))?;
        let bytes = self.to_bytes()?;
        let temp = dir.join(format!("{FILE_NAME}.{}.tmp", std::process::id()));
        std::fs::write(&temp, bytes).map_err(|err| format!("{}: {err}", temp.display()))?;
        std::fs::rename(&temp, &path).map_err(|err| format!("{}: {err}", path.display()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn elapsed_time_round_trips_and_bad_files_are_rejected() {
        let state = WorldState { elapsed_seconds: 86_412.5 };
        let bytes = state.to_bytes().unwrap();
        assert_eq!(&bytes[..4], MAGIC);
        assert_eq!(bytes.len(), BYTE_LEN);
        assert_eq!(WorldState::from_bytes(&bytes).unwrap(), state);

        for cut in 0..bytes.len() {
            assert!(WorldState::from_bytes(&bytes[..cut]).is_err(), "cut={cut}");
        }
        let mut trailing = bytes.clone();
        trailing.push(0);
        assert!(WorldState::from_bytes(&trailing).is_err());
        let mut wrong_version = bytes.clone();
        wrong_version[4..6].copy_from_slice(&2u16.to_le_bytes());
        assert!(WorldState::from_bytes(&wrong_version).is_err());
        for bad in [f32::NAN, f32::INFINITY, -1.0, MAX_ELAPSED_SECONDS * 2.0] {
            assert!(WorldState { elapsed_seconds: bad }.to_bytes().is_err());
        }
    }

    #[test]
    fn state_file_is_isolated_per_world_and_removed_with_world_data() {
        let name = format!("state-test-{}", std::process::id());
        let dir = WorldSpec::dir(&name).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(WorldState::load(&name).unwrap(), None);
        let state = WorldState { elapsed_seconds: 12_345.75 };
        state.save(&name).unwrap();
        assert_eq!(WorldState::load(&name).unwrap(), Some(state));
        state.save(&name).unwrap();
        assert_eq!(WorldState::from_bytes(&std::fs::read(WorldState::path(&name).unwrap()).unwrap()).unwrap(), state);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
