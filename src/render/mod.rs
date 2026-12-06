//! 渲染层：区块网格的增量上传、视锥剔除、每帧绘制。
//!
//! # 一帧的结构
//!
//! ```text
//! update()  ── 卸载远处区块 → 有预算地补缺失的网格
//! render()  ── 更新 uniform → 视锥剔除 → draw
//! ```
//!
//! # 为什么要「预算」
//!
//! 生成一个区块网格在 debug 下要几毫秒。如果一帧里补 200 个，就会卡住好几秒。
//! 所以每帧只补固定数量（`MESH_BUDGET`），世界会在前一两秒内「慢慢长出来」，
//! 但画面始终流畅。这也是真实游戏里「区块加载排队」的基本思路。
//!
//! # 卸载半径为什么比可见半径大
//!
//! 玩家在区块边界来回走时，如果加载/卸载用同一个半径，会反复卸载再生成。
//! 卸载半径多留一圈可以避免这种抖动（类似 CPU 缓存的工作方式）。

use std::collections::HashMap;

use glam::Vec3;

use crate::camera::Camera;
use crate::gpu::GpuContext;
use crate::render::frustum::Frustum;
use crate::render::mesh::GpuMesh;
use crate::render::pipeline::DEPTH_FORMAT;
use crate::render::uniforms::Globals;
use crate::texture::BlockTextures;
use crate::world::World;
use crate::world::coords::ChunkPos;
use crate::world::mesher;

pub mod frustum;
pub mod hud;
pub mod mesh;
pub mod modes;
pub mod pipeline;
pub mod uniforms;

use crate::render::hud::Hud;
use crate::render::modes::RenderMode;
use crate::render::pipeline::ChunkPipelines;

/// 每帧统计，给 F3 面板用
#[derive(Default, Clone, Copy)]
pub struct RenderStats {
    /// 通过视锥剔除、实际绘制的区块数
    pub drawn: usize,
    /// 被视锥剔除掉的区块数
    pub culled: usize,
    /// 提交的三角形数
    pub triangles: usize,
}

/// 每帧最多烘焙多少个区块网格
const MESH_BUDGET: usize = 6;

/// 一个区块的 GPU 资源 + 用于视锥剔除的包围盒
struct ChunkMesh {
    mesh: GpuMesh,
    min: Vec3,
    max: Vec3,
}

pub struct Renderer {
    pipelines: ChunkPipelines,
    /// 当前调试模式
    mode: RenderMode,
    /// `None` 表示这个区块已经处理过，但没有任何可见面（例如全空气）
    chunk_meshes: HashMap<ChunkPos, Option<ChunkMesh>>,
    globals_buffer: wgpu::Buffer,
    globals_bind_group: wgpu::BindGroup,
    atlas_bind_group: wgpu::BindGroup,
    depth_view: wgpu::TextureView,
    hud: Hud,
    /// 上一帧的统计（F3 面板下一帧才显示，差一帧看不出来）
    pub stats: RenderStats,
}

