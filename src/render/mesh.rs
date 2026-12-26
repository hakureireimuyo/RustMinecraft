//! GPU 侧网格：一对 vertex/index buffer + 绘制。
//!
//! 现在是「一个区块 = 一个 GpuMesh = 一次 draw」。
//! 25 个区块就是 25 次 draw call —— 完全可以接受，因为每次画的三角形很多，
//! 瓶颈已经从「draw call 数量」转移到了「顶点/三角形数量」，这正是面剔除想要的结果。
//!
//! 进阶优化（暂时不做）：把所有区块的顶点合并进一个大 buffer，
//! 用 `draw_indexed(index_range, base_vertex)` 只改便宜的状态，减少绑定次数。

use wgpu::util::DeviceExt;

use crate::gpu::buffer::{PoolAlloc, PoolStats, RangePool};
use crate::vertex::Vertex;
use crate::world::block::{self, Geometry};

// Keep opaque indices first, followed by PBR translucent blocks (so shadow draws cover
// `0..opaque_count + translucent_count` in one range), and procedural water last.
pub(super) fn split_transparent(
    vertices: &[Vertex],
    indices: &mut Vec<u32>,
    translucent: &mut Vec<u32>,
    water: &mut Vec<u32>,
) {
    let mut write = 0;
    for start in (0..indices.len()).step_by(3) {
        let vertex = vertices[indices[start] as usize];
        let block_id = (vertex.packed >> Vertex::BLOCK_SHIFT) as u16;
        let model = block::info(block_id).model;
        match model.geometry {
            Geometry::Fluid => water.extend_from_slice(&indices[start..start + 3]),
            Geometry::Cube if model.uses_translucent_pass() => {
                translucent.extend_from_slice(&indices[start..start + 3]);
            }
            Geometry::Cube => {
                if write != start {
                    indices.copy_within(start..start + 3, write);
                }
                write += 3;
            }
            Geometry::Invisible | Geometry::PlantInstance | Geometry::Parts(_) => continue,
        }
    }
    indices.truncate(write);
}

const SHARED_VERTEX_PAGE_BYTES: u64 = 4 * 1024 * 1024;
const SHARED_INDEX_PAGE_BYTES: u64 = 4 * 1024 * 1024;
const SHARED_ALIGNMENT: u64 = 16;
pub const SHARED_RETIRE_DELAY_FRAMES: u64 = 2;

#[derive(Clone, Copy, Debug)]
pub struct SharedMesh {
    pub opaque_count: u32,
    pub translucent_count: u32,
    pub vertex: PoolAlloc,
    pub index: PoolAlloc,
    pub index_count: u32,
    pub byte_size: u64,
}

/// 分页共享顶点/索引池：大缓冲按范围复用，替换旧网格先延迟退休再回收。
pub struct SharedMeshPool {
    #[cfg(test)]
    pub(super) fail_at_write: Option<u64>,
    vertices: RangePool,
    indices: RangePool,
    vertex_pages: Vec<wgpu::Buffer>,
    index_pages: Vec<wgpu::Buffer>,
    writes: u64,
    writes_bytes: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SharedMeshPoolStats {
    pub vertices: PoolStats,
    pub indices: PoolStats,
    pub writes: u64,
    pub writes_bytes: u64,
}

impl SharedMeshPool {
    pub fn new() -> Self {
        Self {
            #[cfg(test)]
            fail_at_write: None,
            vertices: RangePool::new(SHARED_VERTEX_PAGE_BYTES, SHARED_ALIGNMENT),
            indices: RangePool::new(SHARED_INDEX_PAGE_BYTES, SHARED_ALIGNMENT),
            vertex_pages: Vec::new(),
            index_pages: Vec::new(),
            writes: 0,
            writes_bytes: 0,
        }
    }

