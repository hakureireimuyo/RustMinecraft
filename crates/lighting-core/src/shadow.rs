//! 相机附近的太阳深度图。光空间按纹素对齐，减少移动时的阴影抖动。
//!
//! 用四级级联覆盖从近景到 LOD 远景：
//! 近处纹素细、能看清单个方块的影子；远处纹素粗，但整片 LOD 地形都有阴影，
//! 不会在固定半径处突然「影子消失」。级联之间留一段混合带，过渡不用硬切。

use glam::{DVec3, Mat4, Vec3};

use nature_core::DAY_CYCLE_SECONDS;

pub const SIZE: u32 = 1536;
pub const CASCADES: usize = 4;
/// 近景每格 64 个纹素，保留原有的 1024 格远端覆盖。
pub const RADII: [f32; CASCADES] = [12., 72., 288., 1024.];
/// 一次平移 16 个纹素，各级分别约为 0.25、1.5、6、21.33 格。
const SNAP: f64 = 16.;
/// 沿太阳方向最多追踪多长的投影光线（方块）。默认远景覆盖半径 6144，
/// 加一档瓦片余量后仍不足以超出这个距离，再远的地形本来就不在渲染集合里。
const MAX_CASTER_REACH: f32 = 8192.0;
/// 接收者一侧的深度余量（方块）。
const RECEIVER_MARGIN: f32 = 320.0;

/// 太阳相位偏移。0 表示 0 秒正好是日出（高度角 0° 上升）。
const PHASE_OFFSET: f32 = 0.0;

pub fn sun_direction(time_seconds: f32) -> Vec3 {
    let phase = time_seconds.rem_euclid(DAY_CYCLE_SECONDS) / DAY_CYCLE_SECONDS
        * std::f32::consts::TAU
        + PHASE_OFFSET;
    let elevation = phase.sin() * std::f32::consts::FRAC_PI_2;
    // 方位角必须和相位一样走完整一圈，否则午夜前太阳会从一侧落下、日出时突然跳到另一侧，
    // 晨昏云层的受光方向也会在周期边界闪断。步进一秒时方位角变化不到 0.2°。
    let azimuth = phase - 3.08;
    Vec3::new(
        elevation.cos() * azimuth.cos(),
        elevation.sin(),
        elevation.cos() * azimuth.sin(),
    )
    .normalize()
}

/// 太阳达到指定高度角（度）时的当天时刻，`rising` 取上升段（清晨），否则取下降段。
/// 高度角按正弦相位定义，可以直接反解，用来推导 day/noon/sunset 等时间别名。
pub fn time_at_elevation(elevation_deg: f32, rising: bool) -> f32 {
    let ratio = (elevation_deg.to_radians() / std::f32::consts::FRAC_PI_2).clamp(-1.0, 1.0);
    let phase = ratio.asin();
    let phase = if rising {
        phase
    } else {
        std::f32::consts::PI - phase
    };
    ((phase - PHASE_OFFSET) / std::f32::consts::TAU * DAY_CYCLE_SECONDS)
        .rem_euclid(DAY_CYCLE_SECONDS)
}

/// 单个级联的阴影贴图纹素在世界空间的宽度（方块）。
pub fn world_texel(radius: f32) -> f32 {
    2.0 * radius / SIZE as f32
}

/// All cascades and their shader depth scales must use the same caster reach.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Projection {
    sun: Vec3,
    reach: f32,
}

impl Projection {
    /// `sun` is a unit vector toward the sun; `max_height` bounds vertical relief in blocks.
    pub fn new(sun: Vec3, max_height: usize) -> Self {
        // 高度差 h 对应的光程为 h / sin(高度角)，低太阳时按最大投影距离截断。
        let reach = if sun.y <= 0.0 {
            MAX_CASTER_REACH
        } else {
            (max_height as f32 / sun.y).min(MAX_CASTER_REACH)
        };
        Self { sun, reach }
    }

    fn depth_extents(self, radius: f32) -> (f32, f32) {
        let toward_sun = radius + self.reach;
        let depth = toward_sun + radius + RECEIVER_MARGIN;
        (toward_sun, depth)
    }

    /// 每级阴影深度图的完整深度跨度（方块），写入 shader 把世界尺度偏移换算为深度值。
    pub fn depth_ranges(self) -> [f32; CASCADES] {
        RADII.map(|radius| self.depth_extents(radius).1)
    }

    pub fn cascade(self, eye: Vec3, radius: f32) -> Cascade {
        let light = light_rotation(self.sun)
            .as_dmat4()
            .transform_point3(eye.as_dvec3());
        let step = SNAP * f64::from(world_texel(radius));
        Cascade {
            projection: self,
            radius,
            center: (light / step).round() * step,
        }
    }
}

/// 每级贴图的纹素宽度（方块）。横向覆盖半径没有随投影距离放大，近景仍然清晰。
pub fn world_texels() -> [f32; CASCADES] {
    RADII.map(world_texel)
}

fn light_rotation(sun: Vec3) -> Mat4 {
    // The usual up vector is parallel to the light at the zenith and nadir.
    let up = if sun.y.abs() > 0.999 {
        Vec3::Z
    } else {
        Vec3::Y
    };
    glam::camera::rh::view::look_to_mat4(Vec3::ZERO, -sun, up)
}

// Cache in absolute light space. Crossing a camera anchor only rebases the sampling matrix.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Cascade {
    projection: Projection,
    radius: f32,
    center: DVec3,
}

impl Cascade {
    pub fn matrix(self, anchor: Vec3) -> Mat4 {
        let rotation = light_rotation(self.projection.sun);
        let origin = rotation.as_dmat4().transform_point3(anchor.as_dvec3());
        let local = (self.center - origin).as_vec3();
        let radius = self.radius;
        let (toward_sun, depth) = self.projection.depth_extents(radius);
        let view = Mat4::from_translation(-local - Vec3::Z * toward_sun) * rotation;
        glam::camera::rh::proj::directx::orthographic(-radius, radius, -radius, radius, 0.0, depth)
            * view
    }
}

#[cfg(test)]
mod tests;
