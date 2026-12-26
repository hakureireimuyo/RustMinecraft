use super::*;

// Orthographic views of the two-material stair fixture. Keep ambiguous seam hits
// separate so triangle iteration order cannot decide the measured material.
pub(super) fn check_stairs(faces: &[Triangle], side: u16, stats: &mut Stats) {
    let mut hits = vec![[None::<(f64, u16)>; 2]; usize::from(side).pow(2)];
    for &(t, id) in faces {
        visit(t, |x, z, view, depth| {
            let hit = &mut hits[z * usize::from(side) + x][view];
            match *hit {
                Some((old, other)) if old == depth && other != id => *hit = Some((depth, AIR)),
                Some((old, _)) if old >= depth => (),
                _ => *hit = Some((depth, id)),
            }
        });
    }
    for pair in hits {
        for (view, expected) in [GRASS, STONE].into_iter().enumerate() {
            match pair[view] {
                None => stats.missing[view] += 1,
                Some((_, AIR)) => stats.ties[view] += 1,
                Some((_, id)) if id != expected => stats.wrong[view] += 1,
                _ => (),
            }
        }
    }
}

#[test]
fn vertical_views_distinguish_material_loss_from_missing_faces() {
    let quad = |y, face, id| Quad {
        face,
        id,
        lo: [0, y, 0],
        hi: [2, y, 2],
    };
    let mut stats = Stats::default();
    let part = prepare(
        2,
        Part {
            walls: vec![quad(1, 3, STONE), quad(3, 2, GRASS), quad(2, 2, STONE)],
            faces: vec![],
        },
    );
    check_stairs(&part.faces, 2, &mut stats);
    assert_eq!(
        (stats.missing, stats.wrong, stats.ties),
        ([0; 2], [0; 2], [0; 2])
    );
    check_stairs(&part.faces[4..], 2, &mut stats);
    assert_eq!((stats.missing, stats.wrong), ([0, 4], [4, 0]));
}

pub(super) fn visit(t: [Point; 3], mut hit: impl FnMut(usize, usize, usize, f64)) {
    let [a, b, c] = t.map(|p| glam::DVec3::from_array(p.map(f64::from)));
    let normal = (b - a).cross(c - a);
    if normal.y == 0. {
        return;
    }
    let view = usize::from(normal.y < 0.);
    let lo = a.min(b).min(c);
    let hi = a.max(b).max(c);
    for z in lo.z as usize..hi.z as usize {
        for x in lo.x as usize..hi.x as usize {
            let q = glam::DVec3::new(x as f64 + 0.5, 0., z as f64 + 0.5);
            let weights = [
                (b - q).cross(c - q).y,
                (c - q).cross(a - q).y,
                (a - q).cross(b - q).y,
            ];
            if weights.iter().any(|w| w * normal.y < 0.) {
                continue;
            }
            let depth = (weights[0] * a.y + weights[1] * b.y + weights[2] * c.y) / normal.y.abs();
            hit(x, z, view, depth);
        }
    }
}
