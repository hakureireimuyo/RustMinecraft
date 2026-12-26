//! CPU-only adapter shared with the database LOD probe.
use super::*;
use glam::Vec3;
use std::{collections::HashMap, process::Child};

pub(in crate::world) type Triangle = ([Point; 3], BlockId);

pub(in crate::world) fn split(input: &[Triangle]) -> Vec<Triangle> {
    split_sources(input).map(|(_, face)| face).collect()
}
pub(in crate::world) fn split_sources(
    input: &[Triangle],
) -> impl Iterator<Item = (usize, Triangle)> + '_ {
    let points = input.iter().flat_map(|(t, _)| *t).collect();
    input.iter().enumerate().flat_map(move |(i, &(t, id))| {
        lod_edges::split_edges(&[t], &points)
            .into_iter()
            .map(move |t| (i, (t, id)))
    })
}

pub(in crate::world) fn simplify(
    input: &[Triangle],
    error: f32,
    helper: &mut Child,
) -> Vec<Triangle> {
    let mut vertices = Vec::new();
    let mut ids = HashMap::new();
    let mut indices = vec![];
    let mut materials = vec![];
    // Duplicate positions across material seams so every surviving triangle
    // keeps a discrete source material, even on a thin overhang.
    for &(t, id) in input {
        for p in t {
            indices.push(*ids.entry((p, id)).or_insert_with(|| {
                vertices.push(p);
                materials.push(id);
                (vertices.len() - 1) as u32
            }));
        }
    }
    source::simplify_indices(&vertices, &indices, error, helper)
        .into_iter()
        .map(|t| {
            let id = materials[t[0]];
            assert!(t.iter().all(|&i| materials[i] == id));
            (t.map(|i| vertices[i]), id)
        })
        .collect()
}

pub(in crate::world) fn roundtrip(faces: &[Triangle], side: u16) -> (usize, usize) {
    let mut mesh = Mesh::default();
    let mut ids = HashMap::new();
    for &(t, id) in faces {
        mesh.triangles.push(t.map(|p| {
            *ids.entry(p).or_insert_with(|| {
                mesh.vertices.push(p);
                u16::try_from(mesh.vertices.len() - 1).unwrap()
            })
        }));
        mesh.materials.push(id);
    }
    let raw = encode(&mesh, side, true);
    let compressed = compress(&raw, Compression::new(6));
    assert_eq!(unpack(&compressed, raw.len(), side).unwrap(), mesh);
    (raw.len(), compressed.len())
}

pub(in crate::world) fn mismatch(faces: &[Triangle], probes: &[(Vec3, BlockId)]) -> usize {
    if faces.is_empty() {
        return probes.len();
    }
    let geometry: Vec<_> = faces
        .iter()
        .map(|&(t, id)| transfer::Face::new(t.map(|p| Vec3::from_array(p.map(f32::from))), [id; 2]))
        .collect();
    probes
        .iter()
        .filter(|&&(p, id)| faces[transfer::nearest(&geometry, p)].1 != id)
        .count()
}
