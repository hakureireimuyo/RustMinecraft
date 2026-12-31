//! 生成页、体素段的基础尺寸与格网范围。世界高度由调用方提供。

/// 生成页（二维区块键）在 X 方向的边长（方块）。
pub const GENERATION_PAGE_X: usize = 16;
/// 生成页在 Z 方向的边长（方块）。
pub const GENERATION_PAGE_Z: usize = 16;
/// 体素段（mesh section）水平边长（方块）。
pub const VOXEL_SECTION_SIZE: usize = 16;
/// 体素段垂直高度（方块）。
pub const VOXEL_SECTION_HEIGHT: usize = 16;
/// 世界 Y 下界（包含）。
pub const WORLD_MIN_Y: i32 = 0;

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
        for height in [1, 16, 17, 512, 1024, 2048] {
            let bounds = WorldBounds::for_height(height);
            assert!(bounds.contains(WORLD_MIN_Y));
            assert!(!bounds.contains(bounds.max_y));
            assert_eq!(bounds.height(), height);
        }
        assert_eq!(WorldBounds::new(5, 5), None);
        assert_eq!(BlockRadius::new(-1), None);
        assert_eq!(BlockRadius::from_chunks(16).unwrap().blocks(), 256);
        assert_eq!(BlockRadius::from_chunks(1).unwrap().chunks_ceil(), 1);
        assert_eq!(BlockRadius::new(17).unwrap().chunks_ceil(), 2);
        assert_eq!(BlockRadius::from_chunks(i32::MAX), None);
    }
}
