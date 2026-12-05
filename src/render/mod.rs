//! 渲染层：把 CPU 侧几何变成 GPU draw call。
//!
//! 一帧的固定套路：
//!
//! ```text
//! 1. 更新 uniform（相机矩阵、模型矩阵）         queue.write_buffer
//! 2. surface.get_current_texture()             拿到这一帧的 image
//! 3. encoder ─ render_pass(begin/end)          录制命令：set_pipeline / set_bind_group / draw_indexed
//! 4. queue.submit([encoder.finish()])          提交
//! 5. queue.present(frame)                      呈现
//! ```
//!
//! 深度缓冲怎么工作：
//! - 每个 fragment 会拿自己的深度（NDC 的 z）和深度缓冲里同位置的值比较
//! - `CompareFunction::Less` + `depth_write_enabled: true`：更近才通过，通过后把新深度写进去
//! - 每帧开头 `LoadOp::Clear(1.0)` 把深度重置成「最远」（1.0 在 wgpu 的 [0,1] 深度范围里最远）
//! - 结束后 `StoreOp::Discard`：深度只在本帧有用，不必写回显存（省带宽）

use glam::Mat4;

use crate::camera::Camera;
use crate::gpu::GpuContext;
use crate::gpu::buffer::Vertex;
use crate::render::mesh::GpuMesh;
use crate::render::pipeline::DEPTH_FORMAT;
use crate::render::uniforms::Globals;

pub mod mesh;
pub mod pipeline;
pub mod uniforms;

pub struct Renderer {
    pipeline: wgpu::RenderPipeline,
    mesh: GpuMesh,
    globals_buffer: wgpu::Buffer,
    globals_bind_group: wgpu::BindGroup,
    depth_view: wgpu::TextureView,
}

impl Renderer {
    pub fn new(gpu: &GpuContext) -> Self {
        let basic = pipeline::create_basic_pipeline(gpu);

        let (vertices, indices) = build_world_mesh();
        let mesh = GpuMesh::from_vertices_indices(&gpu.device, "world", &vertices, &indices);

        // UNIFORM：shader 里可读；COPY_DST：允许 queue.write_buffer 更新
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
            mesh,
            globals_buffer,
            globals_bind_group,
            depth_view,
        }
    }

    /// 窗口尺寸变化时，深度纹理必须跟着重建（尺寸必须和颜色附件的像素尺寸一致）。
    pub fn resize(&mut self, gpu: &GpuContext) {
        let (width, height) = gpu.size();
        self.depth_view = create_depth_view(&gpu.device, width, height);
    }

    pub fn render(&mut self, gpu: &mut GpuContext, camera: &Camera) {
        // ---- 1. 更新 uniform ----
        // 模型矩阵：地面和参照立方体都已经烘焙在世界坐标里，所以这里是单位矩阵。
        // 第 6 步做实例化时，模型矩阵会变成 per-instance 顶点属性，
        // 一个 draw call 就能画上万个方块，而不是每个物体改一次 uniform。
        let model = Mat4::IDENTITY;
        let view_proj = camera.view_proj(gpu.aspect_ratio());

        let globals = Globals {
            // to_cols_array_2d：列主序的 [[f32;4];4]，正好对应 WGSL 的 mat4x4
            view_proj: view_proj.to_cols_array_2d(),
            model: model.to_cols_array_2d(),
            camera_pos: camera.position.extend(1.0).to_array(),
        };
        gpu.queue
            .write_buffer(&self.globals_buffer, 0, bytemuck::bytes_of(&globals));

        // ---- 2. 取帧 ----
        let frame = match gpu.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(frame)
            | wgpu::CurrentSurfaceTexture::Suboptimal(frame) => frame,
            wgpu::CurrentSurfaceTexture::Outdated => {
                log::debug!("surface outdated, reconfiguring");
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
                        // 1.0 = 最远，等价于「清空深度」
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
            self.mesh.draw(&mut pass);
        }

        // ---- 4/5. 提交 + 呈现 ----
        gpu.queue.submit(std::iter::once(encoder.finish()));
        gpu.queue.present(frame);
    }
}

/// 深度纹理：一张只有深度、没有颜色的纹理，尺寸必须和 surface 一致。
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
        // 深度缓冲只作为渲染附件用，不需要被采样
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    texture.create_view(&wgpu::TextureViewDescriptor::default())
}

