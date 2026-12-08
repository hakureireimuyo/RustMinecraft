use std::time::{Duration, Instant};

use bytemuck::{Pod, Zeroable};
use glam::Vec3;
use wgpu::util::DeviceExt;

use crate::gpu::GpuContext;
use crate::gpu::buffer::Vertex;
use crate::render::mesh::GpuMesh;
use crate::world::World;
use crate::world::coords::{CHUNK_SIZE_X, CHUNK_SIZE_Y, CHUNK_SIZE_Z, ChunkPos};
use crate::world::mesher;

use super::{GeometryTotals, Renderer, hiz};

/// 一个聚簇 = 4×4 个区块
const CLUSTER_CHUNKS: i32 = 4;
const CLUSTER_WIDTH: usize = CLUSTER_CHUNKS as usize * CHUNK_SIZE_X;
const CLUSTER_DEPTH: usize = CLUSTER_CHUNKS as usize * CHUNK_SIZE_Z;

/// Follow the mesh LOD so distant regions need fewer depth queries, but cap the
/// box at 64 blocks: coarser cells also keep more hidden geometry on screen.
fn cull_edge(step: i32) -> usize {
    16 * step.clamp(1, 4) as usize
}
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

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(super) struct ClusterPos {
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

pub(super) struct ClusterMesh {
    pub(super) mesh: GpuMesh,
    pub(super) bind_group: wgpu::BindGroup,
    pub(super) min: Vec3,
    pub(super) max: Vec3,
    quads: u32,
    faces: u32,
    /// 构建时用的 LOD 步长（相机移动后可能过期）
    step: i32,
    /// 该聚簇几何里的空洞数（自检用）
    holes: u32,
    pub(super) sections: Vec<SectionDraw>,
}

/// 一个非空剔除单元在本簇占一段连续索引，可与相邻可见段合并提交。
pub(super) struct SectionDraw {
    pub(super) index_start: u32,
    pub(super) index_count: u32,
    pub(super) min: Vec3,
    pub(super) max: Vec3,
    pub(super) id: hiz::Id,
}

fn section_bounds(vertices: &[Vertex], indices: &[u32], origin: [i32; 3]) -> hiz::Id {
    debug_assert!(!indices.is_empty());
    let (mut lo, mut hi) = ([u16::MAX; 3], [0u16; 3]);
    for &i in indices {
        let p = vertices[i as usize].pos;
        for axis in 0..3 {
            lo[axis] = lo[axis].min(p[axis]);
            hi[axis] = hi[axis].max(p[axis]);
        }
    }
    [lo, hi].map(|p| std::array::from_fn(|i| origin[i] + i32::from(p[i])))
}

/// 正在拼装的聚簇
pub(super) struct PartialCluster {
    vertices: Vec<Vertex>,
    cell_indices: Vec<Vec<u32>>,
    min: Vec3,
    max: Vec3,
    meshed: [bool; (CLUSTER_CHUNKS * CLUSTER_CHUNKS) as usize],
    left: usize,
    quads: u32,
    faces: u32,
    /// 本次拼装使用的 LOD 步长
    step: i32,
    holes: u32,
}

impl PartialCluster {
    fn new(step: i32) -> Self {
        let edge = cull_edge(step);
        Self {
            vertices: Vec::with_capacity(16 * 1024),
            cell_indices: vec![Vec::new(); CLUSTER_WIDTH.div_ceil(edge) * CLUSTER_DEPTH.div_ceil(edge) * CHUNK_SIZE_Y.div_ceil(edge)],
            min: Vec3::splat(f32::MAX),
            max: Vec3::splat(f32::MIN),
            meshed: [false; (CLUSTER_CHUNKS * CLUSTER_CHUNKS) as usize],
            left: (CLUSTER_CHUNKS * CLUSTER_CHUNKS) as usize,
            quads: 0,
            faces: 0,
            step,
            holes: 0,
        }
    }

    fn append_section(&mut self, chunk_idx: usize, layer: usize, base: u32, indices: &[u32]) {
        // Use the owning voxel section, not vertex positions: boundary faces may lie
        // exactly on the next cell's plane. Chunk indices are local even at negative origins.
        let edge = cull_edge(self.step);
        let x = chunk_idx % CLUSTER_CHUNKS as usize * CHUNK_SIZE_X / edge;
        let z = chunk_idx / CLUSTER_CHUNKS as usize * CHUNK_SIZE_Z / edge;
        let y = layer * mesher::SECTION_HEIGHT / edge;
        let cell = (y * CLUSTER_DEPTH.div_ceil(edge) + z) * CLUSTER_WIDTH.div_ceil(edge) + x;
        self.cell_indices[cell].extend(indices.iter().map(|i| i + base));
    }

    fn pack_cells(&mut self, origin: [i32; 3]) -> (Vec<u32>, Vec<SectionDraw>) {
        let mut indices = Vec::with_capacity(self.cell_indices.iter().map(Vec::len).sum());
        let mut sections = Vec::new();
        for mut cell in self.cell_indices.drain(..).filter(|v| !v.is_empty()) {
            let id = section_bounds(&self.vertices, &cell, origin);
            let [min, max] = id.map(|p| Vec3::from_array(p.map(|v| v as f32)));
            self.min = self.min.min(min);
            self.max = self.max.max(max);
            sections.push(SectionDraw { index_start: indices.len() as u32, index_count: cell.len() as u32, min, max, id });
            indices.append(&mut cell);
        }
        (indices, sections)
    }
}

impl Renderer {
    /// 已烘焙几何的合并统计：(四边形数, 单位面数, 聚簇数, 空洞数)
    pub fn geometry_totals(&self) -> GeometryTotals {
        let mut t = GeometryTotals::default();
        for cluster in self.clusters.values().flatten() {
            t.quads += cluster.quads as u64;
            t.faces += cluster.faces as u64;
            t.holes += cluster.holes as u64;
            t.step_count(cluster.step);
        }
        // 贪心合并后每个四边形固定 4 顶点 / 6 索引。
        t.vertices = t.quads * 4;
        t.indices = t.quads * 6;
        t.clusters = self.clusters.len();
        t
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
        self.mesh_build_ms = 0.0;
        self.upload_ms = 0.0;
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
        // A refined column can change boundary faces and AO in neighboring clusters.
        for pos in world.refined_this_frame() {
            for dz in -1..=1 {
                for dx in -1..=1 {
                    let cp = ClusterPos::from_chunk(ChunkPos::new(pos.x + dx, pos.z + dz));
                    self.partial.remove(&cp);
                    self.stale_clusters.push(cp);
                }
            }
        }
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

            let build_start = Instant::now();
            let Some(data) = mesher::build_mesh(world, pos, self.greedy, origin, step) else {
                log::warn!("已就绪区块 {:?} 未能生成网格", pos);
                break;
            };
            self.mesh_build_ms += build_start.elapsed().as_secs_f32() * 1000.0;

            let complete = {
                let p = self.partial.get_mut(&cp).unwrap();

                if !data.is_empty() {
                    let base = p.vertices.len() as u32;
                    p.vertices.reserve(data.vertices.len());
                    p.vertices.extend_from_slice(&data.vertices);
                    p.quads += data.quads;
                    p.faces += data.faces;
                    p.holes += data.holes;

                    let mut indices = data.indices.as_slice();
                    for (layer, index_count) in data.section_counts.into_iter().enumerate() {
                        if index_count == 0 { continue; }
                        let (section, rest) = indices.split_at(index_count as usize);
                        indices = rest;
                        p.append_section(idx, layer, base, section);
                    }
                }

                p.meshed[idx] = true;
                p.left -= 1;
                p.left == 0
            };

            if complete {
                let p = self.partial.remove(&cp).unwrap();
                let upload_start = Instant::now();
                self.upload_cluster(gpu, cp, p);
                self.upload_ms += upload_start.elapsed().as_secs_f32() * 1000.0;
            }
        }
    }

    fn upload_cluster(&mut self, gpu: &GpuContext, cp: ClusterPos, mut p: PartialCluster) {
        // 新几何就绪，旧 LOD 的过渡几何可以退场了。
        let replaced = self.retired.remove(&cp).is_some();
        if replaced || !p.vertices.is_empty() {
            self.shadow_matrix = None;
        }
        if p.vertices.is_empty() {
            self.clusters.insert(cp, None);
            return;
        }

        let label = format!("cluster-{}-{}", cp.x, cp.z);
        let (indices, sections) = p.pack_cells(cp.origin());
        let mesh = GpuMesh::from_vertices_indices(&gpu.device, &label, &p.vertices, &indices);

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
                sections,
            }),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cave_section_bounds_exclude_empty_space_and_other_sections() {
        let vertices = [[0, 0, 0], [20, 39, 35], [24, 39, 35], [20, 39, 37]]
            .map(|p| Vertex::new(p, 2, 4, 0, 4));
        assert_eq!(section_bounds(&vertices, &[1, 2, 3], [-64, 0, 128]),
            [[-44, 39, 163], [-40, 39, 165]]);
    }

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

    #[test]
    fn lod_cells_cover_all_geometry_and_coarsen_with_distance() {
        use std::collections::HashSet;
        // Four clusters; the culling box grows 16 -> 32 -> 64 blocks and then stops.
        for (step, expected) in [(1, 2048), (2, 256), (4, 32), (16, 32)] {
            let mut ids = HashSet::new();
            for cx in -2..0 {
                for cz in -2..0 {
                    let origin = ClusterPos { x: cx, z: cz }.origin();
                    let mut p = PartialCluster::new(step);
                    for chunk in 0..16 {
                        for layer in 0..32 {
                            let (x, y, z) = ((chunk % 4 * 16) as u16, (layer * 16) as u16, (chunk / 4 * 16) as u16);
                            let base = p.vertices.len() as u32;
                            p.vertices.extend([[x,y,z], [x+16,y+16,z], [x,y,z+16]].map(|pos| Vertex::new(pos, 2, 4, 0, 4)));
                            p.append_section(chunk, layer, base, &[0,1,2]);
                        }
                    }
                    let (mut indices, cells) = p.pack_cells(origin);
                    let mut cursor = 0;
                    for cell in cells {
                        ids.insert(cell.id);
                        assert_eq!(cell.index_start as usize, cursor);
                        for &idx in &indices[cursor..cursor + cell.index_count as usize] {
                            let v = p.vertices[idx as usize].pos;
                            for axis in 0..3 {
                                assert!((cell.id[0][axis]..=cell.id[1][axis]).contains(&(origin[axis] + i32::from(v[axis]))));
                            }
                        }
                        cursor += cell.index_count as usize;
                    }
                    assert_eq!(cursor, indices.len());
                    indices.sort_unstable();
                    assert!(indices.into_iter().eq(0..p.vertices.len() as u32));
                }
            }
            assert_eq!(ids.len(), expected);
        }
    }
}
