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

use glam::{Mat4, Quat, Vec3};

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
        // 高空俯瞰：世界高度 256，地形峰值约 170
        Self::new(Vec3::new(0.0, 190.0, 210.0), 0.0, -0.42)
    }
}
