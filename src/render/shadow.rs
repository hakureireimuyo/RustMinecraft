//! 相机附近的太阳深度图。光空间按纹素对齐，减少移动时的阴影抖动。

use glam::{Mat4, Vec3};

pub const SIZE: u32 = 2048;
const HALF_WIDTH: f32 = 112.0;
const DEPTH: f32 = 640.0;

pub fn sun_direction() -> Vec3 {
    Vec3::new(-0.60, 0.72, -0.35).normalize()
}

pub fn light_matrix(center: Vec3, sun: Vec3) -> Mat4 {
    let rotation = glam::camera::rh::view::look_to_mat4(Vec3::ZERO, -sun, Vec3::Y);
    let texel = 2.0 * HALF_WIDTH / SIZE as f32;
    let light_center = rotation.transform_point3(center);
    let snapped = Vec3::new(
        (light_center.x / texel).round() * texel,
        (light_center.y / texel).round() * texel,
        light_center.z.round(),
    );
    let view = Mat4::from_translation(-snapped - Vec3::Z * (DEPTH * 0.5)) * rotation;
    glam::camera::rh::proj::directx::orthographic(
        -HALF_WIDTH, HALF_WIDTH, -HALF_WIDTH, HALF_WIDTH, 0.0, DEPTH,
    ) * view
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sun_ray_uses_same_texel_and_caster_is_closer_to_the_light() {
        let receiver = Vec3::new(100.0, 60.0, -180.0);
        let sun = sun_direction();
        let matrix = light_matrix(receiver, sun);
        let a = matrix.project_point3(receiver);
        let b = matrix.project_point3(receiver + sun * 150.0);
        assert!(a.truncate().abs().max_element() <= 1.0 / SIZE as f32 + 0.00001);
        assert!((a.truncate() - b.truncate()).length() < 0.00001);
        assert!(0.0 < b.z && b.z < a.z && a.z < 1.0);
    }
}
