//! Diagnostic only. Follow the surviving face through every split and collapse.
use super::*;
use glam::I64Vec3;
use std::io::Read;
use std::process::Child;
mod intersection;
mod uv;

type Tri = [Point; 3];
type Path = Vec<(u32, Tri)>;
fn vector(p: Point) -> I64Vec3 {
    I64Vec3::from_array(p.map(i64::from))
}
fn normal(t: Tri) -> I64Vec3 {
    let [a, b, c] = t.map(vector);
    (b - a).cross(c - a)
}
fn translate(t: Tri, offset: Point) -> Tri {
    t.map(|p| std::array::from_fn(|i| p[i] + offset[i]))
}
fn reduce(
    mut part: Part,
    mut history: Vec<Path>,
    level: u32,
    helper: &mut Child,
    before: Option<&mut intersection::Counts>,
) -> Result<(Part, Vec<Path>)> {
    let side = 16 << (level - 2);
    assert_eq!(part.faces.len(), history.len());
    part = append_walls(side, part);
    // A vertical wall becomes an input triangle only when its neighbor is known.
    history.extend(
        part.faces[history.len()..]
            .iter()
            .map(|&(t, _)| vec![(1, t)]),
    );
    let (owners, faces): (Vec<_>, Vec<_>) = progressive::split_sources(&part.faces).unzip();
    if let Some(before) = before {
        intersection::scan(&faces, before, None);
    }
    let error = 0.5 * (1 << (level - 2)) as f32;
    let mut batches = BTreeMap::<_, Vec<_>>::new();
    for (owner, (t, id)) in owners.into_iter().zip(faces) {
        batches
            .entry(Policy::Shared.group(t, id))
            .or_default()
            .push((owner, (t, id)));
    }
    part.faces.clear();
    let mut paths = Vec::new();
    for batch in batches.into_values() {
        let (owners, faces): (Vec<_>, Vec<_>) = batch.into_iter().unzip();
        let reduced = progressive::simplify(&faces, error, helper);
        let out = helper.stdout.as_mut().unwrap();
        for &(t, id) in &reduced {
            let mut bytes = [0; 4];
            out.read_exact(&mut bytes)?;
            let index = u32::from_le_bytes(bytes) as usize;
            assert_eq!(faces[index].1, id);
            let mut path = history[owners[index]].clone();
            path.push((level, t));
            paths.push(path);
        }
        part.faces.extend(reduced);
    }
    Ok((part, paths))
}

#[test]
#[ignore = "requires meshoptimizer 0.20 and liblodtrace.so built by tools/lod_trace.py"]
fn trace_stair_hits() -> Result<()> {
    run(false)
}

#[test]
#[ignore = "requires meshoptimizer 0.20 and liblodtrace.so built by tools/lod_trace.py"]
fn trace_terrain_uv() -> Result<()> {
    run(true)
}

