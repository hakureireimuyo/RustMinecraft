//! 渲染层：把 CPU 侧几何变成 GPU draw call。
//!
//! 现在每个区块一个 `GpuMesh`，一帧里循环 draw：
//!
//! ```text
//! set_pipeline（一次）
//! for chunk in chunks { set_vertex_buffer / set_index_buffer / draw_indexed }
//! ```

use crate::camera::Camera;
use crate::gpu::GpuContext;
use crate::render::mesh::GpuMesh;
use crate::render::pipeline::DEPTH_FORMAT;
use crate::render::uniforms::Globals;
use crate::texture::BlockTextures;
use crate::world::World;
use crate::world::coords::ChunkPos;
use crate::world::mesher;

pub mod mesh;
pub mod pipeline;
pub mod uniforms;

pub struct Renderer {
    pipeline: wgpu::RenderPipeline,
    /// 每个已加载区块的 GPU 网格
    chunk_meshes: Vec<(ChunkPos, GpuMesh)>,
    globals_buffer: wgpu::Buffer,
    globals_bind_group: wgpu::BindGroup,
    atlas_bind_group: wgpu::BindGroup,
    depth_view: wgpu::TextureView,
}

impl Renderer {
    pub fn new(gpu: &GpuContext, world: &World, tiles: Vec<image::RgbaImage>) -> Self {
        let chunk_pipeline = pipeline::create_chunk_pipeline(gpu);

        // GPU 侧纹理数组（+ 自动 mipmap）
        let textures = BlockTextures::load(&gpu.device, &gpu.queue, tiles);

        // ---- 把每个区块烘焙成 mesh 并上传 ----
        let started = std::time::Instant::now();
        let mut chunk_meshes = Vec::new();
        let mut total_vertices = 0usize;
        let mut total_triangles = 0usize;
        let mut ao_min = 1.0f32;
        let mut ao_sum = 0.0f64;

        for (pos, _chunk) in world.chunks() {
            let data = mesher::build_mesh(world, *pos);
            if data.is_empty() {
                continue;
            }

            for v in &data.vertices {
                ao_min = ao_min.min(v.ao);
                ao_sum += v.ao as f64;
            }

            total_vertices += data.vertices.len();
            total_triangles += data.triangle_count();

            let label = format!("chunk-{}-{}", pos.x, pos.z);
            let mesh =
                GpuMesh::from_vertices_indices(&gpu.device, &label, &data.vertices, &data.indices);
            chunk_meshes.push((*pos, mesh));
        }

        log::info!(
            "区块网格：{} 个区块 / {} 顶点 / {} 三角形（面剔除后，耗时 {:?}）",
            chunk_meshes.len(),
            total_vertices,
            total_triangles,
            started.elapsed()
        );

        log::info!(
            "AO 统计：min={:.2} avg={:.3}",
            ao_min,
            ao_sum / total_vertices.max(1) as f64
        );

        // 对照组：如果不做面剔除，每个非空气方块都要出 6 个面 = 12 个三角形
        let mut naive_triangles = 0usize;
        for (_, chunk) in world.chunks() {
            for y in 0..chunk.max_y() {
                for z in 0..crate::world::coords::CHUNK_SIZE_Z {
                    for x in 0..crate::world::coords::CHUNK_SIZE_X {
                        if !crate::world::block::is_air(chunk.get(x, y, z)) {
                            naive_triangles += 12;
                        }
                    }
                }
            }
        }
        log::info!(
            "面剔除效果：不剔除 {} 三角形 → 剔除后 {} 三角形，减少 {:.1}%",
            naive_triangles,
            total_triangles,
            (1.0 - total_triangles as f64 / naive_triangles.max(1) as f64) * 100.0
        );

        // ---- 全局 uniform ----
        let globals_buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("globals-uniform-buffer"),
            size: Globals::SIZE,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let globals_bind_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("globals-bind-group"),
            layout: &chunk_pipeline.globals_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: globals_buffer.as_entire_binding(),
            }],
        });

        // group 1：把纹理数组和采样器绑给 shader
        let atlas_bind_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("block-textures-bind-group"),
            layout: &chunk_pipeline.atlas_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(textures.view()),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(textures.sampler()),
                },
            ],
        });

        let (width, height) = gpu.size();
        let depth_view = create_depth_view(&gpu.device, width, height);

        Self {
            pipeline: chunk_pipeline.pipeline,
            chunk_meshes,
            globals_buffer,
            globals_bind_group,
            atlas_bind_group,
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
            pass.set_bind_group(1, &self.atlas_bind_group, &[]);

            for (_pos, mesh) in &self.chunk_meshes {
                mesh.draw(&mut pass);
            }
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
