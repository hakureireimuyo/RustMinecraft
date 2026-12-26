//! Feed only the previous level's triangles and unsimplified perimeter walls to each parent.
use super::*;
use crate::world::mesher::{
    self,
    progressive::{self, Triangle},
};
use glam::Vec3;
use std::{
    collections::{BTreeMap, BTreeSet},
    process::{Command, Stdio},
};
mod trace;
mod views;
use views::check_stairs;
type Point = [u16; 3];
#[derive(Default)]
struct Part {
    walls: Mesh,
    faces: Vec<Triangle>,
}

fn prepare(side: u16, part: Part) -> Part {
    let mut part = append_walls(side, part);
    part.faces = progressive::split(&part.faces);
    part
}
fn append_walls(side: u16, mut part: Part) -> Part {
    let corners: Vec<_> = mesher::face_corners().collect();
    part.walls.retain(|q| {
        let n = usize::from(q.face / 2);
        if n != 1 && (q.lo[n] == 0 || q.lo[n] == side) {
            return true;
        }
        let [a, b, c, d] = corners[q.face as usize]
            .map(|v| std::array::from_fn(|i| if v[i] == 0 { q.lo[i] } else { q.hi[i] }));
        part.faces.extend([([a, b, c], q.id), ([a, c, d], q.id)]);
        false
    });
    part
}
fn parent(half: u16, parts: Vec<(Point, Part)>) -> Part {
    prepare(2 * half, join(half, parts))
}
fn join(half: u16, parts: Vec<(Point, Part)>) -> Part {
    let mut faces = vec![];
    let mut walls = vec![];
    for (offset, child) in parts {
        for (t, id) in child.faces {
            faces.push((t.map(|p| std::array::from_fn(|i| p[i] + offset[i])), id));
        }
        walls.push((offset, child.walls));
    }
    Part {
        faces,
        walls: mesh::combine(half, walls),
    }
}
fn boundary(faces: &[Triangle]) -> BTreeSet<(Point, Point)> {
    let mut counts = BTreeMap::new();
    for (t, _) in faces {
        for i in 0..3 {
            let (a, b) = (t[i], t[(i + 1) % 3]);
            *counts.entry((a.min(b), a.max(b))).or_insert(0) += 1;
        }
    }
    counts
        .into_iter()
        .filter_map(|(edge, n)| (n == 1).then_some(edge))
        .collect()
}
fn probes(mesh: &Mesh, side: u16) -> Vec<(Vec3, u16)> {
    let mut result = Vec::new();
    for q in mesh {
        let n = usize::from(q.face / 2);
        if n != 1 && (q.lo[n] == 0 || q.lo[n] == side) {
            continue;
        }
        let u = (n + 1) % 3;
        let v = (n + 2) % 3;
        for x in q.lo[u]..q.hi[u] {
            for y in q.lo[v]..q.hi[v] {
                let mut p = Vec3::from_array(q.lo.map(f32::from));
                p[u] = x as f32 + 0.5;
                p[v] = y as f32 + 0.5;
                result.push((p, q.id));
            }
        }
    }
    result
}

#[test]
fn independent_walls_close_only_when_the_neighbor_is_present() {
    let block = |x| Quad {
        face: 2,
        id: STONE,
        lo: [x, 1, 0],
        hi: [x + 1, 1, 1],
    };
    let wall = |x, face| Quad {
        face,
        id: STONE,
        lo: [x, 0, 0],
        hi: [x, 1, 1],
    };
    let leaf = |x, face| {
        prepare(
            16,
            Part {
                walls: vec![block(if x == 16 { 15 } else { 0 }), wall(x, face)],
                faces: vec![],
            },
        )
    };
    let single = parent(16, vec![([0; 3], leaf(16, 0))]);
    assert_eq!(single.faces.len(), 4);
    let both = parent(16, vec![([0; 3], leaf(16, 0)), ([16, 0, 0], leaf(0, 1))]);
    assert_eq!(both.faces.len(), 4);
    assert!(both.faces.iter().all(|(t, _)| t.iter().all(|p| p[1] == 1)));
}

