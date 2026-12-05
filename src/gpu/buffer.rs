//! 顶点数据布局。
//!
//! 三个必须理解的词：
//! - `array_stride`：**一个顶点占多少字节**
//! - `offset`：字段在顶点内的字节偏移
//! - `format`：字段的解释方式（Float32x3 = 3 个 f32 = 12 字节）
//!
//! ⚠️ 顶点属性和 uniform 的对齐规则**不同**：
//! - 顶点属性按 4 字节对齐，所以 `[f32;3]` 挨着排没问题（stride 36）
//! - WGSL 的 uniform 里 `vec3<f32>` 按 **16 字节**对齐，会留洞
//!
//! 为什么立方体需要 24 个顶点而不是 8 个？
//! 顶点是「位置 + 法线 + 颜色」的**整体**。立方体每个角同时属于 3 个面，
//! 三个面法线不同 → 同一个位置必须存在 3 份不同的顶点。
//! 这就是「顶点无法共享」的经典例子；而同一平面上的 4 个角可以共享（靠索引）。

use bytemuck::{Pod, Zeroable};

/// 一个顶点：位置 + 法线 + 颜色。
///
/// `#[repr(C)]` + `Pod` 是硬性要求：GPU 按「连续字节」解释内存，
/// Rust 默认的结构体布局（字段重排）会让数据和 shader 对不上。
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct Vertex {
    /// 对象空间坐标
    pub position: [f32; 3],
    /// 法线（单位向量，对象空间）。光照、面剔除调试都靠它。
    pub normal: [f32; 3],
    /// 顶点颜色，线性空间
    pub color: [f32; 3],
}

impl Vertex {
    /// `@location(n)` 编号必须和 WGSL 一一对应。
    const ATTRS: [wgpu::VertexAttribute; 3] =
        wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x3];

    pub fn layout() -> wgpu::VertexBufferLayout<'static> {
        wgpu::VertexBufferLayout {
            // 12 + 12 + 12 = 36 字节
            array_stride: std::mem::size_of::<Self>() as wgpu::BufferAddress,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &Self::ATTRS,
        }
    }
}
