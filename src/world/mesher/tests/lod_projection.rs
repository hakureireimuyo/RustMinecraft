//! Compare material transfer independently of silhouette simplification.
use super::*;
use std::collections::BTreeMap;

mod colors;
mod charts;

// (face, u, v) -> all visible depths on that ray, in block coordinates.
type Rays = BTreeMap<(usize, u16, u16), BTreeMap<u16, BlockId>>;

fn rays(mesh: MeshData) -> Rays {
    let mut rays = Rays::new();
    for quad in mesh.vertices.chunks_exact(4) {
        let face = (quad[0].packed & 7) as usize;
        let id = (quad[0].packed >> Vertex::BLOCK_SHIFT) as BlockId;
        let (u, v) = FACES[face].axes;
        let min = |axis: usize| quad.iter().map(|p| p.pos[axis]).min().unwrap();
        let depth = min(FACES[face].normal_axis);
        let hits = rays.entry((face, min(u), min(v))).or_default();
        assert!(hits.insert(depth, id).is_none());
    }
    assert_eq!(mesh.quads, mesh.faces, "expected unit faces");
    rays
}

fn scene(sample: impl Fn([i32; 3]) -> BlockId) -> Rays {
    let mut builder = MeshBuilder::new([0; 3], false, 16);
    mesh_full(&mut builder, 16, |p| {
        if p.iter().all(|v| (0..16).contains(v)) {
            sample(p)
        } else {
            block::AIR
        }
    });
    rays(builder.finish())
}

fn terrain() -> Rays {
    let pos = ChunkPos::new(-2, 3);
    let mut world = World::new(20261205);
    world.stream(pos, 16, 128, 9, 0, Instant::now() + Duration::from_secs(30));
    assert!(world.has_neighbors(pos));
    let (x, z) = pos.origin();
    rays(build_mesh(&world, pos, false, [x, 0, z], 1).unwrap())
}

fn nearest(hits: &BTreeMap<u16, BlockId>, target: f32, radius: f32) -> Option<u16> {
    hits.keys()
        .copied()
        .filter(|&d| (f32::from(d) - target).abs() <= radius)
        .min_by(|&a, &b| {
            (f32::from(a) - target)
                .abs()
                .total_cmp(&(f32::from(b) - target).abs())
        })
}

fn measure(name: &str, rays: Rays) {
    let mut total = 0;
    let mut hidden = 0;
    let mut wrong_material = 0;
    for (&(face, _, _), hits) in &rays {
        let front = if face % 2 == 0 {
            hits.last_key_value()
        } else {
            hits.first_key_value()
        }
        .unwrap();
        for (&depth, &id) in hits {
            total += 1;
            hidden += usize::from(*front.0 != depth);
            wrong_material += usize::from(*front.1 != id);
            for offset in [-0.25, 0.25] {
                assert_eq!(nearest(hits, f32::from(depth) + offset, 0.5), Some(depth));
            }
        }
    }
    println!("{name} faces={total} hidden={hidden} wrong_material={wrong_material}");
    if name == "bridge" || name == "islands" {
        assert!(wrong_material > 0);
    }
    colors::compare(name, &rays);
}

#[test]
fn compare_lod_projection() {
    measure("terrain", terrain());
    measure(
        "bridge",
        scene(|[x, y, z]| match y {
            0 => block::SAND,
            1..=7 if (x < 2 || x >= 14) && (4..12).contains(&z) => block::STONE,
            8 if (4..12).contains(&z) => block::JUNGLE_LOG,
            9 if (4..12).contains(&z) => block::GRASS,
            _ => block::AIR,
        }),
    );
    measure(
        "house",
        scene(|[x, y, z]| {
            if y == 15 {
                block::BASALT
            } else if x == 0 || x == 15 || z == 0 || z == 15 {
                if (4..12).contains(&y) && (4..12).contains(&x) {
                    block::SNOW
                } else {
                    block::TERRACOTTA
                }
            } else {
                block::AIR
            }
        }),
    );
    measure(
        "islands",
        scene(|[_, y, _]| match y {
            2 => block::GRASS,
            6 => block::SAND,
            10 => block::SNOW,
            _ => block::AIR,
        }),
    );
}

#[test]
fn projection_can_miss_or_cross_a_gap() {
    let hits = BTreeMap::from([(2, block::GRASS), (6, block::SAND)]);
    assert_eq!(nearest(&hits, 3.0, 0.5), None);
    assert_eq!(nearest(&hits, 4.25, 3.0), Some(6));
}

#[test]
fn transfer_lod_slope() {
    // Compare the upper envelope with a centered slope. The chart uses horizontal x,z.
    let source = scene(|[x, y, z]| {
        if y >= 2 + x / 2 {
            block::AIR
        } else if (3..6).contains(&z) {
            block::SAND
        } else {
            block::GRASS
        }
    });
    let mut chart = Rays::new();
    let mut missed = 0;
    for x in 0..16 {
        for z in 0..16 {
            let hits = &source[&(2, x, z)];
            let h = 2. + (f32::from(x) + 0.5) * 0.5;
            missed += usize::from(nearest(hits, h, 0.5).is_none());
            let depth = nearest(hits, h - 0.5, 0.5).expect("slope must reach a tread");
            assert_eq!(depth, 2 + x / 2);
            // A single chart for both triangles of this sloping plane.
            chart.insert((2, x, z), BTreeMap::from([(0, hits[&depth])]));
        }
    }
    assert_eq!(missed, 128);
    colors::compare("slope", &chart);
}
