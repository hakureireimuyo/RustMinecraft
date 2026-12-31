//! 方块定义与属性表。
//!
//! 为什么用「ID + 静态属性表」而不是 `enum` 加 `match`？
//! - mesher 对每个方块的每个面都要问「邻居是不是实心」，这是最热的循环。
//!   查一张 `&'static [BlockInfo]` 是 O(1) 数组索引，缓存友好。
//! - 属性表可以像数据一样被后续系统读取（光照、碰撞、掉落物），
//!   而 `match` 会把知识散落在各处。
//!
mod catalog;
pub use catalog::{
    Catalog as ModelCatalog, GlbImage, ImageSource, MAX_MODEL_BYTES, MaterialSource, MeshLibrary,
    MeshMaterial, MeshTriangle, StandardMaterial, inspect_glb_images, install_models, mesh_library,
    validate_glb_for_block, validate_models,
};
mod parts;
pub use parts::{Bounds, MeshNode, Shape};
mod model;
pub use model::{AlphaMode, Geometry, GlassTint, Medium, Model, Placement, PointLight};
mod state;
pub use state::{BlockState, Facing, Mount, Properties, StateId};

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
pub const FURNACE: BlockId = 37;
pub const DOOR: BlockId = 38;
pub const BENCH: BlockId = 39;

pub fn is_glass(id: BlockId) -> bool {
    // Material compilation runs before a model catalog is installed.
    matches!(catalog::optics(id).1, Medium::Glass(_))
}

pub fn is_plant(id: BlockId) -> bool {
    matches!(id, SHORT_GRASS | LAVENDER)
}

pub struct BlockInfo {
    /// sRGB base color for missing textures and map previews.
    pub color: [u8; 3],
    pub name: &'static str,
    pub model: &'static Model,
    /// 邻居是它时，当前面是否被完全遮挡
    pub is_opaque: bool,
    /// 是否能阻断从相机到目标点的视线。
    pub blocks_sight: bool,
    /// Coarse height layers can omit a fixture or use another block's surface.
    pub distant_material: Option<BlockId>,
    pub switchable: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntityKind {
    Furnace,
}

pub struct Definition {
    pub name: &'static str,
    pub color: [u8; 3],
    pub footprint: [u8; 3],
    pub replaceable: bool,
    pub supports_attachment: bool,
    pub blocks_sight: bool,
    pub entity: Option<EntityKind>,
    states: &'static [Properties],
}

const fn definition(name: &'static str, color: [u8; 3]) -> Definition {
    Definition {
        name,
        color,
        footprint: [1, 1, 1],
        replaceable: false,
        supports_attachment: true,
        blocks_sight: true,
        entity: None,
        states: &[Properties::Plain],
    }
}

impl Definition {
    const fn footprint(mut self, footprint: [u8; 3]) -> Self {
        self.footprint = footprint;
        self
    }

    const fn entity(mut self, kind: EntityKind) -> Self {
        self.entity = Some(kind);
        self
    }

    pub fn can_attach_to_wall(&self) -> bool {
        self.states.iter().any(|p| {
            matches!(
                p,
                Properties::Mounted {
                    mount: Mount::Wall(_),
                    ..
                }
            )
        })
    }

    const fn states(mut self, states: &'static [Properties]) -> Self {
        self.states = states;
        self
    }

    const fn replaceable(mut self) -> Self {
        self.replaceable = true;
        self
    }

    const fn no_support(mut self) -> Self {
        self.supports_attachment = false;
        self
    }

