//! 方块定义与属性表。
//!
//! 为什么用「ID + 静态属性表」而不是 `enum` 加 `match`？
//! - mesher 对每个方块的每个面都要问「邻居是不是实心」，这是最热的循环。
//!   查一张 `&'static [BlockInfo]` 是 O(1) 数组索引，缓存友好。
//! - 属性表可以像数据一样被后续系统读取（光照、碰撞、掉落物），
//!   而 `match` 会把知识散落在各处。
//!
mod parts;
pub use parts::{Bounds, Part, Shape};
mod model;
pub use model::{AlphaMode, Geometry, GlassTint, Medium, Model, PointLight};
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
pub const STONE_SLAB: BlockId = 32;
pub const TORCH: BlockId = 33;
pub const RED_STAINED_GLASS: BlockId = 34;
pub const GREEN_STAINED_GLASS: BlockId = 35;
pub const BLUE_STAINED_GLASS: BlockId = 36;

pub fn is_glass(id: BlockId) -> bool {
    matches!(info(id).model.medium, Medium::Glass(_))
}

pub fn is_plant(id: BlockId) -> bool {
    matches!(id, SHORT_GRASS | LAVENDER)
}

pub struct BlockInfo {
    /// sRGB base color for missing textures and map previews.
    pub color: [u8; 3],
    pub name: &'static str,
    /// 普通放置能否直接覆盖此格。管理员命令直接写入体素。
    pub replaceable: bool,
    pub model: &'static Model,
    /// 邻居是它时，当前面是否被完全遮挡
    pub is_opaque: bool,
    /// 是否能阻断从相机到目标点的视线。
    pub blocks_sight: bool,
}

const fn solid(name: &'static str, color: [u8; 3]) -> BlockInfo {
    BlockInfo {
        name,
        color,
        is_opaque: true,
        blocks_sight: true,
        replaceable: false,
        model: &model::CUBE,
    }
}

pub static INFO: [BlockInfo; 37] = [
    BlockInfo {
        replaceable: true,
        model: &model::AIR,
        is_opaque: false,
        blocks_sight: false,
        ..solid("air", [128, 128, 128])
    },
    solid("stone", [124, 124, 126]),
    solid("dirt", [111, 82, 60]),
    solid("grass", [70, 115, 55]),
    solid("jungle_log", [121, 87, 54]),
    BlockInfo {
        is_opaque: false,
        blocks_sight: false,
        model: &model::LEAVES,
        ..solid("oak_leaves", [46, 106, 38])
    },
    BlockInfo {
        model: &model::LIT_GLOWSTONE,
        ..solid("glowstone", [228, 191, 118])
    },
    solid("sand", [181, 160, 124]),
    solid("basalt", [66, 66, 71]),
    solid("snow", [221, 223, 230]),
    BlockInfo {
        is_opaque: false,
        blocks_sight: false,
        model: &model::ICE,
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
        replaceable: true,
        model: &model::WATER,
        is_opaque: false,
        blocks_sight: false,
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
        model: &model::GLASS,
        ..solid("glass", [200, 224, 232])
    },
    BlockInfo {
        replaceable: true,
        model: &model::PLANT,
        is_opaque: false,
        blocks_sight: false,
        ..solid("short_grass", [90, 142, 59])
    },
    BlockInfo {
        replaceable: true,
        model: &model::PLANT,
        is_opaque: false,
        blocks_sight: false,
        ..solid("lavender", [133, 86, 210])
    },
    BlockInfo {
        model: &parts::SLAB,
        is_opaque: false,
        blocks_sight: false,
        ..solid("stone_slab", [124, 124, 126])
    },
    BlockInfo {
        model: &parts::TORCH,
        is_opaque: false,
        blocks_sight: false,
        ..solid("torch", [228, 161, 76])
    },
    BlockInfo {
        is_opaque: false,
        blocks_sight: false,
        model: &model::glass(GlassTint::Red),
        ..solid("red_stained_glass", [225, 64, 50])
    },
    BlockInfo {
        is_opaque: false,
        blocks_sight: false,
        model: &model::glass(GlassTint::Green),
        ..solid("green_stained_glass", [65, 211, 95])
    },
    BlockInfo {
        is_opaque: false,
        blocks_sight: false,
        model: &model::glass(GlassTint::Blue),
        ..solid("blue_stained_glass", [55, 130, 241])
    },
];

/// 查表。未知 ID 一律按石头处理，避免越界 panic。
pub fn info(id: BlockId) -> &'static BlockInfo {
    INFO.get(id as usize).unwrap_or(&INFO[STONE as usize])
}

/// Material authors may supply opacity for both cutout and blended cubes.
pub fn accepts_opacity(id: BlockId) -> bool {
    let model = info(id).model;
    model.geometry == Geometry::Cube && model.alpha != AlphaMode::Opaque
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
        .filter(|b| {
            !matches!(
                b.model.geometry,
                Geometry::Invisible | Geometry::PlantInstance | Geometry::Parts(_)
            )
        })
        .map(|b| b.name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interaction_rules_are_independent_of_face_occlusion() {
        for (id, b) in INFO.iter().enumerate() {
            let id = id as BlockId;
            let passable = matches!(id, AIR | WATER | SHORT_GRASS | LAVENDER | TORCH);
            assert_eq!(b.model.collision != Shape::Empty, !passable, "{}", b.name);
            assert_eq!(
                b.model.selection != Shape::Empty,
                !matches!(id, AIR | WATER),
                "{}",
                b.name
            );
            assert_eq!(b.replaceable, passable && id != TORCH, "{}", b.name);
            assert_eq!(
                accepts_opacity(id),
                is_glass(id) || matches!(id, ICE | OAK_LEAVES)
            );
            assert_eq!(b.model.uses_translucent_pass(), is_glass(id) || id == ICE);
        }
        for id in [GLASS, ICE, OAK_LEAVES] {
            assert!(!info(id).is_opaque && !info(id).blocks_sight);
        }
        assert_eq!(info(OAK_LEAVES).model.alpha, AlphaMode::Mask);
        assert_eq!(info(GLASS).model.alpha, AlphaMode::Blend);
        assert_eq!(info(WATER).model.geometry, Geometry::Fluid);
        assert_eq!(info(AIR).model.geometry, Geometry::Invisible);
        assert!(info(u16::MAX).model.collision == Shape::FullCube && !info(u16::MAX).replaceable);
    }
}
