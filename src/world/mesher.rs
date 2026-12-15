//! 近景与远景都从实心区间提取外露面；近景仅对外露面计算逐体素 AO。

use crate::vertex::Vertex;
use crate::world::World;
use crate::world::block::{self, BlockId};
use crate::world::chunk::Chunk;
use crate::world::coords::{GENERATION_PAGE_X, GENERATION_PAGE_Z, ChunkPos};
use crate::world::surface::{SolidSpan, SurfaceChunk};

pub const SECTION_HEIGHT: usize = crate::units::VOXEL_SECTION_HEIGHT;

pub struct MeshData {
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u32>,
    pub section_counts: Vec<u32>,
    pub quads: u32,
    /// 贪心合并前的单位面数。
    pub faces: u32,
    /// LOD 中请求但未被输出矩形覆盖的单位面数。
    pub holes: u32,
}

/// 建网输出拥有的纵向半开范围；暴露判定仍查询完整邻域。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct YRange {
    pub start: usize,
    pub end: usize,
}

impl YRange {
    pub fn full(height: usize) -> Self {
        Self {
            start: 0,
            end: height,
        }
    }

    pub const fn new(start: usize, end: usize) -> Option<Self> {
        if start < end {
            Some(Self { start, end })
        } else {
            None
        }
    }

    pub fn contains(self, y: usize) -> bool {
        y >= self.start && y < self.end
    }
}

impl MeshData {
    pub fn is_empty(&self) -> bool {
        self.indices.is_empty()
    }

    pub fn triangle_count(&self) -> usize {
        self.indices.len() / 3
    }
}

struct Face {
    dir: [i32; 3],
    corners: [[i32; 3]; 4],
    normal_axis: usize,
    axes: (usize, usize),
}

// 顺序与着色器里的 face_normal / face_uv 一致。
const FACES: [Face; 6] = [
    Face {
        dir: [1, 0, 0],
        corners: [[1, 0, 1], [1, 0, 0], [1, 1, 0], [1, 1, 1]],
        normal_axis: 0,
        axes: (2, 1),
    },
    Face {
        dir: [-1, 0, 0],
        corners: [[0, 0, 0], [0, 0, 1], [0, 1, 1], [0, 1, 0]],
        normal_axis: 0,
        axes: (2, 1),
    },
    Face {
        dir: [0, 1, 0],
        corners: [[0, 1, 1], [1, 1, 1], [1, 1, 0], [0, 1, 0]],
        normal_axis: 1,
        axes: (0, 2),
    },
    Face {
        dir: [0, -1, 0],
        corners: [[0, 0, 0], [1, 0, 0], [1, 0, 1], [0, 0, 1]],
        normal_axis: 1,
        axes: (0, 2),
    },
    Face {
        dir: [0, 0, 1],
        corners: [[0, 0, 1], [1, 0, 1], [1, 1, 1], [0, 1, 1]],
        normal_axis: 2,
        axes: (0, 1),
    },
    Face {
        dir: [0, 0, -1],
        corners: [[1, 0, 0], [0, 0, 0], [0, 1, 0], [1, 1, 0]],
        normal_axis: 2,
        axes: (0, 1),
    },
];

#[derive(Clone, Copy, PartialEq, Eq)]
struct QuadKey {
    block: BlockId,
    ao: [u8; 4],
}

impl QuadKey {
    fn new(id: BlockId) -> Self {
        Self {
            block: id,
            ao: [4; 4],
        }
    }
}

struct MeshBuilder {
    data: MeshData,
    section_indices: Vec<Vec<u32>>,
    base: [i32; 3],
    greedy: bool,
    height: usize,
}

impl MeshBuilder {
    fn new(base: [i32; 3], greedy: bool, height: usize) -> Self {
        let sections = height.div_ceil(SECTION_HEIGHT);
        Self {
            data: MeshData {
                vertices: Vec::with_capacity(1024),
                indices: Vec::with_capacity(1536),
                section_counts: vec![0; sections],
                quads: 0,
                faces: 0,
                holes: 0,
            },
            section_indices: vec![Vec::new(); sections],
            base,
            greedy,
            height,
        }
    }

    fn height(&self) -> usize {
        self.height
    }

