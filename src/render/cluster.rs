use std::time::{Duration, Instant};

use bytemuck::{Pod, Zeroable};
use glam::Vec3;
use wgpu::util::DeviceExt;

use crate::gpu::GpuContext;
use crate::vertex::Vertex;
use crate::lod::{LodLayout, cluster_ring_distance_blocks};
use crate::render::mesh::GpuMesh;
use crate::units::{
    GENERATION_PAGE_X, GENERATION_PAGE_Z, RENDER_CLUSTER_BLOCKS, RENDER_CLUSTER_CHUNKS,
};
use crate::world::World;
use crate::world::coords::ChunkPos;
use crate::world::mesher;

use super::{GeometryTotals, Renderer, hiz};

mod preview;

const CLUSTER_WIDTH: usize = RENDER_CLUSTER_BLOCKS;
const CLUSTER_DEPTH: usize = RENDER_CLUSTER_BLOCKS;
const CLUSTER_CHUNKS: i32 = RENDER_CLUSTER_CHUNKS as i32;

/// Follow the mesh LOD so distant regions need fewer depth queries, but cap the
/// box at 64 blocks: coarser cells also keep more hidden geometry on screen.
fn cull_edge(step: i32) -> usize {
    16 * step.clamp(1, 4) as usize
}
/// 姣忓抚鏈€澶氱儤鐒欏灏戜釜鍖哄潡鐨勭綉鏍?
const MESH_BUDGET_CHUNKS: usize = 4;
const MESH_TIME_BUDGET: Duration = Duration::from_millis(3);

/// 姣忕皣鍘熺偣 uniform锛坓roup 2锛?
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct ClusterOrigin {
    origin: [i32; 4],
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

    /// 鑱氱皣鍘熺偣锛堜笘鐣屽潗鏍囷級
    fn origin(self) -> [i32; 3] {
        [
            self.x * CLUSTER_CHUNKS * GENERATION_PAGE_X as i32,
            0,
            self.z * CLUSTER_CHUNKS * GENERATION_PAGE_Z as i32,
        ]
    }
}

// 鍗曟鎵弿鍙€冭檻鍙儤鐒欑殑鑱氱皣锛岄伩鍏嶆湭鍔犺浇鏃跺弽澶嶆悳绱㈠悓涓€鐗囧尯鍩熴€?
fn nearest_ready_cluster(
    center: ClusterPos,
    keep_dist_blocks: f32,
    mut is_ready: impl FnMut(ClusterPos) -> bool,
) -> Option<ClusterPos> {
    let rings = keep_dist_blocks / RENDER_CLUSTER_BLOCKS as f32;
    let radius = rings as i32;
    let max_d2 = rings * rings;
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
    /// 聚簇原点（世界整数坐标）。
    pub(super) origin: [i32; 3],
    /// 相对聚簇原点的包围盒；渲染时再减去相机整数锚点，避免大坐标 f32 抖动。
    pub(super) min_local: Vec3,
    pub(super) max_local: Vec3,
    quads: u32,
    faces: u32,
    /// 鏋勫缓鏃剁敤鐨?LOD 姝ラ暱锛堢浉鏈虹Щ鍔ㄥ悗鍙兘杩囨湡锛?
    step: i32,
    /// 璇ヨ仛绨囧嚑浣曢噷鐨勭┖娲炴暟锛堣嚜妫€鐢級
    holes: u32,
    pub(super) sections: Vec<SectionDraw>,
}

/// 涓€涓潪绌哄墧闄ゅ崟鍏冨湪鏈皣鍗犱竴娈佃繛缁储寮曪紝鍙笌鐩搁偦鍙娈靛悎骞舵彁浜ゃ€?
pub(super) struct SectionDraw {
    pub(super) index_start: u32,
    pub(super) index_count: u32,
    pub(super) min_local: Vec3,
    pub(super) max_local: Vec3,
    pub(super) id: hiz::Id,
}

impl ClusterMesh {
    pub(super) fn relative_offset(&self, anchor: [i32; 3]) -> Vec3 {
        Vec3::new(
            (i64::from(self.origin[0]) - i64::from(anchor[0])) as f32,
            (i64::from(self.origin[1]) - i64::from(anchor[1])) as f32,
            (i64::from(self.origin[2]) - i64::from(anchor[2])) as f32,
        )
    }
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

/// 姝ｅ湪鎷艰鐨勮仛绨?
pub(super) struct PartialCluster {
    vertices: Vec<Vertex>,
    cell_indices: Vec<Vec<u32>>,
    min_local: Vec3,
    max_local: Vec3,
    meshed: [bool; (CLUSTER_CHUNKS * CLUSTER_CHUNKS) as usize],
    left: usize,
    quads: u32,
    faces: u32,
    /// 鏈鎷艰浣跨敤鐨?LOD 姝ラ暱
    step: i32,
    holes: u32,
}

impl PartialCluster {
    fn append_mesh(&mut self, idx: usize, data: mesher::MeshData) {
        if !data.is_empty() {
            let base = self.vertices.len() as u32;
            self.vertices.extend_from_slice(&data.vertices);
            self.quads += data.quads;
            self.faces += data.faces;
            self.holes += data.holes;
            let mut indices = data.indices.as_slice();
            for (layer, count) in data.section_counts.into_iter().enumerate() {
                if count == 0 { continue; }
                let (section, rest) = indices.split_at(count as usize);
                self.append_section(idx, layer, base, section);
                indices = rest;
            }
        }
        self.meshed[idx] = true;
        self.left -= 1;
    }

