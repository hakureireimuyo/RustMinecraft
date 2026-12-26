use super::*;

pub(super) fn measure(name: &str, build: impl Fn(i32, i32, bool) -> MeshData) {
    let mut rows = source::generate(|x, z| build(x, z, true));
    let mut inputs = BTreeMap::new();
    let mut probes = BTreeMap::new();
    let mut distribution = BTreeMap::new();
    for x in 0..4 {
        for z in 0..4 {
            let m = build(x, z, false);
            assert_eq!(m.quads, m.faces);
            let vertex = |v: &Vertex| Vec3::from_array([0, 1, 2].map(|i| v.pos[i] as f32));
            let id = |v: &Vertex| (v.packed >> Vertex::BLOCK_SHIFT) as BlockId;
            for q in m.vertices.chunks_exact(4) {
                let center = q.iter().map(vertex).sum::<Vec3>() / 4.;
                probes
                    .entry((x, z))
                    .or_insert_with(Vec::new)
                    .push((center, id(&q[0])));
                *distribution
                    .entry(block::info(id(&q[0])).name)
                    .or_insert(0usize) += 1;
            }
            let faces = m
                .indices
                .chunks_exact(3)
                .map(|t| {
                    let v = |i: usize| &m.vertices[t[i] as usize];
                    Face::new([0, 1, 2].map(|i| vertex(v(i))), [id(v(0)); 2])
                })
                .collect::<Vec<_>>();
            inputs.insert((x, z), faces);
        }
    }
    println!("{name} source={distribution:?}");
    for level in 2..=4 {
        let mut parents = BTreeMap::<_, Vec<Face>>::new();
        let mut next = BTreeMap::<_, Vec<_>>::new();
        let mut errors = [0usize; 2];
        let mut bytes = [0usize; 2];
        let mut snow_hits = [0usize; 2];
        let mut floor = 0;
        let mut total = 0;
        let mut retained = [BTreeSet::new(), BTreeSet::new()];
        let side = 16 << (level - 2);
        for (Key(_, x, z), mesh) in rows.iter_mut().filter(|(k, _)| k.0 == level) {
            let key = (*x, *z);
            let parent = (*x / 2, *z / 2);
            let offset = Vec3::new(*x as f32, 0., *z as f32) * side as f32;
            let faces: Vec<_> = mesh
                .triangles
                .iter()
                .map(|t| {
                    let p = t.map(|i| {
                        Vec3::from_array(mesh.vertices[i as usize].map(f32::from)) + offset
                    });
                    Face::new(p, transfer(&inputs[&key], p))
                })
                .collect();
            let mut counts = vec![BTreeMap::new(); faces.len()];
            for &(q, id) in &probes[&key] {
                let i = nearest(&faces, q);
                for k in 0..2 {
                    errors[k] += usize::from(faces[i].ids[k] != id);
                    snow_hits[k] += usize::from(id == block::SNOW && faces[i].ids[k] == id);
                }
                *counts[i].entry(id).or_insert(0usize) += 1;
                total += 1;
            }
            for c in counts {
                floor += c.values().sum::<usize>() - c.values().max().copied().unwrap_or_default();
            }
            for k in 0..2 {
                mesh.materials = faces.iter().map(|f| f.ids[k]).collect();
                retained[k].extend(mesh.materials.iter().copied());
                let raw = encode(mesh, side, true);
                let blob = compress(&raw, Compression::default());
                bytes[k] += blob.len();
                assert_eq!(unpack(&blob, raw.len(), side).unwrap(), *mesh);
                assert!(errors[k] >= floor);
            }
            parents.entry(parent).or_default().extend(faces);
            next.entry(parent)
                .or_default()
                .extend(probes.remove(&key).unwrap());
        }
        assert_eq!(total, distribution.values().sum::<usize>());
        if name == "road" && level == 4 {
            assert_eq!(snow_hits, [0, 0], "recheck the thin-line counterexample");
        }
        println!(
            "{name} L{level} probes={total} floor={floor} wrong={errors:?} snow_hits={snow_hits:?} bytes={bytes:?} retained={:?}",
            retained.map(|ids| ids
                .into_iter()
                .map(|id| block::info(id).name)
                .collect::<Vec<_>>())
        );
        inputs = parents;
        probes = next;
    }
}
