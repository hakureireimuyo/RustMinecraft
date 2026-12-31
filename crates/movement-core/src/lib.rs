//! 自由飞行、原版式鞘翅滑翔和落地后的行走。

use glam::Vec3;
use std::time::{Duration, Instant};

use content::block;
use simulation::{Cell, Object};
use visibility_core::Camera;

/// Read-only player contacts. A present cell with no complete object blocks passage.
/// For an unavailable cell the host may still have a coarse surface or water sample.
pub trait CollisionWorld {
    fn object_at(&self, cell: Cell) -> Option<Object>;
    fn state_at(&self, x: i32, y: i32, z: i32) -> Option<block::StateId>;
    fn block_at(&self, x: i32, y: i32, z: i32) -> block::BlockId;
}

const HALF_WIDTH: f32 = 0.3;
const STANDING_HEIGHT: f32 = 1.8;
const EYE_HEIGHT: f32 = 1.62;
const TICKS_PER_SECOND: f32 = 20.0;
const TICK_SECONDS: f32 = 1.0 / TICKS_PER_SECOND;
const FREE_TO_GLIDE_SPEED: f32 = 16.0;

pub fn occupancy_bounds(feet: Vec3, height: f32) -> (glam::IVec3, glam::IVec3) {
    let lo = (feet - Vec3::new(HALF_WIDTH, 0.0, HALF_WIDTH))
        .floor()
        .as_ivec3();
    let hi = (feet + Vec3::new(HALF_WIDTH, height, HALF_WIDTH))
        .ceil()
        .as_ivec3();
    (lo, hi)
}

pub fn occupied(world: &impl CollisionWorld, feet: Vec3, height: f32) -> bool {
    collision_top(world, feet, height).is_some()
}

// Use the highest overlapping surface for downward contact, including half blocks.
fn collision_top(world: &impl CollisionWorld, feet: Vec3, height: f32) -> Option<f32> {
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
                        let min = local - Vec3::new(HALF_WIDTH, 0., HALF_WIDTH);
                        let max = local + Vec3::new(HALF_WIDTH, height, HALF_WIDTH);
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
    pub fn body(&self, world: &impl CollisionWorld, eye: Vec3) -> simulation::Body {
        let (feet, height) = match self {
            Self::Free => (eye - Vec3::Y * EYE_HEIGHT, STANDING_HEIGHT),
            Self::Glide(_) => (eye - Vec3::Y * HALF_WIDTH, 2. * HALF_WIDTH),
            Self::Walk(w) => (w.feet, w.height(world)),
        };
        simulation::Body {
            feet,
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
        world: &impl CollisionWorld,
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
    pub fn is_grounded(&self) -> bool {
        self.grounded
    }

    fn from_glide(camera: &mut Camera, world: &impl CollisionWorld, contact: Contact) -> Self {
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

    fn height(&self, world: &impl CollisionWorld) -> f32 {
        if occupied(world, self.feet, STANDING_HEIGHT) {
            2.0 * HALF_WIDTH
        } else {
            STANDING_HEIGHT
        }
    }

    fn update_eye(&self, camera: &mut Camera, world: &impl CollisionWorld) {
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
        world: &impl CollisionWorld,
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

    fn advance(
        &mut self,
        camera: &mut Camera,
        dt: f32,
        world: &impl CollisionWorld,
    ) -> Result<Vec3, Contact> {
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
    fn tick(&mut self, camera: &Camera, world: &impl CollisionWorld) -> Result<(), Contact> {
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

    fn move_tick(&mut self, world: &impl CollisionWorld) -> Result<(), Contact> {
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
mod tests;
