//! 渲染层：**逐区块网格 → 聚簇拼装（减少 draw call）+ 顶点压缩**。
//!
//! # 结构
//!
//! ```text
//! 区块网格（16×16，独立的 mesher 结果）
//!     │  每帧按预算烘焙若干个区块，攒进 CPU 侧缓冲区
//!     ▼
//! 聚簇（4×4 区块 = 64×64）：凑满 16 个 → 一次上传 → 一次 draw call
//!     │
//!     ▼
//! 顶点是压缩格式（12 字节），世界坐标 = 局部坐标 + 聚簇原点（group 2 uniform）
//! ```
//!
//! 关键决定：**区块彼此独立**。改一个方块只需要重建它自己（以及相邻一圈），
//! 不会牵动整个 64×64 区域。

use std::collections::HashMap;
use std::time::{Duration, Instant};

use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec2, Vec3};
use wgpu::util::DeviceExt;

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
mod shadow;
pub mod uniforms;

/// 一个聚簇 = 4×4 个区块
const CLUSTER_CHUNKS: i32 = 4;
/// 每帧最多烘焙多少个区块的网格
const MESH_BUDGET_CHUNKS: usize = 4;
const MESH_TIME_BUDGET: Duration = Duration::from_millis(3);

/// 切换滞回（单位：区块距离，浮点）。
/// 没有滞回的话，相机在分界线附近微动一下就会反复重建，
/// 画面会在两种 LOD 之间不停地「变脸」。
const LOD_HYST: f32 = 8.0;

/// 距离（区块）→ LOD 步长。
///
/// 多级分层：从全细节半径开始，**距离每翻一倍，步长翻一倍**，
/// 一直铺到最远加载半径。层数和分界线都随两个视距自动变化，不再写死 1/2/4。
///
/// 例：detail = 16，load = 96
/// ```text
/// d ≤ 16  →  step 1
/// d ≤ 32  →  step 2
/// d ≤ 64  →  step 4
/// d ≤ 96  →  step 8
/// ```
fn lod_step_raw(detail: i32, load: i32, distance: f32) -> i32 {
    let mut step = 1;
    let mut r = detail.max(1) as f32;
    let load = load as f32;
    while distance > r && r < load {
        step = (step * 2).min(16);
        r *= 2.0;
    }
    step
}

/// `current` = 该聚簇当前已用的步长。只要距离还在「宽化后的当前档位区间」里就保持不变。
fn lod_step(detail: i32, load: i32, current: Option<i32>, distance: f32) -> i32 {
    let raw = lod_step_raw(detail, load, distance);
    let Some(c) = current else {
        return raw;
    };
    if c == raw {
        return c;
    }
    // 当前档位的覆盖区间：[detail * c / 2, detail * c]，两边各外扩 HYST
    let hi = detail.max(1) as f32 * c as f32;
    let lo = hi * 0.5;
    if distance <= hi + LOD_HYST && distance + LOD_HYST > lo {
        c
    } else {
        raw
    }
}

/// 聚簇中心到中心的**欧氏距离**（区块单位，浮点）。
///
/// 之前用切比雪夫距离（方形判定），于是方形的四角比正方向远 1.41 倍：
/// 转头朝对角方向时「视距」会突然变长，那片地形就凭空多出/少掉一片，
/// 看起来就是装卸判定在转角处抽风。
///
/// 这里必须用浮点而不能截断成整数：LOD 档位是按距离比较的，
/// 一旦量化到 1 区块的步进，相机微动就会让同一聚簇在档位边界来回翻越，
/// 表现为远处地形持续轻微抖动。
fn cluster_distance(a: ClusterPos, b: ClusterPos) -> f32 {
    let dx = ((a.x - b.x) * CLUSTER_CHUNKS) as f32;
    let dz = ((a.z - b.z) * CLUSTER_CHUNKS) as f32;
    (dx * dx + dz * dz).sqrt()
}

/// 每簇原点 uniform（group 2）
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct ClusterOrigin {
    origin: [f32; 4],
}

