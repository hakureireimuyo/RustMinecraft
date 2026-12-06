//! 渲染层：**渲染聚簇（cluster）** + 视锥剔除 + 调试模式。
//!
//! # 为什么要聚簇
//!
//! 16×16 的区块适合「数据与重建」，但不适合「绘制」：
//! 视距 32 时有 1000+ 个区块，每次 `set_vertex_buffer + draw_indexed` 约 3~4 µs，
//! 光提交就把一帧吃光了。
//!
//! 所以把 **4×4 = 16 个区块** 的顶点合并进同一对 buffer，一次 draw 画完：
//!
//! ```text
//! 区块（16×16，数据/重建单位）  →  聚簇（64×64，绘制单位）
//! 1089 个区块                     →  81 个聚簇
//! ```
//!
//! 代价：剔除粒度变粗（按 64×64 而不是 16×16 判可见性），
//! 以及改动一个方块要重建整个聚簇。目前只做流式加载，这个代价可以接受。
//!
//! # 一帧的结构
//!
//! ```text
//! update()  ── 卸载远处聚簇 → 按预算合并 16 个区块的网格并上传
//! render()  ── uniform → 视锥剔除（按聚簇 AABB）→ draw
//! ```

use std::collections::HashMap;

use glam::Vec3;

use crate::camera::Camera;
use crate::gpu::GpuContext;
use crate::gpu::buffer::Vertex;
use crate::render::frustum::Frustum;
use crate::render::hud::Hud;
use crate::render::mesh::GpuMesh;
use crate::render::modes::RenderMode;
use crate::render::pipeline::{ChunkPipelines, DEPTH_FORMAT};
use crate::render::uniforms::Globals;
use crate::texture::BlockTextures;
use crate::world::World;
use crate::world::coords::{CHUNK_SIZE_X, CHUNK_SIZE_Z, ChunkPos};
use crate::world::mesher;

pub mod frustum;
pub mod hud;
pub mod mesh;
pub mod modes;
pub mod pipeline;
pub mod uniforms;

/// 一个聚簇包含 4×4 个区块（= 64×64 方块）
const CLUSTER_CHUNKS: i32 = 4;
/// 每帧最多烘焙多少个**区块**的网格。
/// 一个聚簇由 16 个区块组成，分帧完成后再一次性上传，
/// 避免「一帧啃 16 个区块」造成的卡顿。
const MESH_BUDGET_CHUNKS: usize = 4;

/// 每帧统计，给 F3 面板用
#[derive(Default, Clone, Copy)]
pub struct RenderStats {
    /// 已烘焙的聚簇总数
    pub clusters: usize,
    /// 通过视锥剔除、实际绘制的聚簇数（= draw call 数）
    pub drawn: usize,
    /// 被剔除的聚簇数
    pub culled: usize,
    /// 提交的三角形数
    pub triangles: usize,
}

/// 聚簇坐标：一个聚簇覆盖 CLUSTER_CHUNKS × CLUSTER_CHUNKS 个区块
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
struct ClusterPos {
    x: i32,
    z: i32,
}

impl ClusterPos {
    fn from_chunk(pos: ChunkPos) -> Self {
        Self {
            x: pos.x.div_euclid(CLUSTER_CHUNKS),
            z: pos.z.div_euclid(CLUSTER_CHUNKS),
        }
    }

    /// 左上角区块坐标
    fn first_chunk(self) -> (i32, i32) {
        (self.x * CLUSTER_CHUNKS, self.z * CLUSTER_CHUNKS)
    }
}

struct ClusterMesh {
    mesh: GpuMesh,
    min: Vec3,
    max: Vec3,
}

/// 正在拼装中的聚簇（CPU 侧暂存）
struct PartialCluster {
    vertices: Vec<Vertex>,
    indices: Vec<u32>,
    min: Vec3,
    max: Vec3,
    /// 16 个成员区块里哪些已经烘焙过
    meshed: [bool; (CLUSTER_CHUNKS * CLUSTER_CHUNKS) as usize],
    /// 还剩多少个区块没处理
    left: usize,
}

impl PartialCluster {
    fn new() -> Self {
        Self {
            vertices: Vec::new(),
            indices: Vec::new(),
            min: Vec3::splat(f32::MAX),
            max: Vec3::splat(f32::MIN),
            meshed: [false; (CLUSTER_CHUNKS * CLUSTER_CHUNKS) as usize],
            left: (CLUSTER_CHUNKS * CLUSTER_CHUNKS) as usize,
        }
    }
}

pub struct Renderer {
    pipelines: ChunkPipelines,
    mode: RenderMode,
    /// `None` = 该聚簇已处理但没有任何可见面
    clusters: HashMap<ClusterPos, Option<ClusterMesh>>,
    /// 正在拼装的聚簇（跨帧累积）
    partial: HashMap<ClusterPos, PartialCluster>,
    globals_buffer: wgpu::Buffer,
    globals_bind_group: wgpu::BindGroup,
    atlas_bind_group: wgpu::BindGroup,
    depth_view: wgpu::TextureView,
    hud: Hud,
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
            clusters: HashMap::new(),
            partial: HashMap::new(),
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

    /// 切换到下一个调试模式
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

