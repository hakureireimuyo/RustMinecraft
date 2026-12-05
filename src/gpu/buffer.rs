//! 顶点 / 实例数据的 Rust 侧布局。
//!
//! 三个必须理解的词：
//! - `array_stride`：**一个元素占多少字节**
//! - `step_mode`：`Vertex`（每个顶点前进一次）还是 `Instance`（每个实例前进一次）
//! - `attributes`：字段在元素内的字节偏移与解释方式
//!
//! 实例化（instancing）的本质：
//! 同一份顶点数据被复用 N 次，每次套用不同的「per-instance」数据。
//! draw call 只发一次，GPU 内部把顶点 × 实例展开成 N 份。
//!
//! ```text
//!           ┌── instance 0 ──┐
//! 24 顶点 ──┼── instance 1 ──┼──▶ 一次 draw_indexed，画 N 个立方体
//!           └── instance N ──┘
//! ```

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
    /// 法线（单位向量，对象空间）
    pub normal: [f32; 3],
    /// 顶点颜色，线性空间
    pub color: [f32; 3],
}

impl Vertex {
    /// `@location(n)` 编号必须和 WGSL 一一对应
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

/// 一个实例：这个方块摆在哪、多大、什么颜色。
///
/// 为什么不用完整的 `mat4`（64 字节）？
/// - MC 的方块永远不旋转，只有平移 + 统一缩放 → 4 个 f32 就够了
/// - 内存带宽是这类场景的第一瓶颈：每实例 32 字节 vs 64 字节，差一倍
///
/// 如果将来需要旋转（比如掉落的方块），再换成 mat4 或四元数。
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct Instance {
    /// xyz = 方块中心的世界坐标，w = 缩放
    pub offset_scale: [f32; 4],
    /// rgb = 色调（与顶点色相乘），a = 预留（比如选中高亮强度）
    pub color: [f32; 4],
}

impl Instance {
    /// location 3、4 —— 接在顶点属性的 0/1/2 后面
    const ATTRS: [wgpu::VertexAttribute; 2] =
        wgpu::vertex_attr_array![3 => Float32x4, 4 => Float32x4];

    pub fn layout() -> wgpu::VertexBufferLayout<'static> {
        wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<Self>() as wgpu::BufferAddress, // 32 字节
            // ⭐ 关键：Instance。每个实例前进一次，而不是每个顶点一次。
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &Self::ATTRS,
        }
    }
}
