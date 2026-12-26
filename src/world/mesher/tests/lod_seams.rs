//! CPU probe for independently extracted voxel boundaries. No runtime cache.
use super::*;
use std::collections::BTreeMap;
mod guard;
mod parent;
mod strip;

type P = (i32, i32);
type Edges = BTreeSet<(P, P)>;

// Normalize long edges against short ones without reading the other mesh.
fn boundary(mesh: &MeshData, axis: usize, plane: i32) -> (Edges, Edges) {
    let mut interior = Edges::new();
    let mut corners = Edges::new();
    for q in mesh.vertices.chunks_exact(4) {
        for i in 0..4 {
            let [a, b] = [q[i].pos, q[(i + 1) % 4].pos];
            if i32::from(a[axis]) != plane || a[axis] != b[axis] {
                continue;
            }
            let project = |p: [u16; 4]| (i32::from(p[2 - axis]), i32::from(p[1]));
            let (a, b) = (project(a), project(b));
            let (mut p, end) = (a.min(b), a.max(b));
            let set = if a.0 == b.0 && a.0 % 16 == 0 {
                &mut corners
            } else {
                &mut interior
            };
            assert!(a.0 == b.0 || a.1 == b.1);
            while p != end {
                let next = (p.0 + i32::from(p.0 != end.0), p.1 + i32::from(p.1 != end.1));
                if !set.insert((p, next)) {
                    set.remove(&(p, next));
                }
                p = next;
            }
        }
    }
    (interior, corners)
}

// Only open, unbranched paths are eligible for this experiment.
fn paths(edges: &Edges) -> Option<Vec<Vec<P>>> {
    let mut adj = BTreeMap::<P, Vec<P>>::new();
    for &(a, b) in edges {
        adj.entry(a).or_default().push(b);
        adj.entry(b).or_default().push(a);
    }
    let mut out = Vec::new();
    while !adj.is_empty() {
        let mut p = *adj.iter().find(|(_, v)| v.len() == 1)?.0;
        let mut path = vec![];
        loop {
            let neighbors = adj.remove(&p)?;
            if neighbors.len() > 2 {
                return None;
            }
            let next = neighbors.into_iter().find(|q| Some(q) != path.last());
            path.push(p);
            let Some(q) = next else { break };
            p = q;
        }
        out.push(path);
    }
    Some(out)
}

// Compare squared distances using one common denominator for each chord.
fn simplify(path: &[P], twice_error: i64) -> Vec<P> {
    let (a, b) = (path[0], *path.last().unwrap());
    let delta = |p: P| (i64::from(p.0 - a.0), i64::from(p.1 - a.1));
    let (x, y) = delta(b);
    let len = x * x + y * y;
    let mut worst = (0, 0);
    for (i, &p) in path.iter().enumerate() {
        let (u, v) = delta(p);
        let dot = u * x + v * y;
        let d = if dot < 0 {
            (u * u + v * v) * len
        } else if dot > len {
            ((u - x).pow(2) + (v - y).pow(2)) * len
        } else {
            (u * y - v * x).pow(2)
        };
        if d > worst.0 {
            worst = (d, i);
        }
    }
    if 4 * worst.0 <= twice_error.pow(2) * len {
        return vec![a, b];
    }
    let mut left = simplify(&path[..=worst.1], twice_error);
    left.pop();
    left.extend(simplify(&path[worst.1..], twice_error));
    left
}

#[test]
fn lod_seams_compare_adjacent_chunks() {
    let mut world = World::new(20261205);
    world.stream(
        ChunkPos::new(-2, 3),
        80,
        128,
        160,
        0,
        Instant::now() + Duration::from_secs(30),
    );
    let mut meshes = BTreeMap::new();
    for x in 0..4 {
        for z in 0..4 {
            let pos = ChunkPos::new(x - 4, z + 1);
            assert!(world.has_neighbors(pos));
            meshes.insert(
                [x, z],
                build_mesh(&world, pos, true, [-64, 0, 16], 1).unwrap(),
            );
        }
    }
    let mut hierarchy = parent::Stats::default();
    let mut totals = [0; 4];
    let mut mismatches = 0;
    let mut triangles = [0; 3];
    for axis in [0, 2] {
        for d in 1..4 {
            let mut sides = [Vec::new(), Vec::new()];
            for s in 0..4 {
                let at = |k| &meshes[&if axis == 0 { [k, s] } else { [s, k] }];
                let (a, ca) = boundary(at(d - 1), axis, d * 16);
                let (b, cb) = boundary(at(d), axis, d * 16);
                assert_eq!(a, b);
                mismatches += usize::from(ca != cb);
                sides[0].push(parent::leaf(&a, ca));
                sides[1].push(parent::leaf(&b, cb));
                let mut fine = paths(&a).unwrap();
                let mut other = paths(&b).unwrap();
                totals[0] += a.len();
                for (i, tol) in [1, 2, 4].into_iter().enumerate() {
                    let coarse = guard::checked(&fine, tol);
                    other = guard::checked(&other, tol);
                    assert_eq!(coarse, other);
                    for (a, b) in fine.iter().zip(&coarse) {
                        totals[i + 1] += b.len() - 1;
                        triangles[i] += strip::verify(a, b);
                    }
                    fine = coarse;
                }
            }
            hierarchy.check(sides);
        }
    }
    println!("{hierarchy:?}");
    println!(
        "edge segments={totals:?} strip triangles={triangles:?} corner differences={mismatches}/24"
    );
    assert_eq!(hierarchy.pairs, [12, 6]);
    assert!(mismatches > 0 && totals[3] < totals[0]);
}

#[test]
fn lod_seams_reject_ambiguous_paths() {
    let mut edges = Edges::from([
        ((0, 0), (1, 0)),
        ((1, 0), (1, 1)),
        ((0, 1), (1, 1)),
        ((0, 0), (0, 1)),
    ]);
    assert!(paths(&edges).is_none());
    edges.insert(((-1, 0), (0, 0)));
    assert!(paths(&edges).is_none());
}

#[test]
fn lod_seams_thin_gap_requires_joint_validation() {
    // Only the upper ridge fits the tolerance. Its chord cuts the lower ridge.
    let lower = [(0, 0), (4, 3), (8, 0)];
    let upper = [(0, 2), (4, 4), (8, 2)];
    assert!(lower.iter().zip(upper).all(|(a, b)| a.1 < b.1));
    assert_eq!(simplify(&lower, 4), lower);
    let chord = simplify(&upper, 4);
    assert_eq!(chord, [(0, 2), (8, 2)]);
    assert!(lower[1].1 > chord[0].1);
    let both = vec![lower.to_vec(), upper.to_vec()];
    assert_eq!(guard::checked(&both, 4), both);
}
