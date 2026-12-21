pub use crate::experiments::SpaceKind;
use std::path::PathBuf;

use crate::camera::OrbitCamera;
use crate::gpu::Gpu;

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
    fn extra_controls(&self) -> &'static str {
        ""
    }
    /// Return true to log a new summary after an experiment-specific key press.
    fn key_pressed(&mut self, _key: winit::keyboard::KeyCode) -> bool {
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
