use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use glam::Vec3;

use crate::gpu::GpuContext;
use crate::vertex::Vertex;
use crate::lod::{LodLayout, cluster_ring_distance_blocks};
use crate::render::mesh::SharedMesh;
use crate::units::{
    GENERATION_PAGE_X, GENERATION_PAGE_Z, RENDER_CLUSTER_BLOCKS, RENDER_CLUSTER_CHUNKS,
};
use crate::world::World;
use crate::world::coords::ChunkPos;
use crate::world::mesher;

use super::{GeometryTotals, Renderer, hiz};

mod coverage;
#[cfg(test)]
mod local_update;
pub(crate) use coverage::FrameCoverage;

const CLUSTER_WIDTH: usize = RENDER_CLUSTER_BLOCKS;
const CLUSTER_DEPTH: usize = RENDER_CLUSTER_BLOCKS;
const CLUSTER_CHUNKS: i32 = RENDER_CLUSTER_CHUNKS as i32;

/// Follow the mesh LOD so distant regions need fewer depth queries, but cap the
/// box at 64 blocks: coarser cells also keep more hidden geometry on screen.
fn cull_edge(step: i32) -> usize {
    16 * step.clamp(1, 4) as usize
}
/// 跨帧累计的建网任务上限。
const MAX_MESH_IN_FLIGHT: usize = 16;
const MESH_TIME_BUDGET: Duration = Duration::from_millis(3);
const MESH_RESERVED_BYTES_LIMIT: usize = 8 * 1024 * 1024;
const UPLOAD_BUDGET_BYTES: usize = 4 * 1024 * 1024;
const UPLOAD_TIME_BUDGET: Duration = Duration::from_millis(3);

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(super) struct ClusterPos {
    x: i32,
    z: i32,
}

impl ClusterPos {
    pub(super) fn coords(self) -> (i32, i32) {
        (self.x, self.z)
    }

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

#[derive(Default)]
pub(super) struct MeshCandidates {
    view: Option<(ClusterPos, i32, i32)>,
    cursor: u64,
    // Preserve the original ring, row, column priority and deduplicate wakeups.
    queue: BTreeSet<(i32, i32, i32)>,
}

impl MeshCandidates {
    fn enqueue(&mut self, cp: ClusterPos) {
        let Some((center, _, load)) = self.view else { return };
        let dx = (cp.x - center.x).abs();
        let dz = (cp.z - center.z).abs();
        let distance = cluster_ring_distance_blocks((cp.x, cp.z), (center.x, center.z));
        if distance <= crate::lod::near_cluster_coverage_blocks(load) {
            self.queue.insert((dx.max(dz), cp.z, cp.x));
        }
    }

    fn refresh(&mut self, world: &World, center: ClusterPos, detail: i32, load: i32) {
        let view = Some((center, detail, load));
        let published = world.published_since(&mut self.cursor);
        if self.view == view && let Some(pages) = published {
            for pos in pages {
                let first = ClusterPos::from_chunk(ChunkPos::new(pos.x - 1, pos.z - 1));
                let last = ClusterPos::from_chunk(ChunkPos::new(pos.x + 1, pos.z + 1));
                for z in first.z..=last.z {
                    for x in first.x..=last.x {
                        self.enqueue(ClusterPos { x, z });
                    }
                }
            }
            return;
        }
        self.view = view;
        self.queue.clear();
        let radius = crate::lod::near_cluster_coverage_blocks(load) as i32 / CLUSTER_WIDTH as i32;
        for z in center.z - radius..=center.z + radius {
            for x in center.x - radius..=center.x + radius {
                self.enqueue(ClusterPos { x, z });
            }
        }
    }

