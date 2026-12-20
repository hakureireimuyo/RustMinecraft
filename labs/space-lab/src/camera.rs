use glam::{Mat4, Vec3};

/// Orbit camera shared by spaces that need a movable view. Angles are degrees.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OrbitCamera {
    pub target: Vec3,
    pub distance: f32,
    pub yaw: f32,
    pub pitch: f32,
    pub fov_y: f32,
}

impl OrbitCamera {
    pub fn new(target: Vec3, distance: f32, yaw: f32, pitch: f32, fov_y: f32) -> Self {
        Self {
            target,
            distance: distance.clamp(0.1, 10_000.0),
            yaw: normalize_degrees(yaw),
            pitch: pitch.clamp(-85.0, 85.0),
            fov_y: fov_y.clamp(10.0, 140.0),
        }
    }

    pub fn eye(self) -> Vec3 {
        let yaw = self.yaw.to_radians();
        let pitch = self.pitch.to_radians();
        let direction = Vec3::new(
            yaw.sin() * pitch.cos(),
            pitch.sin(),
            yaw.cos() * pitch.cos(),
        );
        self.target + direction * self.distance
    }

    pub fn forward(self) -> Vec3 {
        (self.target - self.eye()).normalize()
    }

    pub fn basis(self) -> (Vec3, Vec3, Vec3) {
        let forward = self.forward();
        let right = forward.cross(Vec3::Y).normalize();
        let up = right.cross(forward).normalize();
        (forward, right, up)
    }

    pub fn view_projection(self, aspect: f32) -> Mat4 {
        let projection = glam::camera::rh::proj::directx::perspective(
            self.fov_y.to_radians(),
            aspect.max(0.01),
            0.25,
            5000.0,
        );
        projection * glam::camera::rh::view::look_to_mat4(self.eye(), self.forward(), Vec3::Y)
    }

    pub fn orbit(&mut self, delta_x: f64, delta_y: f64) {
        self.yaw = normalize_degrees(self.yaw - delta_x as f32 * 0.18);
        self.pitch = (self.pitch + delta_y as f32 * 0.15).clamp(-85.0, 85.0);
    }

    pub fn zoom(&mut self, scroll: f64) {
        self.distance = (self.distance * (-scroll as f32 * 0.0018).exp()).clamp(0.5, 10_000.0);
    }
}

fn normalize_degrees(angle: f32) -> f32 {
    angle.rem_euclid(360.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn camera_basis_is_orthonormal_and_forward_points_at_target() {
        let camera = OrbitCamera::new(Vec3::new(3.0, 12.0, -4.0), 80.0, 37.0, 24.0, 60.0);
        let (forward, right, up) = camera.basis();
        assert!((forward.dot(right)).abs() < 1e-5);
        assert!((forward.dot(up)).abs() < 1e-5);
        assert!((right.dot(up)).abs() < 1e-5);
        assert!((camera.target - (camera.eye() + forward * camera.distance)).length() < 1e-3);
    }

    #[test]
    fn zoom_and_pitch_stay_in_finite_bounds() {
        let mut camera = OrbitCamera::new(Vec3::ZERO, 10.0, 0.0, 0.0, 60.0);
        camera.zoom(1_000_000.0);
        camera.orbit(0.0, -1_000_000.0);
        assert!(camera.distance.is_finite() && camera.distance >= 0.5);
        assert_eq!(camera.pitch, -85.0);
    }
}
