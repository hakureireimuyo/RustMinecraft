    use super::*;
    use crate::units::DEFAULT_WORLD_HEIGHT;
    use crate::world::surface::Surface;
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
            surface: Surface::Bare,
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
        assert_eq!(expected, (920, 665, 0, 2660, 3990));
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
                span(0, 2),
                SolidSpan { base: block::DIRT, ..span(2, 4) },
                SolidSpan {
                    start: 8,
                    end: roof,
                    base: block::STONE,
                    surface: Surface::Grass,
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
        let mut exact = MeshBuilder::new([0; 3], true, DEFAULT_WORLD_HEIGHT);
        mesh_full(&mut exact, surface.max_y(), sample);
        let mut fast = MeshBuilder::new([0; 3], true, DEFAULT_WORLD_HEIGHT);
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
    fn water_keeps_the_bed_and_bank_but_culls_internal_faces() {
        let surface = make_surface(|x, _| {
            if x < 8 {
                vec![span(0, 4), SolidSpan { base: block::WATER, ..span(4, 9) }]
            } else {
                vec![span(0, 6), SolidSpan { base: block::WATER, ..span(6, 8) }]
            }
        });
        let mut mesh = MeshBuilder::new([0; 3], true, DEFAULT_WORLD_HEIGHT);
        mesh_spans(&mut mesh, &surface, 1, |_, _| &[], None);
        let mesh = mesh.finish();
        assert_eq!(plane_cells(&mesh, 2, 4).len(), 128);
        assert_eq!(plane_cells(&mesh, 2, 6).len(), 128);
        assert_eq!(plane_cells(&mesh, 2, 8).len(), 128);
        assert_eq!(plane_cells(&mesh, 2, 9).len(), 128);
        assert!(plane_cells(&mesh, 3, 4).is_empty());
        assert!(plane_cells(&mesh, 3, 6).is_empty());
        assert_eq!(plane_cells(&mesh, 0, 8).len(), 16);
        assert_eq!(plane_cells(&mesh, 1, 8).len(), 32);
    }

    #[test]
    fn section_indices_cover_each_outer_face_without_crossing_layers() {
        let surface = make_surface(|_, _| vec![span(0, 32), span(496, 512)]);
        for step in [1, 4, 16] {
            let mut mesh = MeshBuilder::new([0; 3], true, DEFAULT_WORLD_HEIGHT);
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
            let mut mesh = MeshBuilder::new([0; 3], true, DEFAULT_WORLD_HEIGHT);
            mesh_spans(&mut mesh, &surface, step, |_, _| &[], None);
            for (face, y) in [(2, 9), (3, 17), (2, 25)] {
                assert!(
                    plane_cells(&mesh.data, face, y).contains(&(4, 4)),
                    "missing face {face} at {y}, step {step}"
                );
            }
            for (face, y) in [(3, 71), (2, 81)] {
                assert_eq!(plane_cells(&mesh.data, face, y), BTreeSet::from([(5, 5)]));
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
    fn tree_footprints_and_support_survive_coarsening() {
        let surface = make_surface(|x, z| {
            let mut column = vec![span(0, 10)];
            if (x, z) == (5, 5) {
                column.push(SolidSpan { base: block::JUNGLE_LOG, ..span(10, 18) });
            } else if (x, z) == (6, 5) {
                column.push(SolidSpan { base: block::OAK_LEAVES, ..span(16, 17) });
            }
            column
        });
        for step in [1, 2, 4, 8, 16] {
            let mut mesh = MeshBuilder::new([0; 3], true, DEFAULT_WORLD_HEIGHT);
            mesh_spans(&mut mesh, &surface, step, |_, _| &[], None);
            assert_eq!(plane_cells(&mesh.data, 2, 18), BTreeSet::from([(5, 5)]));
            assert_eq!(plane_cells(&mesh.data, 2, 17), BTreeSet::from([(6, 5)]));
            assert_eq!(plane_cells(&mesh.data, 3, 16), BTreeSet::from([(6, 5)]));
            assert_eq!(mesh.data.holes, 0);
        }
    }

    #[test]
    fn internal_page_edges_use_the_same_coarse_columns_on_both_sides() {
        let left = make_surface(|x, _| vec![span(0, if x == 15 { 103 } else { 100 })]);
        let right = make_surface(|x, _| vec![span(0, if x == 0 { 98 } else { 102 })]);
        let build = |pos: ChunkPos, page: &SurfaceChunk| {
            let mut mesh = MeshBuilder::new([0; 3], true, DEFAULT_WORLD_HEIGHT);
            let neighbor = |x: i32, z: i32| {
                if !(0..16).contains(&z) {
                    return &[][..];
                }
                match pos.x * 16 + x {
                    wx @ -48..=-33 => left.column((wx + 48) as usize, z as usize),
                    wx @ -32..=-17 => right.column((wx + 32) as usize, z as usize),
                    _ => &[],
                }
            };
            mesh_spans_range(
                &mut mesh, pos, page, 8, neighbor, None, YRange::full(DEFAULT_WORLD_HEIGHT),
            );
            mesh.finish()
        };
        let a = build(ChunkPos::new(-3, -2), &left);
        let b = build(ChunkPos::new(-2, -2), &right);
        assert!(plane_cells(&a, 0, 16).is_empty());
        let wall = plane_cells(&b, 1, 0);
        assert_eq!(wall.len(), 32);
        assert!(wall.iter().all(|&(_, y)| (100..102).contains(&y)));
        assert_eq!(plane_cells(&a, 2, 100).len(), 256);
        assert_eq!(plane_cells(&b, 2, 102).len(), 256);
    }

    #[test]
    fn coarse_ground_keeps_a_shaft_and_does_not_raise_a_cliff_foot() {
        let surface = make_surface(|x, z| match (x, z) {
            (5, 5) => vec![span(0, 60)],
            (6, 5) => vec![span(0, 60), span(75, 100)],
            (8, 8) => vec![span(0, 200)],
            _ => vec![span(0, 100)],
        });
        for step in [2, 4, 8, 16] {
            let mut mesh = MeshBuilder::new([0; 3], true, DEFAULT_WORLD_HEIGHT);
            mesh_spans(&mut mesh, &surface, step, |_, _| &[], None);
            assert_eq!(plane_cells(&mesh.data, 2, 200), BTreeSet::from([(8, 8)]));
            assert_eq!(plane_cells(&mesh.data, 2, 60), BTreeSet::from([(5, 5), (6, 5)]));
            assert_eq!(plane_cells(&mesh.data, 3, 75), BTreeSet::from([(6, 5)]));
            assert_eq!(plane_cells(&mesh.data, 2, 100).len(), 254);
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
        let mut exact = MeshBuilder::new([0; 3], false, DEFAULT_WORLD_HEIGHT);
        mesh_full(&mut exact, left.max_y(), |[x, y, z]| {
            if y < 0 || y >= DEFAULT_WORLD_HEIGHT as i32 || z < 0 || z >= GENERATION_PAGE_Z as i32 {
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
            let mut lod = MeshBuilder::new([0; 3], true, DEFAULT_WORLD_HEIGHT);
            mesh_spans_range(
                &mut lod, ChunkPos::new(3, 0), &left, step, neighbor, None,
                YRange::full(DEFAULT_WORLD_HEIGHT),
            );
            assert_eq!(plane_cells(&lod.data, 0, GENERATION_PAGE_X as u16), expected);
        }
    }

#[test]
fn range_mesh_matches_full_mesh_owned_quads_at_section_boundaries() {
    let surface = make_surface(|x, z| {
        let mut spans = vec![span(0, 12), span(18, 26)];
        if (x + z) % 3 != 0 {
            spans.push(span(32, 70 + (x + z) as u16 % 5));
        }
        if x > 5 && z > 5 {
            spans.push(span(100, 120));
        }
        spans
    });
    let mut full = MeshBuilder::new([0; 3], true, DEFAULT_WORLD_HEIGHT);
    mesh_spans(&mut full, &surface, 1, |_, _| &[], None);
    let full = full.finish();
    let quad_signature = |data: &MeshData| {
        let mut out = Vec::new();
        for quad in data.vertices.chunks_exact(4) {
            let face = quad[0].packed & 7;
            let axis = match face {
                0 | 1 => 0,
                2 | 3 => 1,
                _ => 2,
            };
            let plane = quad[0].pos[axis];
            let owned = if axis == 1 {
                let y = if face == 2 { plane - 1 } else { plane };
                (y as usize, y as usize + 1)
            } else {
                let lo = quad.iter().map(|v| v.pos[1]).min().unwrap();
                let hi = quad.iter().map(|v| v.pos[1]).max().unwrap();
                (lo as usize, hi as usize)
            };
            out.push((
                owned,
                std::array::from_fn::<_, 4, _>(|i| (quad[i].pos, quad[i].packed)),
            ));
        }
        out
    };
    let full_quads = quad_signature(&full);
    for range in [
        YRange::new(0, 16).unwrap(),
        YRange::new(16, 32).unwrap(),
        YRange::new(32, 48).unwrap(),
        YRange::new(48, 64).unwrap(),
        YRange::new(64, 80).unwrap(),
        YRange::new(96, 128).unwrap(),
    ] {
        let mut mesh = MeshBuilder::new([0; 3], true, DEFAULT_WORLD_HEIGHT);
        mesh_spans_range(&mut mesh, ChunkPos::new(0, 0), &surface, 1, |_, _| &[], None, range);
        let mesh = mesh.finish();
        let mut expected: Vec<_> = full_quads
            .iter()
            .filter(|(owned, _)| {
                owned.0 >= range.start && owned.1 <= range.end
            })
            .map(|(_, quad)| quad.clone())
            .collect();
        let mut actual: Vec<_> = quad_signature(&mesh).into_iter().map(|(_, quad)| quad).collect();
        expected.sort_unstable();
        actual.sort_unstable();
        assert_eq!(actual, expected, "range {:?}", range);
        assert_eq!(mesh.holes, 0, "range {:?}", range);
    }
}

#[test]
fn tall_world_mesh_range_keeps_high_faces_without_scanning_lower_sections() {
    let surface = make_surface(|x, z| {
        let mut spans = vec![span(0, 32)];
        if (x + z) % 2 == 0 {
            spans.push(span(1500, 1536));
        }
        if x == 5 && z == 5 {
            spans.push(span(2032, 2048));
        }
        spans
    });
    let mut mesh = MeshBuilder::new([0; 3], true, 2048);
    mesh_spans_range(
        &mut mesh,
        ChunkPos::new(0, 0),
        &surface,
        1,
        |_, _| &[],
        None,
        YRange::new(1488, 1552).unwrap(),
    );
    let mesh = mesh.finish();
    assert_eq!(mesh.section_counts.len(), 128);
    assert!(mesh.section_counts[..93].iter().all(|&count| count == 0));
    assert!(mesh.section_counts[93..97].iter().any(|&count| count > 0));
    assert!(mesh.section_counts[97..].iter().all(|&count| count == 0));

    let mut top = MeshBuilder::new([0; 3], true, 2048);
    mesh_spans_range(
        &mut top,
        ChunkPos::new(0, 0),
        &surface,
        1,
        |_, _| &[],
        None,
        YRange::new(2032, 2048).unwrap(),
    );
    let top = top.finish();
    assert!(top.section_counts[127] > 0);
    assert!(top.section_counts[..127].iter().all(|&count| count == 0));
}

#[test]
fn uniform_solid_section_keeps_all_exterior_faces() {
    let surface = make_surface(|_, _| vec![span(0, 16)]);
    let mut mesh = MeshBuilder::new([0; 3], true, DEFAULT_WORLD_HEIGHT);
    mesh_spans_range(
        &mut mesh,
        ChunkPos::new(0, 0),
        &surface,
        1,
        |_, _| &[],
        None,
        YRange::new(0, 16).unwrap(),
    );
    let mesh = mesh.finish();
    assert_eq!(mesh.faces, 16 * 16 * 2 + 16 * 16 * 4);
    for face in 0..6 {
        let plane = if matches!(face, 0 | 2 | 4) { 16 } else { 0 };
        assert!(!plane_cells(&mesh, face, plane).is_empty(), "face {face}");
    }
}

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

#[test]
fn snapshot_build_matches_direct_mesh_build() {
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

    for step in [1, 4] {
        let origin = [32, -16, 48];
        let direct = build_mesh(&world, pos, true, origin, step).unwrap();
        let snapshot = snapshot(&world, pos, origin, step).unwrap();
        assert!(snapshot_bytes(&snapshot) > 0);
        let copied = build_snapshot(&snapshot, true);
        assert_eq!(direct.faces, copied.faces);
        assert_eq!(direct.quads, copied.quads);
        assert_eq!(direct.holes, copied.holes);
        assert_eq!(direct.indices, copied.indices);
        assert_eq!(direct.section_counts, copied.section_counts);
        let vertices = |mesh: &MeshData| {
            mesh.vertices
                .iter()
                .map(|v| (v.pos, v.packed))
                .collect::<Vec<_>>()
        };
        assert_eq!(vertices(&direct), vertices(&copied));
    }
}

mod lod_projection;
mod lod_edges;
mod lod_seams;
mod lod_storage;
pub(in crate::world) use lod_storage::progressive;
