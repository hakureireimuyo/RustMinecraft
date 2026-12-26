use super::*;
use std::process::{Command, Stdio};

#[derive(Default)]
struct Node {
    geometry: Vec<[Point; 3]>,
    surface: Surface,
    tops: shared::Tops,
}
fn vector(p: Point) -> Vec3 {
    Vec3::from_array(p.map(f32::from))
}
fn probe(name: &str, build: fn(i32, i32, bool) -> MeshData) {
    let mut helper = Command::new("python3")
        .arg("tools/lod_simplify.py")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut nodes = BTreeMap::new();
    let mut probes = BTreeMap::new();
    for ((x, z), geometry) in source::chunks(|x, z| build(x, z, true)) {
        let m = build(x, z, false);
        let pos = |v: &Vertex| vector([v.pos[0], v.pos[1], v.pos[2]]);
        let id = |v: &Vertex| (v.packed >> Vertex::BLOCK_SHIFT) as BlockId;
        let mut surface = Surface::default();
        for t in m.indices.chunks_exact(3) {
            let v = [0, 1, 2].map(|i| &m.vertices[t[i] as usize]);
            surface.faces.push(Face::new(v.map(pos), [id(v[0]); 2]));
            surface.patches.push(vec![]);
        }
        let mut tops = shared::Tops::default();
        for q in m.vertices.chunks_exact(4) {
            if q[0].packed & 7 == 2 {
                tops.insert(q.iter().map(pos).sum::<Vec3>() / 4., id(&q[0]));
            }
        }
        nodes.insert(
            (x, z),
            Node {
                geometry,
                surface,
                tops,
            },
        );
        probes.insert(
            (x, z),
            m.vertices
                .chunks_exact(4)
                .map(|q| {
                    (
                        q.iter().map(pos).sum::<Vec3>() / 4.,
                        id(&q[0]),
                        q[0].packed & 7 == 2,
                    )
                })
                .collect::<Vec<_>>(),
        );
    }
    for level in 2..=4 {
        let side = 16u16 << (level - 2);
        let mut parents = BTreeMap::<_, Node>::new();
        let mut next = BTreeMap::<_, Vec<_>>::new();
        let mut sizes = [0; 3];
        let mut switches = [0usize; 2];
        let mut top_error = [0f64; 2];
        let mut tops = 0;
        let mut types = [0usize; 4];
        let mut error = [0f64; 3];
        let mut footprints = BTreeMap::<_, [Vec3; 4]>::new();
        let mut count = 0;
        let mut slopes = 0;
        for ((x, z), node) in nodes {
            let triangles = source::simplify(&node.geometry, level, &mut helper);
            let origin = [x as u16 * side, 0, z as u16 * side];
            let mut mesh = Mesh::default();
            let mut index = BTreeMap::new();
            let mut patches = vec![];
            for t in triangles {
                let p = t.map(vector);
                let center = p.into_iter().sum::<Vec3>() / 3.;
                let id = node.surface.faces[nearest(&node.surface.faces, center)].ids[0];
                let patch = node.surface.bake(&Face::new(p, [id; 2]), level);
                types[[0, 1, 4, 16]
                    .iter()
                    .position(|&n| n == patch.len())
                    .unwrap()] += 1;
                patches.push(patch);
                mesh.materials.push(id);
                mesh.triangles.push(t.map(|v| {
                    *index.entry(v).or_insert_with(|| {
                        mesh.vertices
                            .push(std::array::from_fn(|i| v[i] - origin[i]));
                        u16::try_from(mesh.vertices.len() - 1).unwrap()
                    })
                }));
            }
            let raw = encode(&mesh, side, true);
            let blob = compress(&raw, Compression::default());
            sizes[0] += blob.len();
            let decoded = unpack(&blob, raw.len(), side).unwrap();
            assert_eq!(mesh, decoded);
            let (patches, bytes) = roundtrip(&patches);
            sizes[1] += bytes;
            let mut out = Node::default();
            for (t, id) in decoded.triangles.iter().zip(decoded.materials) {
                let tri =
                    t.map(|i| std::array::from_fn(|j| decoded.vertices[i as usize][j] + origin[j]));
                out.geometry.push(tri);
                let [a, b, c] = tri.map(vector);
                let normal = (b - a).cross(c - a);
                slopes +=
                    usize::from(normal.to_array().into_iter().filter(|&v| v != 0.).count() > 1);
                out.surface.faces.push(Face::new([a, b, c], [id; 2]));
            }
            out.surface.patches = patches;
            let (map, bytes) = node.tops.reduce(origin, level);
            sizes[2] += bytes;
            out.tops = map;
            // Original centers are used only to score the decoded result.
            let points = probes.remove(&(x, z)).unwrap();
            for &(q, id, top) in &points {
                let i = nearest(&out.surface.faces, q);
                let f = &out.surface.faces[i];
                let target = linear(block::info(id).color);
                let point = shared::top_point(f, q);
                let shared = point.map_or_else(|| color(f), |p| out.tops.lookup(p, origin, level));
                switches[usize::from(top)] += usize::from(top != point.is_some());
                if top {
                    tops += 1;
                    for (k, c) in [out.tops.lookup(q, origin, level), shared]
                        .into_iter()
                        .enumerate()
                    {
                        top_error[k] += (target - linear(c)).abs().element_sum() as f64 / 3.;
                    }
                }
                let colors = [color(f), sample(f, &out.surface.patches[i], q), shared];
                if name == "road" {
                    let key = ((q.x as u16) >> (level - 1), (q.z as u16) >> (level - 1));
                    let sums = footprints.entry(key).or_default();
                    sums[0] += target;
                    sums[1] += linear(colors[0]);
                    sums[2] += linear(colors[1]);
                    sums[3] += linear(colors[2]);
                }
                for (k, c) in colors.into_iter().enumerate() {
                    error[k] += (target - linear(c)).abs().element_sum() as f64 / 3.;
                }
                count += 1;
            }
            let key = (x / 2, z / 2);
            next.entry(key).or_default().extend(points);
            let parent = parents.entry(key).or_default();
            parent.tops.merge(out.tops);
            parent.geometry.extend(out.geometry);
            parent.surface.faces.extend(out.surface.faces);
            parent.surface.patches.extend(out.surface.patches);
        }
        assert_eq!(tops, 4096);
        let top_mae = top_error.map(|v| v / tops as f64);
        println!("shared {name} L{level} switches={switches:?} top_mae={top_mae:.6?}");
        let mae = error.map(|v| v / count as f64);
        println!("patch {name} L{level} count={count} slopes={slopes} types={types:?} bytes={sizes:?} mae={mae:.6?}");
        assert_eq!(count, if name == "road" { 4096 } else { 8350 });
        if name == "road" {
            road_error(level, footprints);
        }
        nodes = parents;
        probes = next;
    }
    drop(helper.stdin.take());
    assert!(helper.wait().unwrap().success());
}
#[test]
#[ignore = "requires Python 3 and libmeshoptimizer.so.2d (0.20)"]
fn lod_storage_patch_transfer() {
    probe("terraces", terraces);
    probe("road", road_mesh);
}

fn road_error(level: u8, footprints: BTreeMap<(u16, u16), [Vec3; 4]>) {
    let side = 64u16 >> (level - 1);
    let area = (1u32 << (2 * (level - 1))) as f32;
    assert_eq!(footprints.len(), usize::from(side).pow(2));
    let mut mae = [0f64; 3];
    let mut hits = [0; 3];
    let mut spill = [0; 3];
    let base = linear(block::info(block::BASALT).color);
    for ((x, z), [target, a, b, c]) in footprints {
        let line = x == 23 >> (level - 1) || z == 41 >> (level - 1);
        for (i, sum) in [a, b, c].into_iter().enumerate() {
            mae[i] += (sum - target).abs().element_sum() as f64 / (3. * 4096.);
            if (sum / area - base).abs().max_element() > 1e-6 {
                if line {
                    hits[i] += 1;
                } else {
                    spill[i] += 1;
                }
            }
        }
    }
    assert_eq!((hits[2], spill[2]), (2 * side - 1, 0));
    println!(
        "footprint road L{level} expected={} hits={hits:?} spill={spill:?} mae={mae:.6?}",
        2 * side - 1
    );
}
