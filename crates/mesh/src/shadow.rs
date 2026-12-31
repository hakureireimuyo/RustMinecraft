//! 独立太阳投影几何。每块瓦片只依赖自己持有的、不透明的实体段。
use crate::{exposed_side, face_corners};

struct Run {
    start: u16,
    end: u16,
    lo: u16,
    hi: u16,
}

/// 从正方形采样网格提取太阳可见的顶面和四向侧壁。太阳在上半球，底面总被背面剔除。
/// 列按 Z 行、X 列排列，每列提供升序、不重叠的非空半开区间，允许空列。
/// 输出是瓦片局部坐标的四角，横向单位和高度均为格，步长只作用于 X/Z。
/// 网格边长乘步长须能用 u16 表示。
pub fn sun_quads(
    columns: &[impl AsRef<[(u16, u16)]>],
    step: u16,
    mut emit: impl FnMut([[u16; 3]; 4]),
) {
    let side = columns.len().isqrt();
    assert_eq!(side * side, columns.len(), "太阳投影需要正方形采样网格");
    assert!(step > 0 && side <= usize::from(u16::MAX / step));
    let mut runs: Vec<Run> = Vec::new();
    for (face, corners) in face_corners().enumerate() {
        if face == 3 {
            continue;
        }
        // X 侧壁沿 Z 延伸，顶面和 Z 侧壁沿 X 延伸。
        let x_wall = face < 2;
        let column = |row: usize, u: usize| {
            let (x, z) = if x_wall { (row, u) } else { (u, row) };
            columns[z * side + x].as_ref()
        };
        for row in 0..side {
            runs.clear();
            let adjacent = match face {
                0 | 4 => (row + 1 < side).then_some(row + 1),
                1 | 5 => row.checked_sub(1),
                _ => None,
            };
            for u in 0..side {
                let start = u as u16 * step;
                let mut append = |lo, hi| {
                    if let Some(last) = runs.last_mut()
                        && last.end == start
                        && last.lo == lo
                        && last.hi == hi
                    {
                        last.end += step;
                    } else {
                        runs.push(Run {
                            start,
                            end: start + step,
                            lo,
                            hi,
                        });
                    }
                };
                let here = column(row, u);
                // 外缘是本瓦片所拥有的实体截面。两块相接时各自的截面都在实体内部或表面。
                let neighbor = adjacent.map_or(&[][..], |n| column(n, u));
                for (i, &(lo, hi)) in here.iter().enumerate() {
                    if face == 2 {
                        if here.get(i + 1).is_none_or(|next| next.0 > hi) {
                            append(hi, hi);
                        }
                    } else {
                        exposed_side(lo, hi, Some(neighbor.iter().copied()), &mut append);
                    }
                }
            }
            let base = row as u16 * step;
            for run in &runs {
                let length = run.end - run.start;
                let (x, z, dx, dz) = if x_wall {
                    (base, run.start, step, length)
                } else {
                    (run.start, base, length, step)
                };
                emit(corners.map(|[cx, cy, cz]| {
                    [
                        x + cx as u16 * dx,
                        if cy == 0 { run.lo } else { run.hi },
                        z + cz as u16 * dz,
                    ]
                }));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_columns_emit_nothing_and_touching_spans_have_no_internal_roof() {
        let empty: &[(u16, u16)] = &[];
        sun_quads(&[empty; 4], 1, |_| panic!("空瓦片产生了投影面"));

        let mut roofs = Vec::new();
        sun_quads(&[[(0, 2), (2, 3), (5, 6), (7, 8), (9, 10)]], 1, |quad| {
            if quad[0][1] == quad[2][1] {
                roofs.push(quad[0][1]);
            }
        });
        assert_eq!(roofs, [3, 6, 8, 10]);
    }

    #[test]
    fn flat_tile_has_four_outer_walls_and_no_internal_faces() {
        let mut quads = Vec::new();
        sun_quads(&[[(0, 8)]; 4], 16, |q| quads.push(q));
        assert_eq!(quads.len(), 6); // Two top strips plus four sides.
        assert!(quads.contains(&[[32, 0, 32], [32, 0, 0], [32, 8, 0], [32, 8, 32]]));
        assert!(quads.contains(&[[0, 8, 16], [32, 8, 16], [32, 8, 0], [0, 8, 0]]));
    }

    #[test]
    fn a_void_stays_open_and_only_exposed_intervals_face_the_next_column() {
        let columns: [&[(u16, u16)]; 4] = [&[(0, 3), (7, 9)], &[(0, 8)], &[], &[]];
        let mut quads = Vec::new();
        sun_quads(&columns, 2, |q| quads.push(q));
        let spans = |x| {
            let mut ranges: Vec<_> = quads
                .iter()
                .filter(|q| q.iter().all(|v| v[0] == x))
                .map(|q| (q[0][1], q[2][1]))
                .collect();
            ranges.sort_unstable();
            ranges
        };
        assert_eq!(spans(0), [(0, 3), (7, 9)]);
        assert_eq!(spans(2), [(3, 7), (8, 9)]);
        assert_eq!(spans(4), [(0, 8)]);
        assert_eq!(quads.iter().filter(|q| q[0][1] == q[2][1]).count(), 3);
    }
}
