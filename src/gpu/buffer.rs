//! 顶点数据的 Rust 侧布局。
//!
//! 三个必须理解的词：
//! - `array_stride`：**一个顶点占多少字节**
//! - `offset`：字段在顶点内的字节偏移
//! - `format`：字段的解释方式（Float32x3 = 3 个 f32 = 12 字节）
//!
//! ⚠️ 顶点属性和 uniform 的对齐规则**不同**：
//! - 顶点属性按 4 字节对齐，所以 `[f32;3]` 挨着排没问题
//! - WGSL 的 uniform 里 `vec3<f32>` 按 **16 字节**对齐，会留洞
//!
//! 顶点里不再存颜色：颜色来自纹理图集，顶点只负责「指到图集的哪个位置」。

use bytemuck::{Pod, Zeroable};

/// 一个顶点：位置 + 法线 + UV + AO。
///
/// `#[repr(C)]` + `Pod` 是硬性要求：GPU 按「连续字节」解释内存，
/// Rust 默认的结构体布局（字段重排）会让数据和 shader 对不上。
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct Vertex {
    /// 世界坐标（mesher 直接烘焙，所以渲染时模型矩阵是单位矩阵）
    pub position: [f32; 3],
    /// 面法线，六个方向之一（用于固定面明暗）
    pub normal: [f32; 3],
    /// 图集 UV（已经算好半像素内缩）
    pub uv: [f32; 2],
    /// 环境光遮蔽系数，0.0（最暗）~ 1.0（无遮挡）
    pub ao: f32,
    /// 纹理数组的层索引（即方块这个面用哪张贴图）
    pub layer: u32,
    /// 顶点色乘数，RGBA8。用 `Unorm8x4` 上传，省空间且够用。
    /// 草方块顶面靠它乘上群系色（贴图本身是灰度）。
    pub tint: [u8; 4],
}

impl Vertex {
    /// `@location(n)` 编号必须和 WGSL 一一对应
    const ATTRS: [wgpu::VertexAttribute; 6] = wgpu::vertex_attr_array![
        0 => Float32x3,
        1 => Float32x3,
        2 => Float32x2,
        3 => Float32,
        4 => Uint32,
        5 => Unorm8x4
    ];

    pub fn layout() -> wgpu::VertexBufferLayout<'static> {
        wgpu::VertexBufferLayout {
            // 12 + 12 + 8 + 4 + 4 + 4 = 44 字节
            array_stride: std::mem::size_of::<Self>() as wgpu::BufferAddress,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &Self::ATTRS,
        }
    }
}
