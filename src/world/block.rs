//! 方块定义与属性表。
//!
//! 为什么用「ID + 静态属性表」而不是 `enum` 加 `match`？
//! - mesher 对每个方块的每个面都要问「邻居是不是实心」，这是最热的循环。
//!   查一张 `&'static [BlockInfo]` 是 O(1) 数组索引，缓存友好。
//! - 属性表可以像数据一样被后续系统读取（光照、碰撞、掉落物），
//!   而 `match` 会把知识散落在各处。
//!
//! # 纹理层索引
//!
//! 每个方块记录 **6 个面的纹理层**，顺序固定为 `+X, -X, +Y, -Y, +Z, -Z`。
//! 「层」对应纹理数组（texture_2d_array）的第几个 layer，
//! 也就是 `assets/textures/` 里第几张图。这样草的顶面和侧面能用不同的图。
//!
//! **换素材后如果编号不一致，只改这里即可。**

pub type BlockId = u16;

pub const AIR: BlockId = 0;
pub const STONE: BlockId = 1;
pub const DIRT: BlockId = 2;
pub const GRASS: BlockId = 3;

/// 纹理数组的层编号（对应 `texture::source::PART_FILES` 的顺序）
pub const LAYER_STONE: u16 = 0;
pub const LAYER_DIRT: u16 = 1;
pub const LAYER_GRASS_TOP: u16 = 2;
pub const LAYER_GRASS_SIDE: u16 = 3;

/// 六个面的顺序：+X, -X, +Y, -Y, +Z, -Z
const fn uniform_layers(layer: u16) -> [u16; 6] {
    [layer; 6]
}

/// 草方块顶面的颜色。
/// MC 的 `grass_block_top` 是**灰度图**，真实颜色靠这个乘数着色，
/// 所以换群系只需要换这个值（不需要换贴图）。
/// `#91BD59` = MC 平原草色。
const GRASS_GREEN: [u8; 3] = [145, 189, 89];
const WHITE: [u8; 3] = [255, 255, 255];

pub struct BlockInfo {
    pub name: &'static str,
    /// 邻居是它时，当前面是否被完全遮挡
    pub is_opaque: bool,
    /// 六个面的纹理层索引
    pub layers: [u16; 6],
    /// 六个面的颜色乘数（白色 = 不改变贴图）
    pub tints: [[u8; 3]; 6],
}

static INFO: [BlockInfo; 4] = [
    BlockInfo {
        name: "air",
        is_opaque: false,
        layers: uniform_layers(0),
        tints: [WHITE; 6],
    },
    BlockInfo {
        name: "stone",
        is_opaque: true,
        layers: uniform_layers(LAYER_STONE),
        tints: [WHITE; 6],
    },
    BlockInfo {
        name: "dirt",
        is_opaque: true,
        layers: uniform_layers(LAYER_DIRT),
        tints: [WHITE; 6],
    },
    BlockInfo {
        name: "grass",
        is_opaque: true,
        //           +X                    -X                    +Y（顶）              -Y（底）        +Z                    -Z
        layers: [
            LAYER_GRASS_SIDE,
            LAYER_GRASS_SIDE,
            LAYER_GRASS_TOP,
            LAYER_DIRT,
            LAYER_GRASS_SIDE,
            LAYER_GRASS_SIDE,
        ],
        // 只有顶面染成草绿：灰度的 grass_top × 这个颜色 = 有颜色的草
        // 侧面贴图里已经画好了绿色草边，不需要再乘
        tints: [
            WHITE,
            WHITE,
            GRASS_GREEN,
            WHITE,
            WHITE,
            WHITE,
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
