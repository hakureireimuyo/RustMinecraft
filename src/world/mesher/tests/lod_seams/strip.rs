use super::*;
use glam::IVec3;

// Two input polylines occupy opposite sides of a one-block-wide test strip.
// Advance on the fine side until the next retained vertex, then close the fan.
pub(super) fn verify(fine: &[P], coarse: &[P]) -> usize {
    let mut edges = BTreeMap::new();
    let mut count = 0;
    let mut emit = |t: [[i32; 3]; 3]| {
        let [a, b, c] = t.map(IVec3::from_array);
        assert_ne!((b - a).cross(c - a), IVec3::ZERO);
        for i in 0..3 {
            let (p, q) = (t[i], t[(i + 1) % 3]);
            let e = edges.entry((p.min(q), p.max(q))).or_insert((0, 0));
            e.0 += 1;
            e.1 += if p < q { 1 } else { -1 };
        }
        count += 1;
    };
    let f = |i: usize| [fine[i].0, fine[i].1, 0];
    let c = |i: usize| [coarse[i].0, coarse[i].1, 1];
    let mut i = 0;
    assert_eq!(fine[0], coarse[0]);
    for j in 1..coarse.len() {
        while fine[i] != coarse[j] {
            emit([f(i), f(i + 1), c(j - 1)]);
            i += 1;
        }
        emit([f(i), c(j), c(j - 1)]);
    }
    assert_eq!(i + 1, fine.len());
    let mut check = |a: [i32; 3], b: [i32; 3]| {
        assert_eq!(
            edges.remove(&(a.min(b), a.max(b))),
            Some((1, if a < b { 1 } else { -1 }))
        );
    };
    for j in 1..fine.len() {
        check(f(j - 1), f(j));
    }
    for j in 1..coarse.len() {
        check(c(j), c(j - 1));
    }
    check(c(0), f(0));
    check(f(i), c(coarse.len() - 1));
    assert!(edges.values().all(|&e| e == (2, 0)));
    count
}
