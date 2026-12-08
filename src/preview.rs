use crate::camera::Camera;
use crate::world::coords::CHUNK_SIZE_X;
use crate::world::surface::ColumnStep;
use glam::Vec3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Size(i32);

impl Default for Size {
    fn default() -> Self { Self(16) }
}

impl Size {
    pub fn parse(expr: &str) -> Result<Self, &'static str> {
        let n = expr.strip_suffix('x')
            .and_then(|s| s.parse::<u32>().ok()).filter(|&n| n > 0)
            .ok_or("预览尺寸需要正整数倍数，例如 --size 10x")?;
        let chunks = n.checked_mul(Self::default().0 as u32).ok_or("预览尺寸过大")?;
        // Chunk counts are reported as u32; reject unrepresentable worlds before generating them.
        chunks.checked_mul(chunks).ok_or("预览区块总数超出 u32 范围")?;
        Ok(Self(chunks as i32))
    }

    pub fn blocks(self) -> i32 {
        self.0 * CHUNK_SIZE_X as i32
    }

    pub fn half_chunks(self) -> i32 { self.0 / 2 }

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
    fn default() -> Self { Self { size: Size::default(), generation: ColumnStep::Four, seed: None } }
}
