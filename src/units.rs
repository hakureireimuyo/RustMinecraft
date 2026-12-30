//! 游戏组合格网尺寸与地形配置；视距、渲染聚簇和命令行参数由宿主决定。

pub use mc_grid::units::*;
pub use mc_terrain::units::*;

/// 一个渲染聚簇包含多少个生成页。
pub const RENDER_CLUSTER_CHUNKS: usize = 4;
/// 一个渲染聚簇的水平边长（方块）。
pub const RENDER_CLUSTER_BLOCKS: usize = RENDER_CLUSTER_CHUNKS * GENERATION_PAGE_X;

/// 默认全细节半径（生成页计）。
pub const DEFAULT_DETAIL_CHUNKS: i32 = 16;
/// 默认加载/可见半径（生成页计）。
pub const DEFAULT_DISTANCE_CHUNKS: i32 = 96;
/// 默认全细节方块半径。
pub const DEFAULT_DETAIL_BLOCKS: i32 = DEFAULT_DETAIL_CHUNKS * GENERATION_PAGE_X as i32;
/// 默认加载/可见方块半径。
pub const DEFAULT_DISTANCE_BLOCKS: i32 = DEFAULT_DISTANCE_CHUNKS * GENERATION_PAGE_Z as i32;

pub fn parse_world_height(text: &str) -> Result<usize, String> {
    let height: usize = text
        .parse()
        .map_err(|_| format!("--height 需要 512、1024 或 2048：{text}"))?;
    if valid_world_height(height) {
        Ok(height)
    } else {
        Err(format!("--height 需要 512、1024 或 2048：{text}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn height_argument_and_default_view_distances() {
        assert_eq!(parse_world_height("512"), Ok(512));
        assert_eq!(parse_world_height("2048"), Ok(2048));
        assert!(parse_world_height("500").is_err());
        assert!(parse_world_height("4096").is_err());
        assert_eq!(DEFAULT_DETAIL_BLOCKS, 256);
        assert_eq!(DEFAULT_DISTANCE_BLOCKS, 1536);
    }
}
