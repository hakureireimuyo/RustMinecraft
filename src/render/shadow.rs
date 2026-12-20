//! 相机附近的太阳深度图。光空间按纹素对齐，减少移动时的阴影抖动。
//!
//! 用三级级联覆盖从近景到 LOD 远景：
//! 近处纹素细、能看清单个方块的影子；远处纹素粗，但整片 LOD 地形都有阴影，
//! 不会在固定半径处突然「影子消失」。级联之间留一段混合带，过渡不用硬切。

use glam::{Mat4, Vec3};

use super::clock::DAY_CYCLE_SECONDS;
use crate::units::MAX_WORLD_HEIGHT;

pub const SIZE: u32 = 2048;
pub const CASCADES: usize = 3;
/// 每一级覆盖的半径（方块，相机为中心）。最后一级盖到默认视距的大部分，
/// 更远处由雾接管。
pub const RADII: [f32; CASCADES] = [112.0, 384.0, 1024.0];
/// 级联交界处的混合宽度（方块）。
pub const BLEND: f32 = 24.0;
/// 沿太阳方向最多追踪多长的投影光线（方块）。默认远景覆盖半径 6144，
/// 加一档瓦片余量后仍不足以超出这个距离，再远的地形本来就不在渲染集合里。
pub const MAX_CASTER_REACH: f32 = 8192.0;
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

/// 相机到每级级联边界的距离，写进 shader 做选择与混合。
pub fn splits() -> [f32; 4] {
    [RADII[0], RADII[1], RADII[2], BLEND]
}

/// 阴影 pass 的每级级联矩阵。布局必须和 WGSL 的 CascadeMatrix 一致。
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub struct CascadeUniform {
    pub view_proj: [[f32; 4]; 4],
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
    let [near, middle, far] = RADII.map(|radius| depth_extents(sun, radius).1);
    [near, middle, far, 0.0]
}

/// 每级贴图的纹素宽度（方块）。横向覆盖半径没有随投影距离放大，近景仍然清晰。
pub fn world_texels() -> [f32; 4] {
    let [near, middle, far] = RADII.map(world_texel);
    [near, middle, far, 0.0]
}

fn light_rotation(sun: Vec3) -> Mat4 {
    glam::camera::rh::view::look_to_mat4(Vec3::ZERO, -sun, Vec3::Y)
}

