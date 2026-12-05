//! uniform 数据的 Rust 侧布局 —— 必须和 WGSL 结构体「逐字节」一致。
//!
//! WGSL 的对齐规则（`uniform` 地址空间）：
//! - `f32`      → align 4
//! - `vec3<f32>`→ align 16（**这是最大的坑**：3 个 float 却占 16 字节）
//! - `vec4<f32>`→ align 16, size 16
//! - `mat4x4<f32>` → 等价于 4 个 `vec4`，align 16, size 64
//!
//! 所以 Rust 侧：
//! - 用 `[[f32; 4]; 4]` 表示 mat4（每列一个 vec4，**列主序**，glam 的 `to_cols_array_2d()` 正是这个）
//! - `vec3` 后面紧跟一个 f32 填充，凑成 `vec4`，或在 WGSL 里直接写成 `vec4<f32>`
//!
//! 本结构体总大小 = 64 + 64 + 16 = **144 字节**，与 WGSL 侧完全一致。

use bytemuck::{Pod, Zeroable};

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct Globals {
    /// 投影 × 视图（每帧变）
    pub view_proj: [[f32; 4]; 4],
    /// 模型矩阵（每个物体不同；第 5 步做实例化时它会搬到 per-instance 顶点属性里）
    pub model: [[f32; 4]; 4],
    /// 相机世界坐标，xyz + w 填充。做高光/雾效/距离衰减时会用到。
    pub camera_pos: [f32; 4],
}

impl Globals {
    pub const SIZE: u64 = std::mem::size_of::<Globals>() as u64;
}
