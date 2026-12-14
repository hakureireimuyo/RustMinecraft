use crate::camera::Camera;
use crate::world::surface::ColumnStep;
use crate::world::{
    World,
    coords::{GENERATION_PAGE_X, ChunkPos},
};
use glam::Vec3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Size(i32);

impl Default for Size {
    fn default() -> Self {
        Self(16)
    }
}

impl Size {
    pub fn parse(expr: &str) -> Result<Self, &'static str> {
        let n = expr
            .strip_suffix('x')
            .and_then(|s| s.parse::<u32>().ok())
            .ok_or("预览尺寸需要正整数倍数，例如 --size 10x")?;
        Self::from_multiplier(n)
    }

    /// 按正整数倍数构造；二进制存档直接存这个倍数。
    pub fn from_multiplier(n: u32) -> Result<Self, &'static str> {
        let n = (n > 0)
            .then_some(n)
            .ok_or("预览尺寸需要正整数倍数，例如 --size 10x")?;
        let chunks = n
            .checked_mul(Self::default().0 as u32)
            .ok_or("预览尺寸过大")?;
        // Chunk counts are reported as u32; reject unrepresentable worlds before generating them.
        chunks
            .checked_mul(chunks)
            .ok_or("预览区块总数超出 u32 范围")?;
        Ok(Self(chunks as i32))
    }

    pub fn blocks(self) -> i32 {
        self.0 * GENERATION_PAGE_X as i32
    }

    pub fn half_chunks(self) -> i32 {
        self.0 / 2
    }

    /// 边长相对默认预览的倍数，也就是 `--size` 里写的那个数。
    pub fn multiplier(self) -> i32 {
        self.0 / Size::default().0
    }

    pub fn camera(self, world: &World) -> Camera {
        let width = self.blocks() as f32;
        let z = 32;
        let surface = world
            .slot(ChunkPos::from_block(0, z))
            .expect("preview contains its starting chunk");
        let mut camera = Camera::new(
            Vec3::new(0.0, surface.max_y() as f32 + 24.0, z as f32),
            0.0,
            -0.4,
        );
        camera.zfar = (width * 6.0).max(3000.0);
        camera
    }
}

impl std::fmt::Display for Size {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}x", self.multiplier())
    }
}

#[derive(Default)]
pub struct Flight {
    held_seconds: f32,
}

impl Flight {
    pub fn reset(&mut self) {
        self.held_seconds = 0.0;
    }

    pub fn speed(&mut self, moving: bool, base: f32, dt: f32) -> f32 {
        if !moving {
            self.reset();
            return 0.0;
        }
        let speed = base * (1.0 + 3.0 * self.held_seconds);
        self.held_seconds = (self.held_seconds + dt).min(3.0);
        speed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_preview_keeps_its_256_block_edge() {
        let size = Size::default();
        assert_eq!(size.blocks(), 256);
        assert_eq!(size.half_chunks(), 8);
        assert_eq!(Size::parse("10x").unwrap().blocks(), 2560);
    }

    #[test]
    fn flight_starts_slow_caps_at_ten_times_and_resets_on_release() {
        for fps in [30, 120] {
            let mut flight = Flight::default();
            let dt = 1.0 / fps as f32;
            for frame in 0..4 * fps {
                let expected = 8.0 * (1.0 + 3.0 * (frame as f32 * dt).min(3.0));
                assert!((flight.speed(true, 8.0, dt) - expected).abs() < 0.01);
            }
            assert_eq!(flight.speed(false, 8.0, dt), 0.0);
            assert_eq!(flight.speed(true, 8.0, dt), 8.0);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Preview {
    pub size: Size,
    pub generation: ColumnStep,
    pub seed: Option<u32>,
}

impl Default for Preview {
    fn default() -> Self {
        Self {
            size: Size::default(),
            generation: ColumnStep::Four,
            seed: None,
        }
    }
}