    fn next_ready(
        &mut self,
        mut ready: impl FnMut(ClusterPos) -> Option<usize>,
    ) -> Option<(ClusterPos, usize)> {
        while let Some(&(_, z, x)) = self.queue.first() {
            let cp = ClusterPos { x, z };
            if let Some(idx) = ready(cp) {
                // Keep the candidate for the next page or a budget retry.
                return Some((cp, idx));
            }
            self.queue.pop_first();
        }
        None
    }
}

pub(super) struct ClusterMesh {
    pub(super) mesh: SharedMesh,
    /// 共享原点 storage buffer 的实例槽位。
    pub(super) origin_slot: u32,
    /// 聚簇原点（世界整数坐标）。
    pub(super) origin: [i32; 3],
    /// 相对聚簇原点的包围盒；渲染时再减去相机整数锚点，避免大坐标 f32 抖动。
    pub(super) min_local: Vec3,
    pub(super) max_local: Vec3,
    vertex_count: u32,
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
    pub(super) translucent_start: u32,
    pub(super) translucent_count: u32,
    pub(super) water_start: u32,
    pub(super) water_count: u32,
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
        let vertex = &vertices[i as usize];
        let p = vertex.pos;
        // GPU-driven corners may reach outside the root section or even the root chunk.
        let upper = if vertex.is_model_corner() {
            crate::world::block::StateId::from_slot((vertex.packed >> Vertex::BLOCK_SHIFT) as u16)
                .expect("registered mesh placement")
                .resolve()
                .model
                .cells
                .map(u16::from)
        } else {
            [0; 3]
        };
        for axis in 0..3 {
            lo[axis] = lo[axis].min(p[axis]);
            hi[axis] = hi[axis].max(p[axis] + upper[axis]);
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
    pending: [bool; (CLUSTER_CHUNKS * CLUSTER_CHUNKS) as usize],
    left: usize,
    quads: u32,
    faces: u32,
    /// 鏈鎷艰浣跨敤鐨?LOD 姝ラ暱
    step: i32,
    epoch: u64,
    holes: u32,
}

pub(super) struct PendingUpload {
    pub(super) cp: ClusterPos,
    pub(super) partial: PartialCluster,
}

pub(super) struct ClusterMeshResult {
    cp: ClusterPos,
    epoch: u64,
    idx: usize,
    data: mesher::MeshData,
    reserved_bytes: usize,
    build_ms: f32,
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

