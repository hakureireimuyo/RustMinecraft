//! 世界格转换为水平生成页、三维体素段与段内局部坐标。
//! 负坐标必须用欧几里得除法：世界 X = -1 属于第 -1 页的最后一格，而不是第 0 页。

use crate::units::WorldBounds;

/// 尺寸常量本身定义在 [`crate::units`]；这里重导出给世界层使用。
pub use crate::units::{GENERATION_PAGE_X, GENERATION_PAGE_Z, VOXEL_SECTION_SIZE};

/// 生成页（二维区块）坐标；垂直方向整根柱子属于同一个页。
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct ChunkPos {
    pub x: i32,
    pub z: i32,
}

impl ChunkPos {
    pub const fn new(x: i32, z: i32) -> Self {
        Self { x, z }
    }

    /// 世界方块坐标 → 它所属的生成页。
    pub fn from_block(wx: i32, wz: i32) -> Self {
        Self {
            x: wx.div_euclid(GENERATION_PAGE_X as i32),
            z: wz.div_euclid(GENERATION_PAGE_Z as i32),
        }
    }

    /// 生成页原点（最小角）的世界坐标；超出 i32 范围时返回 `None`。
    pub fn checked_origin(self) -> Option<(i32, i32)> {
        let x = self.x.checked_mul(GENERATION_PAGE_X as i32)?;
        let z = self.z.checked_mul(GENERATION_PAGE_Z as i32)?;
        Some((x, z))
    }

    /// 生成页原点（最小角）的世界坐标。
    pub fn origin(self) -> (i32, i32) {
        self.checked_origin()
            .expect("生成页原点超出 i32 世界坐标范围")
    }

    /// 世界坐标 → 生成页内的局部坐标（0..16）。
    pub fn local_x(wx: i32) -> usize {
        wx.rem_euclid(GENERATION_PAGE_X as i32) as usize
    }

    pub fn local_z(wz: i32) -> usize {
        wz.rem_euclid(GENERATION_PAGE_Z as i32) as usize
    }
}

/// 16³ 体素段的三维坐标；Y 使用半开世界边界 `[min_y, max_y)`。
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub struct SectionPos {
    pub x: i32,
    pub y: i32,
    pub z: i32,
}

impl SectionPos {
    pub const SIZE: i32 = VOXEL_SECTION_SIZE as i32;

    pub const fn new(x: i32, y: i32, z: i32) -> Self {
        Self { x, y, z }
    }

    /// 世界方块坐标 → 体素段坐标；Y 不在 `[0, height)` 内时返回 `None`。
    pub fn from_block(wx: i32, wy: i32, wz: i32, height: usize) -> Option<Self> {
        if !WorldBounds::for_height(height).contains(wy) {
            return None;
        }
        Some(Self {
            x: wx.div_euclid(Self::SIZE),
            y: wy.div_euclid(Self::SIZE),
            z: wz.div_euclid(Self::SIZE),
        })
    }

    pub fn checked_origin(self) -> Option<[i32; 3]> {
        Some([
            self.x.checked_mul(Self::SIZE)?,
            self.y.checked_mul(Self::SIZE)?,
            self.z.checked_mul(Self::SIZE)?,
        ])
    }

    pub fn origin(self) -> [i32; 3] {
        self.checked_origin().expect("体素段原点超出 i32 坐标范围")
    }

    /// 世界坐标 → 段内局部坐标（0..16）。
    pub fn local(wx: i32, wy: i32, wz: i32) -> [usize; 3] {
        [
            wx.rem_euclid(Self::SIZE) as usize,
            wy.rem_euclid(Self::SIZE) as usize,
            wz.rem_euclid(Self::SIZE) as usize,
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::WORLD_MIN_Y;

    const SAMPLES: [i32; 9] = [-65, -33, -32, -1, 0, 31, 32, 63, 64];

    #[test]
    fn block_and_page_coordinates_round_trip_across_origin_and_large_values() {
        for &x in &SAMPLES {
            for &z in &SAMPLES {
                let page = ChunkPos::from_block(x, z);
                let (ox, oz) = page.origin();
                assert_eq!(ox + ChunkPos::local_x(x) as i32, x);
                assert_eq!(oz + ChunkPos::local_z(z) as i32, z);
                assert!(ChunkPos::from_block(x, z) == page);
            }
        }
        for &value in &[1_000_000, -1_000_000, i32::MAX - 1, i32::MIN + 1] {
            let page = ChunkPos::from_block(value, -value);
            let (ox, oz) = page.origin();
            assert_eq!(ox + ChunkPos::local_x(value) as i32, value);
            assert_eq!(oz + ChunkPos::local_z(-value) as i32, -value);
        }
    }

    #[test]
    fn sections_use_euclidean_conversions_and_half_open_y() {
        for height in [1, 16, 17, 512, 1024, 2048] {
            for y in [0i32, 15, 16, 255, 511] {
                if y as usize >= height {
                    continue;
                }
                for &x in &SAMPLES {
                    let section = SectionPos::from_block(x, y, -x, height).unwrap();
                    let [ox, oy, oz] = section.origin();
                    let [lx, ly, lz] = SectionPos::local(x, y, -x);
                    assert_eq!((ox + lx as i32, oy + ly as i32, oz + lz as i32), (x, y, -x));
                    assert_eq!(SectionPos::from_block(ox, oy, oz, height), Some(section));
                }
            }
            assert_eq!(SectionPos::from_block(0, -1, 0, height), None);
            assert_eq!(SectionPos::from_block(0, height as i32, 0, height), None);
            assert!(SectionPos::from_block(0, height as i32 - 1, 0, height).is_some());
        }
        assert_eq!(ChunkPos::new(i32::MAX, i32::MAX).checked_origin(), None);
        assert_eq!(SectionPos::new(0, i32::MIN, 0).checked_origin(), None);
        assert_eq!(WORLD_MIN_Y, 0);
    }
}
