use super::*;

#[derive(Default, Debug)]
pub(super) struct Stats {
    pub pairs: [usize; 2],
    input: [usize; 2],
    output: [usize; 2],
    strip_triangles: [usize; 2],
}

#[derive(Debug)]
pub(super) struct Side {
    lines: Edges,
    ends: Edges,
}

fn segments(paths: &[Vec<P>]) -> Edges {
    let mut edges = Edges::new();
    for path in paths {
        for e in path.windows(2) {
            assert!(edges.insert((e[0].min(e[1]), e[0].max(e[1]))));
        }
    }
    edges
}

pub(super) fn leaf(lines: &Edges, ends: Edges) -> Side {
    Side {
        lines: segments(&guard::checked(&paths(lines).unwrap(), 1)),
        ends,
    }
}

// Release the midpoint when two former corners become part of one edge.
fn join(children: &[Side], mid: i32) -> Side {
    let [a, b] = children else { unreachable!() };
    let mut lines: Edges = a.lines.union(&b.lines).copied().collect();
    let mut ends = Edges::new();
    for &e in a.ends.symmetric_difference(&b.ends) {
        if e.0.0 == mid {
            lines.insert(e);
        } else {
            ends.insert(e);
        }
    }
    Side { lines, ends }
}

impl Stats {
    pub(super) fn check(&mut self, mut sides: [Vec<Side>; 2]) {
        for level in 0..2 {
            let mut next = [vec![], vec![]];
            for i in 0..sides[0].len() / 2 {
                let mid = (2 * i as i32 + 1) * (16 << level);
                let [left, right] = sides
                    .each_ref()
                    .map(|row| join(&row[2 * i..2 * i + 2], mid));
                assert_eq!(left.lines, right.lines);
                let fine = paths(&left.lines).expect("branch or loop in terrain fixture");
                let tol = 2 << level;
                let reduced = guard::checked(&fine, tol);
                let coarse = segments(&reduced);
                let other = segments(&guard::checked(&paths(&right.lines).unwrap(), tol));
                assert_eq!(coarse, other);
                self.pairs[level] += 1;
                self.input[level] += fine.iter().map(|p| p.len() - 1).sum::<usize>();
                self.output[level] += coarse.len();
                for (p, q) in fine.iter().zip(&reduced) {
                    self.strip_triangles[level] += strip::verify(p, q);
                }
                next[0].push(Side {
                    lines: coarse,
                    ends: left.ends,
                });
                next[1].push(Side {
                    lines: other,
                    ends: right.ends,
                });
            }
            sides = next;
        }
    }
}

#[test]
fn lod_seams_flat_parent_releases_old_endpoints() {
    let leaf = |x| Side {
        lines: Edges::from([((x, 3), (x + 16, 3))]),
        ends: Edges::new(),
    };
    let joined = join(&[leaf(-16), leaf(0)], 0);
    let paths = paths(&joined.lines).unwrap();
    assert_eq!(
        segments(&guard::checked(&paths, 2)),
        Edges::from([((-16, 3), (16, 3))])
    );
    assert_eq!(strip::verify(&paths[0], &[(-16, 3), (16, 3)]), 3);
}
