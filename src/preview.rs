use crate::camera::Camera;
use crate::world::coords::CHUNK_SIZE_X;
use crate::world::surface::ColumnStep;
use glam::Vec3;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Size {
    Small,
    #[default]
    Medium,
    Large,
}

impl Size {
    pub fn blocks(self) -> i32 {
        match self { Self::Small => 256, Self::Medium => 1024, Self::Large => 2048 }
    }

    pub fn half_chunks(self) -> i32 { self.blocks() / (2 * CHUNK_SIZE_X as i32) }

    pub fn camera(self) -> Camera {
        let width = self.blocks() as f32;
        let mut camera = Camera::new(Vec3::new(0.0, 380.0 + width, 200.0 + 0.6 * width), 0.0, -1.0);
        camera.zfar = (width * 6.0).max(3000.0);
        camera
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Preview {
    pub size: Size,
    pub generation: ColumnStep,
    pub seed: Option<u32>,
}

impl Default for Preview {
    fn default() -> Self { Self { size: Size::Medium, generation: ColumnStep::Four, seed: None } }
}