    fn ensure_pages(&mut self, device: &wgpu::Device) {
        while self.vertex_pages.len() < self.vertices.page_count() {
            let index = self.vertex_pages.len();
            self.vertex_pages
                .push(device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(&format!("shared-vertex-page-{index}")),
                size: SHARED_VERTEX_PAGE_BYTES,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }));
        }
        while self.index_pages.len() < self.indices.page_count() {
            let index = self.index_pages.len();
            self.index_pages
                .push(device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(&format!("shared-index-page-{index}")),
                size: SHARED_INDEX_PAGE_BYTES,
                usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }));
        }
    }

    fn reserve_mesh(
        &mut self,
        device: &wgpu::Device,
        vertex_bytes: u64,
        index_bytes: u64,
        index_count: u32,
        opaque_count: u32,
        translucent_count: u32,
    ) -> Option<SharedMesh> {
        #[cfg(test)]
        if self.fail_at_write == Some(self.writes) {
            self.fail_at_write = None;
            return None;
        }
        if vertex_bytes == 0 || index_bytes == 0 {
            let empty = PoolAlloc {
                    page: 0,
                    offset: 0,
                    len: 0,
                    generation: 0,
            };
            return Some(SharedMesh {
                vertex: empty,
                index: empty,
                index_count: 0,
                opaque_count: 0,
                translucent_count: 0,
                byte_size: 0,
            });
        }
        if vertex_bytes > SHARED_VERTEX_PAGE_BYTES || index_bytes > SHARED_INDEX_PAGE_BYTES {
            return None;
        }
        let vertex = self.vertices.alloc(vertex_bytes)?;
        let Some(index) = self.indices.alloc(index_bytes) else {
            self.vertices.free(vertex);
            return None;
        };
        self.ensure_pages(device);
        Some(SharedMesh {
            vertex,
            index,
            index_count,
            opaque_count,
            translucent_count,
            byte_size: vertex.len + index.len,
        })
    }

    pub fn allocate_mesh(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        vertices: &[Vertex],
        indices: &[u32],
        opaque_count: u32,
        translucent_count: u32,
    ) -> Option<SharedMesh> {
        let vertex_bytes = (vertices.len() * std::mem::size_of::<Vertex>()) as u64;
        let index_bytes = (indices.len() * std::mem::size_of::<u32>()) as u64;
        let mesh = self.reserve_mesh(
            device,
            vertex_bytes,
            index_bytes,
            indices.len() as u32,
            opaque_count,
            translucent_count,
        )?;
        if mesh.byte_size == 0 {
            return Some(mesh);
        }
        queue.write_buffer(
            &self.vertex_pages[mesh.vertex.page as usize],
            mesh.vertex.offset,
            bytemuck::cast_slice(vertices),
        );
        queue.write_buffer(
            &self.index_pages[mesh.index.page as usize],
            mesh.index.offset,
            bytemuck::cast_slice(indices),
        );
        self.writes += 1;
        self.writes_bytes += vertex_bytes + index_bytes;
        Some(mesh)
    }

    /// 实时上传走可复用暂存环：数据直接写入映射内存，再用独立传输命令缓冲拷贝到共享页。
    pub fn allocate_mesh_staged(
        &mut self,
        device: &wgpu::Device,
        belt: &mut wgpu::util::StagingBelt,
        encoder: &mut wgpu::CommandEncoder,
        vertices: &[Vertex],
        indices: &[u32],
        opaque_count: u32,
        translucent_count: u32,
    ) -> Option<SharedMesh> {
        let vertex_data = bytemuck::cast_slice(vertices);
        let index_data = bytemuck::cast_slice(indices);
        let mesh = self.reserve_mesh(
            device,
            vertex_data.len() as u64,
            index_data.len() as u64,
            indices.len() as u32,
            opaque_count,
            translucent_count,
        )?;
        if mesh.byte_size == 0 {
            return Some(mesh);
        }
        let vertex_size = wgpu::BufferSize::new(vertex_data.len() as u64)?;
        {
            let mut mapped = belt.write_buffer(
                encoder,
                &self.vertex_pages[mesh.vertex.page as usize],
                mesh.vertex.offset,
                vertex_size,
            );
            mapped.copy_from_slice(vertex_data);
        }
        let index_size = wgpu::BufferSize::new(index_data.len() as u64)?;
        {
            let mut mapped = belt.write_buffer(
                encoder,
                &self.index_pages[mesh.index.page as usize],
                mesh.index.offset,
                index_size,
            );
            mapped.copy_from_slice(index_data);
        }
        self.writes += 1;
        self.writes_bytes += vertex_data.len() as u64 + index_data.len() as u64;
        Some(mesh)
    }

    pub fn retire_mesh(&mut self, mesh: SharedMesh, frame: u64) {
        if mesh.byte_size == 0 {
            return;
        }
        self.vertices.release_after(mesh.vertex, frame);
        self.indices.release_after(mesh.index, frame);
    }

    pub fn reclaim(&mut self, frame: u64) {
        self.vertices.reclaim(frame, SHARED_RETIRE_DELAY_FRAMES);
        self.indices.reclaim(frame, SHARED_RETIRE_DELAY_FRAMES);
        self.vertices.trim_empty_tail();
        self.indices.trim_empty_tail();
        self.vertex_pages.truncate(self.vertices.page_count());
        self.index_pages.truncate(self.indices.page_count());
    }

    pub fn bind(&self, pass: &mut wgpu::RenderPass<'_>, mesh: &SharedMesh) {
        if mesh.index_count == 0 || mesh.byte_size == 0 {
            return;
        }
        let vertices = &self.vertex_pages[mesh.vertex.page as usize];
        let indices = &self.index_pages[mesh.index.page as usize];
        pass.set_vertex_buffer(
            0,
            vertices.slice(mesh.vertex.offset..mesh.vertex.offset + mesh.vertex.len),
        );
        pass.set_index_buffer(
            indices.slice(mesh.index.offset..mesh.index.offset + mesh.index.len),
            wgpu::IndexFormat::Uint32,
        );
    }

    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>, mesh: &SharedMesh, instance: u32) {
        if mesh.index_count == 0 || mesh.byte_size == 0 {
            return;
        }
        self.bind(pass, mesh);
        pass.draw_indexed(0..mesh.index_count, 0, instance..instance + 1);
    }

    pub fn draw_range(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        mesh: &SharedMesh,
        start: u32,
        count: u32,
        instance: u32,
    ) {
        if count == 0 || mesh.byte_size == 0 {
            return;
        }
        pass.draw_indexed(start..start + count, 0, instance..instance + 1);
    }

    /// 绑定整页顶点/索引缓冲；同一页上的网格用 `draw_range_on_pages` 按偏移提交。
    pub fn bind_pages(&self, pass: &mut wgpu::RenderPass<'_>, vertex_page: u32, index_page: u32) {
        pass.set_vertex_buffer(0, self.vertex_pages[vertex_page as usize].slice(..));
        pass.set_index_buffer(
            self.index_pages[index_page as usize].slice(..),
            wgpu::IndexFormat::Uint32,
        );
    }

    /// 在已绑定整页的缓冲上按网格的页内偏移提交，避免每个网格重新绑定。
    pub fn draw_range_on_pages(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        mesh: &SharedMesh,
        start: u32,
        count: u32,
        instance: u32,
    ) {
        if count == 0 || mesh.byte_size == 0 {
            return;
        }
        let index_start = (mesh.index.offset / std::mem::size_of::<u32>() as u64) as u32 + start;
        let base_vertex = (mesh.vertex.offset / std::mem::size_of::<Vertex>() as u64) as i32;
        pass.draw_indexed(
            index_start..index_start + count,
            base_vertex,
            instance..instance + 1,
        );
    }

    pub fn stats(&self) -> SharedMeshPoolStats {
        SharedMeshPoolStats {
            vertices: self.vertices.stats(),
            indices: self.indices.stats(),
            writes: self.writes,
            writes_bytes: self.writes_bytes,
        }
    }

    pub fn byte_size(&self) -> u64 {
        let stats = self.stats();
        stats.vertices.capacity_bytes + stats.indices.capacity_bytes
    }
}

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
