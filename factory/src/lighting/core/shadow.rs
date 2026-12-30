//! 相机附近的太阳深度图。光空间按纹素对齐，减少移动时的阴影抖动。
//!
//! 用四级级联覆盖从近景到 LOD 远景：
//! 近处纹素细、能看清单个方块的影子；远处纹素粗，但整片 LOD 地形都有阴影，
//! 不会在固定半径处突然「影子消失」。级联之间留一段混合带，过渡不用硬切。

use glam::{DVec3, Mat4, Vec3};

use mc_nature::DAY_CYCLE_SECONDS;
use mc_terrain::units::MAX_WORLD_HEIGHT;

pub const SIZE: u32 = 1536;
pub const CASCADES: usize = 4;
/// 近景每格 64 个纹素，保留原有的 1024 格远端覆盖。
pub const RADII: [f32; CASCADES] = [12., 72., 288., 1024.];
/// 一次平移 16 个纹素，各级分别约为 0.25、1.5、6、21.33 格。
pub(crate) const SNAP: f64 = 16.;
/// 沿太阳方向最多追踪多长的投影光线（方块）。默认远景覆盖半径 6144，
/// 加一档瓦片余量后仍不足以超出这个距离，再远的地形本来就不在渲染集合里。
pub const MAX_CASTER_REACH: f32 = 8192.0;
/// 接收者一侧的深度余量（方块）。
const RECEIVER_MARGIN: f32 = 320.0;

/// 太阳相位偏移。0 表示 0 秒正好是日出（高度角 0° 上升）。
pub(crate) const PHASE_OFFSET: f32 = 0.0;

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

/// 单个级联的阴影贴图纹素在世界空间的宽度（方块）。
pub fn world_texel(radius: f32) -> f32 {
    2.0 * radius / SIZE as f32
}

/// 从某个接收点朝太阳到投影体的最大光线长度。
///
/// 世界最高点为 MAX_WORLD_HEIGHT，高度差为 h 的投影体需要沿太阳方向走 h / sin(高度角)。
/// 低太阳高度角时这个值会趋于无穷；此时真正限制阴影的是已加载地形，故截断在
/// MAX_CASTER_REACH。高太阳时则按世界高度收缩，不额外遍历无用的高空。
pub fn caster_reach(sun: Vec3) -> f32 {
    if sun.y <= 0.0 {
        MAX_CASTER_REACH
    } else {
        (MAX_WORLD_HEIGHT as f32 / sun.y).min(MAX_CASTER_REACH)
    }
}

/// 返回 (朝太阳一侧的深度, 总深度)。相机附近的接收区只占 radius，
/// 但深度图的近端还必须装下远处山体，否则山脚到平原的长阴影会只剩零碎片段。
fn depth_extents(sun: Vec3, radius: f32) -> (f32, f32) {
    let toward_sun = radius + caster_reach(sun);
    // 背阳侧只需要容纳接收区，保留与旧实现相同的 320 格余量处理跨级联投影。
    let depth = toward_sun + radius + RECEIVER_MARGIN;
    (toward_sun, depth)
}

/// 每级阴影深度图的完整深度跨度（方块），写入 shader 把世界尺度偏移换算为深度值。
pub fn depth_ranges(sun: Vec3) -> [f32; 4] {
    RADII.map(|radius| depth_extents(sun, radius).1)
}

/// 每级贴图的纹素宽度（方块）。横向覆盖半径没有随投影距离放大，近景仍然清晰。
pub fn world_texels() -> [f32; 4] {
    RADII.map(world_texel)
}

pub(crate) fn light_rotation(sun: Vec3) -> Mat4 {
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
    sun: Vec3,
    radius: f32,
    center: DVec3,
}

impl Cascade {
    pub fn new(eye: Vec3, sun: Vec3, radius: f32) -> Self {
        let light = light_rotation(sun)
            .as_dmat4()
            .transform_point3(eye.as_dvec3());
        let step = SNAP * f64::from(world_texel(radius));
        Self {
            sun,
            radius,
            center: (light / step).round() * step,
        }
    }

    pub fn matrix(self, anchor: Vec3) -> Mat4 {
        let rotation = light_rotation(self.sun);
        let origin = rotation.as_dmat4().transform_point3(anchor.as_dvec3());
        let local = (self.center - origin).as_vec3();
        let radius = self.radius;
        let (toward_sun, depth) = depth_extents(self.sun, radius);
        let view = Mat4::from_translation(-local - Vec3::Z * toward_sun) * rotation;
        glam::camera::rh::proj::directx::orthographic(-radius, radius, -radius, radius, 0.0, depth)
            * view
    }
}
