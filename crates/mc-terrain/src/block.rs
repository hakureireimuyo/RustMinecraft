//! 方块定义与属性表。
//!
//! 为什么用「ID + 静态属性表」而不是 `enum` 加 `match`？
//! - mesher 对每个方块的每个面都要问「邻居是不是实心」，这是最热的循环。
//!   查一张 `&'static [BlockInfo]` 是 O(1) 数组索引，缓存友好。
//! - 属性表可以像数据一样被后续系统读取（光照、碰撞、掉落物），
//!   而 `match` 会把知识散落在各处。
//!
mod state;
pub use state::{BlockState, StateId};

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
pub const LIMESTONE: BlockId = 12;
pub const SANDSTONE: BlockId = 13;
pub const RED_SAND: BlockId = 14;
pub const TERRACOTTA: BlockId = 15;
pub const OCHRE: BlockId = 16;
pub const GRAVEL: BlockId = 17;
pub const MUD: BlockId = 18;
pub const CLAY: BlockId = 19;
pub const MOSS: BlockId = 20;
pub const ASH: BlockId = 21;
pub const GRANITE: BlockId = 22;
pub const WATER: BlockId = 23;
pub const SANDY_SOIL: BlockId = 24;
pub const PRAIRIE_GRASS: BlockId = 25;
pub const WEATHERED_LIMESTONE: BlockId = 26;
pub const OBSIDIAN: BlockId = 27;
pub const SOLID_MAGMA: BlockId = 28;
pub const GLASS: BlockId = 29;
pub const SHORT_GRASS: BlockId = 30;
pub const LAVENDER: BlockId = 31;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RenderKind {
    Invisible,
    Cube,
    CutoutCube,
    TranslucentCube,
    Water,
    Plant,
}

impl RenderKind {
    pub fn uses_translucent_pass(self) -> bool {
        matches!(self, Self::CutoutCube | Self::TranslucentCube)
    }
}

pub fn is_plant(id: BlockId) -> bool {
    matches!(id, SHORT_GRASS | LAVENDER)
}

pub struct BlockInfo {
    /// sRGB base color for missing textures and map previews.
    pub color: [u8; 3],
    pub name: &'static str,
    /// 当前只有整格碰撞和无碰撞两种形状。
    pub collidable: bool,
    /// 普通玩家射线能否选中此格。
    pub selectable: bool,
    /// 普通放置能否直接覆盖此格。管理员命令直接写入体素。
    pub replaceable: bool,
    pub render: RenderKind,
    /// 邻居是它时，当前面是否被完全遮挡
    pub is_opaque: bool,
    /// 是否能阻断从相机到目标点的视线。
    pub blocks_sight: bool,
    /// 光照穿过该方块时的额外衰减；15 视为不透光。
    pub light_attenuation: u8,
    /// 方块自身发出的光照等级 0..15。
    pub light_emission: u8,
}

const fn solid(name: &'static str, color: [u8; 3]) -> BlockInfo {
    BlockInfo {
        name,
        color,
        is_opaque: true,
        blocks_sight: true,
        collidable: true,
        selectable: true,
        replaceable: false,
        render: RenderKind::Cube,
        light_attenuation: 15,
        light_emission: 0,
    }
}

