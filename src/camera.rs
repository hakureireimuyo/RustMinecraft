//! 相机：view / projection 矩阵。
//!
//! 坐标变换链（记住这一句，3D 就通了一半）：
//!
//! ```text
//! 对象空间 ──model──▶ 世界空间 ──view──▶ 相机空间 ──projection──▶ 裁剪空间 ──÷w──▶ NDC ──▶ 屏幕
//! ```
//!
//! - **model**：这个物体摆在哪、朝哪、多大（旋转立方体就是每帧改它）
//! - **view**：世界相对于相机怎么动 → 实际上是把相机放在原点、看向 -Z
//! - **projection**：透视投影，`fov` 决定视野宽度，`near/far` 决定深度精度分布
//!
//! wgpu 的约定（和 glam 对得上）：
//! - 右手系，y 朝上
//! - NDC 的 z ∈ [0, 1] → 用 `Mat4::perspective_rh`，**不要**用 `perspective_rh_gl`（那是 z ∈ [-1,1]）
//!
//! 关于深度精度：透视投影下深度值是非线性分布的，绝大部分精度被 near 平面附近吃掉。
//! near 设得太小（比如 0.001）会导致远处 z-fighting。MC 里 near 用 0.1 就够了。

use glam::{IVec3, Mat4, Quat, Vec3};

#[derive(Clone)]
pub struct Camera {
    pub position: Vec3,
    /// 绕 Y 轴旋转，弧度。0 表示朝 -Z 看
    pub yaw: f32,
    /// 俯仰，弧度。正值抬头
    pub pitch: f32,
    glide_attitude: Option<Quat>,
    /// 垂直视野角（弧度）。MC 默认约 70°
    pub fov_y: f32,
    pub znear: f32,
    pub zfar: f32,
}

impl Camera {
    pub fn new(position: Vec3, yaw: f32, pitch: f32) -> Self {
        Self {
            position,
            yaw,
            pitch,
            glide_attitude: None,
            fov_y: 70f32.to_radians(),
            znear: 0.1,
            zfar: 1000.0,
        }
    }

    /// 由 yaw/pitch 求朝向向量。
    /// yaw = 0, pitch = 0 → (0, 0, -1)，即朝 -Z（右手系里「前」的方向）。
    pub fn forward(&self) -> Vec3 {
        if let Some(q) = self.glide_attitude {
            return q * Vec3::NEG_Z;
        }
        Vec3::new(
            self.yaw.sin() * self.pitch.cos(),
            self.pitch.sin(),
            -self.yaw.cos() * self.pitch.cos(),
        )
    }

    pub fn up(&self) -> Vec3 {
        self.glide_attitude.map_or(Vec3::Y, |q| q * Vec3::Y)
    }

    /// 世界 → 相机空间。`rh::view` 表示右手系、相机看向 -Z。
    pub fn view(&self) -> Mat4 {
        glam::camera::rh::view::look_to_mat4(self.position, self.forward(), self.up())
    }

    pub fn begin_glide(&mut self) {
        self.glide_attitude =
            Some(Quat::from_rotation_y(-self.yaw) * Quat::from_rotation_x(self.pitch));
    }

    pub fn level_view(&mut self) {
        self.glide_attitude = None;
        self.pitch = self.pitch.clamp(-Self::MAX_PITCH, Self::MAX_PITCH);
    }

    pub fn roll(&mut self, right: f32, dt: f32) {
        if right != 0.0
            && let Some(q) = self.glide_attitude
        {
            self.glide_attitude =
                Some((q * Quat::from_rotation_z(-right * std::f32::consts::PI * dt)).normalize());
        }
    }

    const MAX_PITCH: f32 = std::f32::consts::FRAC_PI_2 - 0.01;

