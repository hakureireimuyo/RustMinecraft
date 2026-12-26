//! Compare projections without changing the inherited block or texture face.
use super::*;

// Match shaders/chunk.wgsl face_uv. Integer node translations are whole repeats.
fn uv(f: usize, [x, y, z]: [i64; 3]) -> [i64; 2] {
    match f {
        0 => [-z, -y],
        1 => [z, -y],
        2 => [x, z],
        3 => [x, -z],
        4 => [x, -y],
        5 => [-x, -y],
        _ => unreachable!(),
    }
}
fn dominant(n: I64Vec3) -> usize {
    let m = n.abs().max_element();
    assert!(m > 0);
    let axis = (0..3).find(|&i| n[i].abs() == m).unwrap();
    axis * 2 + usize::from(n[axis] < 0)
}

#[derive(Default, Debug)]
pub(super) struct Stats {
    pub(super) edges: Vec<crate::texture::lod_edges::Edge>,
    changed: usize,
    zero_area: usize,
    collapsed: usize,
    worst_finite: [f64; 2],
    shared: usize,
    seams: [usize; 2],
}
impl Stats {
    pub(super) fn measure(&mut self, faces: &[Triangle], paths: &[Path]) {
        let mut edges = BTreeMap::<_, Vec<_>>::new();
        assert_eq!(faces.len(), paths.len());
        for (&(t, id), path) in faces.iter().zip(paths) {
            let source = dominant(normal(path[0].1));
            let n = normal(t);
            if n == I64Vec3::ZERO {
                self.zero_area += 1;
                continue;
            }
            let axes = [source, dominant(n)];
            self.changed += usize::from(source != axes[1]);
            for (i, f) in axes.into_iter().enumerate() {
                let projected = n[f / 2].abs();
                if projected == 0 {
                    assert_eq!(i, 0);
                    self.collapsed += 1;
                    continue;
                }
                let stretch = n.as_dvec3().length() / projected as f64;
                if i == 1 {
                    assert!(stretch <= 3f64.sqrt() + 1e-12);
                }
                self.worst_finite[i] = self.worst_finite[i].max(stretch);
            }
            for i in 0..3 {
                let (a, b) = (t[i], t[(i + 1) % 3]);
                edges
                    .entry((a.min(b), a.max(b)))
                    .or_default()
                    .push((id, axes));
            }
        }
        for ((a, b), owners) in edges {
            let &[(id, left), (other, right)] = owners.as_slice() else {
                continue;
            };
            if id != other || left[0] != right[0] {
                continue;
            }
            self.shared += 1;
            // With integral endpoints and Repeat, phases agree everywhere on
            // the edge iff both UV increments along the edge are identical.
            let d = (vector(b) - vector(a)).to_array();
            let delta = [uv(left[1], d), uv(right[1], d)];
            if delta[0] != delta[1] {
                self.edges.push(crate::texture::lod_edges::Edge {
                    block: id,
                    face: left[0],
                    delta,
                });
            }
            for i in 0..2 {
                self.seams[i] += usize::from(uv(left[i], d) != uv(right[i], d));
            }
        }
        assert_eq!(self.seams[0], 0);
    }
}

#[test]
fn six_faces_and_oblique_projection() {
    let expected = [[-5, -3], [5, -3], [2, 5], [2, -5], [2, -3], [-2, -3]];
    for (f, corners) in mesher::face_corners().enumerate() {
        let [a, b, c, _] = corners.map(|p| p.map(|v| v as u16));
        assert_eq!(dominant(normal([a, b, c])), f);
        assert_eq!(uv(f, [2, 3, 5]), expected[f]);
    }
    let t = [[0, 0, 0], [0, 0, 1], [1, 2, 0]];
    let mut stats = Stats::default();
    stats.measure(
        &[(t, GRASS)],
        &[vec![(1, [[0, 0, 0], [0, 0, 1], [1, 0, 0]]), (2, t)]],
    );
    assert_eq!(stats.changed, 1);
    assert_eq!(stats.worst_finite, [5f64.sqrt(), 5f64.sqrt() / 2.]);
}
