use super::*;

fn turn(a: P, b: P, c: P) -> i64 {
    i64::from(b.0 - a.0) * i64::from(c.1 - a.1) - i64::from(b.1 - a.1) * i64::from(c.0 - a.0)
}

fn intersects(a: P, b: P, c: P, d: P) -> bool {
    let overlap = |a: i32, b: i32, c: i32, d: i32| a.min(b) <= c.max(d) && c.min(d) <= a.max(b);
    overlap(a.0, b.0, c.0, d.0)
        && overlap(a.1, b.1, c.1, d.1)
        && turn(a, b, c).signum() * turn(a, b, d).signum() <= 0
        && turn(c, d, a).signum() * turn(c, d, b).signum() <= 0
}

// Use the original paths for this side if the proposed chords collide.
pub(super) fn checked(fine: &[Vec<P>], tol: i64) -> Vec<Vec<P>> {
    let coarse: Vec<_> = fine.iter().map(|p| simplify(p, tol)).collect();
    let mut seen = Vec::new();
    for path in &coarse {
        for (i, e) in path.windows(2).enumerate() {
            let (a, b) = (e[0], e[1]);
            for &(c, d) in &seen {
                if i > 0 && d == a {
                    if turn(c, d, b) != 0 || !intersects(c, d, b, b) && !intersects(a, b, c, c) {
                        continue;
                    }
                }
                if intersects(a, b, c, d) {
                    return fine.to_vec();
                }
            }
            seen.push((a, b));
        }
    }
    coarse
}
