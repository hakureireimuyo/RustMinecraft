//! Buffer 封装与顶点数据布局。
//!
//! 为什么顶点数据要放进 buffer，而不是写死在 shader 里？
//! - shader 是「每个顶点跑一次的程序」，它需要输入；输入来自 vertex buffer
//! - 几何量一大（一个区块上万三角形），逐顶点上传/改代码是灾难；buffer 常驻显存，draw 时才绑定
//!
//! 三个必须理解的词：
//! - `array_stride`：**一个顶点占多少字节**（不是字段大小之和的思想，而是真实字节跨度）
//! - `offset`：字段在顶点内的字节偏移
//! - `format`：字段的解释方式（Float32x3 = 3 个 f32 = 12 字节）
//!
//! ⚠️ 对齐陷阱（后面一定会撞到）：
//! - WGSL 里 `vec3<f32>` 在 **uniform buffer** 中按 16 字节对齐，而顶点属性按 4 字节对齐。
//!   也就是说：顶点里用 `[f32;3]` 是安全的（stride 12），但 uniform 里 `[f32;3]` 后面会“自动留洞”。
//! - 所以顶点结构体和 uniform 结构体的打包规则**不一样**，别把经验互相套用。

use bytemuck::{Pod, Zeroable};

/// 一个顶点：位置 + 颜色。
///
/// `#[repr(C)]` + `Pod` 是硬性要求：GPU 按「连续字节」解释这块内存，
/// Rust 默认的结构体布局（field reordering）会让数据和 shader 对不上。
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct Vertex {
    /// 顶点位置，**对象空间**坐标（目前三角形直接写 NDC 附近的数值）。
    pub position: [f32; 3],
    /// 顶点颜色，**线性空间**（着色器输出时再决定是否编码）。
    pub color: [f32; 3],
}

impl Vertex {
    /// 注意这里的 `@location(n)` 编号，必须和 WGSL 里 `@location(n)` 一一对应。
    /// 这个宏只能在 const 上下文里用，因为它要生成静态数组。
    const ATTRS: [wgpu::VertexAttribute; 2] =
        wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3];

    pub fn layout() -> wgpu::VertexBufferLayout<'static> {
        wgpu::VertexBufferLayout {
            // 12 + 12 = 24 字节
            array_stride: std::mem::size_of::<Self>() as wgpu::BufferAddress,
            // 每个顶点前进一次（相对的还有 Instance：每个实例前进一次，第 5 步用）
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &Self::ATTRS,
        }
    }
}
