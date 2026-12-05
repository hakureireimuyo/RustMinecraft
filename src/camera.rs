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

use glam::{Mat4, Vec3};

pub struct Camera {
    pub position: Vec3,
    /// 绕 Y 轴旋转，弧度。0 表示朝 -Z 看
    pub yaw: f32,
    /// 俯仰，弧度。正值抬头
    pub pitch: f32,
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
            fov_y: 70f32.to_radians(),
            znear: 0.1,
            zfar: 1000.0,
        }
    }

    /// 由 yaw/pitch 求朝向向量。
    /// yaw = 0, pitch = 0 → (0, 0, -1)，即朝 -Z（右手系里「前」的方向）。
    pub fn forward(&self) -> Vec3 {
        Vec3::new(
            self.yaw.sin() * self.pitch.cos(),
            self.pitch.sin(),
            -self.yaw.cos() * self.pitch.cos(),
        )
    }

    /// 世界 → 相机空间。`rh::view` 表示右手系、相机看向 -Z。
    pub fn view(&self) -> Mat4 {
        glam::camera::rh::view::look_to_mat4(self.position, self.forward(), Vec3::Y)
    }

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
}

impl Default for Camera {
    fn default() -> Self {
        // 站在 (0,0,3)，看向原点，立方体正好在视野里
        Self::new(Vec3::new(0.0, 0.0, 3.0), 0.0, 0.0)
    }
}
