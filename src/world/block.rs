//! 方块定义与属性表。
//!
//! 为什么用「ID + 静态属性表」而不是 `enum` 加 `match`？
//! - mesher 对每个方块的每个面都要问「邻居是不是实心」，这是最热的循环。
//!   查一张 `&'static [BlockInfo]` 是 O(1) 数组索引，缓存友好。
//! - 属性表可以像数据一样被后续系统读取（光照、碰撞、掉落物），
//!   而 `match` 会把知识散落在各处。
//!
pub type BlockId = u16;

pub const AIR: BlockId = 0;
pub const STONE: BlockId = 1;
pub const DIRT: BlockId = 2;
pub const GRASS: BlockId = 3;
pub const JUNGLE_LOG: BlockId = 4;
pub const OAK_LEAVES: BlockId = 5;
pub const GLOWSTONE: BlockId = 6;
pub const SAND: BlockId = 7;
pub const BASALT: BlockId = 8;
pub const SNOW: BlockId = 9;
pub const ICE: BlockId = 10;
pub const DRY_GRASS: BlockId = 11;

pub struct BlockInfo {
    pub name: &'static str,
    /// 邻居是它时，当前面是否被完全遮挡
    pub is_opaque: bool,
    /// 是否能阻断从相机到目标点的视线。
    pub blocks_sight: bool,
    /// 光照穿过该方块时的额外衰减；15 视为不透光。
    pub light_attenuation: u8,
    /// 方块自身发出的光照等级 0..15。
    pub light_emission: u8,
}

pub static INFO: [BlockInfo; 12] = [
    BlockInfo {
        name: "air",
        is_opaque: false,
        blocks_sight: false,
        light_attenuation: 0,
        light_emission: 0,
    },
    BlockInfo {
        name: "stone",
        is_opaque: true,
        blocks_sight: true,
        light_attenuation: 15,
        light_emission: 0,
    },
    BlockInfo {
        name: "dirt",
        is_opaque: true,
        blocks_sight: true,
        light_attenuation: 15,
        light_emission: 0,
    },
    BlockInfo {
        name: "grass",
        is_opaque: true,
        blocks_sight: true,
        light_attenuation: 15,
        light_emission: 0,
    },
    BlockInfo {
        name: "jungle_log",
        is_opaque: true,
        blocks_sight: true,
        light_attenuation: 15,
        light_emission: 0,
    },
    BlockInfo {
        name: "oak_leaves",
        is_opaque: true,
        blocks_sight: false,
        light_attenuation: 1,
        light_emission: 0,
    },
    BlockInfo {
        name: "glowstone",
        is_opaque: true,
        blocks_sight: true,
        light_attenuation: 15,
        light_emission: 15,
    },
    BlockInfo {
        name: "sand",
        is_opaque: true,
        blocks_sight: true,
        light_attenuation: 15,
        light_emission: 0,
    },
    BlockInfo {
        name: "basalt",
        is_opaque: true,
        blocks_sight: true,
        light_attenuation: 15,
        light_emission: 0,
    },
    BlockInfo {
        name: "snow",
        is_opaque: true,
        blocks_sight: true,
        light_attenuation: 15,
        light_emission: 0,
    },
    BlockInfo {
        name: "ice",
        is_opaque: true,
        blocks_sight: true,
        light_attenuation: 15,
        light_emission: 0,
    },
    BlockInfo {
        name: "dry_grass",
        is_opaque: true,
        blocks_sight: true,
        light_attenuation: 15,
        light_emission: 0,
    },
];

/// 查表。未知 ID 一律按石头处理，避免越界 panic。
pub fn info(id: BlockId) -> &'static BlockInfo {
    INFO.get(id as usize).unwrap_or(&INFO[STONE as usize])
}

pub fn is_air(id: BlockId) -> bool {
    id == AIR
}

pub fn id_named(name: &str) -> Option<BlockId> {
    INFO.iter().position(|b| b.name == name).map(|i| i as BlockId)
}

/// 按 ID 顺序排列的法方块名。材质层用它建立「ID → 贴图槽位」映射，
/// 从而不需要反过来依赖本模块。
pub fn names() -> impl Iterator<Item = &'static str> {
    INFO.iter().map(|b| b.name)
}