    fn emit_plane(
        &mut self,
        face_index: usize,
        plane: i32,
        v_start: usize,
        width: usize,
        mask: &mut [Option<QuadKey>],
    ) {
        let face = &FACES[face_index];
        let (au, av) = face.axes;
        let rows = mask.len() / width;
        let idx = |u, v| v * width + u;
        for v in 0..rows {
            let mut u = 0;
            while u < width {
                let Some(key) = mask[idx(u, v)] else {
                    u += 1;
                    continue;
                };
                let (mut du, mut dv) = (1, 1);
                if self.greedy {
                    while u + du < width && mask[idx(u + du, v)] == Some(key) {
                        du += 1;
                    }
                    while v + dv < rows
                        && (av != 1 || (v_start + v + dv) / SECTION_HEIGHT == (v_start + v) / SECTION_HEIGHT)
                        && (u..u + du).all(|x| mask[idx(x, v + dv)] == Some(key)) {
                        dv += 1;
                    }
                }
                for row in v..v + dv {
                    let start = idx(u, row);
                    mask[start..start + du].fill(None);
                }

                let base_index = self.data.vertices.len() as u32;
                let area = (du * dv).min(255) as u8;
                for (i, corner) in face.corners.iter().enumerate() {
                    let mut p = self.base;
                    p[face.normal_axis] += plane;
                    p[au] += u as i32 + corner[au] * du as i32;
                    p[av] += (v_start + v) as i32 + corner[av] * dv as i32;
                    self.data.vertices.push(Vertex::new(
                        p.map(|value| value as u16),
                        face_index as u32,
                        key.ao[i],
                        key.block,
                        area,
                    ));
                }
                let order = if key.ao[0] + key.ao[2] > key.ao[1] + key.ao[3] {
                    [0, 1, 2, 0, 2, 3]
                } else {
                    [1, 2, 3, 1, 3, 0]
                };
                // A top face on a section boundary belongs to the voxel below it.
                let y = if face.normal_axis == 1 {
                    (plane - face.dir[1].max(0)) as usize
                } else {
                    v_start + v
                };
                self.section_indices[y / SECTION_HEIGHT].extend(order.map(|i| base_index + i));
                self.data.quads += 1;
                self.data.faces += (du * dv) as u32;
                u += du;
            }

        }
    }

    fn finish(mut self) -> MeshData {
        self.data.indices.reserve(self.data.quads as usize * 6);
        for (count, indices) in self.data.section_counts.iter_mut().zip(self.section_indices) {
            *count = indices.len() as u32;
            self.data.indices.extend(indices);
        }
        self.data
    }
}

/// 缺少邻居时暂不生成网格，避免边界误判和 AO 接缝。
pub fn build_mesh(
    world: &World,
    pos: ChunkPos,
    greedy: bool,
    origin: [i32; 3],
    step: i32,
) -> Option<MeshData> {
    build_mesh_range(world, pos, greedy, origin, step, YRange::full(world.height()))
}

pub fn build_mesh_range(
    world: &World,
    pos: ChunkPos,
    greedy: bool,
    origin: [i32; 3],
    step: i32,
    range: YRange,
) -> Option<MeshData> {
    if !world.has_neighbors(pos) {
        return None;
    }
    build_loaded_mesh_range(world, pos, greedy, origin, step, range)
}

/// In a complete finite world, missing neighbors are exterior air, not pending chunks.
pub(crate) fn build_loaded_mesh(
    world: &World,
    pos: ChunkPos,
    greedy: bool,
    origin: [i32; 3],
    step: i32,
) -> Option<MeshData> {
    build_loaded_mesh_range(world, pos, greedy, origin, step, YRange::full(world.height()))
}

pub(crate) fn build_loaded_mesh_range(
    world: &World,
    pos: ChunkPos,
    greedy: bool,
    origin: [i32; 3],
    step: i32,
    range: YRange,
) -> Option<MeshData> {
    build_mesh_input(world, pos, greedy, origin, step, range)
}

