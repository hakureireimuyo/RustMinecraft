use std::fmt;
use std::str::FromStr;

use crate::camera::OrbitCamera;
use crate::cli::LabOptions;
use crate::gpu::Gpu;
use crate::spaces::{skybox::SkyboxSpace, terrain::TerrainSpace};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpaceKind {
    Skybox,
    Terrain,
}

impl SpaceKind {
    pub const ALL: [Self; 2] = [Self::Skybox, Self::Terrain];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Skybox => "skybox",
            Self::Terrain => "terrain",
        }
    }

    pub const fn description(self) -> &'static str {
        match self {
            Self::Skybox => "程序化天空穹顶：方向映射、太阳、昼夜配色与夜空层级",
            Self::Terrain => "真实 mc-terrain 生成器预览：按种子、群系与采样步长生成地形表面",
        }
    }

    pub const fn default_time(self) -> f32 {
        match self {
            Self::Skybox => 30_600.0,
            Self::Terrain => 30_600.0,
        }
    }

    pub const fn time_rate(self) -> f32 {
        match self {
            Self::Skybox => 180.0,
            Self::Terrain => 0.0,
        }
    }
}

impl fmt::Display for SpaceKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

impl FromStr for SpaceKind {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|kind| kind.name().eq_ignore_ascii_case(value))
            .ok_or_else(|| {
                let names: Vec<_> = Self::ALL.into_iter().map(Self::name).collect();
                format!("未知空间 `{value}`；可用空间：{}", names.join("、"))
            })
    }
}

#[derive(Clone, Copy)]
pub struct SpaceFrame {
    pub viewport: [u32; 2],
    pub camera: OrbitCamera,
    pub time_seconds: f32,
    pub elapsed_seconds: f32,
}

/// A self-contained visual experiment. A space owns its generation, animation and GPU resources.
pub trait Space {
    fn camera(&self) -> OrbitCamera;
    fn camera_mut(&mut self) -> &mut OrbitCamera;
    fn resize(&mut self, gpu: &Gpu, width: u32, height: u32);
    fn update(&mut self, _gpu: &Gpu, _frame: &SpaceFrame) {}
    fn render(
        &mut self,
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        frame: &SpaceFrame,
    ) -> Result<(), String>;
    fn summary(&self) -> String;
}

pub fn create(
    kind: SpaceKind,
    gpu: &Gpu,
    format: wgpu::TextureFormat,
    options: &LabOptions,
) -> Result<Box<dyn Space>, String> {
    match kind {
        SpaceKind::Skybox => Ok(Box::new(SkyboxSpace::new(gpu, format, options))),
        SpaceKind::Terrain => Ok(Box::new(TerrainSpace::new(gpu, format, options)?)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn space_names_parse_without_changing_the_registry() {
        for kind in SpaceKind::ALL {
            assert_eq!(kind.name().parse::<SpaceKind>().unwrap(), kind);
        }
        assert!("missing".parse::<SpaceKind>().is_err());
    }
}
