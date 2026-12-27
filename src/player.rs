//! 自由飞行、原版式鞘翅滑翔和落地后的行走。

use glam::Vec3;
use std::time::{Duration, Instant};

use crate::camera::Camera;
use crate::world::{World, block};

const HALF_WIDTH: f32 = 0.3;
const STANDING_HEIGHT: f32 = 1.8;
const EYE_HEIGHT: f32 = 1.62;
const TICKS_PER_SECOND: f32 = 20.0;
const TICK_SECONDS: f32 = 1.0 / TICKS_PER_SECOND;
const FREE_TO_GLIDE_SPEED: f32 = 16.0;

pub(crate) fn occupancy_bounds(feet: Vec3, height: f32) -> (glam::IVec3, glam::IVec3) {
    let lo = (feet - Vec3::new(HALF_WIDTH, 0.0, HALF_WIDTH))
        .floor()
        .as_ivec3();
    let hi = (feet + Vec3::new(HALF_WIDTH, height, HALF_WIDTH))
        .ceil()
        .as_ivec3();
    (lo, hi)
}

pub(crate) fn occupied(world: &World, feet: Vec3, height: f32) -> bool {
    collision_top(world, feet, height).is_some()
}

// Use the highest overlapping surface for downward contact, including half blocks.
fn collision_top(world: &World, feet: Vec3, height: f32) -> Option<f32> {
    let (lo, hi) = occupancy_bounds(feet, height);
    let mut top: Option<f32> = None;
    for y in (lo.y..hi.y).rev() {
        for z in lo.z..hi.z {
            for x in lo.x..hi.x {
                let (root, shape) = match world.object_at([x, y, z]) {
                    Some(object) => (object.root, object.state.collision()),
                    // A partial object cannot prove free passage through the missing page.
                    None if world.state_at(x, y, z).is_some() => {
                        ([x, y, z], &block::Shape::FullCube)
                    }
                    None => (
                        [x, y, z],
                        &block::info(world.block_at(x, y, z)).model.collision,
                    ),
                };
                match shape {
                    block::Shape::Empty => continue,
                    block::Shape::FullCube if root == [x, y, z] => {
                        top = Some(top.unwrap_or_default().max(y as f32 + 1.));
                    }
                    _ => {
                        let local = feet - glam::IVec3::from_array(root).as_vec3();
                        let min = (local - Vec3::new(HALF_WIDTH, 0., HALF_WIDTH)).to_array();
                        let max = (local + Vec3::new(HALF_WIDTH, height, HALF_WIDTH)).to_array();
                        for b in shape.boxes() {
                            if b.overlaps(min, max) {
                                let surface = root[1] as f32 + b.max[1] as f32 / 16.;
                                top = Some(top.unwrap_or(surface).max(surface));
                            }
                        }
                    }
                }
            }
        }
        if top.is_some() {
            break;
        }
    }
    top
}

pub enum Movement {
    Free,
    Glide(Elytra),
    Walk(Walker),
}

impl Movement {
    pub(crate) fn body(&self, world: &World, eye: Vec3) -> mc_simulation::Body {
        let (feet, height) = match self {
            Self::Free => (eye - Vec3::Y * EYE_HEIGHT, STANDING_HEIGHT),
            Self::Glide(_) => (eye - Vec3::Y * HALF_WIDTH, 2. * HALF_WIDTH),
            Self::Walk(w) => (w.feet, w.height(world)),
        };
        mc_simulation::Body {
            feet: feet.to_array(),
            half_width: HALF_WIDTH,
            height,
        }
    }

