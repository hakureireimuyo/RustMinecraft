//! 从实心区间提取外露面，近景仅对外露面计算逐体素 AO。
use crate::{SECTION_HEIGHT, Vertex};
use content::block::{self, BlockId};
use grid::coords::{ChunkPos, GENERATION_PAGE_X, GENERATION_PAGE_Z};
use terrain::surface::{SolidSpan, SurfaceChunk};
use voxel::SectionColumn;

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

pub struct Face {
    dir: [i32; 3],
    corners: [[i32; 3]; 4],
    pub normal_axis: usize,
    pub axes: (usize, usize),
}

// 顺序与着色器里的 face_normal / face_uv 一致。
pub fn face_corners() -> impl Iterator<Item = [[i32; 3]; 4]> {
    FACES.iter().map(|face| face.corners)
}

pub const FACES: [Face; 6] = [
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
pub struct QuadKey {
    block: BlockId,
    ao: [u8; 4],
    dark: bool,
}

impl QuadKey {
    pub fn new(id: BlockId) -> Self {
        Self {
            block: id,
            ao: [4; 4],
            dark: false,
        }
    }
}

mod models;

pub struct MeshBuilder<'a> {
    sections: Option<&'a SectionColumn>,
    special: Vec<([usize; 3], BlockId)>,
    data: MeshData,
    section_indices: Vec<Vec<u32>>,
    base: [i32; 3],
    greedy: bool,
    height: usize,
}

