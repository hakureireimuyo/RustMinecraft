//! 游戏提供已加载的对象、精确状态和地表回退查询。
use crate::world::{World, block};
use movement_core::CollisionWorld;
pub use movement_core::Movement;
#[cfg(test)]
pub use movement_core::{Elytra, occupancy_bounds, occupied};
use simulation::{Cell, Object};

impl CollisionWorld for World {
    fn object_at(&self, cell: Cell) -> Option<Object> {
        World::object_at(self, cell)
    }

    fn state_at(&self, x: i32, y: i32, z: i32) -> Option<block::StateId> {
        World::state_at(self, x, y, z)
    }

    fn block_at(&self, x: i32, y: i32, z: i32) -> block::BlockId {
        World::block_at(self, x, y, z)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::camera::Camera;
    use crate::world::{MapKind, coords::ChunkPos, terrain::TerrainConfig};
    use glam::Vec3;
    use std::time::{Duration, Instant};

    #[test]
    fn submerged_walker_can_surface_and_dive() {
        let mut world = World::new(42);
        let (x, z) = (-10240, -7808);
        world.stream(
            ChunkPos::from_block(x, z),
            16,
            32,
            1,
            0,
            Instant::now() + Duration::from_secs(5),
        );
        let feet = Vec3::new(x as f32 + 0.5, 104.0, z as f32 + 0.5);
        assert_eq!(world.block_at(x, 104, z), block::WATER);
        assert!(!occupied(&world, feet, 1.8));
        let mut camera = Camera::new(feet + Vec3::Y * 0.3, 0.0, 0.0);
        let mut movement = Movement::Glide(Elytra::open(&camera, Vec3::ZERO));
        movement.advance(&mut camera, Vec3::ZERO, 8.0, false, 0.05, &world);
        assert_eq!(movement.label(), "SWIM");
        movement.advance(&mut camera, Vec3::Y, 8.0, false, 0.5, &world);
        assert_eq!(movement.label(), "SWIM");
        assert!(movement.body(&world, camera.position).feet.y > feet.y);
        movement.advance(&mut camera, Vec3::NEG_Y, 8.0, false, 1.0, &world);
        assert!(movement.body(&world, camera.position).feet.y < feet.y);
    }

    #[test]
    fn landing_walk_jump_and_double_space_flight() {
        let mut world = World::with_map(
            TerrainConfig::from_seed(0),
            MapKind::named("occlusion-test").unwrap(),
        );
        let now = Instant::now();
        world.stream(
            ChunkPos::new(0, 0),
            16,
            32,
            1,
            0,
            now + Duration::from_secs(5),
        );
        let mut camera = Camera::new(Vec3::new(8.0, 4.8, 14.0), 0.0, -1.0);
        let mut movement = Movement::Glide(Elytra::open(&camera, Vec3::ZERO));
        for _ in 0..20 {
            movement.advance(&mut camera, Vec3::ZERO, 8.0, false, 0.05, &world);
            if matches!(movement, Movement::Walk(_)) {
                break;
            }
        }
        assert!(matches!(movement, Movement::Walk(_)));
        let eye = camera.position.y;
        assert!((eye - (4.0 + 1.62)).abs() < 1e-4);
        movement.advance(
            &mut camera,
            Vec3::new(1.0, 1.0, 0.0),
            8.0,
            false,
            0.1,
            &world,
        );
        assert!(camera.position.x > 8.0 && camera.position.y == eye);
        movement.tap_space(&mut camera, now);
        movement.advance(&mut camera, Vec3::Y, 8.0, true, 0.1, &world);
        assert!(camera.position.y > eye && matches!(movement, Movement::Walk(_)));
        movement.tap_space(&mut camera, now + Duration::from_millis(300));
        assert!(matches!(movement, Movement::Walk(_)));
        movement.tap_space(&mut camera, now + Duration::from_millis(500));
        assert!(matches!(movement, Movement::Free));
        movement.tap_space(&mut camera, now + Duration::from_millis(600));
        assert!(matches!(movement, Movement::Glide(_)));
    }

    #[test]
    fn airborne_wall_hit_enters_upright_walking_and_falls() {
        let mut world = World::with_map(
            TerrainConfig::from_seed(0),
            MapKind::named("occlusion-test").unwrap(),
        );
        world.stream(
            ChunkPos::new(0, 0),
            16,
            32,
            1,
            0,
            Instant::now() + Duration::from_secs(5),
        );
        let mut camera = Camera::new(Vec3::new(8.0, 40.0, 10.0), 0.2, -0.2);
        let glider = Elytra::open(&camera, camera.forward() * 64.0);
        let mut movement = Movement::Glide(glider);
        movement.advance(&mut camera, Vec3::ZERO, 8.0, false, 0.1, &world);
        assert!(matches!(&movement, Movement::Walk(w) if !w.is_grounded()));
        assert_eq!(camera.yaw, 0.2);
        assert_eq!(camera.pitch, 0.0);
        assert!(camera.view().transform_vector3(Vec3::Y).distance(Vec3::Y) < 1e-5);
        assert!((8.3..10.0).contains(&camera.position.z));
        let y = camera.position.y;
        movement.advance(&mut camera, Vec3::ZERO, 8.0, true, 0.1, &world);
        assert!(camera.position.y < y);
    }
}
