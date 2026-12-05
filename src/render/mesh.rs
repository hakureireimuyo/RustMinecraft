//! GPU 侧网格与实例缓冲。
//!
//! 现在有两类 buffer：
//! - **vertex / index buffer**：几何本身（一个立方体 = 24 顶点 + 36 索引）
//! - **instance buffer**：每个实例的「位置 / 缩放 / 颜色」
//!
//! 这就是 MC 的渲染骨架：几何模板只有几百字节，实例数据才是随世界规模线性增长的部分。
//! 一个 16³ 的区块如果有 2000 个可见方块，用实例化只需 24 个顶点 + 2000×32 字节实例数据。

use wgpu::util::DeviceExt;

use crate::gpu::buffer::{Instance, Vertex};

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

    /// 实例化绘制：几何只绑定一次，实例范围决定画多少个。
    pub fn draw_instanced(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        instances: &wgpu::Buffer,
        instance_count: u32,
    ) {
        // slot 编号必须和 pipeline 里 buffers 的顺序一致
        pass.set_vertex_buffer(0, self.vertex_buffer.slice(..)); // → Vertex::layout()
        pass.set_vertex_buffer(1, instances.slice(..)); // → Instance::layout()
        pass.set_index_buffer(self.index_buffer.slice(..), wgpu::IndexFormat::Uint32);
        // 参数：(索引范围, base_vertex, 实例范围)
        pass.draw_indexed(0..self.index_count, 0, 0..instance_count);
    }
}

/// 实例数据的 GPU 副本。
pub struct InstanceBuffer {
    pub buffer: wgpu::Buffer,
    pub count: u32,
}

impl InstanceBuffer {
    pub fn new(device: &wgpu::Device, label: &str, instances: &[Instance]) -> Self {
        let buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some(label),
            contents: bytemuck::cast_slice(instances),
            // 注意是 VERTEX，不是 UNIFORM：实例数据走的是顶点属性通道
            usage: wgpu::BufferUsages::VERTEX,
        });

        Self {
            buffer,
            count: instances.len() as u32,
        }
    }
}
