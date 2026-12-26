use super::*;
use std::collections::HashMap;
use std::io::Read;
use std::process::{Child, Command, Stdio};

type Triangle = [Point; 3];
pub(super) fn world() -> World {
    let mut world = World::new(20261205);
    world.stream(
        ChunkPos::new(-2, 3),
        80,
        128,
        160,
        0,
        Instant::now() + Duration::from_secs(30),
    );
    world
}

pub(super) fn terrain(world: &World, x: i32, z: i32, greedy: bool) -> MeshData {
    let pos = ChunkPos::new(x - 4, z + 1);
    assert!(world.has_neighbors(pos));
    build_mesh(world, pos, greedy, [-64, 0, 16], 1).unwrap()
}

pub(super) fn chunks(build: impl Fn(i32, i32) -> MeshData) -> BTreeMap<(i32, i32), Vec<Triangle>> {
    let mut chunks = BTreeMap::new();
    for x in 0..4 {
        for z in 0..4 {
            let m = build(x, z);
            let faces: Vec<Triangle> = m
                .indices
                .chunks_exact(3)
                .map(|t| {
                    [0, 1, 2].map(|i| {
                        let [x, y, z, _] = m.vertices[t[i] as usize].pos;
                        [x, y, z]
                    })
                })
                .collect();
            chunks.insert((x, z), faces);
        }
    }
    let points = chunks.values().flatten().flatten().copied().collect();
    for faces in chunks.values_mut() {
        // Match the original experiment's depth-first triangle order.
        faces.reverse();
        *faces = lod_edges::split_edges(faces, &points);
    }
    chunks
}

pub(super) fn simplify(input: &[Triangle], level: u8, helper: &mut Child) -> Vec<Triangle> {
    let mut vertices = Vec::new();
    let mut ids = HashMap::new();
    let mut indices = Vec::new();
    for &p in input.iter().flatten() {
        indices.push(*ids.entry(p).or_insert_with(|| {
            vertices.push(p);
            (vertices.len() - 1) as u32
        }));
    }
    simplify_indices(&vertices, &indices, 0.5 * (1 << (level - 2)) as f32, helper)
        .into_iter()
        .map(|t| t.map(|i| vertices[i]))
        .collect()
}

pub(super) fn simplify_indices(
    vertices: &[Point],
    indices: &[u32],
    error: f32,
    helper: &mut Child,
) -> Vec<[usize; 3]> {
    if indices.is_empty() {
        return Vec::new();
    }
    let mut w = Writer::new(0);
    w.u32(vertices.len() as u32);
    w.u32(indices.len() as u32);
    w.f32(error);
    for &v in vertices.iter().flatten() {
        w.u16(v);
    }
    for &i in indices {
        w.u32(i);
    }
    helper
        .stdin
        .as_mut()
        .unwrap()
        .write_all(&w.finish())
        .unwrap();
    let out = helper.stdout.as_mut().unwrap();
    let mut header = [0; 4];
    out.read_exact(&mut header).unwrap();
    let count = u32::from_le_bytes(header) as usize;
    assert!(count <= indices.len() && count % 3 == 0);
    let mut bytes = vec![0; 4 * count];
    out.read_exact(&mut bytes).unwrap();
    let mut r = Reader::new(&bytes);
    (0..count / 3)
        .map(|_| std::array::from_fn(|_| r.u32().unwrap() as usize))
        .collect()
}

pub(super) fn generate(build: impl Fn(i32, i32) -> MeshData) -> Vec<(Key, Mesh)> {
    let mut helper = Command::new("python3")
        .arg("tools/lod_simplify.py")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut chunks = chunks(build);
    let mut samples = vec![];
    for level in 2..=4 {
        let side = 16 << (level - 2);
        let mut parents = BTreeMap::<_, Vec<Triangle>>::new();
        for ((x, z), input) in chunks {
            let faces = simplify(&input, level, &mut helper);
            let mut mesh = Mesh::default();
            let mut ids = HashMap::new();
            for t in &faces {
                let indices = t.map(|p| {
                    *ids.entry(p).or_insert_with(|| {
                        mesh.vertices
                            .push([p[0] - x as u16 * side, p[1], p[2] - z as u16 * side]);
                        u16::try_from(mesh.vertices.len() - 1).unwrap()
                    })
                });
                mesh.triangles.push(indices);
                mesh.materials.push(block::GRANITE);
            }
            samples.push((Key(level, x, z), mesh));
            parents.entry((x / 2, z / 2)).or_default().extend(faces);
        }
        chunks = parents;
    }
    drop(helper.stdin.take());
    assert!(helper.wait().unwrap().success());
    samples
}
