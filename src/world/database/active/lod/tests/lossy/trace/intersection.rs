use super::*;
#[derive(PartialEq, Eq, Debug, Clone, Copy)]
enum Contact {
    Outside,
    Cross,
    Coplanar,
}

// Strict separating-axis test on the small integer fixture. A shared edge or
// vertex alone has zero overlap on a separating axis and is not a crossing.
fn contact(a: Tri, b: Tri) -> Contact {
    let (n, m) = (normal(a), normal(b));
    if n == I64Vec3::ZERO || m == I64Vec3::ZERO {
        return Contact::Outside;
    }
    let (a, b) = (a.map(vector), b.map(vector));
    let separates = |axis: I64Vec3| {
        if axis == I64Vec3::ZERO {
            return false;
        }
        let interval = |t: [I64Vec3; 3]| {
            let p = t.map(|v| axis.dot(v));
            (p[0].min(p[1]).min(p[2]), p[0].max(p[1]).max(p[2]))
        };
        let ((lo, hi), (l, h)) = (interval(a), interval(b));
        hi <= l || h <= lo
    };
    let edges = |[x, y, z]: [I64Vec3; 3]| [y - x, z - y, x - z];
    if n.cross(m) == I64Vec3::ZERO {
        if n.dot(a[0] - b[0]) != 0
            || edges(a)
                .into_iter()
                .chain(edges(b))
                .any(|e| separates(n.cross(e)))
        {
            return Contact::Outside;
        }
        return Contact::Coplanar;
    }
    if separates(n)
        || separates(m)
        || edges(a)
            .into_iter()
            .any(|e| edges(b).into_iter().any(|f| separates(e.cross(f))))
    {
        Contact::Outside
    } else {
        Contact::Cross
    }
}

#[derive(Default, Debug)]
pub(super) struct Counts {
    pub cross: usize,
    pub coplanar: usize,
    pub degenerate: usize,
    pub mixed_cross: usize,
    pub mixed_coplanar: usize,
}
pub(super) fn scan(
    faces: &[Triangle],
    counts: &mut Counts,
    selected: Option<(&BTreeSet<usize>, &[Path])>,
) {
    counts.degenerate += faces
        .iter()
        .filter(|(t, _)| normal(*t) == I64Vec3::ZERO)
        .count();
    let bounds: Vec<_> = faces
        .iter()
        .map(|(t, _)| {
            let [a, b, c] = t.map(vector);
            (a.min(b).min(c), a.max(b).max(c))
        })
        .collect();
    let mut partners = BTreeMap::<usize, usize>::new();
    let mut origins = BTreeMap::new();
    for (i, &(a, _)) in faces.iter().enumerate() {
        for (j, &(b, _)) in faces.iter().enumerate().skip(i + 1) {
            if bounds[i].1.cmplt(bounds[j].0).any() || bounds[j].1.cmplt(bounds[i].0).any() {
                continue;
            }
            let kind = contact(a, b);
            match kind {
                Contact::Outside => continue,
                Contact::Cross => {
                    counts.cross += 1;
                    counts.mixed_cross += usize::from(faces[i].1 != faces[j].1);
                }
                Contact::Coplanar => {
                    counts.coplanar += 1;
                    counts.mixed_coplanar += usize::from(faces[i].1 != faces[j].1);
                }
            }
            if let Some((ids, paths)) = selected {
                let (stone, grass) = if faces[i].1 == STONE { (i, j) } else { (j, i) };
                if kind == Contact::Cross {
                    let start = |index: usize| normal(paths[index][0].1).y.signum();
                    *origins.entry((start(stone), start(grass))).or_insert(0) += 1;
                }
                if ids.contains(&i) || ids.contains(&j) {
                    let (side, bottom) = if ids.contains(&i) { (i, j) } else { (j, i) };
                    assert_eq!(kind, Contact::Coplanar);
                    assert_eq!(faces[bottom].1, STONE);
                    assert!(normal(paths[bottom][0].1).y < 0);
                    assert!(normal(a).dot(normal(b)) < 0);
                    assert!(partners.insert(side, bottom).is_none());
                }
            }
        }
    }
    if let Some((ids, _)) = selected {
        assert_eq!(partners.len(), ids.len());
        assert_eq!(origins, BTreeMap::from([((-1, 1), 50)]));
        eprintln!(
            "side to bottom overlap: {partners:?}, crossings by source normal Y (stone,grass): {origins:?}"
        );
    }
}

#[test]
fn separates_boundary_contacts_from_interior_overlap() {
    let a = [[0, 2, 0], [4, 2, 0], [0, 2, 4]];
    for (b, kind) in [
        ([[0, 2, 0], [4, 2, 0], [2, 4, 2]], Contact::Outside),
        ([[4, 2, 4], [4, 2, 0], [0, 2, 4]], Contact::Outside),
        ([[1, 0, 1], [1, 4, 1], [2, 2, 2]], Contact::Cross),
        ([[1, 2, 1], [4, 2, 1], [1, 2, 4]], Contact::Coplanar),
    ] {
        assert_eq!(contact(a, b), kind);
        assert_eq!(contact(b, a), kind);
    }
}
