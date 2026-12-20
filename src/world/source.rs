//! World streaming consumes columns. Only this dispatch knows where those columns come from.
use super::{
    chunk::Chunk,
    coords::ChunkPos,
    scene::Scene,
    surface::{ColumnStep, SurfaceChunk},
    terrain::{Terrain, TerrainConfig, TerrainTileExt},
};
use std::sync::Arc;

/// 生成算法。与固定地图（`assets/scenes`）互斥：有固定地图时算法不参与。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Algorithm {
    #[default]
    Natural,
    GenerationLod,
}

impl Algorithm {
    pub const ALL: [Self; 2] = [Self::Natural, Self::GenerationLod];

    pub fn named(name: &str) -> Result<Self, String> {
        match name {
            "natural" => Ok(Self::Natural),
            "generation-lod" => Ok(Self::GenerationLod),
            _ => Err(format!(
                "未知的生成算法: {name}；可用：natural、generation-lod"
            )),
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Natural => "natural",
            Self::GenerationLod => "generation-lod",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::Natural => "自然地形：高度场、洞穴、空岛和树木",
            Self::GenerationLod => "远景按稀疏列生成，走近后恢复完整细节",
        }
    }

    pub fn map_kind(self) -> MapKind {
        match self {
            Self::Natural => MapKind::Natural,
            Self::GenerationLod => MapKind::GenerationLod,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum MapKind {
    Natural,
    GenerationLod,
    Fixed(Arc<Scene>),
}

impl MapKind {
    /// 内置算法名或固定地图名；测试里按名字建图用。
    pub fn named(name: &str) -> Result<Self, String> {
        match Algorithm::named(name) {
            Ok(algorithm) => Ok(algorithm.map_kind()),
            Err(_) => Self::scene_named(name),
        }
    }

    /// 只接受固定地图，避免把 `natural` 当文件名去读。
    pub fn scene_named(name: &str) -> Result<Self, String> {
        if Algorithm::named(name).is_ok() {
            return Err(format!(
                "{name} 是生成算法，请用 --algorithm {name}"
            ));
        }
        Scene::load(name).map(|s| Self::Fixed(s.into()))
    }

    pub fn name(&self) -> &str {
        match self {
            Self::Natural => "natural",
            Self::GenerationLod => "generation-lod",
            Self::Fixed(scene) => &scene.name,
        }
    }

    pub fn scene(&self) -> Option<&Scene> {
        match self {
            Self::Fixed(scene) => Some(scene),
            _ => None,
        }
    }

    pub fn algorithm(&self) -> Option<Algorithm> {
        match self {
            Self::Natural => Some(Algorithm::Natural),
            Self::GenerationLod => Some(Algorithm::GenerationLod),
            Self::Fixed(_) => None,
        }
    }
}

#[derive(Clone)]
pub(crate) enum TerrainSource {
    Generated {
        terrain: Terrain,
        sparse_far: bool,
    },
    Stored {
        scene: Arc<Scene>,
        height: usize,
    },
}

impl TerrainSource {
    pub fn new(config: TerrainConfig, kind: MapKind) -> Self {
        let height = config.height;
        match kind {
            MapKind::Fixed(scene) => Self::Stored { scene, height },
            _ => Self::Generated {
                terrain: Terrain::new(config),
                sparse_far: kind == MapKind::GenerationLod,
            },
        }
    }

    pub fn height(&self) -> usize {
        match self {
            Self::Generated { terrain, .. } => terrain.height(),
            Self::Stored { height, .. } => *height,
        }
    }

    pub fn approximate_far(&self) -> bool {
        matches!(
            self,
            Self::Generated {
                sparse_far: true,
                ..
            }
        )
    }

    pub fn set_generation_lod(&mut self, enabled: bool) {
        if let Self::Generated { sparse_far, .. } = self {
            *sparse_far = enabled;
        }
    }

    pub fn tile_summary(&self, key: super::terrain::tile::TileKey) -> super::terrain::tile::TileSummary {
        match self {
            Self::Generated { terrain, .. } => terrain.tile_summary(key),
            Self::Stored { scene, height } => {
                super::terrain::tile::summarize_scene(scene, *height, key)
            }
        }
    }

    pub fn generate_far_surface(&self, pos: ChunkPos, step: ColumnStep) -> SurfaceChunk {
        match self {
            Self::Generated { terrain, .. } => terrain.generate_far_surface(pos, step),
            Self::Stored { scene, .. } => scene.surface(pos, step),
        }
    }

    pub fn generate_surface(&self, pos: ChunkPos) -> SurfaceChunk {
        self.generate_far_surface(pos, ColumnStep::Exact)
    }

    pub fn generate_chunk(&self, pos: ChunkPos) -> Chunk {
        Chunk::from_surface_ready(self.generate_surface(pos), self.height())
    }
}
