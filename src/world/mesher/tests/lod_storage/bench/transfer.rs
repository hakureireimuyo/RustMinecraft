//! Measure material loss separately from the geometry error of a fixed simplification.
use super::*;
use glam::Vec3;

pub(super) struct Face {
    p: [Vec3; 3],
    min: Vec3,
    max: Vec3,
    ids: [BlockId; 2],
}

impl Face {
    pub(super) fn new(p: [Vec3; 3], ids: [BlockId; 2]) -> Self {
        let [a, b, c] = p;
        Self {
            p,
            min: a.min(b).min(c),
            max: a.max(b).max(c),
            ids,
        }
    }

    fn distance2(&self, q: Vec3) -> f32 {
        let [a, b, c] = self.p;
        let n = (b - a).cross(c - a);
        let mut best = f32::INFINITY;
        for (u, v) in [(a, b), (b, c), (c, a)] {
            let edge = v - u;
            if edge.cross(q - u).dot(n) < 0.0 || n == Vec3::ZERO {
                let t = ((q - u).dot(edge) / edge.length_squared()).clamp(0., 1.);
                best = best.min(q.distance_squared(u + t * edge));
            }
        }
        if best.is_finite() {
            best
        } else {
            (q - a).dot(n).powi(2) / n.length_squared()
        }
    }
}

pub(super) fn nearest(faces: &[Face], q: Vec3) -> usize {
    let mut best = f32::INFINITY;
    let mut index = None;
    for (i, f) in faces.iter().enumerate() {
        if q.distance_squared(q.clamp(f.min, f.max)) >= best {
            continue;
        }
        let d = f.distance2(q);
        if d < best {
            best = d;
            index = Some(i);
        }
    }
    index.unwrap()
}

fn transfer(input: &[Face], p: [Vec3; 3]) -> [BlockId; 2] {
    let center = p.into_iter().sum::<Vec3>() / 3.;
    let first = input[nearest(input, center)].ids;
    // Each strategy reads only its own previous level. Ties favor the earliest sample.
    let mut votes = vec![first[1]];
    for v in p {
        for q in [center.lerp(v, 0.65), center.lerp(v, -0.4)] {
            votes.push(input[nearest(input, q)].ids[1]);
        }
    }
    let count = |id| votes.iter().filter(|&&v| v == id).count();
    let winner = votes
        .iter()
        .copied()
        .rev()
        .max_by_key(|&id| count(id))
        .unwrap();
    [first[0], winner]
}

#[test]
fn lod_storage_material_transfer() {
    let [a, b, c] = [Vec3::ZERO, Vec3::X, Vec3::Y];
    let stone = Face::new([a, b, c], [block::STONE; 2]);
    assert_eq!(stone.distance2(Vec3::new(0.2, 0.2, 1.)), 1.);
    assert_eq!(stone.distance2(Vec3::ONE), 1.5);
    assert_eq!(stone.distance2(-Vec3::ONE), 3.);
    let input = [
        stone,
        Face::new([a, b, c].map(|p| p + Vec3::Z), [block::SNOW; 2]),
    ];
    assert_eq!(transfer(&input, [a, b, c]), [block::STONE; 2]);
    assert_eq!(
        transfer(&input, [a, b, c].map(|p| p + Vec3::Z)),
        [block::SNOW; 2]
    );
}

mod measure;
use measure::measure;

#[test]
#[ignore = "requires Python 3 and libmeshoptimizer.so.2d (0.20)"]
fn lod_storage_material_benchmark() {
    let world = source::world();
    measure("terrain", |x, z, greedy| {
        source::terrain(&world, x, z, greedy)
    });
    measure("terraces", |x, z, greedy| {
        let mut builder = MeshBuilder::new([16 * x, 0, 16 * z], greedy, 16);
        mesh_full(&mut builder, 16, |[u, y, v]| {
            let (u, v) = (16 * x + u, 16 * z + v);
            let h = 4 + (u + 2 * v).div_euclid(5).rem_euclid(8);
            if y > h {
                block::AIR
            } else if y < h {
                block::STONE
            } else if u.rem_euclid(9) == 0 {
                block::SNOW
            } else if v.rem_euclid(7) < 3 {
                block::GRASS
            } else {
                block::SAND
            }
        });
        builder.finish()
    });
    measure("road", |x, z, greedy| {
        let mut builder = MeshBuilder::new([16 * x, 0, 16 * z], greedy, 1);
        mesh_full(&mut builder, 1, |[u, y, v]| {
            if y > 0 {
                block::AIR
            } else {
                road(u + 16 * x, v + 16 * z)
            }
        });
        builder.finish()
    });
}

fn road(x: i32, z: i32) -> BlockId {
    if x == 23 || z == 41 {
        block::SNOW
    } else {
        block::BASALT
    }
}

#[test]
fn lod_storage_road_color() {
    use image::{Rgba, RgbaImage};
    let color = |id| {
        let [r, g, b] = block::info(id).color;
        Rgba([r, g, b, 255])
    };
    let base = color(block::BASALT);
    let image = RgbaImage::from_fn(64, 64, |x, z| color(road(x as i32, z as i32)));
    let chain = crate::texture::mipmap::generate(&image);
    for (i, img) in chain.iter().enumerate().take(4).skip(1) {
        let scale = 1 << i;
        let mut hits = 0;
        for (x, z, pixel) in img.enumerate_pixels() {
            let line = x == 23 / scale || z == 41 / scale;
            assert_eq!(*pixel != base, line);
            hits += usize::from(line);
        }
        let mut bytes = 0;
        let mut mixed = 0;
        for x in (0..img.width()).step_by(8) {
            for z in (0..img.height()).step_by(8) {
                let tile = image::imageops::crop_imm(img, x, z, 8, 8).to_image();
                if tile.pixels().any(|p| p != tile.get_pixel(0, 0)) {
                    mixed += 1;
                    bytes += compress(tile.as_raw(), Compression::default()).len();
                }
            }
        }
        println!(
            "road color L{} visible_texels={hits} mixed_tiles={mixed} extra_zlib_bytes={bytes}",
            i + 1
        );
    }
}