    pub fn tap_space(&mut self, camera: &mut Camera, now: Instant) {
        let is_double = |last: Instant| now.duration_since(last) <= Duration::from_millis(250);
        match self {
            Self::Walk(walker) => {
                if walker.last_space.replace(now).is_some_and(is_double) {
                    walker.last_space = None;
                    *self = Self::Free;
                } else if !walker.swimming && !walker.grounded && walker.vertical < 0.0 {
                    let mut glider = Elytra::open(camera, walker.velocity);
                    // Deploy immediately but still honor a walking double-tap begun mid-fall.
                    glider.walk_tap = Some(now);
                    *self = Self::Glide(glider);
                }
            }
            Self::Free => {
                *self = Self::Glide(Elytra::open(camera, camera.forward() * FREE_TO_GLIDE_SPEED));
            }
            Self::Glide(glider) if glider.walk_tap.is_some_and(is_double) => {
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
            Self::Glide(glider) => match glider.advance(camera, dt, world) {
                    Ok(v) => v,
                    Err(contact) => {
                        *self = Self::Walk(Walker::from_glide(camera, world, contact));
                        Vec3::ZERO
                    }
            },
        }
    }
}

pub struct Walker {
    feet: Vec3,
    vertical: f32,
    /// 上一帧实际位移速度；中途展开鞘翅时继承，避免凭空获得固定初速。
    velocity: Vec3,
    grounded: bool,
    swimming: bool,
    last_space: Option<Instant>,
}

impl Walker {
    fn from_glide(camera: &mut Camera, world: &World, contact: Contact) -> Self {
        camera.pitch = 0.0;
        let feet = camera.position - Vec3::Y * HALF_WIDTH;
        let grounded = contact == Contact::Ground;
        let walker = Self {
            feet,
            vertical: 0.0,
            velocity: Vec3::ZERO,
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
                let next = self.feet + delta;
                if let Some(top) = collision_top(world, next, height) {
                    // Check both ends of the lift so a low ceiling cannot be bypassed.
                    let rise = top - self.feet.y;
                    if self.grounded
                        && !self.swimming
                        && rise > 0.
                        && rise <= 0.5
                        && !occupied(world, self.feet.with_y(top), height)
                        && !occupied(world, next.with_y(top), height)
                    {
                        self.feet = next.with_y(top);
                    }
                } else {
                    self.feet = next;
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
            if let Some(top) = collision_top(world, next, height) {
                self.grounded = self.vertical < 0.0;
                if self.grounded {
                    self.feet.y = top;
                }
                self.vertical = 0.0;
            } else {
                self.feet = next;
                self.grounded = false;
            }
        }
        self.update_eye(camera, world);
        self.velocity = (self.feet - start) / dt;
        self.velocity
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
    /// Minecraft 原版滑翔公式的速度，单位是方块 / 游戏刻（20 TPS）。
    velocity: Vec3,
    /// 固定 20 TPS 的模拟位置；相机在两个游戏刻之间做线性插值，避免低刻率抖动。
    tick_position: Vec3,
    previous_tick_position: Vec3,
    accumulator: f32,
}

impl Elytra {
    const GRAVITY_PER_TICK: f32 = -0.08;
    const VERTICAL_LOOK_CUTOFF: f32 = 0.001;

    pub fn open(camera: &Camera, initial_velocity: Vec3) -> Self {
        Self {
            walk_tap: None,
            velocity: initial_velocity / TICKS_PER_SECOND,
            tick_position: camera.position,
            previous_tick_position: camera.position,
            accumulator: 0.0,
        }
    }

    fn velocity(&self) -> Vec3 {
        self.velocity * TICKS_PER_SECOND
    }

    fn advance(&mut self, camera: &mut Camera, dt: f32, world: &World) -> Result<Vec3, Contact> {
        if dt <= 0.0 {
            return Ok(self.velocity());
                }
        self.accumulator += dt;
        while self.accumulator + 1e-6 >= TICK_SECONDS {
            self.accumulator = (self.accumulator - TICK_SECONDS).max(0.0);
            self.previous_tick_position = self.tick_position;
            if let Err(contact) = self.tick(camera, world) {
                self.accumulator = 0.0;
                camera.position = self.tick_position;
                return Err(contact);
            }
        }
        let alpha = (self.accumulator / TICK_SECONDS).clamp(0.0, 1.0);
        camera.position = self.previous_tick_position.lerp(self.tick_position, alpha);
        Ok(self.velocity())
    }

    /// 一游戏刻的原版鞘翅速度更新。
    ///
    /// 俯仰只通过相机朝向和垂向速度改变升力、俯冲推力与航向，不再旋转相机上方向，
    /// 也不读取 A/D 输入；大幅转向时旧水平动量按 0.9 / 0.1 混合，因而会掉速。
    fn tick(&mut self, camera: &Camera, world: &World) -> Result<(), Contact> {
        let horizontal_forward = Vec3::new(camera.yaw.sin(), 0.0, -camera.yaw.cos());
        let cos_pitch = camera.pitch.cos();
        let cos_sq = cos_pitch * cos_pitch;
        let sin_pitch = camera.pitch.sin();
        let horizontal_speed = self.velocity.x.hypot(self.velocity.z);

        self.velocity.y += Self::GRAVITY_PER_TICK * (1.0 - 0.75 * cos_sq);
        if cos_pitch > Self::VERTICAL_LOOK_CUTOFF {
            if self.velocity.y < 0.0 {
                // 向下看时，下落速度的一部分转成沿视线水平方向的前进速度。
                let dive = -0.1 * self.velocity.y * cos_sq;
                self.velocity.x += horizontal_forward.x * dive;
                self.velocity.z += horizontal_forward.z * dive;
                self.velocity.y *= 1.0 - 0.1 * cos_sq;
            }
            if camera.pitch > 0.0 {
                // 抬头把当前水平速度转化为升力和高度，水平分量随之减少。
                self.velocity.y += 0.128 * horizontal_speed * sin_pitch;
                let push = 0.04 * horizontal_speed * sin_pitch;
                self.velocity.x -= horizontal_forward.x * push;
                self.velocity.z -= horizontal_forward.z * push;
            }
            // 保留 90% 的旧动量，再加入 10% 朝向当前水平视线的速度；急转弯会因此损失速度。
            self.velocity.x = 0.9 * self.velocity.x + 0.1 * horizontal_speed * horizontal_forward.x;
            self.velocity.z = 0.9 * self.velocity.z + 0.1 * horizontal_speed * horizontal_forward.z;
        }
        self.velocity.x *= 0.99;
        self.velocity.y *= 0.98;
        self.velocity.z *= 0.99;

        self.move_tick(world)
    }

    fn move_tick(&mut self, world: &World) -> Result<(), Contact> {
        let delta = self.velocity;
        let step_length = delta.x.abs().max(delta.y.abs()).max(delta.z.abs());
        let steps = (step_length / 0.2).ceil().max(1.0) as u32;
        let step = delta / steps as f32;
        for _ in 0..steps {
            for delta_axis in [Vec3::X * step.x, Vec3::Z * step.z] {
                let next = self.tick_position + delta_axis;
                if occupied(world, next - Vec3::Y * HALF_WIDTH, 2.0 * HALF_WIDTH) {
                return Err(Contact::Obstacle);
            }
                self.tick_position = next;
            }
            let next_y = self.tick_position.y + step.y;
            let candidate = Vec3::new(self.tick_position.x, next_y, self.tick_position.z);
            if let Some(top) =
                collision_top(world, candidate - Vec3::Y * HALF_WIDTH, 2.0 * HALF_WIDTH)
            {
                return Err(if step.y < 0.0 {
                    self.tick_position.y = top + HALF_WIDTH;
                    Contact::Ground
                } else {
                    Contact::Obstacle
                });
            }
            self.tick_position.y = next_y;
            let cell = self.tick_position.floor().as_ivec3();
            if world.block_at(cell.x, cell.y, cell.z) == block::WATER {
                return Err(Contact::Water);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::{MapKind, coords::ChunkPos, terrain::TerrainConfig};

    #[test]
    fn vanilla_elytra_uses_look_steering_without_roll_or_a_d_strafe() {
        let world = World::new(0);
        let mut camera = Camera::new(Vec3::Y * 100.0, 0.0, 0.0);
        let facing = camera.forward();
        let mut movement = Movement::Glide(Elytra::open(&camera, facing * 16.0));

        for _ in 0..16 {
            movement.advance(&mut camera, Vec3::X, 8.0, false, 0.05, &world);
        assert!(camera.view().transform_vector3(Vec3::Y).distance(Vec3::Y) < 1e-5);
            assert!(camera.forward().distance(facing) < 1e-5);
        }
        let Movement::Glide(glider) = &movement else {
            panic!("elytra should remain open in open air");
        };
        assert!(
            glider.velocity.x.abs() < 1e-5,
            "A/D must not bank or strafe the elytra"
        );
        assert!(glider.velocity.z < -0.4);
    }

    #[test]
    fn looking_turns_glide_velocity_and_a_sharp_turn_costs_speed() {
        let world = World::new(0);
        let mut camera = Camera::new(Vec3::Y * 200.0, 0.0, 0.0);
        let mut glider = Elytra::open(&camera, camera.forward() * 50.0);
        for _ in 0..4 {
            glider.advance(&mut camera, TICK_SECONDS, &world).unwrap();
        }
        let before = glider.velocity.x.hypot(glider.velocity.z);

        camera.yaw = std::f32::consts::FRAC_PI_2;
        glider.advance(&mut camera, TICK_SECONDS, &world).unwrap();
        assert!(glider.velocity.x > 0.0 && glider.velocity.z < 0.0);
        let after = glider.velocity.x.hypot(glider.velocity.z);
        assert!(
            after < before * 0.93,
            "a 90 degree turn should bleed momentum"
        );

        for _ in 0..40 {
            glider.advance(&mut camera, TICK_SECONDS, &world).unwrap();
        }
        assert!(glider.velocity.x > glider.velocity.z.abs());
    }

    #[test]
    fn dive_builds_speed_and_pull_up_trades_it_for_altitude() {
        let world = World::new(0);
        let mut camera = Camera::new(Vec3::Y * 1200.0, 0.0, -0.8);
        let mut glider = Elytra::open(&camera, camera.forward() * 16.0);
        for _ in 0..80 {
            glider.advance(&mut camera, TICK_SECONDS, &world).unwrap();
            }
            let dive = glider.velocity();
            assert!(dive.y < 0.0 && dive.length() > 25.0);

            camera.pitch = 0.6;
        for _ in 0..30 {
            glider.advance(&mut camera, TICK_SECONDS, &world).unwrap();
        }
        let climb = glider.velocity();
        assert!(
            climb.y > 0.0 && climb.length() < dive.length(),
            "dive={dive:?} climb={climb:?}"
        );
    }

    #[test]
    fn level_cruise_converges_to_vanilla_speed_and_sink_rate() {
        let world = World::new(0);
        let mut camera = Camera::new(Vec3::Y * 400.0, 0.0, 0.0);
        let mut glider = Elytra::open(&camera, camera.forward() * 16.0);
        for _ in 0..400 {
            glider.advance(&mut camera, TICK_SECONDS, &world).unwrap();
        }
        let speed = glider.velocity();
        let horizontal = speed.x.hypot(speed.z);
        assert!(
            (27.0..33.0).contains(&horizontal),
            "horizontal speed {horizontal}"
        );
        assert!(
            (-3.4..-2.6).contains(&speed.y),
            "vertical speed {}",
            speed.y
        );
    }

    #[test]
    fn twenty_tick_elytra_simulation_is_frame_rate_independent() {
        let world = World::new(0);
        let fly = |fps: usize| {
            let mut camera = Camera::new(Vec3::new(0.0, 1200.0, 0.0), 0.0, -0.25);
            let mut glider = Elytra::open(&camera, camera.forward() * 18.0);
            for frame in 0..2 * fps {
                if frame == fps / 2 {
                    camera.pitch = 0.25;
                }
                glider
                    .advance(&mut camera, 1.0 / fps as f32, &world)
                    .unwrap();
            }
            glider.tick_position
        };
        assert!(fly(30).distance(fly(120)) < 0.5);
    }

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
            movement.advance(&mut camera, Vec3::ZERO, 8.0, false, TICK_SECONDS, &world);
            if matches!(movement, Movement::Walk(_)) {
                break;
            }
        }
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
    fn sustained_dive_reaches_vanilla_like_terminal_speed_without_exploding() {
        let world = World::new(0);
        for fps in [30, 144] {
            let mut camera = Camera::new(Vec3::Y * 1200.0, 0.0, -0.94);
            let mut glider = Elytra::open(&camera, camera.forward() * 16.0);
            for _ in 0..10 * fps {
                glider
                    .advance(&mut camera, 1.0 / fps as f32, &world)
                    .unwrap();
            }
            let speed = glider.velocity().length();
            assert!((55.0..85.0).contains(&speed), "dive speed {speed}");
        }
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
