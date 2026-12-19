//! 自由飞行、鞘翅滑翔和落地后的行走。

use glam::{Quat, Vec3};
use std::time::{Duration, Instant};

use crate::camera::Camera;
use crate::world::{World, block};

const HALF_WIDTH: f32 = 0.3;
const STANDING_HEIGHT: f32 = 1.8;
const EYE_HEIGHT: f32 = 1.62;

fn occupied(world: &World, feet: Vec3, height: f32) -> bool {
    let lo = (feet - Vec3::new(HALF_WIDTH, 0.0, HALF_WIDTH))
        .floor()
        .as_ivec3();
    let hi = (feet + Vec3::new(HALF_WIDTH, height, HALF_WIDTH))
        .ceil()
        .as_ivec3();
    (lo.y..hi.y).any(|y| {
        (lo.z..hi.z).any(|z| (lo.x..hi.x).any(|x| block::info(world.block_at(x, y, z)).is_opaque))
    })
}

pub enum Movement {
    Free,
    Glide(Elytra),
    Walk(Walker),
}

impl Movement {
    pub fn tap_space(&mut self, camera: &mut Camera, now: Instant) {
        let is_double = |last: Instant| now.duration_since(last) <= Duration::from_millis(250);
        match self {
            Self::Walk(walker) => {
                if walker.last_space.replace(now).is_some_and(is_double) {
                    *self = Self::Free;
                } else if !walker.swimming && !walker.grounded && walker.vertical < 0.0 {
                    camera.begin_glide();
                    let mut glider = Elytra::open(camera);
                    // Deploy immediately but still honor a walking double-tap begun mid-fall.
                    glider.walk_tap = Some(now);
                    *self = Self::Glide(glider);
                }
            }
            Self::Free => self.toggle_glide(camera),
            Self::Glide(glider) if glider.walk_tap.is_some_and(is_double) => {
                camera.level_view();
                *self = Self::Free;
            }
            Self::Glide(_) => {}
        }
    }

    pub fn clear_taps(&mut self) {
        match self {
            Self::Walk(walker) => walker.last_space = None,
            Self::Glide(glider) => glider.walk_tap = None,
            Self::Free => {}
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            Self::Free => "FREE FLIGHT",
            Self::Glide(_) => "ELYTRA",
            Self::Walk(walker) if walker.swimming => "SWIM",
            Self::Walk(_) => "WALK",
        }
    }

    pub fn toggle_glide(&mut self, camera: &mut Camera) {
        *self = if matches!(self, Self::Glide(_)) {
            camera.level_view();
            Self::Free
        } else {
            camera.begin_glide();
            Self::Glide(Elytra::open(camera))
        };
    }

    pub fn boost(&mut self) {
        if let Self::Glide(glider) = self {
            // Consume after this frame's mouse look and roll, not in the button event.
            glider.pending_boosts = glider.pending_boosts.saturating_add(1);
        }
    }

    pub fn advance(
        &mut self,
        camera: &mut Camera,
        axes: Vec3,
        fly_speed: f32,
        jump: bool,
        dt: f32,
        world: &World,
    ) -> Vec3 {
        match self {
            Self::Free => camera.fly(axes, fly_speed, dt),
            Self::Walk(walker) => walker.advance(camera, axes, jump, dt, world),
            Self::Glide(glider) => {
                camera.roll(axes.x, dt);
                match glider.advance(camera, dt, world) {
                    Ok(v) => v,
                    Err(contact) => {
                        *self = Self::Walk(Walker::from_glide(camera, world, contact));
                        Vec3::ZERO
                    }
                }
            }
        }
    }
}

pub struct Walker {
    feet: Vec3,
    vertical: f32,
    grounded: bool,
    swimming: bool,
    last_space: Option<Instant>,
}

impl Walker {
    fn from_glide(camera: &mut Camera, world: &World, contact: Contact) -> Self {
        camera.level_view();
        camera.pitch = 0.0;
        let mut feet = camera.position - Vec3::Y * HALF_WIDTH;
        let grounded = contact == Contact::Ground;
        if grounded {
            feet.y = feet.y.floor();
        }
        let walker = Self {
            feet,
            vertical: 0.0,
            grounded,
            swimming: contact == Contact::Water,
            last_space: None,
        };
        walker.update_eye(camera, world);
        walker
    }

    fn height(&self, world: &World) -> f32 {
        if occupied(world, self.feet, STANDING_HEIGHT) {
            2.0 * HALF_WIDTH
        } else {
            STANDING_HEIGHT
        }
    }

    fn update_eye(&self, camera: &mut Camera, world: &World) {
        let eye = if self.height(world) == STANDING_HEIGHT {
            EYE_HEIGHT
        } else {
            HALF_WIDTH
        };
        camera.position = self.feet + Vec3::Y * eye;
    }