pub fn light_matrix(center: Vec3, sun: Vec3, radius: f32) -> Mat4 {
    let rotation = light_rotation(sun);
    let texel = world_texel(radius);
    let light_center = rotation.transform_point3(center);
    let snapped = Vec3::new(
        (light_center.x / texel).round() * texel,
        (light_center.y / texel).round() * texel,
        light_center.z.round(),
    );
    // 光空间 +Z 指向太阳。把近平面对齐到“接收区+最长投影光线”的太阳侧边界，
    // 这样相机附近的平原也能收到数公里外山体的投影。
    let (toward_sun, depth) = depth_extents(sun, radius);
    let view = Mat4::from_translation(-snapped - Vec3::Z * toward_sun) * rotation;
    glam::camera::rh::proj::directx::orthographic(-radius, radius, -radius, radius, 0.0, depth)
        * view
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sun_ray_uses_same_texel_and_caster_is_closer_to_the_light() {
        let receiver = Vec3::new(100.0, 60.0, -180.0);
        let sun = sun_direction(0.0);
        let matrix = light_matrix(receiver, sun, RADII[0]);
        let a = matrix.project_point3(receiver);
        let b = matrix.project_point3(receiver + sun * 150.0);
        assert!(a.truncate().abs().max_element() <= 2.0 / SIZE as f32 + 0.00001);
        assert!((a.truncate() - b.truncate()).length() < 0.00001);
        assert!(0.0 < b.z && b.z < a.z && a.z < 1.0);
    }

    #[test]
    fn low_sun_depth_keeps_distant_mountain_casters_inside_the_map() {
        let sunrise = sun_direction(time_at_elevation(1.0, true));
        let center = Vec3::new(100.0, 40.0, -180.0);
        let matrix = light_matrix(center, sunrise, RADII[0]);
        let projection = matrix * glam::Vec4::new(center.x, center.y, center.z, 1.0);
        let center_depth = projection.z / projection.w;
        // 同一束阳光上的山体与平原共享光空间 XY，只沿深度轴前移。
        for distance in [150.0, 1_000.0, 4_000.0, MAX_CASTER_REACH] {
            let projected = matrix.project_point3(center + sunrise * distance);
            assert!(
                projected.z > 0.0 && projected.z < center_depth,
                "caster at {distance} blocks lost: {projected:?}, receiver {center_depth}"
            );
            assert!(
                projected.x.abs() <= 2.0 / SIZE as f32 + 0.00001
                    && projected.y.abs() <= 2.0 / SIZE as f32 + 0.00001,
                "caster at {distance} blocks drifted in light XY: {projected:?}"
            );
        }
        let high_sun = sun_direction(time_at_elevation(60.0, true));
        assert!(caster_reach(sunrise) > caster_reach(high_sun));
        assert!(depth_ranges(sunrise)[0] > depth_ranges(high_sun)[0]);
        assert!(
            depth_ranges(sunrise)[..CASCADES]
                .windows(2)
                .all(|pair| pair[1] > pair[0])
        );
    }

    #[test]
    fn cascades_cover_increasing_areas_and_splits_match_radii() {
        let sun = sun_direction(0.0);
        let center = Vec3::new(12.0, 80.0, -5.0);
        let splits = splits();
        assert_eq!(&splits[..CASCADES], &RADII);
        assert!(splits[3] > 0.0);
        let rotation = light_rotation(sun);
        let axis_x = rotation.inverse().transform_vector3(Vec3::X);
        let axis_y = rotation.inverse().transform_vector3(Vec3::Y);
        let mut previous_reach = 0.0;
        for (index, radius) in RADII.iter().enumerate() {
            let matrix = light_matrix(center, sun, *radius);
            for axis in [axis_x, axis_y] {
                let inside = matrix.project_point3(center + axis * radius * 0.95);
                let outside = matrix.project_point3(center + axis * radius * 1.05);
                assert!(
                    inside.truncate().abs().max_element() <= 1.0,
                    "cascade {index}: inside={inside:?}"
                );
                assert!(
                    outside.truncate().abs().max_element() > 1.0,
                    "cascade {index}: outside={outside:?}"
                );
            }
            assert!(*radius > previous_reach, "cascade radii grow");
            previous_reach = *radius;
        }
    }

    #[test]
    fn time_at_elevation_round_trips_through_the_sun_model() {
        for (elevation, rising) in [
            (90.0, true),
            (6.0, true),
            (0.0, true),
            (0.0, false),
            (-6.0, false),
            (-18.0, false),
            (-90.0, false),
        ] {
            let time = time_at_elevation(elevation, rising);
            let altitude = sun_direction(time).y.asin().to_degrees();
            assert!(
                (altitude - elevation).abs() < 0.01,
                "elevation {elevation} rising {rising} -> {time}s gives {altitude}"
            );
        }
    }

    #[test]
    fn day_cycle_starts_at_sunrise_and_repeats() {
        // 0 秒正好日出（高度角 0°、正在上升），四分之一周期是正午，四分之三是午夜。
        let sunrise = sun_direction(0.0);
        let noon = sun_direction(DAY_CYCLE_SECONDS * 0.25);
        let night = sun_direction(DAY_CYCLE_SECONDS * 0.75);
        assert!(sunrise.y.abs() < 0.001);
        assert!(sun_direction(1.0).y > sunrise.y);
        assert!(noon.y > 0.99);
        assert!(night.y < -0.99);
        assert!(sunrise.distance(sun_direction(DAY_CYCLE_SECONDS)) < 0.00001);
    }

    #[test]
    fn solar_azimuth_crosses_the_cycle_boundary_without_jumping() {
        let before = sun_direction(DAY_CYCLE_SECONDS - 1.0);
        let sunrise = sun_direction(0.0);
        let after = sun_direction(1.0);
        assert!(before.distance(sunrise) < 0.01, "sunset-to-sunrise jump: {before:?} -> {sunrise:?}");
        assert!(sunrise.distance(after) < 0.01, "sunrise step jump: {sunrise:?} -> {after:?}");
        assert!(before.y < 0.0 && after.y > 0.0);
    }
}