    /// 相机 → 裁剪空间。aspect = 宽 / 高，必须是**物理像素**的比值。
    ///
    /// ⚠️ glam 0.34 把投影函数按图形 API 约定拆成了三个子模块，必须选对：
    /// - `opengl`  : z ∈ [-1, 1]，y 朝上
    /// - `directx` : z ∈ [0, 1]，y 朝上  ← **wgpu 用这个**
    /// - `vulkan`  : z ∈ [0, 1]，y 朝下
    /// 选错了的典型症状：画面上下颠倒，或者几何被裁剪掉一半。
    pub fn projection(&self, aspect: f32) -> Mat4 {
        glam::camera::rh::proj::directx::perspective(self.fov_y, aspect, self.znear, self.zfar)
    }

    /// 合并成一次矩阵乘：`proj * view`。
    /// 注意顺序：矩阵写在坐标左边，所以先 view 后 proj。
    pub fn view_proj(&self, aspect: f32) -> Mat4 {
        self.projection(aspect) * self.view()
    }

    /// 相机所在的世界整数锚点；渲染顶点和阴影矩阵都在锚点相对坐标中计算。
    pub fn anchor(&self) -> IVec3 {
        self.position.floor().as_ivec3()
    }

    /// 相机位置相对自身锚点的小数偏移。
    pub fn local_position(&self) -> Vec3 {
        self.position - self.anchor().as_vec3()
    }

    /// 以指定世界锚点为原点的视图投影矩阵。
    pub fn view_proj_relative(&self, anchor: IVec3, aspect: f32) -> Mat4 {
        let eye = self.position - anchor.as_vec3();
        let view = glam::camera::rh::view::look_to_mat4(eye, self.forward(), self.up());
        self.projection(aspect) * view
    }

    /// 鼠标位移 → 视角。sensitivity 单位是「弧度 / 像素」，0.0022 左右接近 MC 手感。
    ///
    /// 注意符号：屏幕坐标 y 朝**下**，而 pitch 正方向是抬头，
    /// 所以 dy 要**取反**。写反了的症状是「上下颠倒」，非常常见。
    pub fn apply_look_delta(&mut self, dx: f32, dy: f32, sensitivity: f32) {
        // clamp 到 ±89°，避免视线与 Y 轴平行导致 look_to_mat4 的 up 向量退化
        const TAU: f32 = std::f32::consts::TAU;

        if let Some(q) = self.glide_attitude {
            let q = (q
                * Quat::from_rotation_y(-dx * sensitivity)
                * Quat::from_rotation_x(-dy * sensitivity))
            .normalize();
            self.glide_attitude = Some(q);
            let f = q * Vec3::NEG_Z;
            let horizontal = f.x.hypot(f.z);
            if horizontal > 1e-6 {
                self.yaw = f.x.atan2(-f.z).rem_euclid(TAU);
            }
            self.pitch = f.y.atan2(horizontal);
            return;
        }

        // yaw 环绕回 [0, 2π)。
        //
        // 为什么必须做：f32 的尾数只有 24 位，数值越大精度越差。
        // 一直往一个方向转会累积到几万弧度，此时最小可分辨步长约 0.5°，
        // 表现为「转动变得一格一格」。环绕之后 yaw 永远在 6.28 以内，
        // 精度始终是一流的。sin/cos 本来就是周期函数，环绕不改变朝向。
        //
        // 用 rem_euclid 而不是 `%`：后者对负数向 0 取整，会得到负的 yaw。
        self.yaw = (self.yaw + dx * sensitivity).rem_euclid(TAU);

        self.pitch = (self.pitch - dy * sensitivity).clamp(-Self::MAX_PITCH, Self::MAX_PITCH);
    }

