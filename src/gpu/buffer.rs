//! 顶点缓冲布局。
//!
//! 顶点格式本身在 [`crate::vertex`]（纯 CPU，不依赖 wgpu）；这里只负责把它
//! 翻译成管线的 `VertexBufferLayout`。压缩格式的原理见 `crates/mesh/src/vertex.rs` 的模块文档。

use crate::vertex::Vertex;

/// 压缩顶点的缓冲布局：一条 12 字节。
pub fn vertex_layout() -> wgpu::VertexBufferLayout<'static> {
    const ATTRS: [wgpu::VertexAttribute; 2] =
        wgpu::vertex_attr_array![0 => Uint16x4, 1 => Uint32];
    wgpu::VertexBufferLayout {
        // 8 + 4 = 12 字节
        array_stride: std::mem::size_of::<Vertex>() as wgpu::BufferAddress,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &ATTRS,
    }
}

pub use mesh::pool::{PoolAlloc, PoolStats, RangePool};
