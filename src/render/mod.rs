//! 渲染层：**渲染聚簇 + 跨区块贪心合并** + 视锥剔除 + 调试模式。
//!
//! # 数据流
//!
//! ```text
//! 世界（16×16 区块）───build_region_mesh(4×4 区块)───▶ 一个聚簇的顶点/索引
//!                                                        │
//!                                            一次 draw call 画 64×64 方块
//! ```
//!
//! 因为 mesher 直接吃「一个区域」，贪心矩形可以跨过区块边界，
//! 不再被 16×16 的网格线切断。
//!
//! # 每帧
//!
//! ```text
//! update()  ── 卸载远处聚簇 → 最多烘焙 1 个聚簇（区域网格较贵）
//! render()  ── uniform → 视锥剔除（按聚簇 AABB）→ draw
//! ```

use std::collections::HashMap;

use glam::Vec3;

use crate::camera::Camera;
use crate::gpu::GpuContext;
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
/// 每帧最多烘焙几个聚簇（一个聚簇要算 64×64 区域的网格，比较贵）
const CLUSTERS_PER_FRAME: usize = 1;

/// 每帧统计，给 F3 面板用
#[derive(Default, Clone, Copy)]
pub struct RenderStats {
    pub clusters: usize,
    /// 通过视锥剔除、实际绘制的聚簇数（= draw call 数）
    pub drawn: usize,
    pub culled: usize,
    pub triangles: usize,
}

/// 聚簇坐标：覆盖 CLUSTER_CHUNKS × CLUSTER_CHUNKS 个区块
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

    fn first_chunk(self) -> ChunkPos {
        ChunkPos::new(self.x * CLUSTER_CHUNKS, self.z * CLUSTER_CHUNKS)
    }
}

struct ClusterMesh {
    mesh: GpuMesh,
    min: Vec3,
    max: Vec3,
    /// 四边形数量与覆盖的单位面数（用于统计合并效果）
    quads: u32,
    faces: u32,
}

pub struct Renderer {
    pipelines: ChunkPipelines,
    mode: RenderMode,
    /// `None` = 已处理但没有任何可见面
    clusters: HashMap<ClusterPos, Option<ClusterMesh>>,
    globals_buffer: wgpu::Buffer,
    globals_bind_group: wgpu::BindGroup,
    atlas_bind_group: wgpu::BindGroup,
    depth_view: wgpu::TextureView,
    hud: Hud,
    /// 是否开启贪心合并（可用 `MC_NO_GREEDY=1` 关掉做对比）
    greedy: bool,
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
            globals_buffer,
            globals_bind_group,
            atlas_bind_group,
            depth_view,
            hud,
            greedy: std::env::var("MC_NO_GREEDY").is_err(),
            stats: RenderStats::default(),
        }
    }

    pub fn resize(&mut self, gpu: &GpuContext) {
        let (width, height) = gpu.size();
        self.depth_view = create_depth_view(&gpu.device, width, height);
    }

    pub fn cycle_mode(&mut self) -> RenderMode {
        self.mode = self.mode.next();
        self.mode
    }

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

    /// 已烘焙几何的合并统计：(四边形数, 单位面数, 聚簇数)
    pub fn geometry_totals(&self) -> (u64, u64, usize) {
        let mut quads = 0u64;
        let mut faces = 0u64;
        for cluster in self.clusters.values().flatten() {
            quads += cluster.quads as u64;
            faces += cluster.faces as u64;
        }
        (quads, faces, self.clusters.len())
    }

    /// 每帧调用：卸载远处聚簇，并烘焙新的聚簇。
    pub fn update(
        &mut self,
        gpu: &GpuContext,
        world: &World,
        camera_chunk: ChunkPos,
        view_radius: i32,
    ) {
        let center = ClusterPos::from_chunk(camera_chunk);

        // ---- 1. 卸载远处聚簇 ----
        let keep = view_radius / CLUSTER_CHUNKS + 2;
        self.clusters.retain(|cp, _| {
            (cp.x - center.x).abs() <= keep && (cp.z - center.z).abs() <= keep
        });

        // ---- 2. 收集候选（范围内的、还没建的），近的优先 ----
        let radius = (view_radius / CLUSTER_CHUNKS).max(1);
        let mut candidates: Vec<(i32, ClusterPos)> = Vec::new();
        for dz in -radius..=radius {
            for dx in -radius..=radius {
                let cp = ClusterPos {
                    x: center.x + dx,
                    z: center.z + dz,
                };
                if !self.clusters.contains_key(&cp) {
                    candidates.push((dx * dx + dz * dz, cp));
                }
            }
        }
        candidates.sort_by_key(|(d, _)| *d);

        // ---- 3. 按预算烘焙 ----
        let mut built = 0usize;
        for (_, cp) in candidates {
            if built >= CLUSTERS_PER_FRAME {
                break;
            }

            let first = cp.first_chunk();
            // 依赖未就绪（区块或外圈邻居缺失）→ 跳过这个聚簇，试下一个
            let Some(data) = mesher::build_region_mesh(world, first, CLUSTER_CHUNKS, self.greedy) else {
                continue;
            };
            built += 1;

            if data.is_empty() {
                self.clusters.insert(cp, None);
                continue;
            }

            // 包围盒：只用于视锥剔除，用区域范围 + 最高方块高度即可
            let mut top = 1.0f32;
            for dz in 0..CLUSTER_CHUNKS {
                for dx in 0..CLUSTER_CHUNKS {
                    let pos = ChunkPos::new(first.x + dx, first.z + dz);
                    if let Some(chunk) = world.chunk(pos) {
                        top = top.max(chunk.max_y() as f32 + 1.0);
                    }
                }
            }

            let (ox, oz) = first.origin();
            let min = Vec3::new(ox as f32, 0.0, oz as f32);
            let max = Vec3::new(
                ox as f32 + (CLUSTER_CHUNKS as f32) * CHUNK_SIZE_X as f32,
                top,
                oz as f32 + (CLUSTER_CHUNKS as f32) * CHUNK_SIZE_Z as f32,
            );

            let label = format!("cluster-{}-{}", cp.x, cp.z);
            let mesh = GpuMesh::from_vertices_indices(
                &gpu.device,
                &label,
                &data.vertices,
                &data.indices,
            );

            self.clusters.insert(
                cp,
                Some(ClusterMesh {
                    mesh,
                    min,
                    max,
                    quads: data.quads,
                    faces: data.faces,
                }),
            );
        }

        log::debug!(
            "聚簇：已建 {}，世界区块 {}",
            self.clusters.len(),
            world.loaded_count()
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

        // ---- 4. HUD ----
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
