//! 一次启动的完整意图：命令行解析完成后交给 [`crate::app::App`]，
//! App 不再自己读命令行参数。

use std::path::PathBuf;

use crate::units::DEFAULT_WORLD_HEIGHT;
use crate::world::terrain::Biome;
use crate::world::MapKind;

#[derive(Clone, Debug, PartialEq)]
pub struct Launch {
    /// 启动后先显示标题主界面，还是直接进入 `World`。
    pub entry: Entry,
    pub map: MapKind,
    /// 显式种子；`None` 表示沿用默认种子。
    pub seed: Option<u32>,
    /// 世界高度（方块）。
    pub height: u16,
    /// 强制单一群系；`Default` 沿用环境变量或气候分布。
    pub biome: BiomeOverride,
    /// 是否写每秒一行的性能日志。
    pub metrics: bool,
    /// 世界名；有名字时地形缓存落在 `worlds/<名字>/`。
    pub world: Option<String>,
    /// 离屏截图任务；`Some` 时不创建窗口，渲染完直接写 PNG 并退出。
    pub capture: Option<Capture>,
}

impl Default for Launch {
    fn default() -> Self {
        Self {
            entry: Entry::Frontend,
            map: MapKind::Natural,
            seed: None,
            height: DEFAULT_WORLD_HEIGHT as u16,
            biome: BiomeOverride::Default,
            metrics: false,
            world: None,
            capture: None,
        }
    }
}

/// 窗口启动入口。显式命令行仍然可以直接进入世界；裸启动打开前端。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Entry {
    #[default]
    Frontend,
    World,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BiomeOverride {
    #[default]
    Default,
    Clear,
    Force(Biome),
}

/// `minecraft capture` 的任务参数。
#[derive(Clone, Debug, PartialEq)]
pub struct Capture {
    pub path: PathBuf,
    /// 开始渲染后等待多少秒再取帧，给流式加载留时间。
    pub wait: f32,
    /// 固定太阳时刻（秒），`None` 时使用上午光照。
    pub time: Option<f32>,
    pub size: (u32, u32),
    pub camera: Option<CameraSpec>,
    /// 是否启用 HDR 后处理；`false` 时只做直通合成，便于对比原始光照。
    pub post: bool,
    /// 是否等待远景瓦片收敛；`wait` 同时作为超时时间。
    pub converge: bool,
    pub converge_frame: bool,
    pub flight_x: Option<u16>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CameraSpec {
    pub position: [f32; 3],
    /// 角度制，便于命令行填写。
    pub yaw_degrees: f32,
    pub pitch_degrees: f32,
}
