//! 生成页使用共享格网坐标；这里的瓦片以一个生成页为基准。

pub use mc_grid::coords::{ChunkPos, GENERATION_PAGE_X, GENERATION_PAGE_Z, VOXEL_SECTION_SIZE};

/// 四叉树远景瓦片键；`level` 0 的瓦片边长是一个生成页。
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub struct TileKey {
    pub level: u32,
    pub x: i32,
    pub z: i32,
}

impl TileKey {
    pub fn tile_size(level: u32) -> Option<i32> {
        let size = GENERATION_PAGE_X.checked_shl(level)?;
        i32::try_from(size).ok().filter(|side| *side > 0)
    }

    pub fn containing(wx: i32, wz: i32, level: u32) -> Option<Self> {
        let side = Self::tile_size(level)?;
        Some(Self {
            level,
            x: wx.div_euclid(side),
            z: wz.div_euclid(side),
        })
    }

    pub fn checked_origin(self) -> Option<(i32, i32)> {
        let side = Self::tile_size(self.level)?;
        Some((self.x.checked_mul(side)?, self.z.checked_mul(side)?))
    }

    pub fn origin(self) -> (i32, i32) {
        self.checked_origin()
            .expect("远景瓦片原点超出 i32 坐标范围")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tiles_use_euclidean_conversions_and_reject_oversized_levels() {
        for level in 0..=8 {
            let side = TileKey::tile_size(level).unwrap();
            let key = TileKey::containing(-1, 63, level).unwrap();
            let (ox, oz) = key.origin();
            assert!(ox <= -1 && -1 < ox + side);
            assert!(oz <= 63 && 63 < oz + side);
            assert_eq!(TileKey::containing(ox, oz, level), Some(key));
        }
        assert_eq!(TileKey::tile_size(40), None);
        assert_eq!(TileKey::containing(0, 0, 40), None);
    }
}
