//! 渲染层：把 CPU 侧几何变成 GPU draw call。
//!
//! 一帧的固定套路（现在整个地形只用 **一次** draw call）：
//!
//! ```text
//! 1. 更新 uniform（view_proj）                queue.write_buffer
//! 2. surface.get_current_texture()
//! 3. render_pass: set_pipeline / set_bind_group / set_vertex_buffer(0,1) / draw_indexed(.., 0..N)
//! 4. queue.submit
//! 5. queue.present
//! ```
//!
//! 深度缓冲：`CompareFunction::Less` + 写入，每帧 `Clear(1.0)`，结束 `Discard`。

use crate::camera::Camera;
use crate::gpu::GpuContext;
use crate::gpu::buffer::{Instance, Vertex};
use crate::render::mesh::{GpuMesh, InstanceBuffer};
use crate::render::pipeline::DEPTH_FORMAT;
use crate::render::uniforms::Globals;

pub mod mesh;
pub mod pipeline;
pub mod uniforms;

pub struct Renderer {
    pipeline: wgpu::RenderPipeline,
    /// 一个立方体的几何模板（24 顶点 / 36 索引）
    block_mesh: GpuMesh,
    /// 世界里所有方块的位置/颜色
    instances: InstanceBuffer,
    globals_buffer: wgpu::Buffer,
    globals_bind_group: wgpu::BindGroup,
    depth_view: wgpu::TextureView,
}

impl Renderer {
    pub fn new(gpu: &GpuContext) -> Self {
        let basic = pipeline::create_basic_pipeline(gpu);

        // 几何模板：只有一份，无论世界多大
        let (vertices, indices) = cube_mesh();
        let block_mesh = GpuMesh::from_vertices_indices(&gpu.device, "block", &vertices, &indices);

        // 实例数据：随世界规模增长的部分
        let instances = build_instances();
        log::info!(
            "实例化：{} 个方块，几何仅 {} 顶点 / {} 索引，实例数据 {} 字节",
            instances.len(),
            vertices.len(),
            indices.len(),
            instances.len() * std::mem::size_of::<Instance>()
        );
        let instances = InstanceBuffer::new(&gpu.device, "block-instances", &instances);

        let globals_buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("globals-uniform-buffer"),
            size: Globals::SIZE,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let globals_bind_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("globals-bind-group"),
            layout: &basic.bind_group_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: globals_buffer.as_entire_binding(),
            }],
        });

        let (width, height) = gpu.size();
        let depth_view = create_depth_view(&gpu.device, width, height);

        Self {
            pipeline: basic.pipeline,
            block_mesh,
            instances,
            globals_buffer,
            globals_bind_group,
            depth_view,
        }
    }

    pub fn resize(&mut self, gpu: &GpuContext) {
        let (width, height) = gpu.size();
        self.depth_view = create_depth_view(&gpu.device, width, height);
    }

    pub fn render(&mut self, gpu: &mut GpuContext, camera: &Camera) {
        // ---- 1. uniform ----
        let globals = Globals {
            view_proj: camera.view_proj(gpu.aspect_ratio()).to_cols_array_2d(),
            camera_pos: camera.position.extend(1.0).to_array(),
        };
        gpu.queue
            .write_buffer(&self.globals_buffer, 0, bytemuck::bytes_of(&globals));

        // ---- 2. 取帧 ----
        let frame = match gpu.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(frame)
            | wgpu::CurrentSurfaceTexture::Suboptimal(frame) => frame,
            wgpu::CurrentSurfaceTexture::Outdated => {
                gpu.reconfigure();
                return;
            }
            wgpu::CurrentSurfaceTexture::Lost => {
                log::warn!("surface lost");
                gpu.reconfigure();
                return;
            }
            wgpu::CurrentSurfaceTexture::Timeout | wgpu::CurrentSurfaceTexture::Occluded => return,
            wgpu::CurrentSurfaceTexture::Validation => {
                log::error!("surface validation error");
                return;
            }
        };

        let view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());

        // ---- 3. 录制 ----
        let mut encoder =
            gpu.device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("frame-encoder"),
                });

        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("main-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(gpu.clear_color),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.depth_view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Discard,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });

            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &self.globals_bind_group, &[]);
            // ⭐ 一次 draw call 画出全部方块
            self.block_mesh
                .draw_instanced(&mut pass, &self.instances.buffer, self.instances.count);
        }

        // ---- 4/5. 提交 + 呈现 ----
        gpu.queue.submit(std::iter::once(encoder.finish()));
        gpu.queue.present(frame);
    }
}

