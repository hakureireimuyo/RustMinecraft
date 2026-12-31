use super::*;
use mesh::{
    Vertex,
    reference::{FACES, MeshBuilder, QuadKey, mesh_full},
};
use std::collections::BTreeSet;
use std::hint::black_box;
use std::time::{Duration, Instant};

#[test]
fn fixed_mesher_workload_benchmark() {
    const WARMUP: usize = 10;
    const BATCHES: usize = 7;
    const ITERATIONS: usize = 40;

    let pos = ChunkPos::new(-2, 3);
    let mut world = World::new(20261205);
    world.stream(pos, 16, 128, 9, 0, Instant::now() + Duration::from_secs(30));
    assert!(world.has_neighbors(pos));

    let expected = {
        let mesh = build_mesh(&world, pos, true, [0; 3], 1).unwrap();
        (
            mesh.faces,
            mesh.quads,
            mesh.holes,
            mesh.vertices.len(),
            mesh.indices.len(),
        )
    };
    assert_eq!(expected, (920, 665, 0, 2660, 3990));
    for _ in 0..WARMUP {
        let mesh = build_mesh(&world, pos, true, [0; 3], 1).unwrap();
        assert_eq!(
            (
                mesh.faces,
                mesh.quads,
                mesh.holes,
                mesh.vertices.len(),
                mesh.indices.len(),
            ),
            expected
        );
        black_box(mesh);
    }

    let mut batch_us = Vec::with_capacity(BATCHES);
    for _ in 0..BATCHES {
        let start = Instant::now();
        for _ in 0..ITERATIONS {
            let mesh = build_mesh(&world, pos, true, [0; 3], 1).unwrap();
            assert_eq!(
                (
                    mesh.faces,
                    mesh.quads,
                    mesh.holes,
                    mesh.vertices.len(),
                    mesh.indices.len(),
                ),
                expected
            );
            black_box(mesh);
        }
        batch_us.push(start.elapsed().as_secs_f64() * 1_000_000.0 / ITERATIONS as f64);
    }
    batch_us.sort_by(f64::total_cmp);
    eprintln!(
        "fixed mesher: median {:.1} us/build, geometry {:?}",
        batch_us[BATCHES / 2],
        expected
    );
}

#[test]
fn snapshot_build_matches_direct_mesh_build() {
    let pos = ChunkPos::new(-2, 3);
    let mut world = World::new(20261205);
    world.stream(pos, 16, 128, 9, 0, Instant::now() + Duration::from_secs(30));
    assert!(world.has_neighbors(pos));

    for step in [1, 4] {
        let origin = [32, -16, 48];
        let direct = build_mesh(&world, pos, true, origin, step).unwrap();
        let snapshot = snapshot(&world, pos, origin, step).unwrap();
        let bytes = mesh::snapshot_bytes(&snapshot);
        assert!(bytes > 0);
        let extra = world
            .chunk(pos)
            .map_or(0, |chunk| chunk.surface().byte_size());
        assert_eq!(snapshot_reservation(&world, pos, &snapshot), bytes + extra);
        let copied = build_snapshot(&snapshot, true);
        assert_eq!(direct.faces, copied.faces);
        assert_eq!(direct.quads, copied.quads);
        assert_eq!(direct.holes, copied.holes);
        assert_eq!(direct.indices, copied.indices);
        assert_eq!(direct.section_counts, copied.section_counts);
        let vertices = |mesh: &MeshData| {
            mesh.vertices
                .iter()
                .map(|v| (v.pos, v.packed))
                .collect::<Vec<_>>()
        };
        assert_eq!(vertices(&direct), vertices(&copied));
    }
}

mod lod_edges;
mod lod_projection;
mod lod_seams;
mod lod_storage;
pub(in crate::world) use lod_storage::progressive;
