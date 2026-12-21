use std::fmt;
use std::path::PathBuf;
use std::str::FromStr;

use crate::camera::OrbitCamera;
use crate::gpu::Gpu;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpaceKind {
    Skybox,
    FarCloud,
    Terrain,
}

impl SpaceKind {
    pub const ALL: [Self; 3] = [Self::Skybox, Self::FarCloud, Self::Terrain];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Skybox => "skybox",
            Self::FarCloud => "far-cloud",
            Self::Terrain => "terrain",
        }
    }

    pub const fn description(self) -> &'static str {
        match self {
            Self::Skybox => "程序化天空穹顶：只验证方向映射、太阳、昼夜与星空",
            Self::FarCloud => "极远地平线云系：暖亮云冠、冷色虚化暗部与大气融合",
            Self::Terrain => "独立高度场实验：固定光照，只让频率、脊线与域扭曲等假设变化",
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
                format!("未知实验 `{value}`；可用实验：{}", names.join("、"))
            })
    }
}

/// Only output mechanics live here. Algorithm inputs are owned by each experiment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommonOptions {
    pub width: u32,
    pub height: u32,
    pub output: Option<PathBuf>,
}

#[derive(Clone, Copy)]
pub struct SpaceFrame {
    pub viewport: [u32; 2],
    pub camera: OrbitCamera,
    pub time_seconds: f32,
    pub elapsed_seconds: f32,
}

/// A self-contained experiment. It owns its assumptions, algorithm, parameters and GPU resources.
pub trait Space {
    fn camera(&self) -> OrbitCamera;
    fn camera_mut(&mut self) -> &mut OrbitCamera;
    fn resize(&mut self, gpu: &Gpu, width: u32, height: u32);
    fn update(&mut self, _gpu: &Gpu, _frame: &SpaceFrame) {}
    fn zoom(&mut self, scroll: f64) {
        self.camera_mut().zoom(scroll);
    }
    /// Returns true when the visible experiment state changed.
    fn randomize(&mut self) -> bool {
        false
    }
    fn render(
        &mut self,
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        frame: &SpaceFrame,
    ) -> Result<(), String>;
    fn summary(&self) -> String;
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