impl MeshBuilder<'_> {
    pub fn new(base: [i32; 3], greedy: bool, height: usize) -> Self {
        let sections = height.div_ceil(SECTION_HEIGHT);
        Self {
            special: Vec::new(),
            sections: None,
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

    pub fn emit_plane(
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
                        && (av != 1
                            || (v_start + v + dv) / SECTION_HEIGHT
                                == (v_start + v) / SECTION_HEIGHT)
                        && (u..u + du).all(|x| mask[idx(x, v + dv)] == Some(key))
                    {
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
                    let mut vertex = Vertex::new(
                        p.map(|value| value as u16),
                        face_index as u32,
                        key.ao[i],
                        key.block,
                        area,
                    );
                    vertex.packed |= u32::from(key.dark) << 6;
                    self.data.vertices.push(vertex);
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

    pub fn finish(mut self) -> MeshData {
        self.data.indices.reserve(self.data.quads as usize * 6);
        for (count, indices) in self
            .data
            .section_counts
            .iter_mut()
            .zip(self.section_indices)
        {
            *count = indices.len() as u32;
            self.data.indices.extend(indices);
        }
        self.data
    }
}

/// 地表可独立存在。中心页有精确体素段时才开启近景 AO 与状态变体。
pub trait MeshInput {
    fn height(&self) -> usize;
    fn surface(&self, pos: ChunkPos) -> Option<&SurfaceChunk>;
    fn sections(&self, pos: ChunkPos) -> Option<&SectionColumn>;
    fn column(&self, wx: i32, wz: i32) -> &[SolidSpan] {
        let pos = ChunkPos::from_block(wx, wz);
        self.surface(pos).map_or(&[], |surface| {
            surface.column(ChunkPos::local_x(wx), ChunkPos::local_z(wz))
        })
    }

    fn block_at_local(&self, pos: ChunkPos, x: usize, y: usize, z: usize) -> BlockId {
        self.surface(pos)
            .map_or(block::AIR, |surface| surface.get(x, y, z))
    }
}

pub struct MeshSnapshot {
    pos: ChunkPos,
    origin: [i32; 3],
    step: i32,
    height: usize,
    surfaces: [SurfaceChunk; 9],
    center: Option<SectionColumn>,
}

fn snapshot_index(pos: ChunkPos, center: ChunkPos) -> Option<usize> {
    let dx = pos.x.checked_sub(center.x)?;
    let dz = pos.z.checked_sub(center.z)?;
    ((-1..=1).contains(&dx) && (-1..=1).contains(&dz)).then(|| ((dz + 1) * 3 + dx + 1) as usize)
}

impl MeshInput for MeshSnapshot {
    fn height(&self) -> usize {
        self.height
    }

    fn surface(&self, pos: ChunkPos) -> Option<&SurfaceChunk> {
        snapshot_index(pos, self.pos).map(|index| &self.surfaces[index])
    }

    fn sections(&self, pos: ChunkPos) -> Option<&SectionColumn> {
        (pos == self.pos).then_some(self.center.as_ref()).flatten()
    }
}

/// 复制建网所需的最小世界切片，让 CPU 建网可以离开主线程。
pub fn snapshot(
    world: &impl MeshInput,
    pos: ChunkPos,
    origin: [i32; 3],
    step: i32,
) -> Option<MeshSnapshot> {
    let height = world.height();
    let mut surfaces = Vec::with_capacity(9);
    for dz in -1..=1 {
        for dx in -1..=1 {
            let surface = world.surface(ChunkPos::new(
                pos.x.checked_add(dx)?,
                pos.z.checked_add(dz)?,
            ))?;
            surfaces.push(surface.clone());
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
        center: world.sections(pos).cloned(),
    })
}

pub fn snapshot_bytes(snapshot: &MeshSnapshot) -> usize {
    snapshot
        .surfaces
        .iter()
        .map(SurfaceChunk::byte_size)
        .sum::<usize>()
        + snapshot.center.as_ref().map_or(0, SectionColumn::byte_size)
}

pub fn build_snapshot(snapshot: &MeshSnapshot, greedy: bool) -> MeshData {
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

impl MeshSnapshot {
    /// 局部替换要求中心页有精确体素段，并且与基线使用相同的步长和贪心模式。
    pub fn build_band(&self, band: crate::update::Band, greedy: bool) -> Option<MeshData> {
        if self.step != 1 || self.pos != band.page() {
            return None;
        }
        let center = self.center.as_ref()?;
        if center.side() != SECTION_HEIGHT
            || center.layers() != self.height.div_ceil(SECTION_HEIGHT)
            || center.known_count() != center.layers()
            || center.occupied_count() != center.materialized_count()
            || self
                .surfaces
                .iter()
                .any(|s| s.step() != terrain::surface::ColumnStep::Exact)
        {
            return None;
        }
        build_mesh_input(
            self,
            self.pos,
            greedy,
            self.origin,
            self.step,
            band.range(self.height)?,
        )
    }
}

pub fn build_mesh_input<T: MeshInput + ?Sized>(
    input: &T,
    pos: ChunkPos,
    greedy: bool,
    origin: [i32; 3],
    step: i32,
    range: YRange,
) -> Option<MeshData> {
    let surface = input.surface(pos)?;
    let (ox, oz) = pos.origin();
    let column = |x: i32, z: i32| input.column(ox + x, oz + z);
    let height = input.height();
    debug_assert!(range.end <= height, "建网范围超出世界高度");
    let mut mesh = MeshBuilder::new([ox - origin[0], -origin[1], oz - origin[2]], greedy, height);
    mesh.sections = input.sections(pos);
    let step = step.max(1) as usize;
    if step == 1
        && let Some(sections) = mesh.sections
    {
        let opaque = |[x, y, z]: [i32; 3]| {
            if !(0..height as i32).contains(&y) {
                return false;
            }
            if (0..GENERATION_PAGE_X as i32).contains(&x)
                && (0..GENERATION_PAGE_Z as i32).contains(&z)
            {
                let [x, y, z] = [x, y, z].map(|v| v as usize);
                let id = sections
                    .get(y / SECTION_HEIGHT, [x, y % SECTION_HEIGHT, z])
                    .unwrap_or_else(|| surface.get(x, y, z));
                return block::info(id).is_opaque;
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
        mesh_spans_range(&mut mesh, pos, surface, step, column, Some(&opaque), range);
    } else {
        mesh_spans_range(&mut mesh, pos, surface, step, column, None, range);
    }
    mesh.emit_models();
    Some(mesh.finish())
}

fn exposed_key(
    sections: Option<&SectionColumn>,
    direction: usize,
    id: BlockId,
    plane: i32,
    u: usize,
    v: usize,
    opaque: Option<&dyn Fn([i32; 3]) -> bool>,
) -> QuadKey {
    let mut key = QuadKey::new(id);
    let switchable = block::info(id).switchable;
    if opaque.is_some() || switchable {
        let face = &FACES[direction];
        let (au, av) = face.axes;
        let mut p = [0; 3];
        p[face.normal_axis] = plane + face.dir[face.normal_axis].min(0);
        p[au] = u as i32;
        p[av] = v as i32;
        if switchable && let Some(sections) = sections {
            let [x, y, z] = p.map(|n| n as usize);
            key.dark = sections
                .voxel_state(y / SECTION_HEIGHT, [x, y % SECTION_HEIGHT, z])
                .is_some_and(|state| state.lit() == Some(false));
        }
        let Some(opaque) = opaque else { return key };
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

// Both pages inside a cluster use the same step. Keep the outermost columns
// exact so independently updated clusters agree even across different steps.
fn lod_column<'a>(
    wx: i32,
    wz: i32,
    step: usize,
    sample: impl Fn(i32, i32) -> &'a [SolidSpan],
) -> &'a [SolidSpan] {
    let original = sample(wx, wz);
    let [ground] = original else {
        return original;
    };
    let edge = crate::cluster::RENDER_CLUSTER_BLOCKS as i32;
    let on_edge = |v: i32| {
        let local = v.rem_euclid(edge);
        local == 0 || local == edge - 1
    };
    if step == 1
        || on_edge(wx)
        || on_edge(wz)
        || matches!(
            block::info(ground.base).model.geometry,
            block::Geometry::Mesh(_)
        )
        || ground.start != 0
        || matches!(ground.base, block::JUNGLE_LOG | block::OAK_LEAVES)
    {
        return original;
    }

    // Only replace simple ground with a nearby surface of the same material.
    // Preserve cliffs, shafts, vegetation and disjoint solid layers in place.
    let mut width = step.min(GENERATION_PAGE_X) as i32;
    while width > 1 {
        let center = |v: i32| v.div_euclid(width) * width + width / 2;
        let candidate = sample(center(wx), center(wz));
        if let [other] = candidate
            && other.start == 0
            && other.base == ground.base
            && other.surface == ground.surface
            && ground.end.abs_diff(other.end) <= (width / 2) as u16
        {
            return candidate;
        }
        width /= 2;
    }
    original
}

// Keep all outer faces until a parent combines adjacent source meshes.
#[cfg(feature = "reference")]
pub fn isolated_mesh(surface: &SurfaceChunk, sections: &SectionColumn, height: usize) -> MeshData {
    let mut builder = MeshBuilder::new([0; 3], true, height);
    builder.sections = Some(sections);
    mesh_spans(&mut builder, surface, 1, |_, _| &[], None);
    // The experimental LOD extractor accepts only axis-aligned quads.
    builder.finish()
}

#[cfg(any(test, feature = "reference"))]
fn mesh_spans<'a>(
    mesh: &mut MeshBuilder,
    surface: &'a SurfaceChunk,
    step: usize,
    neighbor: impl Fn(i32, i32) -> &'a [SolidSpan],
    opaque: Option<&dyn Fn([i32; 3]) -> bool>,
) {
    let range = YRange::full(mesh.height());
    mesh_spans_range(
        mesh,
        ChunkPos::new(0, 0),
        surface,
        step,
        neighbor,
        opaque,
        range,
    );
}

fn mesh_spans_range<'a>(
    mesh: &mut MeshBuilder,
    pos: ChunkPos,
    surface: &'a SurfaceChunk,
    step: usize,
    neighbor: impl Fn(i32, i32) -> &'a [SolidSpan],
    opaque: Option<&dyn Fn([i32; 3]) -> bool>,
    range: YRange,
) {
    let height = mesh.height();
    let full_range = range.start == 0 && range.end == height;
    let range_lo = u16::try_from(range.start).expect("世界高度不超过 u16");
    let range_hi = u16::try_from(range.end).expect("世界高度不超过 u16");
    let (ox, oz) = pos.origin();
    let sample = |wx: i32, wz: i32| {
        let (x, z) = (wx - ox, wz - oz);
        if (0..GENERATION_PAGE_X as i32).contains(&x) && (0..GENERATION_PAGE_Z as i32).contains(&z)
        {
            surface.column(x as usize, z as usize)
        } else {
            neighbor(x, z)
        }
    };
    // Cache the page and its one-column halo using the same world-aligned rule.
    const STRIDE: usize = GENERATION_PAGE_X + 2;
    const COLUMN_COUNT: usize = STRIDE * (GENERATION_PAGE_Z + 2);
    let columns: [&[SolidSpan]; COLUMN_COUNT] = std::array::from_fn(|i| {
        let x = ox + (i % STRIDE) as i32 - 1;
        let z = oz + (i / STRIDE) as i32 - 1;
        lod_column(x, z, step, sample)
    });
    let column = |x: i32, z: i32| columns[(z + 1) as usize * STRIDE + (x + 1) as usize];

    let mut required = 0;
    // 只为实际柱高分配侧面掩码，顶面和底面复用同一缓冲。
    let side_height = columns
        .iter()
        .filter_map(|spans| spans.last())
        .map(|span| usize::from(span.end))
        .max()
        .unwrap_or(0)
        .min(range.end);
    let horizontal = GENERATION_PAGE_X * GENERATION_PAGE_Z;
    let vertical = GENERATION_PAGE_X.max(GENERATION_PAGE_Z) * side_height;
    let mut mask = vec![None; horizontal.max(vertical)];
    let mut ends = Vec::new();
    for direction in [2, 3] {
        ends.clear();
        let top = direction == 2;
        for z in 0..GENERATION_PAGE_Z {
            for x in 0..GENERATION_PAGE_X {
                let spans = column(x as i32, z as i32);
                for (i, &span) in spans.iter().enumerate() {
                    if matches!(
                        block::info(span.base).model.geometry,
                        block::Geometry::Mesh(_)
                    ) {
                        if top {
                            for y in span.start.max(range_lo)..span.end.min(range_hi) {
                                mesh.special.push(([x, y as usize, z], span.base));
                            }
                        }
                        continue;
                    }
                    // Exact voxel columns can split adjacent solids at a material change.
                    let neighbor = if top {
                        spans.get(i + 1).filter(|next| next.start == span.end)
                    } else {
                        i.checked_sub(1)
                            .map(|prev| &spans[prev])
                            .filter(|prev| prev.end == span.start)
                    };
                    if neighbor.is_some_and(|other| {
                        other.base == span.base || block::info(other.base).is_opaque
                    }) {
                        continue;
                    }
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
                    mesh.sections,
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
                    if matches!(
                        block::info(span.base).model.geometry,
                        block::Geometry::Mesh(_)
                    ) {
                        return;
                    }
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
                            mesh.sections,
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
            if !block::info(other.base).is_opaque && span.base != other.base {
                continue;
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

#[cfg(any(test, feature = "reference"))]
pub fn mesh_full(mesh: &mut MeshBuilder, height: usize, sample: impl Fn([i32; 3]) -> BlockId) {
    let extents = [GENERATION_PAGE_X, height, GENERATION_PAGE_Z];
    let opaque = |p| block::info(sample(p)).is_opaque;
    for (direction, face) in FACES.iter().enumerate() {
        let an = face.normal_axis;
        let (au, av) = face.axes;
        let (width, rows) = (extents[au], extents[av]);
        let mut mask = vec![None; width * rows];
        for n in 0..extents[an] {
            for v in 0..rows {
                for u in 0..width {
                    let mut p = [0; 3];
                    p[an] = n as i32;
                    p[au] = u as i32;
                    p[av] = v as i32;
                    let id = sample(p);
                    p[an] += face.dir[an];
                    if block::is_air(id) || opaque(p) {
                        continue;
                    }
                    let mut key = QuadKey::new(id);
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
                    mask[v * width + u] = Some(key);
                }
            }
            mesh.emit_plane(
                direction,
                n as i32 + face.dir[an].max(0),
                0,
                width,
                &mut mask,
            );
        }
    }
}

#[cfg(test)]
mod tests;