#[derive(Default, Clone, Copy)]
pub struct RenderStats {
    pub clusters: usize,
    /// 实际绘制的聚簇数
    pub drawn: usize,
    pub culled: usize,
    /// 视线被地形遮挡而跳过的区块数
    pub occluded_chunks: usize,
    pub triangles: usize,
    /// 实际提交的 draw_indexed 次数（按区块分段后可能多于 drawn）
    pub draws: usize,
}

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

    fn chunk_at(self, index: usize) -> ChunkPos {
        let first = self.first_chunk();
        ChunkPos::new(
            first.x + index as i32 % CLUSTER_CHUNKS,
            first.z + index as i32 / CLUSTER_CHUNKS,
        )
    }

    /// 聚簇原点（世界坐标）
    fn origin(self) -> [i32; 3] {
        [
            self.x * CLUSTER_CHUNKS * CHUNK_SIZE_X as i32,
            0,
            self.z * CLUSTER_CHUNKS * CHUNK_SIZE_Z as i32,
        ]
    }
}

// 单次扫描只考虑可烘焙的聚簇，避免未加载时反复搜索同一片区域。
fn nearest_ready_cluster(
    center: ClusterPos,
    keep_dist: f32,
    mut is_ready: impl FnMut(ClusterPos) -> bool,
) -> Option<ClusterPos> {
    let radius = (keep_dist / CLUSTER_CHUNKS as f32) as i32;
    let max_d2 = (keep_dist / CLUSTER_CHUNKS as f32).powi(2);
    for ring in 0..=radius {
        for dz in -ring..=ring {
            for dx in -ring..=ring {
                if dx.abs() != ring && dz.abs() != ring {
                    continue;
                }
                let d2 = dx * dx + dz * dz;
                if d2 as f32 > max_d2 {
                    continue;
                }
                let cp = ClusterPos {
                    x: center.x + dx,
                    z: center.z + dz,
                };
                if is_ready(cp) {
                    return Some(cp);
                }
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cluster_selection_skips_unloaded_and_out_of_range_chunks() {
        let center = ClusterPos { x: 0, z: 0 };
        let ready = ClusterPos { x: 0, z: -2 };
        let outside = ClusterPos { x: 2, z: 2 };
        assert_eq!(nearest_ready_cluster(center, 8.0, |_| false), None);
        assert_eq!(nearest_ready_cluster(center, 8.0, |cp| cp == outside), None);
        assert_eq!(
            nearest_ready_cluster(center, 8.0, |cp| cp == ready || cp == outside),
            Some(ready)
        );
    }
}

struct ClusterMesh {
    mesh: GpuMesh,
    bind_group: wgpu::BindGroup,
    min: Vec3,
    max: Vec3,
    quads: u32,
    faces: u32,
    /// 构建时用的 LOD 步长（相机移动后可能过期）
    step: i32,
    /// 该聚簇几何里的空洞数（自检用）
    holes: u32,
    /// 簇内 16 个区块各自的索引区间与 AABB（按区块剔除用）
    chunks: Vec<ChunkDraw>,
}

/// 一个区块在聚簇 mesh 里的切片。
///
/// mesher 是按区块顺序追加顶点的，所以每个区块对应一段**连续**的索引，
/// 于是「按区块剔除」不需要逐块 draw：把可见块合并成若干连续段，
/// 每段提交一次 `draw_indexed` 就行。
/// 视锥是凸的，投在 4×4 网格上通常只切出一两块区域，
/// 所以 draw call 只会从 1 涨到 1～3 次，而三角形能少画一大截。
struct ChunkDraw {
    index_start: u32,
    index_count: u32,
    min: Vec3,
    max: Vec3,
    occlusion_points: Vec<Vec3>,
}

/// 正在拼装的聚簇
struct PartialCluster {
    vertices: Vec<Vertex>,
    indices: Vec<u32>,
    min: Vec3,
    max: Vec3,
    meshed: [bool; (CLUSTER_CHUNKS * CLUSTER_CHUNKS) as usize],
    left: usize,
    quads: u32,
    faces: u32,
    /// 本次拼装使用的 LOD 步长
    step: i32,
    holes: u32,
    chunks: Vec<ChunkDraw>,
}

impl PartialCluster {
    fn new(step: i32) -> Self {
        Self {
            vertices: Vec::with_capacity(16 * 1024),
            indices: Vec::with_capacity(24 * 1024),
            min: Vec3::splat(f32::MAX),
            max: Vec3::splat(f32::MIN),
            meshed: [false; (CLUSTER_CHUNKS * CLUSTER_CHUNKS) as usize],
            left: (CLUSTER_CHUNKS * CLUSTER_CHUNKS) as usize,
            quads: 0,
            faces: 0,
            step,
            holes: 0,
            chunks: Vec::new(),
        }
    }
}

pub struct Renderer {
    start_time: Instant,
    snapshot_time: Option<f32>,
    pipelines: ChunkPipelines,
    mode: RenderMode,
    greedy: bool,
    clusters: HashMap<ClusterPos, Option<ClusterMesh>>,
    partial: HashMap<ClusterPos, PartialCluster>,
    stale_clusters: Vec<ClusterPos>,
    /// LOD 档位变化后「退休」的旧几何。新几何烘培完成前继续画它，
    /// 否则那片区域会空白几帧（切换时的闪烁）。
    retired: HashMap<ClusterPos, ClusterMesh>,
    globals_buffer: wgpu::Buffer,
    globals_bind_group: wgpu::BindGroup,
    atlas_bind_group: wgpu::BindGroup,
    depth_view: wgpu::TextureView,
    shadow_view: wgpu::TextureView,
    shadow_bind_group: wgpu::BindGroup,
    shadow_matrix: Option<Mat4>,
    shadows_enabled: bool,
    occlusion_enabled: bool,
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
        let shadow_view = gpu
            .device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("sun-shadow-map"),
                size: wgpu::Extent3d {
                    width: shadow::SIZE,
                    height: shadow::SIZE,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: DEPTH_FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            })
            .create_view(&wgpu::TextureViewDescriptor::default());
        let shadow_sampler = gpu.device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("sun-shadow-comparison-sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            compare: Some(wgpu::CompareFunction::LessEqual),
            ..Default::default()
        });
        let shadow_bind_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("shadow-map-bind-group"),
            layout: &pipelines.shadow_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&shadow_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&shadow_sampler),
                },
            ],
        });
        let hud = Hud::new(&gpu.device, &gpu.queue, gpu.config.format);

        Self {
            start_time: Instant::now(),
            snapshot_time: None,
            pipelines,
            mode: RenderMode::Textured,
            greedy: std::env::var("MC_NO_GREEDY").is_err(),
            clusters: HashMap::new(),
            partial: HashMap::new(),
            stale_clusters: Vec::with_capacity(64),
            retired: HashMap::new(),
            globals_buffer,
            globals_bind_group,
            atlas_bind_group,
            depth_view,
            shadow_view,
            shadow_bind_group,
            shadow_matrix: None,
            shadows_enabled: std::env::var_os("MC_NO_SHADOWS").is_none(),
            occlusion_enabled: std::env::var_os("MC_OCCLUSION").is_some(),
            hud,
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

    /// 已烘焙几何的合并统计：(四边形数, 单位面数, 聚簇数, 空洞数)
    pub fn geometry_totals(&self) -> (u64, u64, usize, u64) {
        let mut quads = 0u64;
        let mut faces = 0u64;
        let mut holes = 0u64;
        for cluster in self.clusters.values().flatten() {
            quads += cluster.quads as u64;
            faces += cluster.faces as u64;
            holes += cluster.holes as u64;
        }
        (quads, faces, self.clusters.len(), holes)
    }

    /// 每帧调用：卸载远处聚簇，按预算烘焙区块，凑满一个聚簇就上传。
    ///
    /// - `detail_radius`：区块半径，以内是 step=1 的全细节
    /// - `load_radius`：区块半径，LOD 一直铺到这里
    pub fn update(
        &mut self,
        gpu: &GpuContext,
        world: &World,
        camera_chunk: ChunkPos,
        detail_radius: i32,
        load_radius: i32,
    ) {
        let deadline = Instant::now() + MESH_TIME_BUDGET;
        let center = ClusterPos::from_chunk(camera_chunk);
        // 聚簇距离 → 区块距离（欧氏）
        let chunk_dist = |cp: &ClusterPos| cluster_distance(*cp, center);

        // 聚簇边长 4 区块，中心到最远角约 2.83 区块；
        // 再给世界多加载的一圈邻居留出余量，所以最后收一圈。
        let keep_dist = (load_radius - 3).max(CLUSTER_CHUNKS) as f32;
        let in_range = |cp: &ClusterPos| cluster_distance(*cp, center) <= keep_dist;

        // 卸载远处；相机移动导致 LOD 步长变化的聚簇也要重建。
        //
        // 重建时不能直接丢——一个聚簇要 16 个区块、每帧只烘 4 个，
        // 中间至少 4 帧那片地形是空的。所以先把旧几何放进 `retired`，
        // 新几何上传时再丢掉。
        self.stale_clusters.clear();
        self.stale_clusters
            .extend(self.clusters.iter().filter_map(|(cp, v)| {
                if !in_range(cp) {
                    return Some(*cp);
                }
                match v {
                    Some(m)
                        if m.step
                            != lod_step(
                                detail_radius,
                                load_radius,
                                Some(m.step),
                                chunk_dist(cp),
                            ) =>
                    {
                        Some(*cp)
                    }
                    _ => None,
                }
            }));
        for cp in self.stale_clusters.drain(..) {
            if let Some(Some(m)) = self.clusters.remove(&cp) {
                if in_range(&cp) {
                    self.retired.insert(cp, m);
                } else {
                    self.shadow_matrix = None;
                }
            }
        }
        let retired_count = self.retired.len();
        self.retired.retain(|cp, _| in_range(cp));
        if self.retired.len() != retired_count {
            self.shadow_matrix = None;
        }
        self.partial.retain(|cp, p| {
            in_range(cp)
                && p.step == lod_step(detail_radius, load_radius, Some(p.step), chunk_dist(cp))
        });

        for i in 0..MESH_BUDGET_CHUNKS {
            if i > 0 && Instant::now() >= deadline {
                break;
            }
            let Some(cp) = nearest_ready_cluster(center, keep_dist, |cp| {
                if self.clusters.contains_key(&cp) {
                    return false;
                }
                let idx = self
                    .partial
                    .get(&cp)
                    .map_or(Some(0), |p| p.meshed.iter().position(|done| !done));
                idx.is_some_and(|idx| {
                    let pos = cp.chunk_at(idx);
                    world.slot(pos).is_some() && world.has_neighbors(pos)
                })
            }) else {
                break;
            };

            self.partial.entry(cp).or_insert_with(|| {
                PartialCluster::new(lod_step(detail_radius, load_radius, None, chunk_dist(&cp)))
            });

            let idx = {
                let p = &self.partial[&cp];
                match p.meshed.iter().position(|done| !done) {
                    Some(i) => i,
                    None => break,
                }
            };

            let pos = cp.chunk_at(idx);
            let origin = cp.origin();
            let step = self.partial[&cp].step;

            let Some(data) = mesher::build_mesh(world, pos, self.greedy, origin, step) else {
                log::warn!("已就绪区块 {:?} 未能生成网格", pos);
                break;
            };

            let complete = {
                let p = self.partial.get_mut(&cp).unwrap();

                if !data.is_empty() {
                    let base = p.vertices.len() as u32;
                    let index_start = p.indices.len() as u32;
                    p.vertices.reserve(data.vertices.len());
                    p.indices.reserve(data.indices.len());
                    p.vertices.extend_from_slice(&data.vertices);
                    p.indices.extend(data.indices.iter().map(|i| i + base));
                    p.quads += data.quads;
                    p.faces += data.faces;
                    p.holes += data.holes;

                    let (ox, oz) = pos.origin();
                    // 必须用 `slot()` 而不是 `chunk()`：
                    // `chunk()` 只对完整精度的区块返回 Some，远景的 Surface 区块会拿到 None，
                    // 于是 max_y 退化成 1，整个聚簇的 AABB 变成 [0, 2] 的贴地薄片。
                    // 那样视锥剔除会拿一个根本不代表地形的盒子去判断，
                    // 转动视角时远处地形就会莫名其妙地成片消失/出现。
                    let top = world.slot(pos).map(|c| c.max_y()).unwrap_or(1) as f32 + 1.0;

                    let cmin = Vec3::new(ox as f32, 0.0, oz as f32);
                    let cmax = Vec3::new(
                        ox as f32 + CHUNK_SIZE_X as f32,
                        top,
                        oz as f32 + CHUNK_SIZE_Z as f32,
                    );
                    p.min = p.min.min(cmin);
                    p.max = p.max.max(cmax);

                    p.chunks.push(ChunkDraw {
                        index_start,
                        index_count: (p.indices.len() as u32) - index_start,
                        min: cmin,
                        max: cmax,
                        occlusion_points: world.occlusion_points(pos),
                    });
                }

                p.meshed[idx] = true;
                p.left -= 1;
                p.left == 0
            };

            if complete {
                let p = self.partial.remove(&cp).unwrap();
                self.upload_cluster(gpu, cp, p);
            }
        }
    }

    fn upload_cluster(&mut self, gpu: &GpuContext, cp: ClusterPos, p: PartialCluster) {
        // 新几何就绪，旧 LOD 的过渡几何可以退场了。
        if self.retired.remove(&cp).is_some() || !p.indices.is_empty() {
            self.shadow_matrix = None;
        }
        if p.indices.is_empty() {
            self.clusters.insert(cp, None);
            return;
        }

        let label = format!("cluster-{}-{}", cp.x, cp.z);
        let mesh = GpuMesh::from_vertices_indices(&gpu.device, &label, &p.vertices, &p.indices);

        // 每簇一个原点 uniform（16 字节）
        let origin = cp.origin();
        let uniform = ClusterOrigin {
            origin: [origin[0] as f32, origin[1] as f32, origin[2] as f32, 0.0],
        };
        let buffer_label = format!("{label}-origin");
        let origin_buffer = gpu
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some(&buffer_label),
                contents: bytemuck::bytes_of(&uniform),
                usage: wgpu::BufferUsages::UNIFORM,
            });

        let bind_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some(&buffer_label),
            layout: &self.pipelines.cluster_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: origin_buffer.as_entire_binding(),
            }],
        });

        self.clusters.insert(
            cp,
            Some(ClusterMesh {
                mesh,
                bind_group,
                min: p.min,
                max: p.max,
                quads: p.quads,
                faces: p.faces,
                step: p.step,
                holes: p.holes,
                chunks: p.chunks,
            }),
        );
    }

    fn draw_shadow_map(&self, encoder: &mut wgpu::CommandEncoder, matrix: Mat4) {
        let light_frustum = Frustum::from_view_proj(matrix);
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("sun-shadow-pass"),
            color_attachments: &[],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &self.shadow_view,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(1.0),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            ..Default::default()
        });
        pass.set_pipeline(&self.pipelines.shadow_pipeline);
        pass.set_bind_group(0, &self.globals_bind_group, &[]);
        pass.set_bind_group(1, &self.atlas_bind_group, &[]);
        for cluster in self
            .clusters
            .values()
            .flatten()
            .chain(self.retired.values())
        {
            // 投影物可能在相机视锥之外，只按太阳视锥剔除。
            if light_frustum.intersects_aabb(cluster.min, cluster.max) {
                pass.set_bind_group(2, &cluster.bind_group, &[]);
                cluster.mesh.draw(&mut pass);
            }
        }
    }

    pub fn render(
        &mut self,
        gpu: &mut GpuContext,
        camera: &Camera,
        culling_camera: &Camera,
        world: &World,
        overlay: Option<&str>,
        snapshot_view: bool,
    ) {
        let view_proj = camera.view_proj(gpu.aspect_ratio());
        let culling_view_proj = culling_camera.view_proj(gpu.aspect_ratio());
        let elapsed = self.start_time.elapsed().as_secs_f32();
        let time_seconds = if snapshot_view {
            *self.snapshot_time.get_or_insert(elapsed)
        } else {
            self.snapshot_time = None;
            elapsed
        };
        let sun = shadow::sun_direction(time_seconds);
        let daylight = shadow::daylight(sun.y);
        let shadows = self.shadows_enabled && self.mode == RenderMode::Textured && daylight > 0.02;
        let shadow_sun = shadow::sun_direction((time_seconds * 2.0).floor() * 0.5);
        let light_view_proj = if shadows {
            shadow::light_matrix(culling_camera.position, shadow_sun)
        } else {
            Mat4::IDENTITY
        };
        let twilight = 1.0 - (sun.y.abs() / 0.48).clamp(0.0, 1.0);
        let horizon = Vec3::new(0.012, 0.020, 0.060)
            .lerp(Vec3::new(0.34, 0.62, 0.88), daylight)
            .lerp(
                Vec3::new(0.95, 0.30, 0.10),
                twilight * 4.0 * daylight * (1.0 - daylight),
            );
        let (width, height) = gpu.size();
        let snapshot_backface_culling =
            snapshot_view && self.pipelines.culls_backfaces(self.mode);
        let globals = Globals {
            view_proj: view_proj.to_cols_array_2d(),
            camera_pos_far: camera.position.extend(camera.zfar).to_array(),
            snapshot_face_camera: culling_camera
                .position
                .extend(if snapshot_backface_culling { 1.0 } else { 0.0 })
                .to_array(),
            sky_color: horizon.extend(1.0).to_array(),
            light_view_proj: light_view_proj.to_cols_array_2d(),
            sun: sun.extend(if shadows { 1.0 } else { 0.0 }).to_array(),
            inv_view_proj: view_proj.inverse().to_cols_array_2d(),
            sky_params: [width as f32, height as f32, time_seconds, daylight],
        };
        gpu.queue
            .write_buffer(&self.globals_buffer, 0, bytemuck::bytes_of(&globals));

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

        let culling_frustum = Frustum::from_view_proj(culling_view_proj);

        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("frame-encoder"),
            });

        let mut drawn = 0usize;
        let mut culled = 0usize;
        let mut occluded_chunks = 0usize;
        let mut triangles = 0usize;
        let mut draws = 0usize;
        let culling_camera_xz = Vec2::new(culling_camera.position.x, culling_camera.position.z);
        let culling_camera_world = culling_camera.position.to_array();

        if shadows && self.shadow_matrix != Some(light_view_proj) {
            self.draw_shadow_map(&mut encoder, light_view_proj);
            self.shadow_matrix = Some(light_view_proj);
        }

        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("sky-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(gpu.clear_color),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&self.pipelines.sky_pipeline);
            pass.set_bind_group(0, &self.globals_bind_group, &[]);
            pass.draw(0..3, 0..1);
        }

        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("main-pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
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

            let pipeline = if snapshot_view {
                self.pipelines.get_snapshot(self.mode)
            } else {
                self.pipelines.get(self.mode)
            };
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, &self.globals_bind_group, &[]);
            pass.set_bind_group(1, &self.atlas_bind_group, &[]);
            pass.set_bind_group(3, &self.shadow_bind_group, &[]);

            for cluster in self.clusters.values().flatten() {
                if !culling_frustum.intersects_aabb(cluster.min, cluster.max) {
                    culled += 1;
                    continue;
                }

                // 逐区块剔除。
                //
                // mesher 按区块顺序追加索引，所以一个区块 = 一段连续索引。
                // 视锥是凸的，投在 4×4 的区块网格上只会切出一两块区域，
                // 于是「连续可见区块」通常就是 1～3 段，每段一次 draw_indexed。
                // 这样既不用为每个区块单独提交 draw call，又能把视锥外的地块挖掉。
                pass.set_bind_group(2, &cluster.bind_group, &[]);
                cluster.mesh.bind(&mut pass);

                let mut run_start: Option<u32> = None;
                let mut run_count = 0u32;
                let mut runs = 0usize;

                for c in &cluster.chunks {
                    let in_frustum = culling_frustum.intersects_aabb(c.min, c.max);
                    let center = (c.min + c.max) * 0.5;
                    let center_xz = Vec2::new(center.x, center.z);
                    let occluded = in_frustum
                        && self.occlusion_enabled
                        && culling_camera_xz.distance(center_xz) > 32.0
                        && !c.occlusion_points.is_empty()
                        && c.occlusion_points
                            .iter()
                            .all(|point| world.ray_occluded(culling_camera_world, *point));

                    if occluded {
                        occluded_chunks += 1;
                    }
                    if in_frustum && !occluded {
                        if run_start.is_none() {
                            run_start = Some(c.index_start);
                        }
                        run_count += c.index_count;
                        triangles += c.index_count as usize / 3;
                    } else if let Some(s) = run_start.take() {
                        cluster.mesh.draw_range(&mut pass, s, run_count);
                        run_count = 0;
                        runs += 1;
                    }
                }
                if let Some(s) = run_start {
                    cluster.mesh.draw_range(&mut pass, s, run_count);
                    runs += 1;
                }

                draws += runs;
                drawn += usize::from(runs > 0);
            }

            // 过渡期的旧几何（新 LOD 还没烘完）。
            // 同一位置不会同时存在新旧两份，所以只会填住本来会空掉的那一帧区块。
            for cluster in self.retired.values() {
                if culling_frustum.intersects_aabb(cluster.min, cluster.max) {
                    pass.set_bind_group(2, &cluster.bind_group, &[]);
                    cluster.mesh.draw(&mut pass);
                }
            }
        }

        self.stats = RenderStats {
            clusters: self.clusters.len(),
            drawn,
            culled,
            occluded_chunks,
            triangles,
            draws,
        };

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
