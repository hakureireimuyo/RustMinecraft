//! 地形生成器与游戏世界配置共用的高度档位。

/// 默认世界高度（方块）。世界实际上界是半开区间 `[0, height)`。
pub const DEFAULT_WORLD_HEIGHT: usize = 2048;
/// 允许的最大世界高度（方块）。
pub const MAX_WORLD_HEIGHT: usize = 2048;
/// 玩家可选的世界高度。
pub const WORLD_HEIGHTS: [usize; 3] = [512, 1024, 2048];

pub fn valid_world_height(height: usize) -> bool {
    WORLD_HEIGHTS.contains(&height)
}