trait MeshInput {
    fn height(&self) -> usize;
    fn surface(&self, pos: ChunkPos) -> Option<&SurfaceChunk>;
    fn chunk(&self, pos: ChunkPos) -> Option<&Chunk>;
    fn column(&self, wx: i32, wz: i32) -> &[SolidSpan];
    fn block_at_local(&self, pos: ChunkPos, x: usize, y: usize, z: usize) -> BlockId;
}

impl MeshInput for World {
    fn height(&self) -> usize {
        self.height()
    }

    fn surface(&self, pos: ChunkPos) -> Option<&SurfaceChunk> {
        self.slot(pos).map(|slot| slot.surface())
    }

    fn chunk(&self, pos: ChunkPos) -> Option<&Chunk> {
        World::chunk(self, pos)
    }

    fn column(&self, wx: i32, wz: i32) -> &[SolidSpan] {
        World::column(self, wx, wz)
    }

    fn block_at_local(&self, pos: ChunkPos, x: usize, y: usize, z: usize) -> BlockId {
        self.slot(pos).map_or(block::AIR, |slot| slot.get(x, y, z))
    }
}

pub(crate) struct MeshSnapshot {
    pos: ChunkPos,
    origin: [i32; 3],
    step: i32,
    height: usize,
    surfaces: [SurfaceChunk; 9],
    center_chunk: Option<Chunk>,
}

fn snapshot_index(pos: ChunkPos, center: ChunkPos) -> Option<usize> {
    let dx = pos.x - center.x;
    let dz = pos.z - center.z;
    ((-1..=1).contains(&dx) && (-1..=1).contains(&dz))
        .then_some(((dz + 1) * 3 + dx + 1) as usize)
}

impl MeshInput for MeshSnapshot {
    fn height(&self) -> usize {
        self.height
    }

    fn surface(&self, pos: ChunkPos) -> Option<&SurfaceChunk> {
        snapshot_index(pos, self.pos).map(|index| &self.surfaces[index])
    }

    fn chunk(&self, pos: ChunkPos) -> Option<&Chunk> {
        (pos == self.pos).then_some(self.center_chunk.as_ref()).flatten()
    }

    fn column(&self, wx: i32, wz: i32) -> &[SolidSpan] {
        let pos = ChunkPos::from_block(wx, wz);
        self.surface(pos).map_or(&[], |surface| {
            surface.column(ChunkPos::local_x(wx), ChunkPos::local_z(wz))
        })
    }

    fn block_at_local(&self, pos: ChunkPos, x: usize, y: usize, z: usize) -> BlockId {
        self.surface(pos).map_or(block::AIR, |surface| surface.get(x, y, z))
    }
}

/// 复制建网所需的最小世界切片，让 CPU 建网可以离开主线程。
pub(crate) fn snapshot(
    world: &World,
    pos: ChunkPos,
    origin: [i32; 3],
    step: i32,
) -> Option<MeshSnapshot> {
    let height = world.height();
    let mut surfaces = Vec::with_capacity(9);
    for dz in -1..=1 {
        for dx in -1..=1 {
            let slot = world.slot(ChunkPos::new(pos.x + dx, pos.z + dz))?;
            surfaces.push(slot.surface().clone());
        }
    }
    let Ok(surfaces) = surfaces.try_into() else {
        return None;
    };
    Some(MeshSnapshot {
        pos,
        origin,
        step,
        height,
        surfaces,
        center_chunk: world.chunk(pos).cloned(),
    })
}

pub(crate) fn snapshot_bytes(snapshot: &MeshSnapshot) -> usize {
    snapshot
        .surfaces
        .iter()
        .map(SurfaceChunk::byte_size)
        .sum::<usize>()
        + snapshot
            .center_chunk
            .as_ref()
            .map_or(0, Chunk::byte_size)
}

pub(crate) fn build_snapshot(snapshot: &MeshSnapshot, greedy: bool) -> MeshData {
    build_mesh_input(
        snapshot,
        snapshot.pos,
        greedy,
        snapshot.origin,
        snapshot.step,
        YRange::full(snapshot.height),
    )
    .expect("snapshot 已复制完整邻域")
}