    const fn see_through(mut self) -> Self {
        self.blocks_sight = false;
        self
    }
}

pub static INFO: [Definition; 40] = [
    definition("air", [128, 128, 128])
        .replaceable()
        .no_support()
        .see_through(),
    definition("stone", [124, 124, 126]),
    definition("dirt", [111, 82, 60]),
    definition("grass", [70, 115, 55]),
    definition("jungle_log", [121, 87, 54]),
    definition("oak_leaves", [46, 106, 38]).see_through(),
    definition("glowstone", [228, 191, 118]).states(&state::SWITCH),
    definition("sand", [181, 160, 124]),
    definition("basalt", [66, 66, 71]),
    definition("snow", [221, 223, 230]),
    definition("ice", [149, 188, 206]).see_through(),
    definition("dry_grass", [162, 152, 93]),
    definition("limestone", [196, 193, 170]),
    definition("sandstone", [198, 158, 104]),
    definition("red_sand", [195, 102, 63]),
    definition("terracotta", [153, 72, 50]),
    definition("ochre", [213, 138, 72]),
    definition("gravel", [131, 124, 112]),
    definition("mud", [91, 70, 54]),
    definition("clay", [153, 118, 104]),
    definition("moss", [86, 115, 53]),
    definition("ash", [130, 120, 115]),
    definition("granite", [137, 109, 104]),
    definition("water", [36, 135, 178])
        .replaceable()
        .no_support()
        .see_through(),
    definition("sandy_soil", [168, 136, 85]),
    definition("prairie_grass", [128, 148, 70]),
    definition("weathered_limestone", [159, 148, 124]),
    definition("obsidian", [39, 30, 56]),
    definition("solid_magma", [171, 61, 26]),
    definition("glass", [200, 224, 232]).see_through(),
    definition("short_grass", [90, 142, 59])
        .states(&[Properties::Grounded])
        .replaceable()
        .no_support()
        .see_through(),
    definition("lavender", [133, 86, 210])
        .states(&[Properties::Grounded])
        .replaceable()
        .no_support()
        .see_through(),
    definition("stone_slab", [124, 124, 126])
        .states(&state::slab(STONE))
        .no_support()
        .see_through(),
    definition("torch", [228, 161, 76])
        .states(&state::MOUNTED)
        .no_support()
        .see_through(),
    definition("red_stained_glass", [225, 64, 50]).see_through(),
    definition("green_stained_glass", [65, 211, 95]).see_through(),
    definition("blue_stained_glass", [55, 130, 241]).see_through(),
    definition("furnace", [131, 116, 97])
        .entity(EntityKind::Furnace)
        .states(&state::HORIZONTAL)
        .no_support()
        .see_through(),
    definition("door", [156, 103, 61])
        .footprint([1, 2, 1])
        .states(&state::DOOR)
        .no_support()
        .see_through(),
    definition("bench", [146, 94, 56])
        .footprint([2, 1, 1])
        .states(&state::BENCH)
        .no_support()
        .see_through(),
];

/// 查表。未知 ID 一律按石头处理，避免越界 panic。
pub fn info(id: BlockId) -> &'static BlockInfo {
    static TABLE: std::sync::OnceLock<[BlockInfo; INFO.len()]> = std::sync::OnceLock::new();
    let table = TABLE.get_or_init(|| {
        std::array::from_fn(|i| {
            let id = i as BlockId;
            let default = StateId::default_for(id).unwrap();
            let model = catalog::model(default);
            let opaque = model.geometry == Geometry::Cube && model.alpha == AlphaMode::Opaque;
            BlockInfo {
                name: INFO[i].name,
                color: INFO[i].color,
                model,
                is_opaque: opaque,
                blocks_sight: INFO[i].blocks_sight,
                distant_material: match id {
                    TORCH | DOOR | BENCH => None,
                    STONE_SLAB => Some(STONE),
                    _ => Some(id),
                },
                switchable: default.lit().is_some(),
            }
        })
    });
    table.get(id as usize).unwrap_or(&table[STONE as usize])
}

/// Material authors may supply opacity for both cutout and blended cubes.
pub fn accepts_opacity(id: BlockId) -> bool {
    matches!(
        id,
        OAK_LEAVES | ICE | GLASS | RED_STAINED_GLASS | GREEN_STAINED_GLASS | BLUE_STAINED_GLASS
    )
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
    names()
        .enumerate()
        .filter_map(|(i, name)| (i != usize::from(AIR) && !is_plant(i as BlockId)).then_some(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interaction_rules_are_independent_of_face_occlusion() {
        for id in 0..INFO.len() {
            let id = id as BlockId;
            let b = info(id);
            let passable = matches!(id, AIR | WATER | SHORT_GRASS | LAVENDER | TORCH);
            assert_eq!(b.model.collision != Shape::Empty, !passable, "{}", b.name);
            assert_eq!(
                b.model.selection() != &Shape::Empty,
                !matches!(id, AIR | WATER),
                "{}",
                b.name
            );
            assert_eq!(
                INFO[id as usize].replaceable,
                passable && id != TORCH,
                "{}",
                b.name
            );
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
        assert!(info(u16::MAX).model.collision == Shape::FullCube);
    }
}
