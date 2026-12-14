//! 近景与远景都从实心区间提取外露面；近景仅对外露面计算逐体素 AO。

use crate::vertex::Vertex;
use crate::world::World;
use crate::world::block::{self, BlockId};
use crate::world::coords::{GENERATION_PAGE_X, WORLD_HEIGHT, GENERATION_PAGE_Z, ChunkPos};
use crate::world::surface::{SolidSpan, SurfaceChunk};

pub const SECTION_HEIGHT: usize = 16;
const SECTION_COUNT: usize = WORLD_HEIGHT.div_ceil(SECTION_HEIGHT);

pub struct MeshData {
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u32>,
    pub section_counts: [u32; SECTION_COUNT],
    pub quads: u32,
    /// 贪心合并前的单位面数。
    pub faces: u32,
    /// LOD 中请求但未被输出矩形覆盖的单位面数。
    pub holes: u32,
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
    section_indices: [Vec<u32>; SECTION_COUNT],
    base: [i32; 3],
    greedy: bool,
}

impl MeshBuilder {
    fn new(base: [i32; 3], greedy: bool) -> Self {
        Self {
            data: MeshData {
                vertices: Vec::with_capacity(1024),
                indices: Vec::with_capacity(1536),
                section_counts: [0; SECTION_COUNT],
                quads: 0,
                faces: 0,
                holes: 0,
            },
            base,
            section_indices: Default::default(),
            greedy,
        }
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
    if !world.has_neighbors(pos) {
        return None;
    }
    build_loaded_mesh(world, pos, greedy, origin, step)
}

/// In a complete finite world, missing neighbors are exterior air, not pending chunks.
pub(crate) fn build_loaded_mesh(
    world: &World, pos: ChunkPos, greedy: bool, origin: [i32; 3], step: i32,
) -> Option<MeshData> {
    let slot = world.slot(pos)?;
    let (ox, oz) = pos.origin();
    const X_EDGE_COLUMNS: usize = 2 * (GENERATION_PAGE_Z + 2);
    const COLUMN_CACHE_LEN: usize = X_EDGE_COLUMNS + 2 * GENERATION_PAGE_X;
    let mut column_cache = [&[][..]; COLUMN_CACHE_LEN];
    for z in -1..=GENERATION_PAGE_Z as i32 {
        let edge = (z + 1) as usize * 2;
        column_cache[edge] = world.column(ox - 1, oz + z);
        column_cache[edge + 1] = world.column(ox + GENERATION_PAGE_X as i32, oz + z);
    }
    for x in 0..GENERATION_PAGE_X {
        let edge = X_EDGE_COLUMNS + x * 2;
        column_cache[edge] = world.column(ox + x as i32, oz - 1);
        column_cache[edge + 1] = world.column(ox + x as i32, oz + GENERATION_PAGE_Z as i32);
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
    let mut mesh = MeshBuilder::new([ox - origin[0], -origin[1], oz - origin[2]], greedy);
    let step = step.max(1) as usize;
    if step == 1
        && let Some(chunk) = world.chunk(pos)
    {
        let mut neighbor_slots = [None; 9];
        for dz in -1..=1 {
            for dx in -1..=1 {
                let index = (dz + 1) as usize * 3 + (dx + 1) as usize;
                neighbor_slots[index] = world.slot(ChunkPos::new(pos.x + dx, pos.z + dz));
            }
        }
        let opaque = |[x, y, z]: [i32; 3]| {
            if !(0..WORLD_HEIGHT as i32).contains(&y) {
                return false;
            }
            if (0..GENERATION_PAGE_X as i32).contains(&x)
                && (0..GENERATION_PAGE_Z as i32).contains(&z)
            {
                return block::info(chunk.get(x as usize, y as usize, z as usize)).is_opaque;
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
            let index = ((dz + 1) * 3 + dx + 1) as usize;
            let id = neighbor_slots[index].map_or(block::AIR, |slot| {
                slot.get(
                    x.rem_euclid(GENERATION_PAGE_X as i32) as usize,
                    y as usize,
                    z.rem_euclid(GENERATION_PAGE_Z as i32) as usize,
                )
            });
            block::info(id).is_opaque
        };
        mesh_spans(
            &mut mesh,
            slot.surface(),
            step,
            column,
            Some(&opaque),
        );
    } else {
        mesh_spans(&mut mesh, slot.surface(), step, column, None);
    }
    Some(mesh.finish())
}

#[cfg(test)]
fn mesh_full(mesh: &mut MeshBuilder, height: usize, sample: impl Fn([i32; 3]) -> BlockId) {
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
    offsets: Vec<u16>,
    spans: Vec<SolidSpan>,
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
                    pending.extend_from_slice(surface.column(x, z));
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
            offsets.push(spans.len() as u16);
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
    let coarse = coarse_columns(surface, step);
    let stride = GENERATION_PAGE_X.div_ceil(step);
    let column = |x: i32, z: i32| {
        if !(0..GENERATION_PAGE_X as i32).contains(&x) || !(0..GENERATION_PAGE_Z as i32).contains(&z) {
            return neighbor(x, z);
        }
        let (x, z) = (x as usize, z as usize);
        // 边缘保留原列：无论邻块使用哪个 LOD，两侧在边界都减去同一份占用。
        if step == 1 || is_border(x, z) {
            surface.column(x, z)
        } else {
            let i = z / step * stride + x / step;
            &coarse.spans[coarse.offsets[i] as usize..coarse.offsets[i + 1] as usize]
        }
    };

    let mut required = 0;
    let mut mask = vec![None; GENERATION_PAGE_X.max(GENERATION_PAGE_Z) * WORLD_HEIGHT];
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
                    ends.push((plane, z * GENERATION_PAGE_X + x, span.material(y)));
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
            let (mut min_y, mut max_y) = (WORLD_HEIGHT, 0);
            for u in 0..width {
                let (x, z) = if along_x { (n, u) } else { (u, n) };
                let (x, z) = (x as i32, z as i32);
                let here = column(x, z);
                let there = column(x + dx, z + dz);
                if here == there {
                    continue;
                }
                exposed_spans(here, there, |span, lo, hi| {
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
mod tests {
    use super::*;
    use std::collections::BTreeSet;
    use std::hint::black_box;
    use std::time::{Duration, Instant};

    fn make_surface(mut column: impl FnMut(usize, usize) -> Vec<SolidSpan>) -> SurfaceChunk {
        let mut surface = SurfaceChunk::new();
        for z in 0..GENERATION_PAGE_Z {
            for x in 0..GENERATION_PAGE_X {
                surface.push_column(&column(x, z));
            }
        }
        surface
    }

    fn span(start: u16, end: u16) -> SolidSpan {
        SolidSpan {
            start,
            end,
            base: block::STONE,
            grassy: false,
        }
    }

    #[test]
    fn fixed_mesher_workload_benchmark() {
        const WARMUP: usize = 10;
        const BATCHES: usize = 7;
        const ITERATIONS: usize = 40;

        let pos = ChunkPos::new(-2, 3);
        let mut world = World::new(20261205);
        world.stream(
            pos,
            16,
            128,
            9,
            0,
            Instant::now() + Duration::from_secs(30),
        );
        assert!(world.has_neighbors(pos));

        let expected = {
            let mesh = build_mesh(&world, pos, true, [0; 3], 1).unwrap();
            (
                mesh.faces,
                mesh.quads,
                mesh.holes,
                mesh.vertices.len(),
                mesh.indices.len(),
            )
        };
        assert_eq!(expected, (1109, 597, 0, 2388, 3582));
        for _ in 0..WARMUP {
            let mesh = build_mesh(&world, pos, true, [0; 3], 1).unwrap();
            assert_eq!(
                (
                    mesh.faces,
                    mesh.quads,
                    mesh.holes,
                    mesh.vertices.len(),
                    mesh.indices.len(),
                ),
                expected
            );
            black_box(mesh);
        }

        let mut batch_us = Vec::with_capacity(BATCHES);
        for _ in 0..BATCHES {
            let start = Instant::now();
            for _ in 0..ITERATIONS {
                let mesh = build_mesh(&world, pos, true, [0; 3], 1).unwrap();
                assert_eq!(
                    (
                        mesh.faces,
                        mesh.quads,
                        mesh.holes,
                        mesh.vertices.len(),
                        mesh.indices.len(),
                    ),
                    expected
                );
                black_box(mesh);
            }
            batch_us.push(start.elapsed().as_secs_f64() * 1_000_000.0 / ITERATIONS as f64);
        }
        batch_us.sort_by(f64::total_cmp);
        eprintln!(
            "fixed mesher: median {:.1} us/build, geometry {:?}",
            batch_us[BATCHES / 2],
            expected
        );
    }

    #[test]
    fn span_meshing_matches_voxel_meshing_with_ao_and_materials() {
        let surface = make_surface(|x, z| {
            let roof = 12 + ((x + z) % 5) as u16;
            let mut spans = vec![
                span(0, 4),
                SolidSpan {
                    start: 8,
                    end: roof,
                    base: block::STONE,
                    grassy: true,
                },
            ];
            if (3..8).contains(&x) && (4..9).contains(&z) {
                spans.push(span(30, 35));
            }

            spans
        });
        let sample = |[x, y, z]: [i32; 3]| {
            if (0..GENERATION_PAGE_X as i32).contains(&x)
                && (0..GENERATION_PAGE_Z as i32).contains(&z)
                && y >= 0
            {
                surface.get(x as usize, y as usize, z as usize)
            } else {
                block::AIR
            }
        };
        let mut exact = MeshBuilder::new([0; 3], true);
        mesh_full(&mut exact, surface.max_y(), sample);
        let mut fast = MeshBuilder::new([0; 3], true);
        mesh_spans(
            &mut fast,
            &surface,
            1,
            |_, _| &[],
            Some(&|p| block::info(sample(p)).is_opaque),
        );
        let quads = |data: &MeshData| {
            let mut out = data
                .vertices
                .chunks_exact(4)
                .map(|quad| std::array::from_fn::<_, 4, _>(|i| (quad[i].pos, quad[i].packed)))
                .collect::<Vec<_>>();
            out.sort_unstable();
            out
        };
        assert_eq!(fast.data.faces, exact.data.faces);
        assert_eq!(quads(&fast.data), quads(&exact.data));
    }

    #[test]
    fn section_indices_cover_each_outer_face_without_crossing_layers() {
        let surface = make_surface(|_, _| vec![span(0, 32), span(496, 512)]);
        for step in [1, 4, 16] {
            let mut mesh = MeshBuilder::new([0; 3], true);
            mesh_spans(&mut mesh, &surface, step, |_, _| &[], None);
            let mesh = mesh.finish();
            assert_eq!(mesh.faces, 4 * 16 * 48 + 4 * 16 * 16);
            assert_eq!(&mesh.section_counts[..2], &[30, 30]);
            assert_eq!(mesh.section_counts[31], 36);
            let mut indices = mesh.indices.as_slice();
            for (layer, count) in mesh.section_counts.into_iter().enumerate() {
                let (section, rest) = indices.split_at(count as usize);
                let y = layer * SECTION_HEIGHT;
                assert!(section.iter().all(|&i| (y..=y + SECTION_HEIGHT)
                    .contains(&(mesh.vertices[i as usize].pos[1] as usize))));
                indices = rest;
            }
            assert!(indices.is_empty());
        }
    }

    fn plane_cells(mesh: &MeshData, face_index: usize, plane: u16) -> BTreeSet<(u16, u16)> {
        let face = &FACES[face_index];
        let (u, v) = face.axes;
        let mut cells = BTreeSet::new();
        for quad in mesh.vertices.chunks_exact(4) {
            if quad[0].packed & 7 != face_index as u32 || quad[0].pos[face.normal_axis] != plane {
                continue;
            }
            let bounds = |axis: usize| {
                let a = quad[0].pos[axis];
                let b = quad[2].pos[axis];
                a.min(b)..a.max(b)
            };
            for b in bounds(v) {
                for a in bounds(u) {
                    assert!(cells.insert((a, b)), "duplicate face cell");
                }
            }
        }
        cells
    }

    #[test]
    fn lod_preserves_cave_roof_and_island_underside_at_exact_heights() {
        let surface = make_surface(|x, z| {
            let mut spans = vec![span(0, 9), span(17, 25)];
            if (x, z) == (5, 5) {
                spans.push(span(71, 81));
            }
            spans
        });
        for step in [2, 4, 8, 16] {
            let mut mesh = MeshBuilder::new([0; 3], true);
            mesh_spans(&mut mesh, &surface, step, |_, _| &[], None);
            for (face, y) in [(2, 9), (3, 17), (2, 25), (3, 71), (2, 81)] {
                assert!(
                    plane_cells(&mesh.data, face, y).contains(&(4, 4)),
                    "missing face {face} at {y}, step {step}"
                );
            }
            assert!(
                plane_cells(&mesh.data, 0, 16)
                    .iter()
                    .all(|&(_, y)| !(9..17).contains(&y) && y < 25)
            );
            assert_eq!(mesh.data.holes, 0);
        }
    }

    #[test]
    fn mixed_lod_boundary_matches_exact_voxel_faces() {
        let left =
            make_surface(|_, z| vec![span(0, 11), span(20 + z as u16 % 4, 37), span(100, 113)]);
        let right = make_surface(|x, z| {
            if x == 0 && z % 2 == 0 {
                vec![span(0, 16), span(28, 35), span(102, 117)]
            } else {
                vec![span(0, 8), span(25, 37)]
            }
        });
        let neighbor = |x: i32, z: i32| {
            if x == GENERATION_PAGE_X as i32 && (0..GENERATION_PAGE_Z as i32).contains(&z) {
                right.column(0, z as usize)
            } else {
                &[]
            }
        };
        let mut exact = MeshBuilder::new([0; 3], false);
        mesh_full(&mut exact, left.max_y(), |[x, y, z]| {
            if y < 0 || y >= WORLD_HEIGHT as i32 || z < 0 || z >= GENERATION_PAGE_Z as i32 {
                return block::AIR;
            }
            if (0..GENERATION_PAGE_X as i32).contains(&x) {
                left.get(x as usize, y as usize, z as usize)
            } else if x == GENERATION_PAGE_X as i32 {
                right.get(0, y as usize, z as usize)
            } else {
                block::AIR
            }
        });
        let expected = plane_cells(&exact.data, 0, GENERATION_PAGE_X as u16);
        assert!(expected.contains(&(0, 100)) && !expected.contains(&(0, 105)));
        for step in [1, 2, 4, 8, 16] {
            let mut lod = MeshBuilder::new([0; 3], true);
            mesh_spans(&mut lod, &left, step, neighbor, None);
            assert_eq!(plane_cells(&lod.data, 0, GENERATION_PAGE_X as u16), expected);
        }
    }
}