fn build_mesh_input<T: MeshInput + ?Sized>(
    input: &T,
    pos: ChunkPos,
    greedy: bool,
    origin: [i32; 3],
    step: i32,
    range: YRange,
) -> Option<MeshData> {
    let surface = input.surface(pos)?;
    let (ox, oz) = pos.origin();
    const X_EDGE_COLUMNS: usize = 2 * (GENERATION_PAGE_Z + 2);
    const COLUMN_CACHE_LEN: usize = X_EDGE_COLUMNS + 2 * GENERATION_PAGE_X;
    let mut column_cache = [&[][..]; COLUMN_CACHE_LEN];
    for z in -1..=GENERATION_PAGE_Z as i32 {
        let edge = (z + 1) as usize * 2;
        column_cache[edge] = input.column(ox - 1, oz + z);
        column_cache[edge + 1] = input.column(ox + GENERATION_PAGE_X as i32, oz + z);
    }
    for x in 0..GENERATION_PAGE_X {
        let edge = X_EDGE_COLUMNS + x * 2;
        column_cache[edge] = input.column(ox + x as i32, oz - 1);
        column_cache[edge + 1] = input.column(ox + x as i32, oz + GENERATION_PAGE_Z as i32);
    }
    let column = |x: i32, z: i32| {
        debug_assert!((-1..=GENERATION_PAGE_X as i32).contains(&x));
        debug_assert!((-1..=GENERATION_PAGE_Z as i32).contains(&z));
        if x < 0 {
            column_cache[(z + 1) as usize * 2]
        } else if x >= GENERATION_PAGE_X as i32 {
            column_cache[(z + 1) as usize * 2 + 1]
        } else if z < 0 {
            column_cache[X_EDGE_COLUMNS + x as usize * 2]
        } else {
            column_cache[X_EDGE_COLUMNS + x as usize * 2 + 1]
        }
    };
    let height = input.height();
    debug_assert!(range.end <= height, "建网范围超出世界高度");
    let mut mesh = MeshBuilder::new([ox - origin[0], -origin[1], oz - origin[2]], greedy, height);
    let step = step.max(1) as usize;
    if step == 1
        && let Some(chunk) = input.chunk(pos)
    {
        let opaque = |[x, y, z]: [i32; 3]| {
            if !(0..height as i32).contains(&y) {
                return false;
            }
            if (0..GENERATION_PAGE_X as i32).contains(&x)
                && (0..GENERATION_PAGE_Z as i32).contains(&z)
            {
                return chunk.is_opaque(x as usize, y as usize, z as usize);
            }
            let dx: i32 = if x < 0 {
                -1
            } else if x >= GENERATION_PAGE_X as i32 {
                1
            } else {
                0
            };
            let dz: i32 = if z < 0 {
                -1
            } else if z >= GENERATION_PAGE_Z as i32 {
                1
            } else {
                0
            };
            let id = input.block_at_local(
                ChunkPos::new(pos.x + dx, pos.z + dz),
                x.rem_euclid(GENERATION_PAGE_X as i32) as usize,
                y as usize,
                z.rem_euclid(GENERATION_PAGE_Z as i32) as usize,
            );
            block::info(id).is_opaque
        };
        mesh_spans_range(&mut mesh, surface, step, column, Some(&opaque), range);
    } else {
        mesh_spans_range(&mut mesh, surface, step, column, None, range);
    }
    Some(mesh.finish())
}

fn exposed_key(
    direction: usize,
    id: BlockId,
    plane: i32,
    u: usize,
    v: usize,
    opaque: Option<&dyn Fn([i32; 3]) -> bool>,
) -> QuadKey {
    let mut key = QuadKey::new(id);
    if let Some(opaque) = opaque {
        let face = &FACES[direction];
        let (au, av) = face.axes;
        let mut p = [0; 3];
        p[face.normal_axis] = plane + face.dir[face.normal_axis].min(0);
        p[au] = u as i32;
        p[av] = v as i32;
        for (i, corner) in face.corners.iter().enumerate() {
            let mut a = p;
            let mut b = p;
            a[au] += 2 * corner[au] - 1;
            b[av] += 2 * corner[av] - 1;
            let mut c = a;
            c[av] = b[av];
            let (a, b) = (opaque(a), opaque(b));
            key.ao[i] = if a && b {
                0
            } else {
                4 - a as u8 - b as u8 - opaque(c) as u8
            };
        }
    }
    key
}