    fn new(step: i32, height: usize) -> Self {
        let edge = cull_edge(step);
        Self {
            vertices: Vec::with_capacity(16 * 1024),
            cell_indices: vec![Vec::new(); CLUSTER_WIDTH.div_ceil(edge) * CLUSTER_DEPTH.div_ceil(edge) * height.div_ceil(edge)],
            min_local: Vec3::splat(f32::MAX),
            max_local: Vec3::splat(f32::MIN),
            meshed: [false; (CLUSTER_CHUNKS * CLUSTER_CHUNKS) as usize],
            left: (CLUSTER_CHUNKS * CLUSTER_CHUNKS) as usize,
            quads: 0,
            faces: 0,
            step,
            holes: 0,
        }
    }

    pub(super) fn byte_size(&self) -> usize {
        self.vertices.capacity() * std::mem::size_of::<Vertex>()
            + self
                .cell_indices
                .iter()
                .map(|v| v.capacity() * std::mem::size_of::<u32>())
                .sum::<usize>()
    }

    fn append_section(&mut self, chunk_idx: usize, layer: usize, base: u32, indices: &[u32]) {
        // Use the owning voxel section, not vertex positions: boundary faces may lie
        // exactly on the next cell's plane. Chunk indices are local even at negative origins.
        let edge = cull_edge(self.step);
        let x = chunk_idx % CLUSTER_CHUNKS as usize * GENERATION_PAGE_X / edge;
        let z = chunk_idx / CLUSTER_CHUNKS as usize * GENERATION_PAGE_Z / edge;
        let y = layer * mesher::SECTION_HEIGHT / edge;
        let cell = (y * CLUSTER_DEPTH.div_ceil(edge) + z) * CLUSTER_WIDTH.div_ceil(edge) + x;
        self.cell_indices[cell].extend(indices.iter().map(|i| i + base));
    }

    fn pack_cells(&mut self, origin: [i32; 3]) -> (Vec<u32>, Vec<SectionDraw>) {
        let mut indices = Vec::with_capacity(self.cell_indices.iter().map(Vec::len).sum());
        let mut sections = Vec::new();
        for mut cell in self.cell_indices.drain(..).filter(|v| !v.is_empty()) {
            let id = section_bounds(&self.vertices, &cell, origin);
            let [min_local, max_local] = id.map(|p| {
                Vec3::from_array(std::array::from_fn(|axis| (p[axis] - origin[axis]) as f32))
            });
            self.min_local = self.min_local.min(min_local);
            self.max_local = self.max_local.max(max_local);
            sections.push(SectionDraw {
                index_start: indices.len() as u32,
                index_count: cell.len() as u32,
                min_local,
                max_local,
                id,
            });
            indices.append(&mut cell);
        }
        (indices, sections)
    }
}

impl Renderer {
    /// 宸茬儤鐒欏嚑浣曠殑鍚堝苟缁熻锛?鍥涜竟褰㈡暟, 鍗曚綅闈㈡暟, 鑱氱皣鏁? 绌烘礊鏁?
    pub fn geometry_totals(&self) -> GeometryTotals {
        let mut t = GeometryTotals::default();
        for cluster in self.clusters.values().flatten() {
            t.quads += cluster.quads as u64;
            t.faces += cluster.faces as u64;
            t.holes += cluster.holes as u64;
            t.step_count(cluster.step);
        }
        // 璐績鍚堝苟鍚庢瘡涓洓杈瑰舰鍥哄畾 4 椤剁偣 / 6 绱㈠紩銆?
        t.vertices = t.quads * 4;
        t.indices = t.quads * 6;
        t.clusters = self.clusters.len();
        t
    }