fn create_depth_view(device: &wgpu::Device, width: u32, height: u32) -> wgpu::TextureView {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("depth-texture"),
        size: wgpu::Extent3d {
            width: width.max(1),
            height: height.max(1),
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: DEPTH_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    texture.create_view(&wgpu::TextureViewDescriptor::default())
}

/// 立方体模板：24 个顶点 + 36 个索引，中心在原点、边长 1。
///
/// 每个面的四个角**从外面看是逆时针**（已验证：`(b-a) × (c-a)` 恰好等于该面法线）。
/// 方块在世界里的位置由实例数据决定，所以这里不需要 center 参数。
fn cube_mesh() -> (Vec<Vertex>, Vec<u32>) {
    type Face = ([f32; 3], [[f32; 3]; 4], [f32; 3]);

    // 顶点色统一为白色，真正的「材质色」来自实例颜色（两者相乘）
    const WHITE: [f32; 3] = [1.0, 1.0, 1.0];

    const FACES: [Face; 6] = [
        // +X
        (
            [1.0, 0.0, 0.0],
            [
                [0.5, -0.5, 0.5],
                [0.5, -0.5, -0.5],
                [0.5, 0.5, -0.5],
                [0.5, 0.5, 0.5],
            ],
            WHITE,
        ),
        // -X
        (
            [-1.0, 0.0, 0.0],
            [
                [-0.5, -0.5, -0.5],
                [-0.5, -0.5, 0.5],
                [-0.5, 0.5, 0.5],
                [-0.5, 0.5, -0.5],
            ],
            WHITE,
        ),
        // +Y
        (
            [0.0, 1.0, 0.0],
            [
                [-0.5, 0.5, 0.5],
                [0.5, 0.5, 0.5],
                [0.5, 0.5, -0.5],
                [-0.5, 0.5, -0.5],
            ],
            WHITE,
        ),
        // -Y
        (
            [0.0, -1.0, 0.0],
            [
                [-0.5, -0.5, -0.5],
                [0.5, -0.5, -0.5],
                [0.5, -0.5, 0.5],
                [-0.5, -0.5, 0.5],
            ],
            WHITE,
        ),
        // +Z
        (
            [0.0, 0.0, 1.0],
            [
                [-0.5, -0.5, 0.5],
                [0.5, -0.5, 0.5],
                [0.5, 0.5, 0.5],
                [-0.5, 0.5, 0.5],
            ],
            WHITE,
        ),
        // -Z
        (
            [0.0, 0.0, -1.0],
            [
                [0.5, -0.5, -0.5],
                [-0.5, -0.5, -0.5],
                [-0.5, 0.5, -0.5],
                [0.5, 0.5, -0.5],
            ],
            WHITE,
        ),
    ];

    let mut vertices = Vec::with_capacity(24);
    let mut indices = Vec::with_capacity(36);

    for (face_index, (normal, corners, color)) in FACES.iter().enumerate() {
        let base = (face_index * 4) as u32;
        for corner in corners {
            vertices.push(Vertex {
                position: *corner,
                normal: *normal,
                color: *color,
            });
        }
        indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    }

    (vertices, indices)
}

/// 第 6 步的「世界」：32×32 根方块柱，高度由伪噪声决定。
///
/// 注意这里生成的是**实例数据**（每方块 32 字节），
/// 而不是把 2500 个立方体的顶点全部展开（那会是 2500 × 24 = 6 万个顶点）。
///
/// 第 8 步会把 `column_height` 换成真正的噪声函数，并把这些数据挪进 `world` 模块。
fn build_instances() -> Vec<Instance> {
    const HALF_SIZE: i32 = 16;

    let mut instances = Vec::new();

    for z in -HALF_SIZE..HALF_SIZE {
        for x in -HALF_SIZE..HALF_SIZE {
            let height = column_height(x, z);
            for y in 0..=height {
                let color = if y == height {
                    [1.0, 1.0, 1.0, 1.0] // 顶层：草
                } else if y >= height - 1 {
                    [0.75, 0.62, 0.45, 1.0] // 泥土
                } else {
                    [0.58, 0.58, 0.62, 1.0] // 石头
                };

                // 方块中心坐标 = 格子左下角 + 0.5
                instances.push(Instance {
                    offset_scale: [x as f32 + 0.5, y as f32 + 0.5, z as f32 + 0.5, 1.0],
                    color,
                });
            }
        }
    }

    instances
}

/// 简易确定性「地形高度」：几个正弦叠加，代替真正的 Perlin 噪声（第 8 步再换）。
fn column_height(x: i32, z: i32) -> i32 {
    let (fx, fz) = (x as f32, z as f32);
    let h = (fx * 0.28).sin() + (fz * 0.23).cos() + ((fx + fz) * 0.12).sin();
    (2.0 + h * 1.6).round().clamp(0.0, 5.0) as i32
}