pub static INFO: [BlockInfo; 32] = [
    BlockInfo {
        collidable: false,
        selectable: false,
        replaceable: true,
        render: RenderKind::Invisible,
        is_opaque: false,
        blocks_sight: false,
        light_attenuation: 0,
        ..solid("air", [128, 128, 128])
    },
    solid("stone", [124, 124, 126]),
    solid("dirt", [111, 82, 60]),
    solid("grass", [70, 115, 55]),
    solid("jungle_log", [121, 87, 54]),
    BlockInfo {
        is_opaque: false,
        blocks_sight: false,
        render: RenderKind::CutoutCube,
        light_attenuation: 1,
        ..solid("oak_leaves", [46, 106, 38])
    },
    BlockInfo {
        light_emission: 15,
        ..solid("glowstone", [228, 191, 118])
    },
    solid("sand", [181, 160, 124]),
    solid("basalt", [66, 66, 71]),
    solid("snow", [221, 223, 230]),
    BlockInfo {
        is_opaque: false,
        blocks_sight: false,
        render: RenderKind::TranslucentCube,
        light_attenuation: 2,
        ..solid("ice", [149, 188, 206])
    },
    solid("dry_grass", [162, 152, 93]),
    solid("limestone", [196, 193, 170]),
    solid("sandstone", [198, 158, 104]),
    solid("red_sand", [195, 102, 63]),
    solid("terracotta", [153, 72, 50]),
    solid("ochre", [213, 138, 72]),
    solid("gravel", [131, 124, 112]),
    solid("mud", [91, 70, 54]),
    solid("clay", [153, 118, 104]),
    solid("moss", [86, 115, 53]),
    solid("ash", [130, 120, 115]),
    solid("granite", [137, 109, 104]),
    BlockInfo {
        collidable: false,
        selectable: false,
        replaceable: true,
        render: RenderKind::Water,
        is_opaque: false,
        blocks_sight: false,
        light_attenuation: 2,
        ..solid("water", [36, 135, 178])
    },
    solid("sandy_soil", [168, 136, 85]),
    solid("prairie_grass", [128, 148, 70]),
    solid("weathered_limestone", [159, 148, 124]),
    solid("obsidian", [39, 30, 56]),
    solid("solid_magma", [171, 61, 26]),
    BlockInfo {
        is_opaque: false,
        blocks_sight: false,
        render: RenderKind::TranslucentCube,
        light_attenuation: 0,
        ..solid("glass", [200, 224, 232])
    },
    BlockInfo {
        collidable: false,
        selectable: true,
        replaceable: true,
        render: RenderKind::Plant,
        is_opaque: false,
        blocks_sight: false,
        light_attenuation: 0,
        ..solid("short_grass", [90, 142, 59])
    },
    BlockInfo {
        collidable: false,
        selectable: true,
        replaceable: true,
        render: RenderKind::Plant,
        is_opaque: false,
        blocks_sight: false,
        light_attenuation: 0,
        ..solid("lavender", [133, 86, 210])
    },
];

/// 查表。未知 ID 一律按石头处理，避免越界 panic。
pub fn info(id: BlockId) -> &'static BlockInfo {
    INFO.get(id as usize).unwrap_or(&INFO[STONE as usize])
}

pub fn is_translucent(id: BlockId) -> bool {
    info(id).render.uses_translucent_pass()
}

pub fn is_grass(id: BlockId) -> bool {
    matches!(id, GRASS | DRY_GRASS | PRAIRIE_GRASS)
}

pub fn is_air(id: BlockId) -> bool {
    id == AIR
}

pub fn id_named(name: &str) -> Option<BlockId> {
    INFO.iter()
        .position(|b| b.name == name)
        .map(|i| i as BlockId)
}

/// 按 ID 顺序排列的方块名。材质层用它建立「ID → 贴图槽位」映射，
/// 从而不需要反过来依赖本模块。
pub fn names() -> impl Iterator<Item = &'static str> {
    INFO.iter().map(|b| b.name)
}

/// 需要参与外部材质名单配对的方块名（排除空气与实例绘制的草本）。
pub fn material_names() -> impl Iterator<Item = &'static str> {
    INFO.iter()
        .filter(|b| !matches!(b.render, RenderKind::Invisible | RenderKind::Plant))
        .map(|b| b.name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interaction_rules_are_independent_of_face_occlusion() {
        for (id, b) in INFO.iter().enumerate() {
            let id = id as BlockId;
            let passable = matches!(id, AIR | WATER | SHORT_GRASS | LAVENDER);
            assert_eq!(b.collidable, !passable, "{}", b.name);
            assert_eq!(b.selectable, !matches!(id, AIR | WATER), "{}", b.name);
            assert_eq!(b.replaceable, passable, "{}", b.name);
            assert_eq!(is_translucent(id), matches!(id, GLASS | ICE | OAK_LEAVES));
        }
        for id in [GLASS, ICE, OAK_LEAVES] {
            assert!(!info(id).is_opaque && !info(id).blocks_sight);
        }
        assert_eq!(info(OAK_LEAVES).render, RenderKind::CutoutCube);
        assert_eq!(info(GLASS).render, RenderKind::TranslucentCube);
        assert_eq!(info(WATER).render, RenderKind::Water);
        assert_eq!(info(AIR).render, RenderKind::Invisible);
        assert!(info(u16::MAX).collidable && !info(u16::MAX).replaceable);
    }
}
