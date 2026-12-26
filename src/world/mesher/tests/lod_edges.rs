//! Test-only topology probe, before simplification and without material seams.
use super::*;
use std::collections::BTreeMap;

type Point = [u16; 3];
type Triangle = [Point; 3];

pub(super) fn split_edges(triangles: &[Triangle], points: &BTreeSet<Point>) -> Vec<Triangle> {
    let mut pending = triangles.to_vec();
    let mut result = Vec::new();
    'triangle: while let Some(t) = pending.pop() {
        for i in 0..3 {
            let (a, b, c) = (t[i], t[(i + 1) % 3], t[(i + 2) % 3]);
            let Some(axis) = (0..3).find(|&k| a[k] != b[k]) else {
                continue;
            };
            if (0..3).any(|k| k != axis && a[k] != b[k]) {
                continue;
            }
            let mut p = a;
            for step in 1..a[axis].abs_diff(b[axis]) {
                p[axis] = if b[axis] > a[axis] {
                    a[axis] + step
                } else {
                    a[axis] - step
                };
                if points.contains(&p) {
                    pending.extend([[a, p, c], [p, b, c]]);
                    continue 'triangle;
                }
            }
        }
        result.push(t);
    }
    result
}

fn internal_open_edges(faces: &[Triangle]) -> usize {
    let mut edges = BTreeMap::new();
    for t in faces {
        for i in 0..3 {
            let (a, b) = (t[i], t[(i + 1) % 3]);
            *edges.entry((a.min(b), a.max(b))).or_insert(0) += 1;
        }
    }
    edges
        .into_iter()
        .filter(|((a, b), n)| {
            *n == 1
                && ![0, 2]
                    .iter()
                    .any(|&k| a[k] == b[k] && matches!(a[k], 0 | 64))
        })
        .count()
}

// Preserve both area and winding for every axis-aligned source plane.
fn area_by_plane(mesh: &[Triangle]) -> BTreeMap<(usize, u16, i32), i64> {
    let mut areas = BTreeMap::new();
    for &[a, b, c] in mesh {
        let [a, b, c] = [a, b, c].map(|p| glam::IVec3::from_array(p.map(i32::from)));
        let cross = (b - a).cross(c - a);
        let axis = (0..3).find(|&k| cross[k] != 0).expect("zero area");
        assert_eq!(cross.abs().element_sum(), cross[axis].abs());
        *areas
            .entry((axis, a[axis] as u16, cross[axis].signum()))
            .or_default() += i64::from(cross[axis].abs());
    }
    areas
}

#[test]
fn lod_edges_need_shared_boundary_vertices() {
    let mut world = World::new(20261205);
    world.stream(
        ChunkPos::new(-2, 3),
        80,
        128,
        160,
        0,
        Instant::now() + Duration::from_secs(30),
    );
    let mut all = Vec::new();
    let mut local = Vec::new();
    for x in -4..0 {
        for z in 1..5 {
            let pos = ChunkPos::new(x, z);
            assert!(world.has_neighbors(pos));
            let mesh = build_mesh(&world, pos, true, [-64, 0, 16], 1).unwrap();
            let triangles: Vec<Triangle> = mesh
                .indices
                .chunks_exact(3)
                .map(|t| {
                    [0, 1, 2].map(|i| {
                        let [x, y, z, _] = mesh.vertices[t[i] as usize].pos;
                        [x, y, z]
                    })
                })
                .collect();
            let points = triangles.iter().flatten().copied().collect();
            local.extend(split_edges(&triangles, &points));
            all.extend(triangles);
        }
    }
    let points = all.iter().flatten().copied().collect();
    let shared = split_edges(&all, &points);
    let counts = [&all, &local, &shared].map(|m| (m.len(), internal_open_edges(m)));
    println!("(triangles, internal open edges) original/local/shared {counts:?}");
    assert!(counts[0].1 > counts[1].1 && counts[1].1 > 0);
    assert_eq!(counts[2].1, 0);
    assert_eq!(area_by_plane(&all), area_by_plane(&shared));
    assert_eq!(split_edges(&shared, &points).len(), shared.len());
}
