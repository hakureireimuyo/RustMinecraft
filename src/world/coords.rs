//! 坐标系与整数坐标类型。
//!
//! 三套坐标，先把它们定清楚，后面 90% 的「方块跑到错误位置」都源于混淆：
//!
//! | 名称     | 类型      | 含义                          |
//! |----------|-----------|-------------------------------|
//! | 世界坐标 | `i32` 三元组 | 全局方块坐标，可正可负        |
//! | 区块坐标 | `ChunkPos`   | 世界坐标 `div_euclid 16`      |
//! | 局部坐标 | `usize` 三元组 | 区块内部 0..16 / 0..CHUNK_SIZE_Y |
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
//! 关于高度：MC 现在是 -64..320（384 层）。这里取 **256**：
//! 单区块 16×256×16 = 65536 个方块（128 KB），
//! 视距 16 时约 1225 个区块 ≈ 157 MB 方块数据。

pub const CHUNK_SIZE_X: usize = 16;
pub const CHUNK_SIZE_Y: usize = 256;
pub const CHUNK_SIZE_Z: usize = 16;

/// 区块的二维坐标（垂直方向不分块，整根柱子在一个区块里）。
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct ChunkPos {
    pub x: i32,
    pub z: i32,
}

impl ChunkPos {
    pub const fn new(x: i32, z: i32) -> Self {
        Self { x, z }
    }

    /// 世界方块坐标 → 它所属的区块
    pub fn from_block(wx: i32, wz: i32) -> Self {
        Self {
            x: wx.div_euclid(CHUNK_SIZE_X as i32),
            z: wz.div_euclid(CHUNK_SIZE_Z as i32),
        }
    }

    /// 区块原点（最小角）的世界坐标
    pub fn origin(self) -> (i32, i32) {
        (
            self.x * CHUNK_SIZE_X as i32,
            self.z * CHUNK_SIZE_Z as i32,
        )
    }

    /// 世界坐标 → 区块内的局部坐标（0..16）
    pub fn local_x(wx: i32) -> usize {
        wx.rem_euclid(CHUNK_SIZE_X as i32) as usize
    }

    pub fn local_z(wz: i32) -> usize {
        wz.rem_euclid(CHUNK_SIZE_Z as i32) as usize
    }
}