    /// 自由飞行：按「右/上/前」的局部轴移动。
    ///
    /// - `axes` 各分量取值 -1/0/1，来自 `InputState::movement_axes()`
    /// - 先**归一化再乘速度**：否则同时按 W+D 的斜向速度是单方向的 √2 倍
    /// - 乘 `dt` 保证帧率无关（60fps 和 144fps 下移动距离一致）
    pub fn fly(&mut self, axes: Vec3, speed: f32, dt: f32) -> Vec3 {
        if axes == Vec3::ZERO {
            return Vec3::ZERO;
        }

        let forward = self.forward();
        // right = forward × up。注意叉乘顺序：反了会让 A/D 左右颠倒
        let right = forward.cross(Vec3::Y).normalize_or_zero();
        let up = Vec3::Y;

        let direction = right * axes.x + up * axes.y + forward * axes.z;
        let velocity = direction.normalize_or_zero() * speed;
        self.position += velocity * dt;
        velocity
    }
}

impl Default for Camera {
    fn default() -> Self {
        // 从高处俯瞰自然地图的山脊与空岛。
        Self::new(Vec3::new(0.0, 440.0, 210.0), 0.0, -0.52)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn anchor_relative_projection_is_invariant_and_continuous_across_boundaries() {
        let aspect = 16.0 / 9.0;
        for base in [0.0f32, -64.0, 10_000.0, 1_000_000.0] {
            let camera = Camera::new(Vec3::new(base + 15.75, 80.0, base - 3.0), 0.4, -0.2);
            let point = Vec3::new(base + 4.25, 90.0, base - 7.5);
            let anchor = camera.anchor();
            assert_eq!(
                (anchor.x, anchor.y, anchor.z),
                (
                    (base + 15.75).floor() as i32,
                    80,
                    (base - 3.0).floor() as i32
                )
            );
            let a = camera
                .view_proj_relative(anchor, aspect)
                .project_point3(point - anchor.as_vec3());
            let other = anchor + IVec3::new(1, 0, 0);
            let b = camera
                .view_proj_relative(other, aspect)
                .project_point3(point - other.as_vec3());
            assert!((a - b).length() < 2e-4, "anchor shift changes projection: {a:?} vs {b:?}");

            if base > 1e5 {
                continue;
            }
            let left = Camera::new(Vec3::new(base + 15.999, 80.0, base - 3.0), 0.4, -0.2);
            let right = Camera::new(Vec3::new(base + 16.001, 80.0, base - 3.0), 0.4, -0.2);
            assert_eq!(left.anchor().x + 1, right.anchor().x);
            let lp = left
                .view_proj_relative(left.anchor(), aspect)
                .project_point3(point - left.anchor().as_vec3());
            let rp = right
                .view_proj_relative(right.anchor(), aspect)
                .project_point3(point - right.anchor().as_vec3());
            assert!((lp - rp).length() < 5e-3, "crossing anchor jumps: {lp:?} vs {rp:?}");
        }
    }

    #[test]
    fn near_geometry_stays_inside_frustum_after_turning_around() {
        use crate::render::frustum::Frustum;
        let aspect = 16.0 / 9.0;
        let camera = Camera::new(Vec3::new(10_000.0, 80.0, -10_000.0), 0.0, 0.0);
        let anchor = camera.anchor();
        for yaw_deg in [0.0f32, 90.0, 180.0, 270.0] {
            let mut view = camera.clone();
            view.yaw = yaw_deg.to_radians();
            let anchor = anchor;
            let frustum = Frustum::from_view_proj(view.view_proj_relative(anchor, aspect));
            let forward = Vec3::from_array([view.forward().x, 0.0, view.forward().z]).normalize();
            let near_point = view.position + forward * 2.0;
            let rel = near_point - anchor.as_vec3();
            assert!(
                frustum.intersects_aabb(rel - Vec3::splat(0.5), rel + Vec3::splat(0.5)),
                "near point missing at yaw {yaw_deg}"
            );
            let behind = view.position - forward * 2.0 - anchor.as_vec3();
            assert!(!frustum.intersects_aabb(behind - Vec3::splat(0.25), behind + Vec3::splat(0.25)));
        }
    }
}
