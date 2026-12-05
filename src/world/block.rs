//! 方块定义与属性表。
//!
//! 为什么用「ID + 静态属性表」而不是 `enum` 加 `match`？
//! - mesher 对每个方块的每个面都要问「邻居是不是实心」，这是最热的循环。
//!   查一张 `&'static [BlockInfo]` 是 O(1) 数组索引，缓存友好；
//!   `match` 在编译后也是跳转表，但每次改动方块种类都要动逻辑代码。
//! - 属性表可以像数据一样被后续系统读取（光照、碰撞、掉落物），
//!   而 `match` 会把知识散落在各处。
//!
//! 关键属性：
//! - `is_opaque`：**是否完全不透光**。面剔除就靠它：
//!   邻居是 opaque → 这个面被完全挡住 → 不生成。
//!   注意「实心」和「不透明」不是一回事：玻璃是实心但不透明的反例，
//!   水的处理更麻烦（后面的水体单独一套规则）。

pub type BlockId = u16;

pub const AIR: BlockId = 0;
pub const STONE: BlockId = 1;
pub const DIRT: BlockId = 2;
pub const GRASS: BlockId = 3;

pub struct BlockInfo {
    pub name: &'static str,
    /// 邻居是它时，当前面是否被完全遮挡
    pub is_opaque: bool,
    /// 顶点色（线性空间）。第 9 步会换成图集里的 UV。
    pub color: [f32; 3],
}

static INFO: [BlockInfo; 4] = [
    BlockInfo {
        name: "air",
        is_opaque: false,
        color: [0.0, 0.0, 0.0],
    },
    BlockInfo {
        name: "stone",
        is_opaque: true,
        color: [0.58, 0.58, 0.62],
    },
    BlockInfo {
        name: "dirt",
        is_opaque: true,
        color: [0.48, 0.36, 0.25],
    },
    BlockInfo {
        name: "grass",
        is_opaque: true,
        color: [0.36, 0.68, 0.30],
    },
];

/// 查表。未知 ID 一律按石头处理，避免越界 panic。
pub fn info(id: BlockId) -> &'static BlockInfo {
    &INFO[(id as usize).min(INFO.len() - 1)]
}

pub fn is_air(id: BlockId) -> bool {
    id == AIR
}