    fn advance(
        &mut self,
        camera: &mut Camera,
        axes: Vec3,
        jump: bool,
        dt: f32,
        world: &World,
    ) -> Vec3 {
        if dt <= 0.0 {
            return Vec3::ZERO;
        }
        let start = self.feet;
        let ankle = (self.feet + Vec3::Y * 0.12).floor().as_ivec3();
        self.swimming = world.block_at(ankle.x, ankle.y, ankle.z) == block::WATER;
        let (s, c) = camera.yaw.sin_cos();
        let horizontal = Vec3::new(c * axes.x + s * axes.z, 0.0, s * axes.x - c * axes.z)
            .normalize_or_zero()
            * if self.swimming { 2.6 } else { 4.5 };
        if jump && self.grounded {
            self.vertical = 8.0;
            self.grounded = false;
        }
        let steps = (dt * 120.0).ceil() as u32;
        let h = dt / steps as f32;
        for _ in 0..steps {
            let height = self.height(world);
            for delta in [Vec3::X * horizontal.x * h, Vec3::Z * horizontal.z * h] {
                if !occupied(world, self.feet + delta, height) {
                    self.feet += delta;
                }
            }
            if self.swimming {
                let target = if axes.y > 0.0 {
                    4.0
                } else if axes.y < 0.0 {
                    -4.0
                } else {
                    -1.4
                };
                self.vertical = self.vertical.clamp(-4.0, 4.0);
                self.vertical += (target - self.vertical) * (9.0 * h);
            } else {
                self.vertical = (self.vertical - 24.0 * h).max(-50.0);
            }
            let next = self.feet + Vec3::Y * self.vertical * h;
            if occupied(world, next, height) {
                self.grounded = self.vertical < 0.0;
                if self.grounded {
                    self.feet.y = self.feet.y.floor();
                }
                self.vertical = 0.0;
            } else {
                self.feet = next;
                self.grounded = false;
            }
        }
        self.update_eye(camera, world);
        (self.feet - start) / dt
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Contact {
    Water,
    Ground,
    Obstacle,
}

pub struct Elytra {
    walk_tap: Option<Instant>,
    pending_boosts: u8,
    direction: Vec3,
    speed: f32,
}

impl Elytra {
    const MAX_SPEED: f32 = 64.0;
    const GRAVITY: f32 = 18.0;

    pub fn open(camera: &Camera) -> Self {
        Self {
            direction: camera.forward(),
            speed: 16.0,
            walk_tap: None,
            pending_boosts: 0,
        }
    }

    fn velocity(&self) -> Vec3 {
        self.direction * self.speed
    }

    fn advance(&mut self, camera: &mut Camera, dt: f32, world: &World) -> Result<Vec3, Contact> {
        let nose = camera.forward();
        let wing_up = camera.up();
        for _ in 0..std::mem::take(&mut self.pending_boosts) {
            let boosted = self.velocity() + nose * 12.0;
            self.direction = boosted.normalize_or(nose);
            self.speed = boosted.length().min(Self::MAX_SPEED);
        }
        let steps = (dt * 120.0).ceil().max(1.0) as u32;
        let h = dt / steps as f32;
        for _ in 0..steps {
            // Low airspeed stalls the wings. In a dive gravity restores speed; a climb spends it.
            let lift = ((self.speed - 5.0) / 9.0).clamp(0.0, 1.0);
            // Bank tilts lift with the wings; gravity stays in world space.
            let target = (nose * lift - Vec3::Y * (1.0 - 0.9 * lift)
                + (wing_up - Vec3::Y) * (0.35 * lift))
                .normalize_or(Vec3::NEG_Y);
            let turn = Quat::from_rotation_arc(self.direction, target);
            let fraction = (1.8 * h / self.direction.angle_between(target).max(1e-6)).min(1.0);
            self.direction = if fraction == 1.0 {
                target
            } else {
                (Quat::IDENTITY.slerp(turn, fraction) * self.direction).normalize()
            };
            // 垂直俯冲达到速度上限时，平方阻力与重力平衡。
            let speed_ratio = self.speed / Self::MAX_SPEED;
            let acceleration = Self::GRAVITY * (-self.direction.y - speed_ratio * speed_ratio);
            self.speed = (self.speed + acceleration * h).clamp(0.0, Self::MAX_SPEED);
            let next = camera.position + self.velocity() * h;
            let feet = next - Vec3::Y * HALF_WIDTH;
            if occupied(world, feet, 2.0 * HALF_WIDTH) {
                let above = Vec3::new(feet.x, camera.position.y - HALF_WIDTH, feet.z);
                if next.y < camera.position.y && !occupied(world, above, 2.0 * HALF_WIDTH) {
                    camera.position.x = next.x;
                    camera.position.z = next.z;
                    return Err(Contact::Ground);
                }
                return Err(Contact::Obstacle);
            }
            camera.position = next;
            let cell = next.floor().as_ivec3();
            if world.block_at(cell.x, cell.y, cell.z) == block::WATER {
                return Err(Contact::Water);
            }
        }
        Ok(self.velocity())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::{coords::ChunkPos, terrain::TerrainConfig, MapKind};

    #[test]
    fn banked_pitch_steers_in_local_space_and_level_view_is_restored() {
        let world = World::new(0);
        let mut camera = Camera::new(Vec3::Y * 100.0, 0.0, 0.0);
        let mut movement = Movement::Free;
        movement.toggle_glide(&mut camera);
        camera.roll(1.0, 0.5);
        assert!(camera.view().transform_vector3(Vec3::X).distance(Vec3::Y) < 1e-5);
        camera.apply_look_delta(0.0, -0.6, 1.0);
        assert!(camera.forward().x > 0.5 && camera.forward().y.abs() < 1e-5);
        let v = movement.advance(&mut camera, Vec3::ZERO, 8.0, false, 0.1, &world);
        assert!(v.x > 1.0);
        let facing = camera.forward();
        movement.toggle_glide(&mut camera);
        assert!(matches!(movement, Movement::Free));
        assert!(camera.forward().distance(facing) < 1e-5);
        assert!(camera.view().transform_vector3(Vec3::Y).distance(Vec3::Y) < 1e-5);
    }

    #[test]
    fn glider_can_loop_past_vertical_and_complete_a_roll() {
        let mut camera = Camera::new(Vec3::ZERO, 0.0, 0.0);
        camera.begin_glide();
        for _ in 0..4 {
            camera.roll(-1.0, 0.5);
        }
        assert!(camera.view().transform_vector3(Vec3::Y).distance(Vec3::Y) < 1e-5);
        camera.apply_look_delta(0.0, -std::f32::consts::FRAC_PI_2, 1.0);
        assert!(camera.forward().distance(Vec3::Y) < 1e-5 && camera.view().is_finite());
        camera.apply_look_delta(0.0, -std::f32::consts::FRAC_PI_2, 1.0);
        assert!(camera.forward().distance(Vec3::Z) < 1e-5);
        assert!(
            camera
                .view()
                .transform_vector3(Vec3::Y)
                .distance(Vec3::NEG_Y)
                < 1e-5
        );
    }

    #[test]
    fn dive_builds_speed_and_pull_up_trades_it_for_altitude() {
        let world = World::new(0);
        let fly = |fps: usize| {
            let mut camera = Camera::default();
            camera.pitch = -0.8;
            let mut glider = Elytra::open(&camera);
            for _ in 0..2 * fps {
                glider
                    .advance(&mut camera, 1.0 / fps as f32, &world)
                    .unwrap();
            }
            let dive = glider.velocity();
            assert!(dive.y < 0.0 && dive.length() > 25.0);
            camera.pitch = 0.6;
            for _ in 0..fps {
                glider
                    .advance(&mut camera, 1.0 / fps as f32, &world)
                    .unwrap();
            }
            assert!(glider.velocity().y > 0.0 && glider.speed < dive.length());
            camera.position
        };
        assert!(fly(30).distance(fly(120)) < 0.1);
    }

    #[test]
    fn submerged_walker_can_surface_and_dive() {
        let mut world = World::new(42);
        let (x, z) = (-10240, -7808);
        world.stream(
            ChunkPos::from_block(x, z), 16, 32, 1, 0,
            Instant::now() + Duration::from_secs(5),
        );
        let feet = Vec3::new(x as f32 + 0.5, 104.0, z as f32 + 0.5);
        assert_eq!(world.block_at(x, 104, z), block::WATER);
        assert!(!occupied(&world, feet, STANDING_HEIGHT));
        let mut camera = Camera::new(feet + Vec3::Y * HALF_WIDTH, 0.0, 0.0);
        let mut walker = Walker::from_glide(&mut camera, &world, Contact::Water);
        walker.advance(&mut camera, Vec3::Y, false, 0.5, &world);
        assert!(walker.swimming && walker.feet.y > feet.y);
        walker.advance(&mut camera, Vec3::NEG_Y, false, 1.0, &world);
        assert!(walker.feet.y < feet.y);
    }

    #[test]
    fn landing_walk_jump_and_double_space_flight() {
        let mut world = World::with_map(TerrainConfig::from_seed(0), MapKind::named("occlusion-test").unwrap());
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
        let mut movement = Movement::Glide(Elytra::open(&camera));
        movement.advance(&mut camera, Vec3::ZERO, 8.0, false, 0.1, &world);
        assert!(matches!(movement, Movement::Walk(_)));
        let eye = camera.position.y;
        assert!((eye - (4.0 + EYE_HEIGHT)).abs() < 1e-4);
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
    fn walking_off_a_ledge_allows_immediate_space_deploy_or_double_tap_flight() {
        let mut camera = Camera::default();
        let world = World::new(0);
        let mut movement = Movement::Walk(Walker::from_glide(&mut camera, &world, Contact::Ground));
        movement.advance(&mut camera, Vec3::ZERO, 8.0, false, 0.1, &world);
        let now = Instant::now();
        movement.tap_space(&mut camera, now);
        assert!(matches!(movement, Movement::Glide(_)));
        movement.tap_space(&mut camera, now + Duration::from_millis(150));
        assert!(matches!(movement, Movement::Free));
    }

    #[test]
    fn boost_uses_final_banked_aim_and_preserves_existing_momentum() {
        let world = World::new(0);
        for bank in [-1.0, 1.0] {
            let mut camera = Camera::new(Vec3::Y * 100.0, 0.7, 0.4);
            let mut movement = Movement::Free;
            movement.toggle_glide(&mut camera);
            let before = camera.forward() * 16.0;
            movement.boost();
            camera.roll(bank, 0.5);
            camera.apply_look_delta(0.3, -0.8, 1.0);
            let after = movement.advance(&mut camera, Vec3::ZERO, 8.0, false, 0.0, &world);
            let local_impulse = camera.view().transform_vector3(after - before);
            assert!(local_impulse.distance(Vec3::NEG_Z * 12.0) < 1e-4);
        }
    }

    #[test]
    fn opposite_banks_deflect_glide_velocity_to_opposite_sides() {
        let world = World::new(0);
        for bank in [-1.0, 1.0] {
            let mut camera = Camera::new(Vec3::Y * 100.0, 0.0, 0.0);
            let mut movement = Movement::Free;
            movement.toggle_glide(&mut camera);
            camera.roll(bank, 0.5);
            let v = movement.advance(&mut camera, Vec3::ZERO, 8.0, false, 0.1, &world);
            assert!(v.x * bank > 1.0 && v.y < 0.0 && v.z < 0.0);
        }
    }

    #[test]
    fn boost_recovers_stall_without_stacking_unbounded_speed() {
        let mut camera = Camera::default();
        let world = World::new(0);
        let mut glider = Elytra::open(&camera);
        glider.speed = 4.0;
        let mut movement = Movement::Glide(glider);
        movement.boost();
        movement.advance(&mut camera, Vec3::ZERO, 8.0, false, 0.0, &world);
        assert!(matches!(&movement, Movement::Glide(g) if g.speed > 14.0));
        for _ in 0..10 {
            movement.boost();
        }
        movement.advance(&mut camera, Vec3::ZERO, 8.0, false, 0.0, &world);
        assert!(matches!(&movement, Movement::Glide(g) if g.speed == 64.0));
    }

    #[test]
    fn sustained_dive_exceeds_old_terminal_speed_and_stays_bounded() {
        let world = World::new(0);
        for fps in [30, 144] {
            let mut camera = Camera::new(Vec3::Y * 1200.0, 0.0, -1.5);
            camera.begin_glide();
            let mut glider = Elytra::open(&camera);
            for _ in 0..10 * fps {
                glider.advance(&mut camera, 1.0 / fps as f32, &world).unwrap();
                assert!(glider.speed <= Elytra::MAX_SPEED);
            }
            assert!(glider.speed > 60.0);
        }
    }

    #[test]
    fn airborne_wall_hit_enters_upright_walking_and_falls() {
        let mut world = World::with_map(TerrainConfig::from_seed(0), MapKind::named("occlusion-test").unwrap());
        world.stream(
            ChunkPos::new(0, 0),
            16,
            32,
            1,
            0,
            Instant::now() + Duration::from_secs(5),
        );
        let mut camera = Camera::new(Vec3::new(8.0, 40.0, 10.0), 0.2, -0.2);
        camera.begin_glide();
        camera.roll(1.0, 0.5);
        let mut glider = Elytra::open(&camera);
        glider.speed = Elytra::MAX_SPEED;
        let mut movement = Movement::Glide(glider);
        movement.advance(&mut camera, Vec3::ZERO, 8.0, false, 0.1, &world);
        assert!(matches!(&movement, Movement::Walk(w) if !w.grounded));
        assert_eq!(camera.yaw, 0.2);
        assert_eq!(camera.pitch, 0.0);
        assert!(camera.view().transform_vector3(Vec3::Y).distance(Vec3::Y) < 1e-5);
        assert!((8.3..10.0).contains(&camera.position.z));
        let y = camera.position.y;
        movement.advance(&mut camera, Vec3::ZERO, 8.0, true, 0.1, &world);
        assert!(camera.position.y < y);
    }
}