fn is_border(x: usize, z: usize) -> bool {
    x == 0 || z == 0 || x + 1 == GENERATION_PAGE_X || z + 1 == GENERATION_PAGE_Z
}

struct CoarseColumns {
    offsets: Vec<u32>,
    spans: Vec<SolidSpan>,
}

fn tree_span(span: &SolidSpan) -> bool {
    matches!(span.base, block::JUNGLE_LOG | block::OAK_LEAVES)
}

fn coarse_columns(surface: &SurfaceChunk, step: usize) -> CoarseColumns {
    if step == 1 {
        return CoarseColumns {
            offsets: Vec::new(),
            spans: Vec::new(),
        };
    }
    let stride = GENERATION_PAGE_X.div_ceil(step);
    let block_count = stride * GENERATION_PAGE_Z.div_ceil(step);
    let mut offsets = Vec::with_capacity(block_count + 1);
    let mut spans = Vec::with_capacity(block_count * 16);
    let mut pending = Vec::with_capacity(GENERATION_PAGE_X * GENERATION_PAGE_Z);
    offsets.push(0);
    for z0 in (0..GENERATION_PAGE_Z).step_by(step) {
        for x0 in (0..GENERATION_PAGE_X).step_by(step) {
            pending.clear();
            for z in z0.max(1)..(z0 + step).min(GENERATION_PAGE_Z - 1) {
                for x in x0.max(1)..(x0 + step).min(GENERATION_PAGE_X - 1) {
                    pending.extend(surface.column(x, z).iter().copied().filter(|span| !tree_span(span)));
                }
            }
            pending.sort_unstable_by_key(|span| (span.start, span.end, span.base, span.grassy));
            let mut write = 0;
            for read in 0..pending.len() {
                let span = pending[read];
                let last = pending[..write].last().copied();
                match last {
                    None => {
                        pending[write] = span;
                        write += 1;
                    }
                    Some(last)
                        if span.start <= last.end
                            && span.base == last.base
                            && span.grassy == last.grassy =>
                    {
                        pending[write - 1].end = last.end.max(span.end);
                    }
                    Some(last) if span.start > last.end => {
                        pending[write] = span;
                        write += 1;
                    }
                    Some(last) if span.end > last.end => {
                        let mut remainder = span;
                        remainder.start = last.end;
                        pending[write] = remainder;
                        write += 1;
                    }
                    Some(_) => {}
                }
            }
            pending.truncate(write);
            spans.extend_from_slice(&pending);
            offsets.push(
                u32::try_from(spans.len()).expect("粗列累计实心区间数超出 u32 范围"),
            );
        }
    }
    CoarseColumns { offsets, spans }
}

fn mesh_spans<'a>(
    mesh: &mut MeshBuilder,
    surface: &SurfaceChunk,
    step: usize,
    neighbor: impl Fn(i32, i32) -> &'a [SolidSpan],
    opaque: Option<&dyn Fn([i32; 3]) -> bool>,
) {
    let range = YRange::full(mesh.height());
    mesh_spans_range(mesh, surface, step, neighbor, opaque, range);
}