    fn new(step: i32, height: usize, epoch: u64) -> Self {
        let edge = cull_edge(step);
        Self {
            vertices: Vec::with_capacity(16 * 1024),
            cell_indices: vec![Vec::new(); CLUSTER_WIDTH.div_ceil(edge) * CLUSTER_DEPTH.div_ceil(edge) * height.div_ceil(edge)],
            min_local: Vec3::splat(f32::MAX),
            max_local: Vec3::splat(f32::MIN),
            meshed: [false; (CLUSTER_CHUNKS * CLUSTER_CHUNKS) as usize],
            pending: [false; (CLUSTER_CHUNKS * CLUSTER_CHUNKS) as usize],
            left: (CLUSTER_CHUNKS * CLUSTER_CHUNKS) as usize,
            quads: 0,
            faces: 0,
            step,
            epoch,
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

    fn pack_cells(&mut self, origin: [i32; 3]) -> (Vec<u32>, Vec<SectionDraw>, u32, u32) {
        let mut indices = Vec::with_capacity(self.cell_indices.iter().map(Vec::len).sum());
        let mut sections = Vec::new();
        let mut translucent = Vec::new();
        let mut water = Vec::new();
        for mut cell in self.cell_indices.drain(..).filter(|v| !v.is_empty()) {
            let id = section_bounds(&self.vertices, &cell, origin);
            let [min_local, max_local] = id.map(|p| {
                Vec3::from_array(std::array::from_fn(|axis| (p[axis] - origin[axis]) as f32))
            });
            self.min_local = self.min_local.min(min_local);
            self.max_local = self.max_local.max(max_local);
            let translucent_start = translucent.len() as u32;
            let water_start = water.len() as u32;
            super::mesh::split_transparent(
                &self.vertices,
                &mut cell,
                &mut translucent,
                &mut water,
            );
            sections.push(SectionDraw {
                translucent_start,
                translucent_count: translucent.len() as u32 - translucent_start,
                water_start,
                water_count: water.len() as u32 - water_start,
                index_start: indices.len() as u32,
                index_count: cell.len() as u32,
                min_local,
                max_local,
                id,
            });
            indices.append(&mut cell);
        }
        let opaque_count = indices.len() as u32;
        let translucent_count = translucent.len() as u32;
        for section in &mut sections {
            section.translucent_start += opaque_count;
            section.water_start += opaque_count + translucent_count;
        }
        indices.append(&mut translucent);
        indices.append(&mut water);
        (indices, sections, opaque_count, translucent_count)
    }
}

impl Renderer {
    /// 宸茬儤鐒欏嚑浣曠殑鍚堝苟缁熻锛?鍥涜竟褰㈡暟, 鍗曚綅闈㈡暟, 鑱氱皣鏁? 绌烘礊鏁?
    pub fn geometry_totals(&self) -> GeometryTotals {
        let mut t = GeometryTotals::default();
        for cluster in self.clusters.values().flatten() {
            t.quads += cluster.quads as u64;
            t.vertices += u64::from(cluster.vertex_count);
            t.indices += u64::from(cluster.mesh.index_count);
            t.faces += cluster.faces as u64;
            t.holes += cluster.holes as u64;
            t.step_count(cluster.step);
        }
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
        mesh_budget: usize,
        detail_radius_blocks: i32,
        load_radius_blocks: i32,
    ) {
        let previous_generation = self.geometry_generation;
        let deadline = Instant::now() + MESH_TIME_BUDGET;
        self.mesh_build_ms = 0.0;
        self.upload_ms = 0.0;
        self.upload_bytes = 0;
        self.drain_mesh_results();
        let center = ClusterPos::from_chunk(camera_chunk);
        let layout = LodLayout::from_block_radii(detail_radius_blocks, load_radius_blocks);
        let chunk_dist = |cp: &ClusterPos| {
            cluster_ring_distance_blocks((cp.x, cp.z), (center.x, center.z))
        };

        let keep_dist = crate::lod::near_cluster_coverage_blocks(load_radius_blocks);
        let in_range = |cp: &ClusterPos| chunk_dist(cp) <= keep_dist;

        self.mesh_candidates.refresh(world, center, detail_radius_blocks, load_radius_blocks);
        self.stale_clusters.clear();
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
        let mut geometry_changed = false;
        for cp in self.stale_clusters.drain(..) {
            self.mesh_candidates.enqueue(cp);
            self.pending_uploads.retain(|upload| upload.cp != cp);
            if let Some(Some(m)) = self.clusters.remove(&cp) {
                if in_range(&cp) {
                    self.retired.insert(cp, m);
                } else {
                    self.cluster_pool.retire_mesh(m.mesh, self.cluster_frame);
                    self.origin_slots.free(m.origin_slot);
                    self.near_dirty_clusters.insert((cp.x, cp.z));
                    geometry_changed = true;
                    shadows_stale = true;
                }
            }
        }
        if geometry_changed {
            self.mark_geometry_changed();
        }
        let out_of_range: Vec<ClusterPos> = self
            .retired
            .keys()
            .copied()
            .filter(|cp| !in_range(cp))
            .collect();
        for cp in out_of_range {
            if let Some(old) = self.retired.remove(&cp) {
                self.cluster_pool.retire_mesh(old.mesh, self.cluster_frame);
                self.origin_slots.free(old.origin_slot);
                self.near_dirty_clusters.insert((cp.x, cp.z));
                self.mark_geometry_changed();
                shadows_stale = true;
            }
        }
        if shadows_stale {
            self.invalidate_shadows();
        }
        self.partial.retain(|cp, p| {
            in_range(cp)
                && p.step == layout.step_hysteretic_blocks(Some(p.step), chunk_dist(cp))
        });
        self.pending_uploads.retain(|upload| {
            in_range(&upload.cp)
                && upload.partial.step
                    == layout.step_hysteretic_blocks(
                        Some(upload.partial.step),
                        chunk_dist(&upload.cp),
                    )
        });

        let available = MAX_MESH_IN_FLIGHT.saturating_sub(self.mesh_in_flight);
        for i in 0..mesh_budget.min(available) {
            if i > 0 && Instant::now() >= deadline {
                break;
            }
            let Some((cp, idx)) = self.mesh_candidates.next_ready(|cp| {
                if self.clusters.contains_key(&cp)
                    || self.pending_uploads.iter().any(|upload| upload.cp == cp)
                {
                    return None;
                }
                let idx = match self.partial.get(&cp) {
                    Some(p) => p.meshed.iter().zip(&p.pending)
                        .position(|(&done, &pending)| !done && !pending)?,
                    None => 0,
                };
                let pos = cp.chunk_at(idx);
                (world.slot(pos).is_some() && world.has_neighbors(pos)).then_some(idx)
            }) else {
                break;
            };

            let step = match self.partial.get(&cp) {
                Some(p) => p.step,
                None => {
                    let step = layout.step_hysteretic_blocks(None, chunk_dist(&cp));
                    self.next_epoch = self.next_epoch.wrapping_add(1);
                    self.partial.insert(
                        cp,
                        PartialCluster::new(step, world.height(), self.next_epoch),
                    );
                    step
                }
            };

            let pos = cp.chunk_at(idx);
            let origin = cp.origin();
            let snapshot_start = Instant::now();
            let Some(snapshot) = mesher::snapshot(world, pos, origin, step) else {
                log::warn!("聚簇快照构建失败: {pos:?}");
                break;
            };
            self.mesh_build_ms += snapshot_start.elapsed().as_secs_f32() * 1000.0;
            let reserved_bytes = mesher::snapshot_bytes(&snapshot);
            if self.mesh_reserved_bytes > 0
                && self.mesh_reserved_bytes + reserved_bytes > MESH_RESERVED_BYTES_LIMIT
            {
                break;
            }
            let epoch = self.partial.get(&cp).map_or(0, |p| p.epoch);
            self.partial.get_mut(&cp).unwrap().pending[idx] = true;
            self.mesh_reserved_bytes += reserved_bytes;
            self.mesh_reserved_peak_bytes = self
                .mesh_reserved_peak_bytes
                .max(self.mesh_reserved_bytes);
            self.mesh_in_flight += 1;

            let tx = self.mesh_tx.clone();
            let greedy = self.greedy;
            rayon::spawn(move || {
                let build_start = Instant::now();
                let data = mesher::build_snapshot(&snapshot, greedy);
                let build_ms = build_start.elapsed().as_secs_f32() * 1000.0;
                let _ = tx.send(ClusterMeshResult {
                    cp,
                    epoch,
                    idx,
                    data,
                    reserved_bytes,
                    build_ms,
                });
            });
        }

        let upload_start = Instant::now();
        let mut uploaded_any = false;
        let mut upload_encoder = None;
        loop {
            if uploaded_any {
                if upload_start.elapsed() >= UPLOAD_TIME_BUDGET {
                    break;
                }
                if self.upload_bytes >= UPLOAD_BUDGET_BYTES {
                    break;
                }
            }
            let Some((index, _)) = self
                .pending_uploads
                .iter()
                .enumerate()
                .min_by(|(_, a), (_, b)| {
                    chunk_dist(&a.cp).total_cmp(&chunk_dist(&b.cp))
                })
            else {
                break;
            };
            let estimated = self.pending_uploads[index].partial.byte_size();
            if self.upload_bytes > 0 && self.upload_bytes + estimated > UPLOAD_BUDGET_BYTES {
                break;
            }
            let pending = self.pending_uploads.remove(index).unwrap();
            let encoder = upload_encoder.get_or_insert_with(|| {
                gpu.device
                    .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                        label: Some("cluster-upload-encoder"),
                    })
            });
            let start = Instant::now();
            self.upload_cluster_staged(gpu, encoder, pending.cp, pending.partial);
            self.upload_ms += start.elapsed().as_secs_f32() * 1000.0;
            uploaded_any = true;
        }
        if let Some(encoder) = upload_encoder {
            self.mesh_upload_belt.finish_and_recall_on_submit(&encoder);
            gpu.queue.submit(std::iter::once(encoder.finish()));
        }
        if self.geometry_generation != previous_generation {
            let coverage = self.clusters.iter()
                .filter_map(|(cp, mesh)| mesh.as_ref().map(|_| cp))
                .chain(self.retired.keys())
                .map(|cp| (cp.x, cp.z))
                .collect();
            self.near_clusters = std::sync::Arc::new(coverage);
            self.near_changed = true;
        }
    }

