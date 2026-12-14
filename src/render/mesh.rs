//! GPU 侧网格：一对 vertex/index buffer + 绘制。
//!
//! 现在是「一个区块 = 一个 GpuMesh = 一次 draw」。
//! 25 个区块就是 25 次 draw call —— 完全可以接受，因为每次画的三角形很多，
//! 瓶颈已经从「draw call 数量」转移到了「顶点/三角形数量」，这正是面剔除想要的结果。
//!
//! 进阶优化（暂时不做）：把所有区块的顶点合并进一个大 buffer，
//! 用 `draw_indexed(index_range, base_vertex)` 只改便宜的状态，减少绑定次数。

use wgpu::util::DeviceExt;

use crate::vertex::Vertex;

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

        let vertex_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some(&vertex_label),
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

    pub fn byte_size(&self) -> u64 {
        self.vertex_buffer.size() + self.index_buffer.size()
    }

    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        pass.set_vertex_buffer(0, self.vertex_buffer.slice(..));
        pass.set_index_buffer(self.index_buffer.slice(..), wgpu::IndexFormat::Uint32);
        pass.draw_indexed(0..self.index_count, 0, 0..1);
    }

    /// 只绑定 buffer，不提交 draw —— 供「按区块分段绘制」使用
    pub fn bind(&self, pass: &mut wgpu::RenderPass<'_>) {
        pass.set_vertex_buffer(0, self.vertex_buffer.slice(..));
        pass.set_index_buffer(self.index_buffer.slice(..), wgpu::IndexFormat::Uint32);
    }

    /// 画一段索引
    pub fn draw_range(&self, pass: &mut wgpu::RenderPass<'_>, start: u32, count: u32) {
        pass.draw_indexed(start..start + count, 0, 0..1);
    }
}
