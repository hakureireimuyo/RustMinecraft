//! GPU 侧网格：几何数据在显存里的表示 + 一次 draw 需要的全部信息。
//!
//! 现在只有 vertex buffer 和顶点数（第 3 步的三角形）。
//! 后面会扩展成：
//! - `index_buffer` + `index_count`（复用顶点，四边形 4 顶点 6 索引而不是 6 顶点）
//! - 多个 mesh 合并 + `base_vertex` / `draw_indexed(offset)` 减少绑定与 draw call
//! - instancing（第 5 步）

use wgpu::util::DeviceExt;

use crate::gpu::buffer::Vertex;

pub struct GpuMesh {
    pub vertex_buffer: wgpu::Buffer,
    pub vertex_count: u32,
}

impl GpuMesh {
    /// `create_buffer_init` 是 wgpu 提供的便捷函数：自动加 COPY_DST + 立刻上传初始数据，
    /// 比「create_buffer + queue.write_buffer」少一次手动调用。
    pub fn from_vertices(device: &wgpu::Device, label: &str, vertices: &[Vertex]) -> Self {
        let vertex_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some(label),
            // bytemuck::cast_slice：把 &[Vertex] 重新解释为 &[u8]。
            // 这是安全的前提是 Vertex: Pod（无 padding 且有确定布局）。
            contents: bytemuck::cast_slice(vertices),
            usage: wgpu::BufferUsages::VERTEX,
        });

        Self {
            vertex_buffer,
            vertex_count: vertices.len() as u32,
        }
    }

    /// 深度/索引都还没有，draw 只需要「顶点数量」和「实例数量」。
    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        // slot 0 对应 pipeline 里 buffers[0]
        pass.set_vertex_buffer(0, self.vertex_buffer.slice(..));
        pass.draw(0..self.vertex_count, 0..1);
    }
}