    fn drain_mesh_results(&mut self) {
        let mut results = Vec::new();
        {
            let rx = self.mesh_rx.lock().expect("mesh result channel poisoned");
            while let Ok(result) = rx.try_recv() {
                results.push(result);
            }
        }
        let mut completed = Vec::new();
        for result in results {
            self.mesh_in_flight = self.mesh_in_flight.saturating_sub(1);
            self.mesh_reserved_bytes = self
                .mesh_reserved_bytes
                .saturating_sub(result.reserved_bytes);
            self.mesh_build_ms += result.build_ms;
            let Some(p) = self.partial.get_mut(&result.cp) else {
                continue;
            };
            if p.epoch != result.epoch || !p.pending[result.idx] {
                continue;
            }
            p.pending[result.idx] = false;
            p.append_mesh(result.idx, result.data);
            if p.left == 0 {
                completed.push(result.cp);
            }
        }
        for cp in completed {
            if let Some(partial) = self.partial.remove(&cp) {
                self.pending_uploads.push_back(PendingUpload { cp, partial });
            }
        }
    }

    fn upload_cluster_staged(
        &mut self,
        gpu: &GpuContext,
        encoder: &mut wgpu::CommandEncoder,
        cp: ClusterPos,
        mut p: PartialCluster,
    ) {
        let uploaded = if p.vertices.is_empty() {
            None
        } else {
            let (indices, sections, opaque_count, translucent_count) = p.pack_cells(cp.origin());
            let Some(mesh) = self.cluster_pool.allocate_mesh_staged(
                &gpu.device,
                &mut self.mesh_upload_belt,
                encoder,
                &p.vertices,
                &indices,
                opaque_count,
                translucent_count,
            ) else {
                self.mesh_candidates.enqueue(cp);
                log::warn!("聚簇 {cp:?} 超出共享页大小，跳过上传");
                return;
            };
            Some((mesh, sections))
        };
        self.commit_cluster(cp, p, uploaded);
    }

