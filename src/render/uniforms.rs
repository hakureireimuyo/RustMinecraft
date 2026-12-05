//! uniform 数据的 Rust 侧布局 —— 必须和 WGSL 结构体「逐字节」一致。
//!
//! WGSL 的对齐规则（`uniform` 地址空间）：
//! - `f32`         → align 4
//! - `vec3<f32>`   → align 16（**最大的坑**：3 个 float 却占 16 字节）
//! - `vec4<f32>`   → align 16, size 16
//! - `mat4x4<f32>` → 4 个 `vec4`，align 16, size 64
//!
//! 现在全局数据只剩「相机」相关的两项，因为**模型矩阵已经搬到实例属性里**了：
//! 实例化之后，每个物体不再需要自己的 uniform，而是自己的顶点属性。
//!
//! 总大小 = 64 + 16 = **80 字节**。

use bytemuck::{Pod, Zeroable};

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct Globals {
    /// 投影 × 视图（每帧变）
    pub view_proj: [[f32; 4]; 4],
    /// 相机世界坐标，xyz + w 填充（做高光/雾效/距离衰减时会用到）
    pub camera_pos: [f32; 4],
}

impl Globals {
    pub const SIZE: u64 = std::mem::size_of::<Globals>() as u64;
}
