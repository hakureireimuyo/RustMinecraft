//! 方块定义与属性表。
//!
//! 为什么用「ID + 静态属性表」而不是 `enum` 加 `match`？
//! - mesher 对每个方块的每个面都要问「邻居是不是实心」，这是最热的循环。
//!   查一张 `&'static [BlockInfo]` 是 O(1) 数组索引，缓存友好。
//! - 属性表可以像数据一样被后续系统读取（光照、碰撞、掉落物），
//!   而 `match` 会把知识散落在各处。
//!
//! # 图集格子索引
//!
//! 每个方块记录 **6 个面的贴图格子**，顺序固定为 `+X, -X, +Y, -Y, +Z, -Z`。
//! 这样草的顶面和侧面能用不同的图（MC 就是这样）。
//!
//! 格子编号对应 `assets/textures/atlas.png` 的排列顺序（见 `texture` 模块的文档）。
//! **拿到真图集后，如果编号不一致，只改这里即可。**

pub type BlockId = u16;

pub const AIR: BlockId = 0;
pub const STONE: BlockId = 1;
pub const DIRT: BlockId = 2;
pub const GRASS: BlockId = 3;

/// 图集格子编号（占位图集的排列）
pub const TILE_STONE: u16 = 0;
pub const TILE_DIRT: u16 = 1;
pub const TILE_GRASS_TOP: u16 = 2;
pub const TILE_GRASS_SIDE: u16 = 3;

/// 六个面的顺序：+X, -X, +Y, -Y, +Z, -Z
const fn uniform_tiles(tile: u16) -> [u16; 6] {
    [tile; 6]
}

pub struct BlockInfo {
    pub name: &'static str,
    /// 邻居是它时，当前面是否被完全遮挡
    pub is_opaque: bool,
    /// 六个面的图集格子索引
    pub tiles: [u16; 6],
}

static INFO: [BlockInfo; 4] = [
    BlockInfo {
        name: "air",
        is_opaque: false,
        tiles: uniform_tiles(0),
    },
    BlockInfo {
        name: "stone",
        is_opaque: true,
        tiles: uniform_tiles(TILE_STONE),
    },
    BlockInfo {
        name: "dirt",
        is_opaque: true,
        tiles: uniform_tiles(TILE_DIRT),
    },
    BlockInfo {
        name: "grass",
        is_opaque: true,
        //          +X            -X            +Y（顶）            -Y（底）      +Z            -Z
        tiles: [
            TILE_GRASS_SIDE,
            TILE_GRASS_SIDE,
            TILE_GRASS_TOP,
            TILE_DIRT,
            TILE_GRASS_SIDE,
            TILE_GRASS_SIDE,
        ],
    },
];

/// 查表。未知 ID 一律按石头处理，避免越界 panic。
pub fn info(id: BlockId) -> &'static BlockInfo {
    &INFO[(id as usize).min(INFO.len() - 1)]
}

pub fn is_air(id: BlockId) -> bool {
    id == AIR
}
