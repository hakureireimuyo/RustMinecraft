//! 世界的物理尺度（方块数）与校验类型。
//!
//! 坐标、LOD、渲染聚簇和着色器都从这一页读取数字，避免 16 方块生成页、
//! 16 方块体素段和 64 方块渲染聚簇被混成同一个“区块”概念。

/// 生成页（二维区块键）在 X 方向的边长（方块）。
pub const GENERATION_PAGE_X: usize = 16;
/// 生成页在 Z 方向的边长（方块）。
pub const GENERATION_PAGE_Z: usize = 16;
/// 体素段（mesh section）水平边长（方块）。
pub const VOXEL_SECTION_SIZE: usize = 16;
/// 体素段垂直高度（方块）。
pub const VOXEL_SECTION_HEIGHT: usize = 16;
/// 一个渲染聚簇包含多少个生成页。
pub const RENDER_CLUSTER_CHUNKS: usize = 4;
/// 一个渲染聚簇的水平边长（方块）。
pub const RENDER_CLUSTER_BLOCKS: usize = RENDER_CLUSTER_CHUNKS * GENERATION_PAGE_X;

/// 世界 Y 下界（包含）。
pub const WORLD_MIN_Y: i32 = 0;
/// 默认世界高度（方块）。世界实际上界是半开区间 `[0, height)`。
pub const DEFAULT_WORLD_HEIGHT: usize = 2048;
/// 允许的最大世界高度（方块）。
pub const MAX_WORLD_HEIGHT: usize = 2048;
/// 玩家可选的世界高度。
pub const WORLD_HEIGHTS: [usize; 3] = [512, 1024, 2048];

pub fn valid_world_height(height: usize) -> bool {
    WORLD_HEIGHTS.contains(&height)
}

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

/// 默认全细节半径（生成页计）。
pub const DEFAULT_DETAIL_CHUNKS: i32 = 16;
/// 默认加载/可见半径（生成页计）。
pub const DEFAULT_DISTANCE_CHUNKS: i32 = 96;
/// 默认全细节方块半径。
pub const DEFAULT_DETAIL_BLOCKS: i32 = DEFAULT_DETAIL_CHUNKS * GENERATION_PAGE_X as i32;
/// 默认加载/可见方块半径。
pub const DEFAULT_DISTANCE_BLOCKS: i32 = DEFAULT_DISTANCE_CHUNKS * GENERATION_PAGE_Z as i32;

/// 半开的世界纵向范围 `[min_y, max_y)`。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WorldBounds {
    pub min_y: i32,
    pub max_y: i32,
}

impl WorldBounds {
    pub fn for_height(height: usize) -> Self {
        Self {
            min_y: WORLD_MIN_Y,
            max_y: WORLD_MIN_Y + height as i32,
        }
    }

    pub const fn new(min_y: i32, max_y: i32) -> Option<Self> {
        if min_y < max_y {
            Some(Self { min_y, max_y })
        } else {
            None
        }
    }

    pub const fn contains(self, y: i32) -> bool {
        y >= self.min_y && y < self.max_y
    }

    pub const fn height(self) -> usize {
        (self.max_y - self.min_y) as usize
    }
}

/// 以方块为单位的非负半径，构造时拒绝负数。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct BlockRadius(i32);

impl BlockRadius {
    pub const ZERO: Self = Self(0);

    pub const fn new(blocks: i32) -> Option<Self> {
        if blocks >= 0 {
            Some(Self(blocks))
        } else {
            None
        }
    }

    pub fn from_chunks(chunks: i32) -> Option<Self> {
        chunks
            .checked_mul(GENERATION_PAGE_X as i32)
            .and_then(Self::new)
    }

    pub const fn blocks(self) -> i32 {
        self.0
    }

    /// 覆盖该方块半径所需的生成页圈数（向上取整）。
    pub fn chunks_ceil(self) -> i32 {
        let size = GENERATION_PAGE_X as i32;
        self.0 / size + i32::from(self.0 % size != 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounds_are_half_open_and_radius_rejects_negative_values() {
        for height in WORLD_HEIGHTS {
            let bounds = WorldBounds::for_height(height);
            assert!(bounds.contains(WORLD_MIN_Y));
            assert!(!bounds.contains(bounds.max_y));
            assert_eq!(bounds.height(), height);
        }
        assert_eq!(parse_world_height("512"), Ok(512));
        assert_eq!(parse_world_height("2048"), Ok(2048));
        assert!(parse_world_height("500").is_err());
        assert!(parse_world_height("4096").is_err());
        assert_eq!(WorldBounds::new(5, 5), None);
        assert_eq!(BlockRadius::new(-1), None);
        assert_eq!(BlockRadius::from_chunks(16).unwrap().blocks(), 256);
        assert_eq!(BlockRadius::from_chunks(1).unwrap().chunks_ceil(), 1);
        assert_eq!(DEFAULT_DETAIL_BLOCKS, 256);
        assert_eq!(DEFAULT_DISTANCE_BLOCKS, 1536);
    }
}
