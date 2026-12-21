pub mod far_cloud;
pub mod skybox;
pub mod terrain;

mod arguments;

use crate::gpu::Gpu;
use crate::space::{CommonOptions, Space, SpaceKind};

/// Each variant owns all assumptions and inputs of one experiment.
#[derive(Clone, Debug, PartialEq)]
pub enum ExperimentConfig {
    Skybox(skybox::SkyboxConfig),
    FarCloud(far_cloud::FarCloudConfig),
    Terrain(terrain::TerrainConfig),
}

impl ExperimentConfig {
    pub fn kind(&self) -> SpaceKind {
        match self {
            Self::Skybox(_) => SpaceKind::Skybox,
            Self::FarCloud(_) => SpaceKind::FarCloud,
            Self::Terrain(_) => SpaceKind::Terrain,
        }
    }

    pub fn time_seconds(&self) -> f32 {
        match self {
            Self::Skybox(config) => config.time_seconds,
            Self::FarCloud(_) => 0.0,
            // Terrain uses a fixed key light; the clock is not an input to the experiment.
            Self::Terrain(_) => 0.0,
        }
    }

    pub fn time_rate(&self) -> f32 {
        match self {
            Self::Skybox(_) => 180.0,
            Self::FarCloud(_) | Self::Terrain(_) => 0.0,
        }
    }

    pub fn create(
        self,
        gpu: &Gpu,
        format: wgpu::TextureFormat,
        common: &CommonOptions,
    ) -> Result<Box<dyn Space>, String> {
        match self {
            Self::Skybox(config) => Ok(Box::new(skybox::SkyboxSpace::new(gpu, format, &config))),
            Self::FarCloud(config) => Ok(Box::new(far_cloud::FarCloudSpace::new(
                gpu, format, &config,
            ))),
            Self::Terrain(config) => Ok(Box::new(terrain::TerrainSpace::new(
                gpu, format, common, &config,
            )?)),
        }
    }
}

pub fn parse(kind: SpaceKind, args: &[String]) -> Result<ExperimentConfig, String> {
    match kind {
        SpaceKind::Skybox => skybox::SkyboxConfig::parse(args).map(ExperimentConfig::Skybox),
        SpaceKind::FarCloud => {
            far_cloud::FarCloudConfig::parse(args).map(ExperimentConfig::FarCloud)
        }
        SpaceKind::Terrain => terrain::TerrainConfig::parse(args).map(ExperimentConfig::Terrain),
    }
}
