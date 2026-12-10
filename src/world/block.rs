//! 方块定义与属性表。
//!
//! 为什么用「ID + 静态属性表」而不是 `enum` 加 `match`？
//! - mesher 对每个方块的每个面都要问「邻居是不是实心」，这是最热的循环。
//!   查一张 `&'static [BlockInfo]` 是 O(1) 数组索引，缓存友好。
//! - 属性表可以像数据一样被后续系统读取（光照、碰撞、掉落物），
//!   而 `match` 会把知识散落在各处。
//!
//! # 材质编号
//!
//! 每个方块记录 **6 个面的材质编号**，顺序固定为 `+X, -X, +Y, -Y, +Z, -Z`。
//! 材质编号由资源清单映射到具体贴图；外置资源包可以覆盖贴图路径而不改方块定义。
//!
//! 材质编号必须与 `assets/textures/materials.json` 及资源包清单中的键一致。

pub type BlockId = u16;

pub const AIR: BlockId = 0;
pub const STONE: BlockId = 1;
pub const DIRT: BlockId = 2;
pub const GRASS: BlockId = 3;
pub const JUNGLE_LOG: BlockId = 4;
pub const OAK_LEAVES: BlockId = 5;

pub const MATERIAL_STONE: u8 = 0;
pub const MATERIAL_DIRT: u8 = 1;
pub const MATERIAL_GRASS_TOP: u8 = 2;
pub const MATERIAL_GRASS_SIDE: u8 = 3;
pub const MATERIAL_JUNGLE_LOG: u8 = 4;
pub const MATERIAL_JUNGLE_LOG_TOP: u8 = 5;
pub const MATERIAL_OAK_LEAVES: u8 = 6;
pub const MATERIAL_GLASS: u8 = 7;

// 以下编号给阶段 3 的地表规则预留：沙滩、河床、雪线、陡坡裸岩等。
// 贴图还没画时按 `texture::source` 里的回退色显示，画好放进 assets/textures 即生效。
pub const MATERIAL_SAND: u8 = 8;
pub const MATERIAL_SANDSTONE: u8 = 9;
pub const MATERIAL_GRAVEL: u8 = 10;
pub const MATERIAL_CLAY: u8 = 11;
pub const MATERIAL_SNOW: u8 = 12;
pub const MATERIAL_ICE: u8 = 13;
pub const MATERIAL_ANDESITE: u8 = 14;
pub const MATERIAL_GRANITE: u8 = 15;
pub const MATERIAL_BEDROCK: u8 = 16;

/// 六个面的顺序：+X, -X, +Y, -Y, +Z, -Z
const fn uniform_materials(material: u8) -> [u8; 6] {
    [material; 6]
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
    /// 是否能阻断从相机到目标点的视线。
    pub blocks_sight: bool,
    /// 六个面的稳定材质编号，由资源清单解析为纹理数组层。
    pub materials: [u8; 6],
    /// 六个面的颜色乘数（白色 = 不改变贴图）
    pub tints: [[u8; 3]; 6],
}

static INFO: [BlockInfo; 6] = [
    BlockInfo {
        name: "air",
        is_opaque: false,
        blocks_sight: false,
        materials: uniform_materials(MATERIAL_STONE),
        tints: [WHITE; 6],
    },
    BlockInfo {
        name: "stone",
        is_opaque: true,
        blocks_sight: true,
        materials: uniform_materials(MATERIAL_STONE),
        tints: [WHITE; 6],
    },
    BlockInfo {
        name: "dirt",
        is_opaque: true,
        blocks_sight: true,
        materials: uniform_materials(MATERIAL_DIRT),
        tints: [WHITE; 6],
    },
    BlockInfo {
        name: "grass",
        is_opaque: true,
        blocks_sight: true,
        //           +X                    -X                    +Y（顶）              -Y（底）        +Z                    -Z
        materials: [
            MATERIAL_GRASS_SIDE,
            MATERIAL_GRASS_SIDE,
            MATERIAL_GRASS_TOP,
            MATERIAL_DIRT,
            MATERIAL_GRASS_SIDE,
            MATERIAL_GRASS_SIDE,
        ],
        // 只有顶面染成草绿：灰度的 grass_top × 这个颜色 = 有颜色的草
        // 侧面贴图里已经画好了绿色草边，不需要再乘
        tints: [WHITE, WHITE, GRASS_GREEN, WHITE, WHITE, WHITE],
    },
    BlockInfo {
        name: "jungle_log",
        is_opaque: true,
        blocks_sight: true,
        materials: [
            MATERIAL_JUNGLE_LOG,
            MATERIAL_JUNGLE_LOG,
            MATERIAL_JUNGLE_LOG_TOP,
            MATERIAL_JUNGLE_LOG_TOP,
            MATERIAL_JUNGLE_LOG,
            MATERIAL_JUNGLE_LOG,
        ],
        tints: [WHITE; 6],
    },
    BlockInfo {
        name: "oak_leaves",
        is_opaque: true,
        blocks_sight: false,
        materials: uniform_materials(MATERIAL_OAK_LEAVES),
        tints: [WHITE; 6],
    },
];

/// 查表。未知 ID 一律按石头处理，避免越界 panic。
pub fn info(id: BlockId) -> &'static BlockInfo {
    INFO.get(id as usize).unwrap_or(&INFO[STONE as usize])
}

pub fn is_air(id: BlockId) -> bool {
    id == AIR
}