    fn commit_cluster(
        &mut self,
        cp: ClusterPos,
        p: PartialCluster,
        uploaded: Option<(SharedMesh, Vec<SectionDraw>)>,
    ) {
        self.mark_geometry_changed();
        self.near_dirty_clusters.insert((cp.x, cp.z));
        if let Some(old) = self.retired.remove(&cp) {
            self.cluster_pool.retire_mesh(old.mesh, self.cluster_frame);
            self.origin_slots.free(old.origin_slot);
            self.invalidate_shadows();
        }
        let Some((mesh, sections)) = uploaded else {
            self.clusters.insert(cp, None);
            return;
        };
        self.invalidate_shadows();
        self.upload_bytes += mesh.byte_size as usize;
        let origin = cp.origin();
        let origin_slot = self.origin_slots.alloc(origin);

        self.clusters.insert(
            cp,
            Some(ClusterMesh {
                mesh,
                origin_slot,
                origin,
                min_local: p.min_local,
                max_local: p.max_local,
                vertex_count: p.vertices.len() as u32,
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
    fn section_bounds_include_gpu_offsets_for_isolated_parts() {
        let state = crate::world::block::StateId::stone_slab(true);
        let mesh = Vertex::model_corner([2, 3, 4], state, 0);
        assert_eq!(section_bounds(&[mesh], &[0], [-4, 0, 0]), [[-2, 3, 4], [-1, 4, 5]]);
        for (key, hi) in [
            ("door", [0, 17, 0]),
            ("bench", [1, 16, 0]),
            ("bench[facing=east]", [0, 16, 1]),
        ] {
            let state = crate::world::block::StateId::from_command(key).unwrap();
            let mesh = Vertex::model_corner([15, 15, 15], state, 0);
            assert_eq!(
                section_bounds(&[mesh], &[0], [-16, 0, -16]),
                [[-1, 15, -1], hi]
            );
        }
    }

    #[test]
    fn mesh_candidates_sleep_until_neighbor_publication_and_retry_on_budget_pressure() {
        let mut world = World::new(42);
        let mut candidates = MeshCandidates::default();
        let center = ClusterPos { x: 0, z: 0 };
        candidates.refresh(&world, center, 0, 256);
        assert_eq!(candidates.next_ready(|_| None), None);
        candidates.refresh(&world, center, 0, 256);
        assert!(candidates.queue.is_empty());

        world.stream(ChunkPos::new(0, 0), 0, 0, 1, 0, Instant::now() + Duration::from_secs(5));
        candidates.refresh(&world, center, 0, 256);
        assert_eq!(candidates.queue.len(), 4);
        let diagonal = ClusterPos { x: -1, z: -1 };
        for _ in 0..2 {
            assert_eq!(
                candidates.next_ready(|cp| (cp == diagonal).then_some(0)),
                Some((diagonal, 0))
            );
        }
        candidates.refresh(&world, diagonal, 0, 256);
        assert_eq!(candidates.next_ready(|_| Some(0)), Some((diagonal, 0)));
        assert!(candidates.queue.len() > 4);
    }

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
                    let mut p = PartialCluster::new(step, crate::units::DEFAULT_WORLD_HEIGHT, 0);
                    for chunk in 0..16 {
                        for layer in 0..32 {
                            let (x, y, z) = ((chunk % 4 * 16) as u16, (layer * 16) as u16, (chunk / 4 * 16) as u16);
                            let base = p.vertices.len() as u32;
                            p.vertices.extend([[x,y,z], [x+16,y+16,z], [x,y,z+16]].map(|pos| Vertex::new(pos, 2, 4, crate::world::block::STONE, 4)));
                            p.append_section(chunk, layer, base, &[0,1,2]);
                        }
                    }
                    let (mut indices, cells, _, _) = p.pack_cells(origin);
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

    #[test]
    fn pack_cells_partitions_opaque_translucent_and_water_in_contiguous_order() {
        use crate::world::block;
        let mut p = PartialCluster::new(1, crate::units::DEFAULT_WORLD_HEIGHT, 0);
        for (i, id) in [
            block::WATER,
            block::GLASS,
            block::AIR,
            block::STONE,
            block::SHORT_GRASS,
            block::OAK_LEAVES,
            block::LAVENDER,
        ]
        .into_iter()
        .enumerate()
        {
            let base = p.vertices.len() as u32;
            let x = (i * 2) as u16;
            p.vertices.extend(
                [[x, 4, 0], [x + 1, 4, 0], [x, 4, 1]].map(|pos| Vertex::new(pos, 2, 4, id, 1)),
            );
            p.append_section(0, 0, base, &[0, 1, 2]);
        }
        let (indices, sections, opaque_count, translucent_count) = p.pack_cells([0, 0, 0]);
        assert_eq!(indices, [9, 10, 11, 15, 16, 17, 3, 4, 5, 0, 1, 2]);
        assert_eq!(opaque_count, 6);
        assert_eq!(translucent_count, 3);
        assert_eq!(sections.len(), 1);
        let sec = &sections[0];
        assert_eq!((sec.index_start, sec.index_count), (0, 6));
        assert_eq!((sec.translucent_start, sec.translucent_count), (6, 3));
        assert_eq!((sec.water_start, sec.water_count), (9, 3));
    }
}
