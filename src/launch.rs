//! 一次启动的完整意图：命令行解析完成后交给 [`crate::app::App`]，
//! App 不再自己读命令行参数。

use crate::preview::Preview;
use crate::world::MapKind;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Launch {
    /// `None` 表示由 `settings.json` 的 generation_lod 决定生成算法。
    pub map: Option<MapKind>,
    /// 显式种子；`None` 表示沿用默认种子（预览模式下随机）。
    pub seed: Option<u32>,
    pub mode: Mode,
    /// 是否写每秒一行的性能日志。
    pub metrics: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Mode {
    /// 流式加载、无限世界的游戏模式。
    #[default]
    Play,
    /// 固定边界、无玩家、自由飞行的地形预览。
    Preview(Preview),
}