fn mesh_spans_range<'a>(
    mesh: &mut MeshBuilder,
    surface: &SurfaceChunk,
    step: usize,
    neighbor: impl Fn(i32, i32) -> &'a [SolidSpan],
    opaque: Option<&dyn Fn([i32; 3]) -> bool>,
    range: YRange,
) {
    let coarse = coarse_columns(surface, step);
    let height = mesh.height();
    let full_range = range.start == 0 && range.end == height;
    let range_lo = u16::try_from(range.start).expect("世界高度不超过 u16");
    let range_hi = u16::try_from(range.end).expect("世界高度不超过 u16");
    let stride = GENERATION_PAGE_X.div_ceil(step);
    let column = |x: i32, z: i32| {
        if !(0..GENERATION_PAGE_X as i32).contains(&x) || !(0..GENERATION_PAGE_Z as i32).contains(&z) {
            return neighbor(x, z);
        }
        let (x, z) = (x as usize, z as usize);
        // 边缘保留原列：无论邻块使用哪个 LOD，两侧在边界都减去同一份占用。
        let original = surface.column(x, z);
        // 保留树木所在列及其支撑面，防止一根树干或一片树叶占满整个粗格。
        if step == 1 || is_border(x, z) || original.iter().any(tree_span) {
            original
        } else {
            let i = z / step * stride + x / step;
            &coarse.spans[coarse.offsets[i] as usize..coarse.offsets[i + 1] as usize]
        }
    };

    let mut required = 0;
    let mut mask = vec![None; GENERATION_PAGE_X.max(GENERATION_PAGE_Z) * height];
    let mut ends = Vec::new();
    for direction in [2, 3] {
        ends.clear();
        let top = direction == 2;
        for z in 0..GENERATION_PAGE_Z {
            for x in 0..GENERATION_PAGE_X {
                for &span in column(x as i32, z as i32) {
                    let (plane, y) = if top {
                        (span.end, span.end - 1)
                    } else {
                        (span.start, span.start)
                    };
                    if full_range || range.contains(y as usize) {
                        ends.push((plane, z * GENERATION_PAGE_X + x, span.material(y)));
                    }
                }
            }
        }
        ends.sort_unstable_by_key(|&(plane, _, _)| plane);
        required += ends.len() as u32;
        let mask = &mut mask[..GENERATION_PAGE_X * GENERATION_PAGE_Z];
        for group in ends.chunk_by(|a, b| a.0 == b.0) {
            for &(plane, index, id) in group {
                mask[index] = Some(exposed_key(
                    direction,
                    id,
                    plane as i32,
                    index % GENERATION_PAGE_X,
                    index / GENERATION_PAGE_X,
                    opaque,
                ));
            }
            mesh.emit_plane(direction, group[0].0 as i32, 0, GENERATION_PAGE_X, mask);
        }
    }

    for direction in [0, 1, 4, 5] {
        let face = &FACES[direction];
        let [dx, _, dz] = face.dir;
        let along_x = dx != 0;
        let (planes, width) = if along_x {
            (GENERATION_PAGE_X, GENERATION_PAGE_Z)
        } else {
            (GENERATION_PAGE_Z, GENERATION_PAGE_X)
        };
        for n in 0..planes {
            let plane = n as i32 + face.dir[face.normal_axis].max(0);
            let (mut min_y, mut max_y) = (height, 0);
            for u in 0..width {
                let (x, z) = if along_x { (n, u) } else { (u, n) };
                let (x, z) = (x as i32, z as i32);
                let here = column(x, z);
                let there = column(x + dx, z + dz);
                if here == there {
                    continue;
                }
                exposed_spans(here, there, |span, lo, hi| {
                    let (lo, hi) = if full_range {
                        (lo, hi)
                    } else {
                        (lo.max(range_lo), hi.min(range_hi))
                    };
                    if lo >= hi {
                        return;
                    }
                    required += u32::from(hi - lo);
                    min_y = min_y.min(lo as usize);
                    max_y = max_y.max(hi as usize);
                    for y in lo..hi {
                        mask[y as usize * width + u] = Some(exposed_key(
                            direction,
                            span.material(y),
                            plane,
                            u,
                            y as usize,
                            opaque,
                        ));
                    }
                });
            }
            if min_y < max_y {
                mesh.emit_plane(
                    direction,
                    plane,
                    min_y,
                    width,
                    &mut mask[min_y * width..max_y * width],
                );
            }
        }
    }
    mesh.data.holes = required
        .checked_sub(mesh.data.faces)
        .expect("LOD emitted more faces than requested");
}

fn exposed_spans(
    here: &[SolidSpan],
    there: &[SolidSpan],
    mut emit: impl FnMut(SolidSpan, u16, u16),
) {
    let mut next = 0;
    for &span in here {
        let mut y = span.start;
        while next < there.len() && there[next].end <= y {
            next += 1;
        }
        for other in &there[next..] {
            if other.start >= span.end {
                break;
            }
            if y < other.start {
                emit(span, y, other.start);
            }
            y = y.max(other.end);
            if y >= span.end {
                break;
            }
        }
        if y < span.end {
            emit(span, y, span.end);
        }
    }
}

#[cfg(test)]
mod tests;