impl Renderer {
    pub fn new(gpu: &GpuContext, tiles: Vec<image::RgbaImage>) -> Self {
        let pipelines = pipeline::create_chunk_pipelines(gpu);

        let textures = BlockTextures::load(&gpu.device, &gpu.queue, tiles);

        let globals_buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("globals-uniform-buffer"),
            size: Globals::SIZE,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let globals_bind_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("globals-bind-group"),
            layout: &pipelines.globals_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: globals_buffer.as_entire_binding(),
            }],
        });

        let atlas_bind_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("block-textures-bind-group"),
            layout: &pipelines.atlas_layout,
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

        let hud = Hud::new(&gpu.device, &gpu.queue, gpu.config.format);

        Self {
            pipelines,
            mode: RenderMode::Textured,
            chunk_meshes: HashMap::new(),
            globals_buffer,
            globals_bind_group,
            atlas_bind_group,
            depth_view,
            hud,
            stats: RenderStats::default(),
        }
    }

    pub fn resize(&mut self, gpu: &GpuContext) {
        let (width, height) = gpu.size();
        self.depth_view = create_depth_view(&gpu.device, width, height);
    }

    /// 切换到下一个调试模式，返回新模式
    pub fn cycle_mode(&mut self) -> RenderMode {
        self.mode = self.mode.next();
        self.mode
    }

    /// 切换到上一个调试模式
    pub fn prev_mode(&mut self) -> RenderMode {
        self.mode = self.mode.prev();
        self.mode
    }

    pub fn mode(&self) -> RenderMode {
        self.mode
    }

    pub fn set_mode(&mut self, mode: RenderMode) {
        self.mode = mode;
    }

    /// 每帧调用：同步区块网格（卸载远处的、补缺失的）。
    pub fn update(
        &mut self,
        gpu: &GpuContext,
        world: &World,
        camera_chunk: ChunkPos,
        view_radius: i32,
    ) {
        // ---- 1. 卸载远处区块 ----
        let keep = view_radius + 2;
        self.chunk_meshes.retain(|pos, _| {
            (pos.x - camera_chunk.x).abs() <= keep && (pos.z - camera_chunk.z).abs() <= keep
        });

        // ---- 2. 找出需要烘焙的区块 ----
        let mut pending: Vec<ChunkPos> = world
            .chunks()
            .map(|(pos, _)| *pos)
            .filter(|pos| {
                // 只在可见半径内
                (pos.x - camera_chunk.x).abs() <= view_radius
                    && (pos.z - camera_chunk.z).abs() <= view_radius
            })
            // 还没处理过
            .filter(|pos| !self.chunk_meshes.contains_key(pos))
            // 邻居齐全（否则遮挡判断与 AO 会算错）
            .filter(|pos| world.has_neighbors(*pos))
            .collect();

        if pending.is_empty() {
            return;
        }

        // 近的优先，玩家周围的区块先出现
        pending.sort_by_key(|pos| {
            let dx = pos.x - camera_chunk.x;
            let dz = pos.z - camera_chunk.z;
            dx * dx + dz * dz
        });

        // ---- 3. 按预算烘焙（每个区块一次 mesher + 一次 buffer 上传）----
        for pos in pending.into_iter().take(MESH_BUDGET) {
            let data = mesher::build_mesh(world, pos);
            if data.is_empty() {
                // 记下来，避免下一帧重复尝试
                self.chunk_meshes.insert(pos, None);
                continue;
            }

            let label = format!("chunk-{}-{}", pos.x, pos.z);
            let mesh = GpuMesh::from_vertices_indices(
                &gpu.device,
                &label,
                &data.vertices,
                &data.indices,
            );

            let (origin_x, origin_z) = pos.origin();
            let top = world
                .chunk(pos)
                .map(|c| c.max_y() as f32 + 1.0)
                .unwrap_or(1.0);

            self.chunk_meshes.insert(
                pos,
                Some(ChunkMesh {
                    mesh,
                    min: Vec3::new(origin_x as f32, 0.0, origin_z as f32),
                    max: Vec3::new(origin_x as f32 + 16.0, top, origin_z as f32 + 16.0),
                }),
            );
        }

        log::debug!(
            "区块网格：已加载 {}（已烘焙 {}）",
            world.loaded_count(),
            self.chunk_meshes.len()
        );
    }

    pub fn render(&mut self, gpu: &mut GpuContext, camera: &Camera, overlay: Option<&str>) {
        // ---- 1. uniform ----
        let view_proj = camera.view_proj(gpu.aspect_ratio());
        let globals = Globals {
            view_proj: view_proj.to_cols_array_2d(),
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

        // ---- 3. 视锥剔除 ----
        let frustum = Frustum::from_view_proj(view_proj);

        let mut encoder =
            gpu.device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("frame-encoder"),
                });

        let mut drawn = 0usize;
        let mut culled = 0usize;
        let mut triangles = 0usize;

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

            pass.set_pipeline(self.pipelines.get(self.mode));
            pass.set_bind_group(0, &self.globals_bind_group, &[]);
            pass.set_bind_group(1, &self.atlas_bind_group, &[]);

            for chunk in self.chunk_meshes.values().flatten() {
                if frustum.intersects_aabb(chunk.min, chunk.max) {
                    chunk.mesh.draw(&mut pass);
                    drawn += 1;
                    triangles += chunk.mesh.index_count as usize / 3;
                } else {
                    culled += 1;
                }
            }
        }

        self.stats = RenderStats {
            drawn,
            culled,
            triangles,
        };

        // ---- 4. HUD（不清屏，直接叠在 3D 画面上）----
        if let Some(text) = overlay {
            let (w, h) = gpu.size();
            let lines: Vec<&str> = text.lines().collect();

            let scale = 2.0f32;
            let line_h = 8.0 * scale + 2.0;
            let pad = 6.0f32;
            let max_chars = lines.iter().map(|l| l.chars().count()).max().unwrap_or(0);
            let box_w = max_chars as f32 * 8.0 * scale + pad * 2.0;
            let box_h = lines.len() as f32 * line_h + pad * 2.0;

            self.hud.begin((w as f32, h as f32));
            // 半透明背景板，保证文字在任何背景下都能看清
            self.hud.rect(8.0, 8.0, box_w, box_h, [0.0, 0.0, 0.0, 0.55]);
            for (i, line) in lines.iter().enumerate() {
                self.hud.text(
                    8.0 + pad,
                    8.0 + pad + i as f32 * line_h,
                    scale,
                    [1.0, 1.0, 1.0, 1.0],
                    line,
                );
            }
            self.hud.finish(&gpu.queue);

            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("hud-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        // Load：保留刚才 3D 绘制的画面
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            self.hud.draw(&mut pass);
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