    /// 姣忓抚璋冪敤锛氬嵏杞借繙澶勮仛绨囷紝鎸夐绠楃儤鐒欏尯鍧楋紝鍑戞弧涓€涓仛绨囧氨涓婁紶銆?
    ///
    /// - `detail_radius`锛氬尯鍧楀崐寰勶紝浠ュ唴鏄?step=1 鐨勫叏缁嗚妭
    /// - `load_radius`锛氬尯鍧楀崐寰勶紝LOD 涓€鐩撮摵鍒拌繖閲?
    pub fn update(
        &mut self,
        gpu: &GpuContext,
        world: &World,
        refined: &[ChunkPos],
        camera_chunk: ChunkPos,
        detail_radius_blocks: i32,
        load_radius_blocks: i32,
    ) {
        let deadline = Instant::now() + MESH_TIME_BUDGET;
        self.mesh_build_ms = 0.0;
        self.upload_ms = 0.0;
        self.upload_bytes = 0;
        let center = ClusterPos::from_chunk(camera_chunk);
        let layout = LodLayout::from_block_radii(detail_radius_blocks, load_radius_blocks);
        // 聚簇环距离按方块计算；渲染与生成共用同一套 LOD 布局。
        let chunk_dist = |cp: &ClusterPos| {
            cluster_ring_distance_blocks((cp.x, cp.z), (center.x, center.z))
        };

        // 聚簇边长 64 方块，中心到最远角约 45 方块；再给加载多铺的一圈留余量。
        let margin = 3.0 * GENERATION_PAGE_X as f32;
        let keep_dist = (load_radius_blocks as f32 - margin)
            .max(RENDER_CLUSTER_BLOCKS as f32);
        let in_range = |cp: &ClusterPos| chunk_dist(cp) <= keep_dist;

        // 鍗歌浇杩滃锛涚浉鏈虹Щ鍔ㄥ鑷?LOD 姝ラ暱鍙樺寲鐨勮仛绨囦篃瑕侀噸寤恒€?
        //
        // 閲嶅缓鏃朵笉鑳界洿鎺ヤ涪鈥斺€斾竴涓仛绨囪 16 涓尯鍧椼€佹瘡甯у彧鐑?4 涓紝
        // 涓棿鑷冲皯 4 甯ч偅鐗囧湴褰㈡槸绌虹殑銆傛墍浠ュ厛鎶婃棫鍑犱綍鏀捐繘 `retired`锛?
        // 鏂板嚑浣曚笂浼犳椂鍐嶄涪鎺夈€?
        self.stale_clusters.clear();
        // A refined column can change boundary faces and AO in neighboring clusters.
        for pos in refined {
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
                            != layout.step_hysteretic_blocks(Some(m.step), chunk_dist(cp)) =>
                    {
                        Some(*cp)
                    }
                    _ => None,
                }
            }));
        let mut shadows_stale = false;
        for cp in self.stale_clusters.drain(..) {
            if let Some(Some(m)) = self.clusters.remove(&cp) {
                if in_range(&cp) {
                    self.retired.insert(cp, m);
                } else {
                    shadows_stale = true;
                }
            }
        }
        let retired_count = self.retired.len();
        self.retired.retain(|cp, _| in_range(cp));
        if self.retired.len() != retired_count {
            shadows_stale = true;
        }
        if shadows_stale {
            self.invalidate_shadows();
        }
        self.partial.retain(|cp, p| {
            in_range(cp)
                && p.step == layout.step_hysteretic_blocks(Some(p.step), chunk_dist(cp))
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
                PartialCluster::new(
                    layout.step_hysteretic_blocks(None, chunk_dist(&cp)),
                    world.height(),
                )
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
                log::warn!("宸插氨缁尯鍧?{:?} 鏈兘鐢熸垚缃戞牸", pos);
                break;
            };
            self.mesh_build_ms += build_start.elapsed().as_secs_f32() * 1000.0;

            let complete = {
                let p = self.partial.get_mut(&cp).unwrap();

                p.append_mesh(idx, data);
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
        // 鏂板嚑浣曞氨缁紝鏃?LOD 鐨勮繃娓″嚑浣曞彲浠ラ€€鍦轰簡銆?
        let replaced = self.retired.remove(&cp).is_some();
        if replaced || !p.vertices.is_empty() {
            self.invalidate_shadows();
        }
        if p.vertices.is_empty() {
            self.clusters.insert(cp, None);
            return;
        }

        let label = format!("cluster-{}-{}", cp.x, cp.z);
        let (indices, sections) = p.pack_cells(cp.origin());
        self.upload_bytes += p.vertices.len() * std::mem::size_of::<Vertex>()
            + indices.len() * std::mem::size_of::<u32>()
            + std::mem::size_of::<ClusterOrigin>();
        let mesh = GpuMesh::from_vertices_indices(&gpu.device, &label, &p.vertices, &indices);

        // 姣忕皣涓€涓師鐐?uniform锛?6 瀛楄妭锛?
        let origin = cp.origin();
        let uniform = ClusterOrigin {
            origin: [origin[0], origin[1], origin[2], 0],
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
                origin,
                min_local: p.min_local,
                max_local: p.max_local,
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
        assert_eq!(nearest_ready_cluster(center, 128.0, |_| false), None);
        assert_eq!(nearest_ready_cluster(center, 128.0, |cp| cp == outside), None);
        assert_eq!(
            nearest_ready_cluster(center, 128.0, |cp| cp == ready || cp == outside),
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
                    let mut p = PartialCluster::new(step, crate::units::DEFAULT_WORLD_HEIGHT);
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