    /// 每帧调用：卸载远处聚簇，并按预算推进「跨帧拼装」。
    pub fn update(
        &mut self,
        gpu: &GpuContext,
        world: &World,
        camera_chunk: ChunkPos,
        view_radius: i32,
    ) {
        let center = ClusterPos::from_chunk(camera_chunk);

        // ---- 1. 卸载远处聚簇（含未拼装完的）----
        let keep = view_radius / CLUSTER_CHUNKS + 2;
        let in_range = |cp: &ClusterPos| {
            (cp.x - center.x).abs() <= keep && (cp.z - center.z).abs() <= keep
        };
        self.clusters.retain(|cp, _| in_range(cp));
        self.partial.retain(|cp, _| in_range(cp));

        // ---- 2. 分帧烘焙：每帧推进 MESH_BUDGET_CHUNKS 个区块 ----
        let radius = (view_radius / CLUSTER_CHUNKS).max(1);
        let mut budget = MESH_BUDGET_CHUNKS;
        // 本帧无法推进的聚簇（依赖还没加载好），避免死循环
        let mut blocked: Vec<ClusterPos> = Vec::new();

        while budget > 0 {
            let Some(cp) = self.nearest_unfinished(center, radius, &blocked) else {
                break;
            };

            if !self.partial.contains_key(&cp) {
                self.partial.insert(cp, PartialCluster::new());
            }

            // 这个聚簇里下一个待处理的区块
            let idx = {
                let p = &self.partial[&cp];
                match p.meshed.iter().position(|done| !done) {
                    Some(i) => i,
                    None => break,
                }
            };

            let (cx0, cz0) = cp.first_chunk();
            let pos = ChunkPos::new(
                cx0 + idx as i32 % CLUSTER_CHUNKS,
                cz0 + idx as i32 / CLUSTER_CHUNKS,
            );

            // 邻居不齐就不能烘焙（遮挡与 AO 会算错）
            if world.chunk(pos).is_none() || !world.has_neighbors(pos) {
                blocked.push(cp);
                continue;
            }

            let data = mesher::build_mesh(world, pos);

            let complete = {
                let p = self.partial.get_mut(&cp).unwrap();

                if !data.is_empty() {
                    // 顶点已经烘焙成世界坐标，直接首尾相接；索引整体平移
                    let base = p.vertices.len() as u32;
                    p.vertices.extend_from_slice(&data.vertices);
                    p.indices.extend(data.indices.iter().map(|i| i + base));

                    let (ox, oz) = pos.origin();
                    let top = world.chunk(pos).map(|c| c.max_y()).unwrap_or(1) as f32 + 1.0;
                    p.min = p.min.min(Vec3::new(ox as f32, 0.0, oz as f32));
                    p.max = p.max.max(Vec3::new(
                        ox as f32 + CHUNK_SIZE_X as f32,
                        top,
                        oz as f32 + CHUNK_SIZE_Z as f32,
                    ));
                }

                p.meshed[idx] = true;
                p.left -= 1;
                p.left == 0
            };

            budget -= 1;

            // ---- 3. 湊满一个聚簇就上传 ----
            if complete {
                let p = self.partial.remove(&cp).unwrap();
                if p.indices.is_empty() {
                    self.clusters.insert(cp, None);
                } else {
                    let label = format!("cluster-{}-{}", cp.x, cp.z);
                    let mesh = GpuMesh::from_vertices_indices(
                        &gpu.device,
                        &label,
                        &p.vertices,
                        &p.indices,
                    );
                    self.clusters.insert(
                        cp,
                        Some(ClusterMesh {
                            mesh,
                            min: p.min,
                            max: p.max,
                        }),
                    );
                }
            }
        }

        log::debug!(
            "聚簇：已建 {} 个，拼装中 {} 个，世界区块 {}",
            self.clusters.len(),
            self.partial.len(),
            world.loaded_count()
        );
    }

    /// 半径内最近的「还没建好、也没在拼装」的聚簇
    fn nearest_unfinished(
        &self,
        center: ClusterPos,
        radius: i32,
        blocked: &[ClusterPos],
    ) -> Option<ClusterPos> {
        let mut best: Option<(i32, ClusterPos)> = None;
        for dz in -radius..=radius {
            for dx in -radius..=radius {
                let cp = ClusterPos {
                    x: center.x + dx,
                    z: center.z + dz,
                };
                if self.clusters.contains_key(&cp) || blocked.contains(&cp) {
                    continue;
                }
                let d = dx * dx + dz * dz;
                if best.is_none_or(|(bd, _)| d < bd) {
                    best = Some((d, cp));
                }
            }
        }
        best.map(|(_, cp)| cp)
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

        // ---- 3. 视锥剔除 + 绘制 ----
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

            for cluster in self.clusters.values().flatten() {
                if frustum.intersects_aabb(cluster.min, cluster.max) {
                    cluster.mesh.draw(&mut pass);
                    drawn += 1;
                    triangles += cluster.mesh.index_count as usize / 3;
                } else {
                    culled += 1;
                }
            }
        }

        self.stats = RenderStats {
            clusters: self.clusters.len(),
            drawn,
            culled,
            triangles,
        };

        // ---- 4. HUD（不清屏，叠在 3D 上）----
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

        // ---- 5. 提交 + 呈现 ----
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