#[derive(Debug, Default)]
struct Stats {
    input: usize,
    output: usize,
    peak: usize,
    raw: usize,
    packed: usize,
    wall_bytes: usize,
    mismatches: usize,
    samples: usize,
    changes: usize,
    wrong: [usize; 2],
    missing: [usize; 2],
    ties: [usize; 2],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Policy {
    Shared,
    Material,
    HalfBlock,
    Orientation,
}
impl Policy {
    fn group(self, t: [Point; 3], id: u16) -> (u16, i32) {
        let material = if self == Self::Material || !block::info(id).is_opaque {
            id
        } else {
            AIR
        };
        let orientation = if self == Self::Orientation {
            let [a, b, c] = t.map(|p| glam::IVec3::from_array(p.map(i32::from)));
            (b - a).cross(c - a).y.signum()
        } else {
            0
        };
        (material, orientation)
    }
}

#[test]
#[ignore = "requires Python 3 and libmeshoptimizer.so.2d (0.20)"]
fn progressive_lossy_database_mesh() -> Result<()> {
    let mut helper = Command::new("python3")
        .arg("tools/lod_simplify.py")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    for (terrain, policy) in [true, false].into_iter().flat_map(|terrain| {
        [
            Policy::Shared,
            Policy::Material,
            Policy::HalfBlock,
            Policy::Orientation,
        ]
        .map(|policy| (terrain, policy))
    }) {
        let tmp = Temp::new();
        let area: Vec<_> = (-4..0)
            .flat_map(|x| (0..4).map(move |z| region(x, z)))
            .collect();
        let mut a = open(&tmp, if terrain { &[] } else { &area })?;
        a.reconcile(&area, state(0.))?;
        if !terrain {
            build_stairs(&mut a)?;
        }
        a.reconcile(&[], state(1.))?;
        let mut nodes = BTreeMap::new();
        for r in area {
            let walls = a.real_mesh(r.center, 2)?.unwrap();
            nodes.insert(
                (r.center.x, r.center.z),
                prepare(
                    16,
                    Part {
                        walls,
                        faces: vec![],
                    },
                ),
            );
        }
        for level in 2..=4 {
            let side = 16u16 << (level - 2);
            let mut groups = BTreeMap::<_, Vec<_>>::new();
            let mut stats = Stats::default();
            for ((x, z), mut part) in nodes {
                let mut batches = BTreeMap::<_, Vec<_>>::new();
                for (t, id) in part.faces.drain(..) {
                    let group = policy.group(t, id);
                    batches.entry(group).or_default().push((t, id));
                }
                for (group, faces) in batches {
                    let before = boundary(&faces);
                    stats.input += faces.len();
                    let error = if policy == Policy::HalfBlock {
                        0.5
                    } else {
                        0.5 * (1 << (level - 2)) as f32
                    };
                    let reduced = progressive::simplify(&faces, error, &mut helper);
                    let after = boundary(&reduced);
                    let changes = before.symmetric_difference(&after).count();
                    if changes > 0 {
                        eprintln!("{x},{z} group {group:?} changes {changes}");
                    }
                    stats.changes += changes;
                    stats.output += reduced.len();
                    part.faces.extend(reduced);
                }
                if !terrain {
                    check_stairs(&part.faces, side, &mut stats);
                }
                let (size, compressed) = progressive::roundtrip(&part.faces, side);
                let walls = store::encode(&part.walls)?;
                part.walls = store::decode(&walls, side, 1024)?;
                stats.wall_bytes += walls.len();
                stats.raw += size + walls.len();
                stats.packed += compressed + walls.len();
                stats.peak = stats.peak.max(size + walls.len());
                // The original geometry is an oracle only. Parents never read it.
                let exact = a
                    .real_mesh(
                        ChunkPos::new(x * i32::from(side / 16), z * i32::from(side / 16)),
                        level,
                    )?
                    .unwrap();
                let points = probes(&exact, side);
                stats.samples += points.len();
                stats.mismatches += progressive::mismatch(&part.faces, &points);
                let offset = [
                    x.rem_euclid(2) as u16 * side,
                    0,
                    z.rem_euclid(2) as u16 * side,
                ];
                groups
                    .entry((x.div_euclid(2), z.div_euclid(2)))
                    .or_default()
                    .push((offset, part));
            }
            eprintln!("terrain={terrain} policy={policy:?} LOD {level}: {stats:?}");
            assert_eq!(stats.changes, 0);
            if !terrain && matches!(policy, Policy::HalfBlock | Policy::Orientation) {
                assert_eq!(stats.wrong, [0; 2]);
                assert_eq!(stats.missing, [0; 2]);
                assert_eq!(stats.ties, [0; 2]);
            }
            if level == 4 {
                break;
            }
            nodes = groups
                .into_iter()
                .map(|(key, parts)| (key, parent(side, parts)))
                .collect();
        }
        assert_eq!(a.world.loaded_count(), 0);
    }
    drop(helper.stdin.take());
    assert!(helper.wait()?.success());
    Ok(())
}

fn build_stairs(a: &mut ActiveWorld) -> Result<()> {
    let mut edits = vec![];
    for x in -64..0 {
        for z in 0..64 {
            let y = 20 + ((x + 64) / 4 + z / 4) % 4;
            edits.extend([([x, y, z], STONE), ([x, y + 1, z], GRASS)]);
        }
    }
    a.edit(&edits)?;
    Ok(())
}
