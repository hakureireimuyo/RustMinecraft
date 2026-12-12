//! World streaming consumes columns. Only this dispatch knows where those columns come from.
use super::{
    chunk::Chunk,
    coords::ChunkPos,
    scene::Scene,
    surface::{ColumnStep, SurfaceChunk},
    terrain::{Terrain, TerrainConfig},
};
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq)]
pub enum MapKind {
    Natural,
    GenerationLod,
    Fixed(Arc<Scene>),
}

impl MapKind {
    pub fn named(name: &str) -> Result<Self, String> {
        match name {
            "natural" => Ok(Self::Natural),
            "generation-lod" => Ok(Self::GenerationLod),
            _ => Scene::load(name).map(|s| Self::Fixed(s.into())),
        }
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
}

pub(super) enum TerrainSource {
    Generated { terrain: Terrain, sparse_far: bool },
    Stored(Arc<Scene>),
}

impl TerrainSource {
    pub fn new(config: TerrainConfig, kind: MapKind) -> Self {
        match kind {
            MapKind::Fixed(scene) => Self::Stored(scene),
            _ => Self::Generated {
                terrain: Terrain::new(config),
                sparse_far: kind == MapKind::GenerationLod,
            },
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

    pub fn generate_far_surface(&self, pos: ChunkPos, step: ColumnStep) -> SurfaceChunk {
        match self {
            Self::Generated { terrain, .. } => terrain.generate_far_surface(pos, step),
            Self::Stored(scene) => scene.surface(pos, step),
        }
    }

    pub fn generate_surface(&self, pos: ChunkPos) -> SurfaceChunk {
        self.generate_far_surface(pos, ColumnStep::Exact)
    }

    pub fn generate_chunk(&self, pos: ChunkPos) -> Chunk {
        Chunk::from_surface(self.generate_surface(pos))
    }
}
