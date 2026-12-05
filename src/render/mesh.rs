//! GPU 侧网格：几何数据在显存里的表示 + 一次 draw 需要的全部信息。
//!
//! 为什么需要索引缓冲？
//! - 立方体如果不用索引：6 个面 × 2 三角形 × 3 顶点 = **36 个顶点**
//! - 用索引：**24 个顶点 + 36 个索引**（每个面的 4 个角只存一次，被两个三角形共用）
//! - 顶点里既有位置也有法线/颜色，每个顶点 36 字节 → 省下的带宽非常可观
//!
//! 真实区块里收益更夸张：一个 16×16 的平面如果用网格顶点是 6×256 个，
//! 复用后只需 4×256 个顶点；再叠加 greedy meshing（第 8 步）还能进一步减少。
//!
//! ⚠️ 索引类型：u16 最多 65535 个顶点，一个区块很容易超过 → 这里统一用 u32。

use wgpu::util::DeviceExt;

use crate::gpu::buffer::Vertex;

pub struct GpuMesh {
    pub vertex_buffer: wgpu::Buffer,
    pub index_buffer: wgpu::Buffer,
    pub index_count: u32,
}

impl GpuMesh {
    pub fn from_vertices_indices(
        device: &wgpu::Device,
        label: &str,
        vertices: &[Vertex],
        indices: &[u32],
    ) -> Self {
        let vertex_label = format!("{label}-vertices");
        let index_label = format!("{label}-indices");

        // create_buffer_init：自动加 COPY_DST 并立刻上传初始数据
        let vertex_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some(&vertex_label),
            // bytemuck::cast_slice 把 &[Vertex] 重解释为 &[u8]；
            // 前提是 Vertex: Pod（无 padding、布局确定）
            contents: bytemuck::cast_slice(vertices),
            usage: wgpu::BufferUsages::VERTEX,
        });

        let index_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some(&index_label),
            contents: bytemuck::cast_slice(indices),
            usage: wgpu::BufferUsages::INDEX,
        });

        Self {
            vertex_buffer,
            index_buffer,
            index_count: indices.len() as u32,
        }
    }

    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        // slot 0 对应 pipeline 里 buffers[0]
        pass.set_vertex_buffer(0, self.vertex_buffer.slice(..));
        pass.set_index_buffer(self.index_buffer.slice(..), wgpu::IndexFormat::Uint32);
        // 参数：(索引范围, base_vertex, 实例范围)
        pass.draw_indexed(0..self.index_count, 0, 0..1);
    }
}
