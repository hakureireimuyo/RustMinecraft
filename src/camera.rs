//! 相机。
//!
//! 概念清单：
//! - 三个矩阵：model（方块自己的变换）→ view（世界到相机）→ projection（相机到裁剪空间）
//! - `glam::Mat4::look_to_rh` / `perspective_rh`：wgpu 的 NDC 是 z ∈ [0,1]，**右手系**
//! - FOV / aspect / near / far 的选择与 z-fighting（远处闪烁）；reversed-Z 能明显改善
//! - 相机位置尽量用 f64 或「相机相对坐标」渲染，避免 float32 在大世界里的抖动
//! - 俯仰角要 clamp 到 ±90°，否则万向节问题
//!
//! TODO(第 4 步)：`Camera { position, yaw, pitch, fov, aspect, znear, zfar }`
//! + `view_proj()` 与 uniform 结构体（注意 16 字节对齐）。

pub struct Camera {
    // position: glam::Vec3, yaw: f32, pitch: f32, ...
}