fn run(terrain: bool) -> Result<()> {
    let lib = crate::texture::MaterialLibrary::load(
        &block::names().collect::<Vec<_>>(),
        std::path::Path::new("assets"),
        None,
    )?;
    eprintln!("material report {:?}", lib.report());
    let mut helper = Command::new("python3")
        .args(["tools/lod_simplify.py", "--trace"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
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
        let part = Part {
            walls: a.real_mesh(r.center, 2)?.unwrap(),
            faces: vec![],
        };
        nodes.insert((r.center.x, r.center.z), (part, vec![]));
    }
    for level in 2..=4 {
        let side = 16u16 << (level - 2);
        let mut groups = BTreeMap::<_, Vec<_>>::new();
        let mut count = 0;
        let mut mapping = uv::Stats::default();
        let mut before = intersection::Counts::default();
        let mut after = intersection::Counts::default();
        for ((x, z), (part, paths)) in nodes {
            let (part, paths) = reduce(
                part,
                paths,
                level,
                &mut helper,
                (!terrain).then_some(&mut before),
            )?;
            count += part.faces.len();
            mapping.measure(&part.faces, &paths);
            if level == 4 {
                if !terrain {
                    report(&part.faces, &paths, &mut after);
                }
                continue;
            }
            if !terrain {
                intersection::scan(&part.faces, &mut after, None);
            }
            let offset = [
                x.rem_euclid(2) as u16 * side,
                0,
                z.rem_euclid(2) as u16 * side,
            ];
            groups
                .entry((x.div_euclid(2), z.div_euclid(2)))
                .or_default()
                .push((offset, part, paths));
        }
        let edges = std::mem::take(&mut mapping.edges);
        crate::texture::lod_edges::measure(&lib, &edges, &format!("terrain={terrain} LOD {level}"));
        eprintln!("terrain={terrain} LOD {level} triangles={count} {mapping:?}");
        if terrain {
            assert_eq!(count, [2069, 674, 225][level as usize - 2]);
        } else {
            eprintln!("level {level} before {before:?} after {after:?}");
            assert_eq!(
                (before.cross, before.coplanar, before.degenerate),
                (0, 0, 0)
            );
            if level < 4 {
                assert_eq!((after.cross, after.coplanar, after.degenerate), (0, 0, 0));
            }
            assert_eq!(count, [2944, 1888, 1414][level as usize - 2]);
        }
        nodes = groups
            .into_iter()
            .map(|(key, children)| {
                let mut history = vec![];
                let mut parts = vec![];
                for (offset, part, paths) in children {
                    parts.push((offset, part));
                    for mut path in paths {
                        for (_, t) in &mut path {
                            *t = translate(*t, offset);
                        }
                        history.push(path);
                    }
                }
                (key, (join(side, parts), history))
            })
            .collect();
    }
    drop(helper.stdin.take());
    assert!(helper.wait()?.success());
    Ok(())
}

fn report(faces: &[Triangle], paths: &[Path], counts: &mut intersection::Counts) {
    let mut back = BTreeMap::<_, Vec<_>>::new();
    let mut hits = BTreeMap::new();
    for (index, &(t, _)) in faces.iter().enumerate() {
        views::visit(t, |x, z, view, depth| {
            if view != 0 {
                back.entry((x, z))
                    .or_default()
                    .push((-depth, index, faces[index].1));
                return;
            }
            let (best, ids) = hits.entry((x, z)).or_insert((f64::NEG_INFINITY, vec![]));
            if depth > *best {
                *best = depth;
                ids.clear();
            }
            if depth == *best {
                ids.push(index);
            }
        });
    }
    assert_eq!(hits.len(), 4096);
    let mut unique = BTreeSet::new();
    let mut samples = 0;
    let mut coincident = 0;
    for ((x, z), (depth, ids)) in hits {
        if ids.iter().any(|&i| faces[i].1 != STONE) {
            continue;
        }
        samples += 1;
        assert_eq!(ids.len(), 1);
        if back[&(x, z)]
            .iter()
            .any(|&(y, _, id)| y == depth && id == STONE)
        {
            coincident += 1;
        }
        eprintln!(
            "hit x={} z={} y={depth} ids={ids:?} back={:?}",
            x as i32 - 64,
            z,
            back.get(&(x, z))
        );
        unique.extend(ids);
    }
    assert_eq!((samples, coincident), (16, 8));
    assert_eq!(unique.len(), 4);
    for &i in &unique {
        let path = &paths[i];
        assert_eq!(
            path.iter()
                .map(|(_, t)| normal(*t).y.signum())
                .collect::<Vec<_>>(),
            [0, 0, 0, 1]
        );
        eprintln!(
            "triangle {i} normals={:?} path={path:?}",
            path.iter()
                .map(|(l, t)| (*l, normal(*t).y))
                .collect::<Vec<_>>()
        );
    }
    intersection::scan(faces, counts, Some((&unique, paths)));
    assert_eq!((counts.cross, counts.mixed_cross), (50, 50));
    assert_eq!((counts.coplanar, counts.mixed_coplanar), (32, 28));
    assert_eq!(counts.degenerate, 0);
}