/// 生成一个立方体：24 个顶点 + 36 个索引。
///
/// 关键教学点：**每个面的四个角，从外面看必须是逆时针（CCW）**。
/// 我按「法线 + 四个角 + 颜色」逐面写出，顺序已经验证过：
/// 取前三个角做叉积 `(b-a) × (c-a)`，其结果恰好等于该面的法线方向。
///
/// 这个写法直接对应 MC 的区块网格生成：遍历 6 个面 → 判断邻居是否透明 →
/// 输出 4 个顶点 + 6 个索引。第 8 步的 `world/mesher.rs` 就是这个模式的放大版。
fn cube_mesh(center: [f32; 3]) -> (Vec<Vertex>, Vec<u32>) {
    type Face = ([f32; 3], [[f32; 3]; 4], [f32; 3]);

    const FACES: [Face; 6] = [
        // +X 右面（亮红）
        (
            [1.0, 0.0, 0.0],
            [
                [0.5, -0.5, 0.5],
                [0.5, -0.5, -0.5],
                [0.5, 0.5, -0.5],
                [0.5, 0.5, 0.5],
            ],
            [0.85, 0.35, 0.30],
        ),
        // -X 左面（暗红）
        (
            [-1.0, 0.0, 0.0],
            [
                [-0.5, -0.5, -0.5],
                [-0.5, -0.5, 0.5],
                [-0.5, 0.5, 0.5],
                [-0.5, 0.5, -0.5],
            ],
            [0.60, 0.25, 0.22],
        ),
        // +Y 顶面（绿）
        (
            [0.0, 1.0, 0.0],
            [
                [-0.5, 0.5, 0.5],
                [0.5, 0.5, 0.5],
                [0.5, 0.5, -0.5],
                [-0.5, 0.5, -0.5],
            ],
            [0.35, 0.80, 0.40],
        ),
        // -Y 底面（暗绿）
        (
            [0.0, -1.0, 0.0],
            [
                [-0.5, -0.5, -0.5],
                [0.5, -0.5, -0.5],
                [0.5, -0.5, 0.5],
                [-0.5, -0.5, 0.5],
            ],
            [0.25, 0.55, 0.30],
        ),
        // +Z 前面（蓝）
        (
            [0.0, 0.0, 1.0],
            [
                [-0.5, -0.5, 0.5],
                [0.5, -0.5, 0.5],
                [0.5, 0.5, 0.5],
                [-0.5, 0.5, 0.5],
            ],
            [0.35, 0.50, 0.85],
        ),
        // -Z 后面（暗蓝）
        (
            [0.0, 0.0, -1.0],
            [
                [0.5, -0.5, -0.5],
                [-0.5, -0.5, -0.5],
                [-0.5, 0.5, -0.5],
                [0.5, 0.5, -0.5],
            ],
            [0.25, 0.38, 0.62],
        ),
    ];

    let mut vertices = Vec::with_capacity(24);
    let mut indices = Vec::with_capacity(36);

    for (face_index, (normal, corners, color)) in FACES.iter().enumerate() {
        let base = (face_index * 4) as u32;
        for corner in corners {
            vertices.push(Vertex {
                position: [
                    corner[0] + center[0],
                    corner[1] + center[1],
                    corner[2] + center[2],
                ],
                normal: *normal,
                color: *color,
            });
        }
        // 四边形的两个三角形：(0,1,2) 和 (0,2,3)，都是 CCW
        indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    }

    (vertices, indices)
}

/// 地面：16×16 个 1×1 格子拼成的棋盘。
///
/// 为什么要有它：在纯色天空里飞，你**看不出自己在动**（缺少视差参照物）。
/// 另外它还演示了「把大量小块几何烘焙进一个 mesh、只发一次 draw call」的思路，
/// 这正是后面区块网格（chunk mesh）要做的事。
fn ground_mesh() -> (Vec<Vertex>, Vec<u32>) {
    const GROUND_SIZE: i32 = 16;
    const HALF: i32 = GROUND_SIZE / 2;

    let mut vertices = Vec::with_capacity((GROUND_SIZE * GROUND_SIZE * 4) as usize);
    let mut indices = Vec::with_capacity((GROUND_SIZE * GROUND_SIZE * 6) as usize);

    for gz in -HALF..HALF {
        for gx in -HALF..HALF {
            let base = vertices.len() as u32;
            let (x0, x1) = (gx as f32, gx as f32 + 1.0);
            let (z0, z1) = (gz as f32, gz as f32 + 1.0);

            // 棋盘格：两种草色交替，飞行时能清楚感知位移
            let color = if (gx + gz) & 1 == 0 {
                [0.30, 0.52, 0.24]
            } else {
                [0.26, 0.46, 0.21]
            };

            // 从 +Y（上方）往下看，这四个角是逆时针
            let corners = [[x0, 0.0, z1], [x1, 0.0, z1], [x1, 0.0, z0], [x0, 0.0, z0]];
            for c in corners {
                vertices.push(Vertex {
                    position: c,
                    normal: [0.0, 1.0, 0.0],
                    color,
                });
            }
            indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
        }
    }

    (vertices, indices)
}

/// 把地面和参照立方体合并成一个 mesh：**一次 draw call 画全部**。
fn build_world_mesh() -> (Vec<Vertex>, Vec<u32>) {
    let (mut vertices, mut indices) = ground_mesh();

    // 立方体坐在原点地面上（半边长 0.5 → 中心抬到 y = 0.5）
    let (cube_vertices, cube_indices) = cube_mesh([0.0, 0.5, 0.0]);

    let offset = vertices.len() as u32;
    vertices.extend(cube_vertices);
    indices.extend(cube_indices.iter().map(|i| i + offset));

    (vertices, indices)
}
