//! 坐标系与整数坐标类型。
//!
//! 三套坐标，先把它们定清楚，后面 90% 的「方块跑到错误位置」都源于混淆：
//!
//! | 名称     | 类型      | 含义                          |
//! |----------|-----------|-------------------------------|
//! | 世界坐标 | `i32` 三元组 | 全局方块坐标，可正可负        |
//! | 区块坐标 | `ChunkPos`   | 世界坐标 `div_euclid 16`      |
//! | 局部坐标 | `usize` 三元组 | 区块内部 0..16 / 0..world_height |
//!
//! ⚠️ 两个必须记住的坑：
//!
//! 1. **负数必须用 `div_euclid` / `rem_euclid`**。
//!    Rust 的 `/` 向 0 取整：`-1 / 16 == 0`，于是 x = -1 会被算进区块 0，
//!    而局部坐标 `-1 % 16 == -1`，索引直接越界 panic。
//!    `div_euclid(-1, 16) == -1`、`rem_euclid(-1, 16) == 15` 才是我们要的。
//!
//! 2. **索引公式的层序**决定了遍历顺序的效率。
//!    这里用 `idx = (y * 16 + z) * 16 + x`，即 x 最内层、y 最外层。
//!    「同一层 y 的 256 个方块在内存里连续」对逐层生成的 mesher 更友好。
//!
//! 区块高度由世界配置决定（默认 512），垂直方向按 16 高分段。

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
    use crate::units::{DEFAULT_WORLD_HEIGHT, WORLD_MIN_Y};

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
    fn section_and_tile_keys_use_euclidean_conversions_and_half_open_y() {
        for &height in &crate::units::WORLD_HEIGHTS {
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
            assert_eq!(
                SectionPos::from_block(0, height as i32 - 1, 0, height).is_some(),
                true
            );
        }
        assert_eq!(
            SectionPos::from_block(0, DEFAULT_WORLD_HEIGHT as i32, 0, DEFAULT_WORLD_HEIGHT),
            None
        );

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
        assert_eq!(ChunkPos::new(i32::MAX, i32::MAX).checked_origin(), None);
        assert_eq!(WORLD_MIN_Y, 0);
    }
}
